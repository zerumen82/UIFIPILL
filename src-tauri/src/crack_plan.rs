// Pipeline de candidatas dirigido (E0-16/E0-17). Offline, sin RF.
// Éxito = .cracked escrito por hashcat (exit 0) o .cracked existente. Sin fakes.
use crate::commands::CmdResponse;
use crate::crack::valid_mask;
use crate::crack_ledger;
use crate::keygen::{self, KeygenAlg};
use crate::keyspace;
use crate::tools_detect::resolve_tool;
use crate::AppState;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{command, AppHandle, Emitter, Manager, State};
use tauri_plugin_shell::ShellExt;

static PLAN_CANCEL: once_cell::sync::Lazy<Mutex<Option<std::sync::Arc<AtomicBool>>>> =
    once_cell::sync::Lazy::new(|| Mutex::new(None));

#[derive(Debug, Clone, Serialize)]
pub struct PlanStage {
    pub id: String,
    pub label: String,
    pub kind: String,
    pub keyspace: Option<u64>,
    pub why: String,
    pub enabled: bool,
    pub skip_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CrackPlan {
    pub hash_file: String,
    pub ssid: String,
    pub bssid: String,
    pub stages: Vec<PlanStage>,
    pub cracked_already: bool,
    /// E0-41: fabricante inferido por OUI/SSID y su keyspace (None = sin match).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<keyspace::VendorProfile>,
    /// E0-41: veredicto de rendicion (None = sin perfil que juzgar).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surrender: Option<keyspace::Surrender>,
}

fn cracked_path(hash_file: &str) -> PathBuf {
    PathBuf::from(format!("{}.cracked", hash_file))
}

fn read_cracked(hash_file: &str) -> Option<String> {
    let p = cracked_path(hash_file);
    let txt = std::fs::read_to_string(p).ok()?;
    txt.lines().map(str::trim).find(|l| !l.is_empty()).map(|s| s.to_string())
}

/// F11/F12 cont.88: buscar una línea matching en todo `.cracked`, no aceptar
/// la primera no vacía si es obsoleta; `cracked_already` exige matching actual.
fn read_cracked_matching(hash_file: &str) -> Option<String> {
    let p = cracked_path(hash_file);
    let txt = std::fs::read_to_string(p).ok()?;
    txt.lines().map(str::trim).find(|l| !l.is_empty() && cracked_matches_hash(hash_file, l)).map(|s| s.to_string())
}

fn hashcat_prog() -> Result<String, String> {
    let (found, hc, _) = resolve_tool("hashcat.exe");
    if found || Path::new("hashcat.exe").exists() {
        Ok(if found { hc } else { "hashcat.exe".into() })
    } else {
        Err("hashcat.exe no encontrado. Colócalo en tools/ o define HASHCAT_PATH.".into())
    }
}

/// Mayor de hashcat (p.ej. 8 para v8.x). None si no se puede determinar.
fn hashcat_major() -> Option<u32> {
    let prog = hashcat_prog().ok()?;
    for args in [["--version"].as_slice(), ["-V"].as_slice()] {
        let wd = Path::new(&prog).parent().unwrap_or_else(|| Path::new("."));
        if let Ok(out) = crate::process_util::hidden_command(&prog).current_dir(wd).args(args).output() {
            let s = String::from_utf8_lossy(&out.stdout);
            let s = if s.trim().is_empty() { String::from_utf8_lossy(&out.stderr) } else { s };
            // Ej.: "v8.0.0", "hashcat (v7.1.2) starting..."
            if let Some(pos) = s.find(|c: char| c.is_ascii_digit()) {
                let rest = &s[pos..];
                let num: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                if let Ok(n) = num.parse::<u32>() { return Some(n); }
            }
        }
    }
    None
}


fn supports_pcfg(major: Option<u32>) -> bool {
    major.map(|m| m >= 8).unwrap_or(false)
}

/// E0-34: `.22000` con material real (≥1 línea WPA*01/WPA*02). El plan y la
/// fuerza bruta no deben lanzar hashcat contra un fichero vacío.
pub(crate) fn count_hashes(hash_file: &str) -> usize {
    std::fs::read_to_string(hash_file)
        .map(|s| s.lines().filter(|l| {
            let t = l.trim_start();
            t.starts_with("WPA*01*") || t.starts_with("WPA*02*")
        }).count())
        .unwrap_or(0)
}

/// Estima keyspace de una máscara hashcat (charset built-in). None si inválida/desconocida.
pub fn mask_keyspace(mask: &str) -> Option<u64> {
    if !valid_mask(mask) { return None; }
    let mut total: u64 = 1;
    let mut it = mask.chars().peekable();
    while let Some(ch) = it.next() {
        let n: u64 = if ch == '?' {
            match it.next()? {
                'l' | 'u' => 26,
                'd' => 10,
                's' => 33,
                'a' => 95,
                'b' => 256,
                'h' | 'H' => 16,
                _ => return None,
            }
        } else {
            1
        };
        total = total.checked_mul(n)?;
    }
    Some(total)
}

fn sanitize_ssid_literal(ssid: &str) -> Option<String> {
    let s = ssid.trim();
    if s.is_empty() || s.len() > 12 { return None; }
    // Literales seguros para máscara hashcat (valid_mask permite estos)
    if s.chars().all(|c| c.is_ascii_graphic() && !"&;|$`<>(){}\n\r?".contains(c)) {
        Some(s.to_string())
    } else {
        None
    }
}

/// Máscaras de bajo coste derivadas del SSID (heurísticas conservadoras, documentadas).
fn derive_masks(ssid: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    // Universales: patrones numéricos muy comunes en routers domésticos.
    for (m, why) in [
        ("?d?d?d?d?d?d?d?d", "8 dígitos (patrón numérico frecuente en routers)"),
        ("?d?d?d?d?d?d?d?d?d?d", "10 dígitos (teléfono/móvil como clave)"),
    ] {
        out.push((m.to_string(), why.to_string()));
    }
    // Derivado del SSID: literal + sufijo numérico corto, solo si el SSID es seguro como literal.
    if let Some(lit) = sanitize_ssid_literal(ssid) {
        for (suf, why) in [
            ("?d?d?d?d", "SSID + 4 dígitos (sufijo numérico corto)"),
            ("?d?d?d?d?d?d?d?d", "SSID + 8 dígitos"),
        ] {
            let m = format!("{}{}", lit, suf);
            if let Some(k) = mask_keyspace(&m) {
                // Solo si el espacio sigue siendo acotado (<= ~10^10)
                if k <= 10_000_000_000u64 {
                    out.push((m, format!("{} — derivado del SSID «{}»", why, lit)));
                }
            }
        }
    }
    out
}

fn wordlist_search_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(manifest) = std::env::var("CARGO_MANIFEST_DIR") {
        if let Some(ws) = Path::new(&manifest).parent() {
            dirs.push(ws.join("tools"));
            dirs.push(ws.join("tools").join("wordlists"));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(p) = exe.parent() {
            dirs.push(p.join("tools"));
            dirs.push(p.join("tools").join("wordlists"));
            dirs.push(p.join("_up_").join("tools"));
            dirs.push(p.join("_up_").join("tools").join("wordlists"));
        }
    }
    for d in crate::tools_detect::install_dirs_pub() {
        dirs.push(d.join("wordlists"));
        dirs.push(d);
    }
    dirs
}

fn find_wordlist(name_fragment: &str) -> Option<String> {
    let frag = name_fragment.to_lowercase();
    let mut candidates: Vec<PathBuf> = Vec::new();
    // exact name in known dirs
    for dir in wordlist_search_dirs() {
        candidates.push(dir.join(name_fragment));
    }
    for c in &candidates {
        if c.exists() { return Some(c.to_string_lossy().into_owned()); }
    }
    // fragment match
    for dir in wordlist_search_dirs() {
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().and_then(|x| x.to_str()).map(|x| x.eq_ignore_ascii_case("txt")).unwrap_or(false)
                    && p.file_name().and_then(|n| n.to_str()).map(|n| n.to_lowercase().contains(&frag)).unwrap_or(false) {
                    return Some(p.to_string_lossy().into_owned());
                }
            }
        }
    }
    None
}

/// Busca wordlists adicionales y exportaciones de candidatas (p.ej. PassGAN/PassGPT)
/// colocadas por el usuario en tools/ o tools/wordlists/.
fn find_extra_wordlists(exclude: Option<&str>) -> Vec<(String, String)> {
    // 1.0.113: nombres REALES actuales de SecLists (bundled en
    // tools/wordlists/) + alias legacy por si el usuario suelta ficheros
    // con los nombres antiguos. Orden: baratas/targeted primero.
    let names = [
        "probable-v2-wpa-top4800.txt",
        "probable-v2_top-12000.txt",
        "Spanish_Pwdb_common-password-list-top-150.txt",
        "darkweb2017_top-10000.txt",
        "Pwdb_top-1000000.txt",
        "xato-net-10-million-passwords-1000000.txt",
        "10-million-password-list-top-1000000.txt",
        "probable-v2-top1575.txt",
        "probable-v2-top12000.txt",
        "darkweb2017-top10000.txt",
        "passwords.txt",
        "common.txt",
    ];
    let mut out: Vec<(String, String)> = Vec::new();
    let ex = exclude.unwrap_or("").to_lowercase();
    let mut push = |label: String, p: String| {
        if p.to_lowercase() == ex { return; }
        if out.iter().any(|(_, x): &(String, String)| x.to_lowercase() == p.to_lowercase()) { return; }
        out.push((label, p));
    };
    for n in names {
        if let Some(p) = find_wordlist(n) {
            push(n.to_string(), p);
        }
    }
    // Candidatas generadas externamente (ML/PCFG exportadas a fichero)
    let prefixes = ["candidates", "passgan", "passgpt", "generated", "samples", "wordgen"];
    for dir in wordlist_search_dirs() {
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let p = e.path();
                if !p.is_file() { continue; }
                let fname = match p.file_name().and_then(|n| n.to_str()) { Some(s) => s.to_string(), None => continue };
                let lower = fname.to_lowercase();
                if !lower.ends_with(".txt") && !lower.ends_with(".lst") && !lower.ends_with(".dict") && !lower.ends_with(".wordlist") { continue; }
                if prefixes.iter().any(|pf| lower.starts_with(pf)) {
                    let full = p.to_string_lossy().into_owned();
                    push(fname, full);
                }
            }
        }
    }
    out
}

pub(crate) fn find_rule(name: &str) -> Option<String> {
    let (found, hc, _) = resolve_tool("hashcat.exe");
    let base = if found { PathBuf::from(&hc).parent().map(|p| p.to_path_buf()).unwrap_or_default() } else { PathBuf::new() };
    let p = base.join("rules").join(name);
    if p.exists() { return Some(p.to_string_lossy().into_owned()); }
    if let Ok(manifest) = std::env::var("CARGO_MANIFEST_DIR") {
        if let Some(ws) = Path::new(&manifest).parent() {
            let q = ws.join("tools").join("rules").join(name);
            if q.exists() { return Some(q.to_string_lossy().into_owned()); }
        }
    }
    None
}

/// E0-42: asset bundled de hashcat (p.ej. `hashcat.hcstat2`) en los mismos
/// directorios que las wordlists (`tools/`, `_up_/tools/`). Ruta absoluta para
/// pasarla a hashcat, que corre con `current_dir(tools/)`.
fn find_hashcat_asset(name: &str) -> Option<String> {
    for dir in wordlist_search_dirs() {
        let p = dir.join(name);
        if p.exists() { return Some(p.to_string_lossy().into_owned()); }
    }
    None
}

/// E0-42: parámetros de `-g` (count, seed, func min/max) desde config.
fn gen_rules_params() -> (u64, u64, u64, u64) {
    (
        crate::app_config::num("crack.generatedRules.count", 50),
        crate::app_config::num("crack.generatedRules.seed", 20_261_213),
        crate::app_config::num("crack.generatedRules.funcMin", 1),
        crate::app_config::num("crack.generatedRules.funcMax", 4),
    )
}

/// E0-42: flags de markov para `-a 3` si el hcstat2 bundled existe y el umbral
/// es > 0. Reordena por probabilidad; no amplía el espacio.
fn markov_args() -> Vec<String> {
    let name = crate::app_config::text("crack.markov.hcstat2", "");
    let threshold = crate::app_config::num("crack.markov.threshold", 0);
    let mut out = Vec::new();
    if !name.trim().is_empty() {
        if let Some(p) = find_hashcat_asset(&name) {
            out.push(format!("--markov-hcstat2={}", p));
        }
    }
    if threshold > 0 {
        out.push(format!("--markov-threshold={}", threshold));
    }
    out
}
/// Cubre nombres de fábrica con sufijo numérico (`Livebox-1234`) o hexadecimal
/// (`WIFI_4F2A`). Sustituir el sufijo por `?d`/`?h` es mucho más barato que
/// `SSID + ?d×8` y ataca justo la parte que varía entre routers del mismo modelo.
fn ssid_pattern_masks(ssid: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let s = ssid.trim();
    if s.len() < 4 { return out; }
    // Sufijo decimal (1..=8 dígitos) al final del nombre.
    let digits: String = s.chars().rev().take_while(|c| c.is_ascii_digit()).collect::<String>()
        .chars().rev().collect();
    if (1..=8).contains(&digits.len()) && digits.len() < s.len() {
        let prefix = &s[..s.len() - digits.len()];
        // El prefijo debe ser literal seguro para la máscara (se conserva el
        // separador: `Livebox-` → `Livebox-?d?d?d?d`).
        if let Some(lit) = sanitize_ssid_literal(prefix) {
            let m = format!("{}{}", lit, "?d".repeat(digits.len()));
            if mask_keyspace(&m).map(|k| k <= 1_000_000).unwrap_or(false) {
                out.push((m.clone(), format!("Patrón del SSID: {} (sufijo decimal variable)", m)));
            }
        }
    }
    // Sufijo hexadecimal (4..=8) con al menos una letra a-f, al final del nombre.
    let hexs: String = s.chars().rev().take_while(|c| c.is_ascii_hexdigit()).collect::<String>()
        .chars().rev().collect();
    let has_hex_letter = hexs.chars().any(|c| c.is_ascii_alphabetic());
    if has_hex_letter && (4..=8).contains(&hexs.len()) && hexs.len() < s.len() {
        let prefix = &s[..s.len() - hexs.len()];
        if let Some(lit) = sanitize_ssid_literal(prefix) {
            let m = format!("{}{}", lit, "?h".repeat(hexs.len()));
            if mask_keyspace(&m).map(|k| k <= 1_000_000).unwrap_or(false) && !out.iter().any(|(x, _)| *x == m) {
                out.push((m.clone(), format!("Patrón del SSID: {} (sufijo hex variable)", m)));
            }
        }
    }
    out
}

/// E0-33/E0-34: identidad del material que prueba una etapa. El registro
/// persistente solo salta una etapa si el material es EXACTAMENTE el mismo:
/// wordlist ampliada, regla nueva o máscara distinta reactivan la etapa.
/// `ssid`/`bssid` entran aquí porque los diccionarios generados del objetivo
/// dependen de ellos (y del año, que cambia sus sufijos).
pub(crate) fn stage_material(stage: &PlanStage, ssid: &str, bssid: &str, external_generator: Option<&str>) -> Option<String> {
    match stage.kind.as_str() {
        "mask" => {
            let mask = stage.label.strip_prefix("Máscara: ").unwrap_or(&stage.label);
            Some(format!("mask:{}", mask))
        }
        "wordlist" => find_wordlist("rockyou.txt").map(|p| crack_ledger::file_material(&p)),
        "wordlist_rule" => {
            let wl = find_wordlist("rockyou.txt")?;
            let rule_name = if stage.id == "rockyou_dive" { "dive.rule" }
                else if stage.id == "rockyou_best66" { "best66.rule" }
                else { "best64.rule" };
            let rule = find_rule(rule_name)?;
            Some(format!("{}|{}", crack_ledger::file_material(&wl), crack_ledger::file_material(&rule)))
        }
        // E0-42: la identidad incluye count/seed/func min-max y el hash de la
        // wordlist: cambiar la semilla o el número de reglas reactiva la etapa.
        "rules_generated" => {
            let wl = find_wordlist("rockyou.txt")?;
            let (count, seed, fmin, fmax) = gen_rules_params();
            Some(format!(
                "genrules:{}:{}:{}:{}|{}",
                count, seed, fmin, fmax,
                crack_ledger::file_material(&wl)
            ))
        }
        "wordlist_path" => {
            let p = stage.path.clone().or_else(|| {
                let name = stage.label.strip_prefix("Diccionario ").unwrap_or("");
                find_wordlist(name)
            })?;
            Some(crack_ledger::file_material(&p))
        }
        // Diccionario del objetivo: generado en cada ejecución a partir de
        // SSID/BSSID/pistas. El año entra en la identidad porque los sufijos
        // de año cambian el contenido.
        "dict_ssid" | "dict_ssid_hybrid" => Some(format!(
            "{}:{}|{}|{}", stage.kind, ssid.trim().to_lowercase(), bssid.trim().to_lowercase(), current_year()
        )),
        "hybrid_wordlist" => {
            let wl = find_wordlist("rockyou.txt")?;
            Some(format!("{}|{}", crack_ledger::file_material(&wl), hybrid_mask(stage)?))
        }
        "pcfg" => Some(format!("pcfg:v{}:default-grammar", hashcat_major().unwrap_or(0))),
        "keygen" => Some(format!("keygen:{}", stage.id)),
        "external_wordlist" | "external_feed" | "external_slow" | "external" => {
            external_generator.map(crack_ledger::file_material)
        }
        _ => None,
    }
}

/// Máscara del sufijo de las etapas híbridas `-a 6` (wordlist + máscara).
fn hybrid_mask(stage: &PlanStage) -> Option<&'static str> {
    if stage.id.ends_with("_2d") { Some("?d?d") }
    else if stage.id.ends_with("_1d") { Some("?d") }
    else { None }
}

fn current_year() -> i32 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map(|d| 1970 + (d.as_secs() / 31_536_000) as i32)
        .unwrap_or(2026)
}

/// 1.0.112: presupuesto por etapa en modo acotado (auto-crack), a la tasa
/// MEDIDA de esta GPU en -m 22000 (473 kH/s): ~lo que tardaría el espacio
/// completo, con techo 90 s. Sin esto, best64 (918 M ≈ 32 min) consumía
/// los 5 min del auto-crack y las etapas posteriores (híbridos/máscaras)
/// nunca se alcanzaban (WIFI2, 2026-12-11).
///
/// 1.0.121: el presupuesto debe cubrir también el ARRANQUE de hashcat
/// dentro del deadline (medido 2026-12-13 sobre el .22000 real de
/// sagemcomDEF0, 5 hashes, hashcat instalado): warm ≈6 s (init de
/// dispositivo + carga de kernel), pero el primer `-a 3` sin `amp_a3`
/// cacheado tarda **35 s** en compilar el kernel OpenCL. Con el suelo
/// anterior de 20 s, las máscaras triviales (10 y 65.536 candidatas)
/// morían a mitad de compilación —la caché nunca se escribía y cada
/// auto-crack repetía el mismo TIMEOUT— y rockyou (presupuesto 30 s <
/// ~6 s de arranque + 29,7 s de crack a 473 kH/s) tampoco llegaba
/// nunca a agotarse en modo acotado. Ahora: overhead fijo de arranque
/// (20 s) + keyspace/tasa, con suelo de 50 s (cubre la compilación en
/// frío) y el mismo techo de 90 s para las etapas grandes.
const HASHCAT_OVERHEAD_SECS: u64 = 20;
const STAGE_BUDGET_FLOOR_SECS: u64 = 50;
fn stage_budget_secs(keyspace: Option<u64>) -> u64 {
    match keyspace {
        Some(ks) => (HASHCAT_OVERHEAD_SECS + ks / 473_000).clamp(STAGE_BUDGET_FLOOR_SECS, 90),
        None => 60,
    }
}

pub fn build_plan(hash_file: &str, ssid: &str, bssid: &str, external_generator: Option<&str>) -> CrackPlan {
    let cracked_already = read_cracked_matching(hash_file).is_some();
    let hc_ok = hashcat_prog().is_ok();
    let mut stages: Vec<PlanStage> = Vec::new();
    // E0-41: perfil del fabricante por OUI/SSID. Aditivo: si no hay match, el
    // plan actual sigue igual.
    let profile = keyspace::profile_for(ssid, bssid);

    // 1) Keygen determinista (CPU, sin GPU)
    let alg = keygen::detect_alg(ssid);
    match alg {
        KeygenAlg::Comtrend => {
            let (ks, why) = match keygen::comtrend_keys(ssid, bssid) {
                Ok(k) => (Some(k.len() as u64), format!("Comtrend (Jazztel_/WLAN_): {} candidato(s) determinista(s) desde SSID+BSSID — verificación directa.", k.len())),
                Err(e) => (None, format!("Comtrend detectado pero BSSID inválido: {}", e)),
            };
            stages.push(PlanStage {
                id: "keygen_comtrend".into(),
                label: "Keygen Comtrend (claves de fábrica)".into(),
                kind: "keygen".into(),
                keyspace: ks,
                why,
                enabled: hc_ok && ks.is_some(),
                path: None,
                skip_reason: if !hc_ok { Some("hashcat.exe no disponible".into()) } else if ks.is_none() { Some("BSSID inválido para este keygen".into()) } else { None },
            });
        }
        KeygenAlg::Thomson => {
            stages.push(PlanStage {
                id: "keygen_thomson".into(),
                label: "Keygen Thomson/SpeedTouch (claves de fábrica)".into(),
                kind: "keygen".into(),
                keyspace: Some(21_840_192),
                why: "Búsqueda Thomson (RouterKeygen, SHA1 CP+AÑO+SEMANA+dic 2004-2012). CPU con threads, verificación con hashcat.".into(),
                enabled: hc_ok,
                path: None,
                skip_reason: if !hc_ok { Some("hashcat.exe no disponible".into()) } else { None },
            });
        }
        KeygenAlg::None => {}
    }

    // 1.5) E0-41: máscaras documentadas del FABRICANTE (perfil OUI/SSID),
    // delante de las genéricas. El keyspace manda en el veredicto; la máscara
    // solo se habilita si cabe en el presupuesto de etapa (≤10^8, igual que las
    // genéricas). Si no, se muestra con su coste real y el motivo.
    if let Some(prof) = &profile {
        for (i, m) in prof.masks.iter().enumerate() {
            let ks = mask_keyspace(m);
            let within = ks.map(|k| k > 0 && k <= 100_000_000u64).unwrap_or(false);
            stages.push(PlanStage {
                id: format!("mask_profile_{}", i),
                label: format!("Máscara: {}", m),
                kind: "mask".into(),
                keyspace: ks,
                why: format!(
                    "Perfil {} ({}) — {} — fuente: {}",
                    prof.vendor,
                    prof.confidence,
                    prof.note,
                    prof.source.as_deref().unwrap_or("tabla local")
                ),
                enabled: hc_ok && within,
                path: None,
                skip_reason: if !hc_ok {
                    Some("hashcat.exe no disponible".into())
                } else if !within {
                    Some(format!(
                        "Perfil {}: máscara fuera del presupuesto de etapa (≤10^8); veredicto {}",
                        prof.vendor, prof.verdict
                    ))
                } else {
                    None
                },
            });
        }
    }

    // 2) Máscaras derivadas (bajo coste → mayor)
    let mut masks = derive_masks(ssid);
    // No duplicar una máscara que ya trae el perfil del fabricante.
    if let Some(prof) = &profile {
        masks.retain(|(m, _)| !prof.masks.iter().any(|x| x == m));
    }
    masks.sort_by_key(|(m, _)| mask_keyspace(m).unwrap_or(u64::MAX));
    for (i, (m, why)) in masks.into_iter().enumerate() {
        let ks = mask_keyspace(&m);
        // M-10: acotar máscaras del plan a 10^8 (8 dígitos). 10^9/10^10 son
        // horas de GPU y en este entorno agotan el presupuesto antes de llegar a
        // los diccionarios. Siguen disponibles manualmente con crack_custom.
        let enabled = hc_ok && ks.map(|k| k > 0 && k <= 100_000_000u64).unwrap_or(false);
        stages.push(PlanStage {
            id: format!("mask_{}", i),
            label: format!("Máscara: {}", m),
            kind: "mask".into(),
            keyspace: ks,
            why,
            enabled,
            path: None,
            skip_reason: if !hc_ok { Some("hashcat.exe no disponible".into()) }
                else if !enabled { Some("Keyspace >10^8 (demasiado lento para el plan; usar crack_custom manual)".into()) }
                else { None },
        });
    }

    // 2b) E0-34: máscaras del PATRÓN del SSID (sufijo numérico/hex del propio
    // nombre). Baratas (≤10^6) y dirigidas a la parte que cambia entre routers
    // del mismo modelo: `Livebox-1234` → `Livebox-?d?d?d?d`.
    for (i, (m, why)) in ssid_pattern_masks(ssid).into_iter().enumerate() {
        let ks = mask_keyspace(&m);
        stages.push(PlanStage {
            id: format!("mask_ssid_{}", i),
            label: format!("Máscara: {}", m),
            kind: "mask".into(),
            keyspace: ks,
            why,
            enabled: hc_ok && ks.map(|k| k > 0 && k <= 1_000_000u64).unwrap_or(false),
            path: None,
            skip_reason: if !hc_ok { Some("hashcat.exe no disponible".into()) }
                else if !ks.map(|k| k > 0 && k <= 1_000_000u64).unwrap_or(false) { Some("Patrón del SSID fuera de presupuesto (≤10^6)".into()) }
                else { None },
        });
    }

    // 3) Diccionarios locales
    let mut primary_wl: Option<String> = None;
    if let Some(wl) = find_wordlist("rockyou.txt") {
        primary_wl = Some(wl.clone());
        stages.push(PlanStage {
            id: "rockyou".into(),
            label: "Diccionario rockyou.txt".into(),
            kind: "wordlist".into(),
            keyspace: Some(14_344_391),
            why: format!("Wordlist local: {} (ataque -a 0).", wl),
            enabled: hc_ok,
            path: None,
            skip_reason: if !hc_ok { Some("hashcat.exe no disponible".into()) } else { None },
        });
        if let Some(rule) = find_rule("best64.rule") {
            stages.push(PlanStage {
                id: "rockyou_best64".into(),
                label: "rockyou.txt + best64.rule".into(),
                kind: "wordlist_rule".into(),
                keyspace: Some(14_344_391 * 64),
                why: format!("Wordlist {} con regla {} (mutaciones comunes).", wl, rule),
                enabled: hc_ok,
                path: None,
                skip_reason: if !hc_ok { Some("hashcat.exe no disponible".into()) } else { None },
            });
        }
        if let Some(rule) = find_rule("best66.rule") {
            stages.push(PlanStage {
                id: "rockyou_best66".into(),
                label: "rockyou.txt + best66.rule".into(),
                kind: "wordlist_rule".into(),
                keyspace: Some(14_344_391u64 * 66),
                why: format!("Wordlist {} con regla {} (mutaciones comunes, coste acotado).", wl, rule),
                enabled: hc_ok,
                path: None,
                skip_reason: if !hc_ok { Some("hashcat.exe no disponible".into()) } else { None },
            });
        }
        if let Some(rule) = find_rule("dive.rule") {
            // M-13: rockyou (14 M) × dive (~98 k reglas) ≈ 1,4 BILLONES de
            // combinaciones: el plan automático se quedaba aquí 5 min y se
            // cortaba sin llegar al resto. Se omite con motivo (sigue
            // disponible con crack_custom manual).
            let ks = 14_344_391u64 * 100_000;
            let too_big = ks > 1_000_000_000;
            stages.push(PlanStage {
                id: "rockyou_dive".into(),
                label: "rockyou.txt + dive.rule".into(),
                kind: "wordlist_rule".into(),
                keyspace: Some(ks),
                why: format!("Wordlist {} con regla {} (más mutaciones; puede tardar bastante).", wl, rule),
                enabled: hc_ok && !too_big,
                path: None,
                skip_reason: if !hc_ok { Some("hashcat.exe no disponible".into()) }
                    else if too_big { Some("Keyspace >10^9 (demasiado lento para el plan; usar crack_custom manual)".into()) }
                    else { None },
            });
        }
        // E0-34: híbrido -a 6 (rockyou + sufijo numérico). 1 dígito = 143 M
        // (~5 min a 490 kH/s): cabe en el plan. 2 dígitos = 1,43 G (~48 min):
        // se marca con el coste real y queda fuera del plan automático.
        stages.push(PlanStage {
            id: "hybrid_rockyou_1d".into(),
            label: "rockyou.txt + 1 dígito (híbrido -a 6)".into(),
            kind: "hybrid_wordlist".into(),
            keyspace: Some(14_344_391u64 * 10),
            why: format!("Wordlist {} con un dígito añadido (hashcat -a 6): cubre «clave7», «clave1»…", wl),
            enabled: hc_ok,
            path: None,
            skip_reason: if !hc_ok { Some("hashcat.exe no disponible".into()) } else { None },
        });
        stages.push(PlanStage {
            id: "hybrid_rockyou_2d".into(),
            label: "rockyou.txt + 2 dígitos (híbrido -a 6)".into(),
            kind: "hybrid_wordlist".into(),
            keyspace: Some(14_344_391u64 * 100),
            why: format!("Wordlist {} con dos dígitos añadidos (hashcat -a 6): «clave12», «clave99»…", wl),
            enabled: false,
            path: None,
            skip_reason: Some("1,43·10^9 candidatas ≈ 48 min: fuera del plan automático (usar crack_custom -a 6)".into()),
        });
        // E0-42: reglas aleatorias reproducibles (-g con semilla). No son
        // adaptativas al hash: hashcat genera reglas random y las aplica; la
        // semilla hace el run reproducible y el material del ledger estable.
        let (gen_count, gen_seed, gen_fmin, gen_fmax) = gen_rules_params();
        let gen_ks = 14_344_391u64.saturating_mul(gen_count);
        let gen_budget_secs = crate::app_config::num("crack.maxStageHours", 2).max(1) * 3600;
        let gen_rate = crate::app_config::num("crack.rateHashesPerSec", 473_000).max(1);
        let gen_within = gen_ks > 0 && gen_ks / gen_rate <= gen_budget_secs;
        stages.push(PlanStage {
            id: "rules_generated".into(),
            label: format!("rockyou.txt + {} reglas aleatorias (-g, semilla {})", gen_count, gen_seed),
            kind: "rules_generated".into(),
            keyspace: Some(gen_ks),
            why: format!(
                "Reglas generadas por hashcat (-g {} — {}-{} funciones/regla, semilla {}): mutaciones aleatorias reproducibles, NO adaptadas al hash. Wordlist {}.",
                gen_count, gen_fmin, gen_fmax, gen_seed, wl
            ),
            enabled: hc_ok && gen_within,
            path: None,
            skip_reason: if !hc_ok {
                Some("hashcat.exe no disponible".into())
            } else if gen_count == 0 {
                Some("count=0 en config (nada que generar)".into())
            } else if !gen_within {
                Some(format!(
                    "keyspace ~{} > maxStageHours ({} h): fuera del plan automático, lanzar a mano",
                    gen_ks,
                    crate::app_config::num("crack.maxStageHours", 2)
                ))
            } else {
                None
            },
        });
    } else {
        stages.push(PlanStage {
            id: "rockyou".into(),
            label: "Diccionario rockyou.txt".into(),
            kind: "wordlist".into(),
            keyspace: None,
            why: "rockyou.txt no encontrado en tools/ (descárgalo y colócalo en tools/ para habilitar esta etapa).".into(),
            enabled: false,
            path: None,
            skip_reason: Some("rockyou.txt no encontrado en tools/".into()),
        });
    }
    // Diccionarios/candidatas adicionales detectados (top-N, exports PassGAN/PassGPT, etc.)
    let cand_prefixes = ["candidates", "passgan", "passgpt", "generated", "samples", "wordgen"];
    for (name, path) in find_extra_wordlists(primary_wl.as_deref()) {
        let lower = name.to_lowercase();
        let is_cand = cand_prefixes.iter().any(|pf| lower.starts_with(pf));
        let id = format!("wl_{}", name.replace(|c: char| !c.is_ascii_alphanumeric(), "_").to_lowercase());
        let (label, why) = if is_cand {
            (format!("Candidatas {}", name), format!("Wordlist de candidatas detectada (p.ej. export PassGAN/PassGPT/PCFG): {} (ataque -a 0).", path))
        } else {
            (format!("Diccionario {}", name), format!("Wordlist local detectada: {} (ataque -a 0).", path))
        };
        stages.push(PlanStage {
            id,
            label,
            kind: "wordlist_path".into(),
            keyspace: None,
            why,
            enabled: hc_ok,
            path: Some(path.clone()),
            skip_reason: if !hc_ok { Some("hashcat.exe no disponible".into()) } else { None },
        });
    }

    // 3c) E0-34: diccionario derivado del PROPIO objetivo (SSID, partes del
    // SSID, leet, cola/OUI del BSSID, años y sufijos). Se genera con
    // `dictionary::generate_dictionary` (CPU) y se prueba con -a 0; la variante
    // híbrida le añade 4 dígitos con -a 6. Sirve para CUALQUIER red: no
    // depende de una wordlist externa.
    let s = ssid.trim();
    let dict_ok = hc_ok && !s.is_empty();
    let dict_reason = if !hc_ok {
        Some("hashcat.exe no disponible".into())
    } else if s.is_empty() {
        Some("Sin SSID: el diccionario del objetivo necesita el nombre de la red".into())
    } else {
        None
    };
    stages.push(PlanStage {
        id: "dict_ssid".into(),
        label: "Diccionario del propio objetivo (SSID/BSSID)".into(),
        kind: "dict_ssid".into(),
        keyspace: None,
        why: format!("Candidatas deterministas desde «{}» y su BSSID (variantes, leet, años, sufijos) — ataque -a 0.", s),
        enabled: dict_ok,
        path: None,
        skip_reason: dict_reason.clone(),
    });
    stages.push(PlanStage {
        id: "dict_ssid_hybrid".into(),
        label: "Diccionario del objetivo + 4 dígitos (híbrido -a 6)".into(),
        kind: "dict_ssid_hybrid".into(),
        keyspace: None,
        why: "Esas mismas candidatas con 4 dígitos añadidos (hashcat -a 6): «<ssid>2026» + «1234»…".into(),
        enabled: dict_ok,
        path: None,
        skip_reason: dict_reason,
    });

    // 4) PCFG (hashcat v8+, -a 4). MEDIDO el 2026-12-05 con v8.1.0 sobre un
    // .22000 real: la gramática por defecto son **26.386.266.585** candidatas
    // (≈15 h a 490 kH/s) y las construye el motor host del plugin (más lento
    // aún). Por eso la etapa se muestra con su coste REAL y queda fuera del
    // plan automático; se lanza a mano con `crack_custom` (modo 4).
    // Antes existía `pcfg_hints` pasando "hintwords=…": hashcat v8 NO tiene esa
    // opción (el segundo posicional de -a 4 es un RULESET) → etapa muerta que
    // siempre fallaba. Eliminada en vez de dejarla mintiendo.
    let major = hashcat_major();
    let pcfg_reason = if !hc_ok {
        "hashcat.exe no disponible".to_string()
    } else if !supports_pcfg(major) {
        format!("Requiere hashcat v8+ con ataque -a 4 PCFG (detectado: {}).",
            major.map(|m| format!("v{}", m)).unwrap_or_else(|| "versión desconocida".into()))
    } else {
        "26,4·10^9 candidatas (orientativo: ~15 h a ~490 kH/s en una RTX 3060 Ti): fuera del plan automático — lanzar a mano con crack_custom modo 4".into()
    };
    stages.push(PlanStage {
        id: "pcfg_default".into(),
        label: "PCFG (hashcat -a 4, gramática por defecto)".into(),
        kind: "pcfg".into(),
        keyspace: Some(26_386_266_585),
        why: "Ataque probabilístico (hashcat v8+): genera candidatas por probabilidad desde gramática entrenada; bueno para contraseñas «humanas».".into(),
        enabled: false,
        path: None,
        skip_reason: Some(pcfg_reason),
    });

    // 5) Generador externo opcional (wordlist / feed plugin / slow-candidates)
    if let Some(ext) = external_generator {
        let p = Path::new(ext);
        let ok = p.exists();
        let lower = ext.to_lowercase();
        let (kind, label, why) = if lower.ends_with(".txt") || lower.ends_with(".lst") || lower.ends_with(".dict") || lower.ends_with(".wordlist") {
            ("external_wordlist".to_string(), "Generador externo (wordlist)".to_string(),
             format!("Wordlist de candidatas aportada por el usuario: {} (ataque -a 0). Útil para PassGAN/PassGPT muestreado a fichero.", ext))
        } else if lower.ends_with(".dll") || lower.ends_with(".so") || lower.ends_with(".dylib") || p.file_name().and_then(|n| n.to_str()).map(|n| n.to_lowercase().starts_with("feed")).unwrap_or(false) {
            ("external_feed".to_string(), "Generador externo (hashcat feed -a 8)".to_string(),
             format!("Feed plugin de hashcat aportado por el usuario: {} (ataque -a 8).", ext))
        } else {
            ("external_slow".to_string(), "Generador externo (--slow-candidates)".to_string(),
             format!("Ejecutable/generador stdout: {}. Se intenta --slow-candidates; si tu hashcat no lo soporta, exporta las candidatas a un .txt y vuelve a probar.", ext))
        };
        let (enabled, skip) = if !hc_ok {
            (false, Some("hashcat.exe no disponible".into()))
        } else if !ok {
            (false, Some("Ruta del generador no existe".into()))
        } else if kind == "external_feed" && !supports_pcfg(major) {
            (false, Some(format!("Feed -a 8 requiere hashcat v8+ (detectado: {}).", major.map(|m| format!("v{}", m)).unwrap_or_else(|| "versión desconocida".into()))))
        } else {
            (true, None)
        };
        stages.push(PlanStage {
            id: "external_gen".into(),
            label,
            kind,
            keyspace: None,
            why,
            enabled,
            path: None,
            skip_reason: skip,
        });
    }

    // E0-42: markov en las máscaras (reordena por probabilidad, no amplía el
    // espacio). Se anota en todas las etapas kind="mask" para que el preview
    // diga qué orden sigue.
    let margs = markov_args();
    if !margs.is_empty() {
        let has_hc = margs.iter().any(|a| a.starts_with("--markov-hcstat2"));
        let note = if has_hc {
            format!(" · Markov (hcstat2, umbral {}) activo: reordena por probabilidad; el espacio es el mismo.",
                crate::app_config::num("crack.markov.threshold", 0))
        } else {
            format!(" · Markov (umbral {}) activo: reordena por probabilidad; el espacio es el mismo.",
                crate::app_config::num("crack.markov.threshold", 0))
        };
        for st in stages.iter_mut().filter(|s| s.kind == "mask") {
            st.why.push_str(&note);
        }
    }

    // M-10 + 1.0.112: orden por probabilidad/coste REAL. Antes rockyou y
    // best64/best66 compartían prioridad 1 y best64 (918 M ≈ 32 min) se
    // comía el presupuesto del auto-crack (5 min) sin llegar a las etapas
    // con patrón (medido 2026-12-11 en WIFI2: handshake válido, clave no
    // encontrada pese a estar tras best64 en el orden). Ahora: keygen →
    // dict_ssid + máscaras del patrón del SSID (baratas/dirigidas) →
    // rockyou → máscaras genéricas → híbridos → externos → reglas
    // best64/best66 AL FINAL. Orden estable dentro de cada prioridad.
    stages.sort_by_key(|s| {
        if s.id.starts_with("mask_ssid") { return 1; }
        match s.kind.as_str() {
            "keygen" => 0,
            "dict_ssid" => 1,
            "wordlist" | "wordlist_path" => 2,
            "mask" => 3,
            "hybrid_wordlist" | "dict_ssid_hybrid" => 4,
            "external_wordlist" | "external_feed" | "external_slow" => 5,
            "wordlist_rule" | "rules_generated" => 6,
            "pcfg" => 7,
            _ => 8,
        }
    });

    // E0-33: no repetir lo que ya se agotó para ESTE AP con el MISMO material.
    // Solo entran aquí etapas agotadas de verdad (nunca canceladas) y cuyo
    // material no ha cambiado; si no, la etapa sigue habilitada.
    for st in stages.iter_mut() {
        if !st.enabled { continue; }
        let mat = stage_material(st, ssid, bssid, external_generator);
        if let Some(e) = crack_ledger::exhausted_entry(bssid, &st.id, mat.as_deref()) {
            st.enabled = false;
            st.skip_reason = Some(format!(
                "ya agotada el {} ({} candidatas) para este AP — no se repite; window.crackLedgerClear() borra el registro para reintentar",
                e.at,
                e.keyspace.map(|k| k.to_string()).unwrap_or_else(|| "?".into())
            ));
        }
    }

    CrackPlan {
        hash_file: hash_file.to_string(),
        ssid: ssid.to_string(),
        bssid: bssid.to_string(),
        stages,
        cracked_already,
        surrender: keyspace::surrender_for(profile.as_ref()),
        profile,
    }
}

async fn run_hashcat(
    app: &AppHandle,
    args: Vec<String>,
    attack_id: &str,
    cancel: &std::sync::Arc<AtomicBool>,
    deadline: Option<std::time::Instant>,
) -> (i32, String, String) {
    let prog = match hashcat_prog() { Ok(p) => p, Err(e) => return (-1, String::new(), e) };
    let shell = app.shell();
    let arg_refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let wd = Path::new(&prog).parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let (mut rx, child) = match shell.command(&prog).current_dir(wd).args(&arg_refs).spawn() {
        Ok(r) => r,
        Err(e) => return (-1, String::new(), e.to_string()),
    };
    // Registrar para cancelación externa (■ Detener / cancel_attack sobre crack_plan)
    {
        let st = app.state::<crate::AppState>();
        let mut map = st.running_attacks.lock().unwrap();
        map.insert(attack_id.to_string(), child);
    }
    let mut stdout = String::new();
    let mut stderr = String::new();
    let mut exit_code = -1i32;
    use tauri_plugin_shell::process::CommandEvent;
    loop {
        // 1.0.112: deadline por etapa en modo acotado. Al vencer se mata el
        // hijo y se devuelve -3 (la etapa NO se marca agotada; el bucle del
        // plan sigue con la siguiente). El cancel global sigue siendo -2.
        let ev = match deadline {
            Some(d) => {
                let now = std::time::Instant::now();
                if now >= d {
                    let st = app.state::<crate::AppState>();
                    if let Some(ch) = st.running_attacks.lock().unwrap().remove(attack_id) {
                        let _ = ch.kill();
                    }
                    return (-3, stdout, "stage-timeout".into());
                }
                match tokio::time::timeout(d - now, rx.recv()).await {
                    Ok(ev) => ev,
                    Err(_) => {
                        let st = app.state::<crate::AppState>();
                        if let Some(ch) = st.running_attacks.lock().unwrap().remove(attack_id) {
                            let _ = ch.kill();
                        }
                        return (-3, stdout, "stage-timeout".into());
                    }
                }
            }
            None => rx.recv().await,
        };
        let Some(event) = ev else { break };
        if cancel.load(Ordering::Relaxed) {
            let st = app.state::<crate::AppState>();
            if let Some(ch) = st.running_attacks.lock().unwrap().remove(attack_id) {
                let _ = ch.kill();
            }
            return (-2, stdout, "cancelado".into());
        }
        match event {
            CommandEvent::Stdout(d) => {
                let t = String::from_utf8_lossy(&d).into_owned();
                stdout.push_str(&t);
            }
            CommandEvent::Stderr(d) => {
                let t = String::from_utf8_lossy(&d).into_owned();
                stderr.push_str(&t);
            }
            CommandEvent::Terminated(s) => { exit_code = s.code.unwrap_or(-1); break; }
            CommandEvent::Error(e) => { stderr.push_str(&e); exit_code = -1; break; }
            _ => {}
        }
    }
    {
        let st = app.state::<crate::AppState>();
        let mut map = st.running_attacks.lock().unwrap();
        map.remove(attack_id);
    }
    (exit_code, stdout, stderr)
}

/// M-11: hashcat solo permite UNA instancia. Si otra instancia (por ejemplo
/// un plan anterior colgado) tiene el lock, TODAS las etapas devolvían
/// "agotada sin coincidencia (exit -1)" aunque no hubieran probado ni una
/// contraseña. Detectar la causa real y abortar la etapa con veredicto honesto.
fn is_hashcat_instance_busy(text: &str) -> bool {
    text.contains("Already an instance") || text.contains("running on pid")
}

fn check_hashcat_instance(stderr: &str) -> Result<(), String> {
    if is_hashcat_instance_busy(stderr) {
        let first = stderr.trim().lines().next().unwrap_or("hashcat en uso").trim();
        return Err(format!("FALSO NEGATIVO EVITADO: hashcat ya está en uso por otra instancia ({first}). No se probaron candidatas; mata esa instancia antes de repetir."));
    }
    Ok(())
}

/// 1.0.118: al cancelar un plan (p. ej. cambio de objetivo) su hashcat puede
/// tardar unos segundos en soltar el lock de instancia única. Reintentar la
/// misma etapa (máx. 2 veces, 5 s) evita el falso «ABORTADO … ya está en uso»
/// al relanzar sobre el objetivo nuevo. Un hashcat externo sigue abortando
/// tras los reintentos con el mensaje honesto de siempre.
async fn run_hashcat_retry(
    app: &AppHandle,
    args: Vec<String>,
    attack_id: &str,
    cancel: &std::sync::Arc<AtomicBool>,
    deadline: Option<std::time::Instant>,
) -> (i32, String, String) {
    let mut attempt = 0u32;
    loop {
        let (code, so, se) = run_hashcat(app, args.clone(), attack_id, cancel, deadline).await;
        let busy = code != -2 && code != -3 && is_hashcat_instance_busy(&format!("{so}\n{se}"));
        if busy && attempt < 2 && !cancel.load(Ordering::Relaxed) {
            attempt += 1;
            emit_progress(app, attack_id, &format!(
                "[plan] hashcat aún ocupado por la instancia anterior; reintento {attempt}/2 en 5 s…\n"));
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            continue;
        }
        return (code, so, se);
    }
}

/// Si hashcat ni siquiera arrancó (spawn fallido → code −1, el centinela de
/// `run_hashcat`), la etapa NO se agotó: abortar sin tocar el ledger E0-33
/// (mismo camino «FALSO NEGATIVO EVITADO» que el lock de instancia).
/// Igual si la salida es un fallo fatal conocido (sin backend, sin hashes,
/// fichero inexistente, opción inválida): la etapa no probó candidatas.
fn ensure_hashcat_ran(code: i32, stdout: &str, stderr: &str) -> Result<(), String> {
    // 1.0.120: -2 (cancelado) y -3 (tope de etapa en modo acotado) NO son
    // «hashcat no llegó a ejecutarse». Antes caían en el mensaje de falso
    // negativo y el plan imprimía «ABORTADO» al cancelar (medido 2026-12-12
    // 21:31: exit -2 tras el timeout del auto-crack).
    if code == -2 { return Err("cancelado".into()); }
    if code == -3 { return Err("stage-timeout".into()); }
    if code < 0 {
        return Err(format!("FALSO NEGATIVO EVITADO: hashcat no llegó a ejecutarse (exit {code}). No se probaron candidatas; la etapa NO se marca agotada."));
    }
    let both = format!("{stdout}\n{stderr}");
    for pat in ["No hashes loaded", "No devices found", "No such file", "Unknown option", "Invalid argument", "Invalid mask"] {
        if both.contains(pat) {
            return Err(format!("FALSO NEGATIVO EVITADO: hashcat falló antes de probar candidatas ({pat}). La etapa NO se marca agotada."));
        }
    }
    Ok(())
}

/// ¿La línea del `.cracked` corresponde a una línea del `.22000` actual?
/// Formato hashcat: `<hash>:<password>`; el hash WPA*01/02 no contiene ':'.
fn cracked_matches_hash(hash_file: &str, cracked_line: &str) -> bool {
    let hash_part = cracked_line.split(':').next().unwrap_or("").trim();
    let Ok(txt) = std::fs::read_to_string(hash_file) else { return false };
    txt.lines().any(|l| l.trim() == hash_part)
}

fn emit_progress(app: &AppHandle, attack_id: &str, msg: &str) {
    let _ = app.emit("attack-progress", serde_json::json!({ "id": attack_id, "type": "stdout", "data": msg }));
}

struct StageCtx<'a> {
    app: &'a AppHandle,
    attack_id: &'a str,
    stage: &'a PlanStage,
    hash_file: &'a str,
    ssid: &'a str,
    bssid: &'a str,
    external_generator: Option<&'a str>,
    cancel: &'a std::sync::Arc<AtomicBool>,
    deadline: Option<std::time::Instant>,
}

async fn run_stage(ctx: StageCtx<'_>) -> Result<(bool, String), String> {
    let StageCtx { app, attack_id, stage, hash_file, ssid, bssid, external_generator, cancel, deadline } = ctx;
    if cancel.load(Ordering::Relaxed) { return Err("cancelado".into()); }
    // hashcat se lanza con current_dir(tools/): una ruta relativa como
    // "./captura.22000" no existe allí → "No hashes loaded". Resolverla
    // respecto al CWD de la app antes de pasarla a hashcat.
    let hash_file_abs = if Path::new(hash_file).is_absolute() {
        hash_file.to_string()
    } else {
        std::env::current_dir().unwrap_or_default().join(hash_file).to_string_lossy().into_owned()
    };
    let hash_file = hash_file_abs.as_str();
    if let Some(pw) = read_cracked_matching(hash_file) { return Ok((true, format!("Ya crackeado: {}", pw))); }

    let cracked_out = format!("{}.cracked", hash_file);
    match stage.kind.as_str() {
        "keygen" => {
            let candidates: Vec<String> = if stage.id == "keygen_comtrend" {
                keygen::comtrend_keys(ssid, bssid).unwrap_or_default()
            } else {
                let ssid_owned = ssid.to_string();
                tauri::async_runtime::spawn_blocking(move || {
                    keygen::thomson_search(&ssid_owned, 50, 4..=12, 1..=52)
                })
                .await
                .map_err(|e| e.to_string())?
                .map(|(hits, _)| hits.into_iter().map(|h| h.key).collect())
                .unwrap_or_else(|e| { let _ = e; Vec::new() })
            };
            if candidates.is_empty() {
                return Ok((false, "Sin candidatos de keygen.".into()));
            }
            let tmp = std::env::temp_dir().join(format!("uifipill_keygen_{}.txt", std::process::id()));
            std::fs::write(&tmp, candidates.join("\n")).map_err(|e| e.to_string())?;
            emit_progress(app, attack_id, &format!("[plan] {}: verificando {} candidato(s)…\n", stage.label, candidates.len()));
            let args = vec!["-m".into(), "22000".into(), "-a".into(), "0".into(), "-o".into(), cracked_out, "--force".into(), "--potfile-disable".into(), hash_file.to_string(), tmp.to_string_lossy().into_owned()];
            let (code, so, se) = run_hashcat_retry(app, args, attack_id, cancel, deadline).await;
            if code == -3 { return Err("stage-timeout".into()); }
            check_hashcat_instance(&format!("{so}\n{se}"))?;
            ensure_hashcat_ran(code, &so, &se)?;
            let _ = std::fs::remove_file(&tmp);
            if read_cracked_matching(hash_file).is_some() { return Ok((true, "Clave encontrada por keygen.".into())); }
            if cancel.load(Ordering::Relaxed) { return Err("cancelado".into()); }
            Ok((false, format!("Keygen agotado sin coincidencia (exit {}). {}", code, se.lines().next().unwrap_or(""))))
        }
        "mask" => {
            let mask = stage.label.strip_prefix("Máscara: ").unwrap_or(&stage.label).to_string();
            if !valid_mask(&mask) { return Err("Máscara inválida".into()); }
            emit_progress(app, attack_id, &format!("[plan] {}…\n", stage.label));
            let mut args: Vec<String> = vec!["-m".into(), "22000".into(), "-a".into(), "3".into(), "-o".into(), cracked_out, "--force".into(), "--potfile-disable".into(), "--status".into(), "--status-timer=10".into()];
            // E0-42: markov con el hcstat2 bundled (reordena por probabilidad,
            // no amplía el espacio).
            args.extend(markov_args());
            args.push(hash_file.to_string());
            args.push(mask);
            let (code, so, se) = run_hashcat_retry(app, args, attack_id, cancel, deadline).await;
            if code == -3 { return Err("stage-timeout".into()); }
            check_hashcat_instance(&format!("{so}\n{se}"))?;
            ensure_hashcat_ran(code, &so, &se)?;
            if read_cracked_matching(hash_file).is_some() { return Ok((true, "Clave encontrada por máscara.".into())); }
            if cancel.load(Ordering::Relaxed) { return Err("cancelado".into()); }
            Ok((false, format!("Máscara agotada sin coincidencia (exit {}). {}", code, se.lines().next().unwrap_or(""))))
        }
        "wordlist" => {
            let wl = find_wordlist("rockyou.txt").ok_or("rockyou.txt no encontrado")?;
            emit_progress(app, attack_id, &format!("[plan] {}…\n", stage.label));
            let args = vec!["-m".into(), "22000".into(), "-a".into(), "0".into(), "-o".into(), cracked_out, "--force".into(), "--potfile-disable".into(), "--status".into(), "--status-timer=10".into(), hash_file.to_string(), wl];
            let (code, so, se) = run_hashcat_retry(app, args, attack_id, cancel, deadline).await;
            if code == -3 { return Err("stage-timeout".into()); }
            check_hashcat_instance(&format!("{so}\n{se}"))?;
            ensure_hashcat_ran(code, &so, &se)?;
            if read_cracked_matching(hash_file).is_some() { return Ok((true, "Clave encontrada en diccionario.".into())); }
            if cancel.load(Ordering::Relaxed) { return Err("cancelado".into()); }
            Ok((false, format!("Diccionario agotado sin coincidencia (exit {}). {}", code, se.lines().next().unwrap_or(""))))
        }
        "wordlist_path" => {
            let wl = stage.path.clone()
                .filter(|p| Path::new(p).exists())
                .or_else(|| {
                    let name = stage.label.strip_prefix("Diccionario ").unwrap_or("");
                    find_wordlist(name)
                })
                .ok_or("Wordlist no encontrada")?;
            emit_progress(app, attack_id, &format!("[plan] {}…\n", stage.label));
            let args = vec!["-m".into(), "22000".into(), "-a".into(), "0".into(), "-o".into(), cracked_out, "--force".into(), "--potfile-disable".into(), "--status".into(), "--status-timer=10".into(), hash_file.to_string(), wl];
            let (code, so, se) = run_hashcat_retry(app, args, attack_id, cancel, deadline).await;
            if code == -3 { return Err("stage-timeout".into()); }
            check_hashcat_instance(&format!("{so}\n{se}"))?;
            ensure_hashcat_ran(code, &so, &se)?;
            if read_cracked_matching(hash_file).is_some() { return Ok((true, "Clave encontrada en diccionario.".into())); }
            if cancel.load(Ordering::Relaxed) { return Err("cancelado".into()); }
            Ok((false, format!("Diccionario agotado sin coincidencia (exit {}). {}", code, se.lines().next().unwrap_or(""))))
        }
        "wordlist_rule" => {
            let wl = find_wordlist("rockyou.txt").ok_or("rockyou.txt no encontrado")?;
            let rule_name = if stage.id == "rockyou_dive" { "dive.rule" }
                else if stage.id == "rockyou_best66" { "best66.rule" }
                else { "best64.rule" };
            let rule = find_rule(rule_name).ok_or(format!("{} no encontrada", rule_name))?;
            emit_progress(app, attack_id, &format!("[plan] {}…\n", stage.label));
            let args = vec!["-m".into(), "22000".into(), "-a".into(), "0".into(), "-r".into(), rule, "-o".into(), cracked_out, "--force".into(), "--potfile-disable".into(), "--status".into(), "--status-timer=10".into(), hash_file.to_string(), wl];
            let (code, so, se) = run_hashcat_retry(app, args, attack_id, cancel, deadline).await;
            if code == -3 { return Err("stage-timeout".into()); }
            check_hashcat_instance(&format!("{so}\n{se}"))?;
            ensure_hashcat_ran(code, &so, &se)?;
            if read_cracked_matching(hash_file).is_some() { return Ok((true, "Clave encontrada con regla.".into())); }
            if cancel.load(Ordering::Relaxed) { return Err("cancelado".into()); }
            Ok((false, format!("Diccionario+regla agotado (exit {}). {}", code, se.lines().next().unwrap_or(""))))
        }
        "rules_generated" => {
            let wl = find_wordlist("rockyou.txt").ok_or("rockyou.txt no encontrado")?;
            let (count, seed, fmin, fmax) = gen_rules_params();
            if count == 0 { return Err("count=0 en config (nada que generar)".into()); }
            emit_progress(app, attack_id, &format!("[plan] {}…\n", stage.label));
            let mut args: Vec<String> = vec![
                "-m".into(), "22000".into(), "-a".into(), "0".into(),
                "-g".into(), count.to_string(),
                "--generate-rules-seed".into(), seed.to_string(),
                "--generate-rules-func-min".into(), fmin.to_string(),
                "--generate-rules-func-max".into(), fmax.to_string(),
                "-o".into(), cracked_out, "--force".into(), "--potfile-disable".into(),
                "--status".into(), "--status-timer=10".into(),
            ];
            args.push(hash_file.to_string());
            args.push(wl);
            let (code, so, se) = run_hashcat_retry(app, args, attack_id, cancel, deadline).await;
            if code == -3 { return Err("stage-timeout".into()); }
            check_hashcat_instance(&format!("{so}\n{se}"))?;
            ensure_hashcat_ran(code, &so, &se)?;
            if se.contains("Unknown option") || (se.contains("--generate-rules") && se.contains("invalid")) {
                return Err("hashcat no soporta -g/--generate-rules en esta instalación (etapa omitida).".into());
            }
            if read_cracked_matching(hash_file).is_some() { return Ok((true, "Clave encontrada con reglas generadas.".into())); }
            if cancel.load(Ordering::Relaxed) { return Err("cancelado".into()); }
            Ok((false, format!("Reglas generadas agotadas (exit {}). {}", code, se.lines().next().unwrap_or(""))))
        }
        "pcfg" => {
            emit_progress(app, attack_id, &format!("[plan] {}…\n", stage.label));
            let args = vec!["-m".into(), "22000".into(), "-a".into(), "4".into(), "-o".into(), cracked_out, "--force".into(), "--potfile-disable".into(), "--status".into(), "--status-timer=10".into(), hash_file.to_string()];
            let (code, so, se) = run_hashcat_retry(app, args, attack_id, cancel, deadline).await;
            if code == -3 { return Err("stage-timeout".into()); }
            check_hashcat_instance(&format!("{so}\n{se}"))?;
            ensure_hashcat_ran(code, &so, &se)?;
            if se.contains("Unknown option") || (se.contains("-a") && se.contains("4")) || se.contains("Invalid attack mode") {
                return Err("hashcat no soporta -a 4 (PCFG) en esta instalación (etapa omitida).".into());
            }
            if read_cracked_matching(hash_file).is_some() { return Ok((true, "Clave encontrada con PCFG.".into())); }
            if cancel.load(Ordering::Relaxed) { return Err("cancelado".into()); }
            Ok((false, format!("PCFG agotado sin coincidencia (exit {}). {}", code, se.lines().next().unwrap_or(""))))
        }
        "dict_ssid" | "dict_ssid_hybrid" => {
            // Diccionario determinista del objetivo, escrito por dictionary.rs en
            // tools/wordlists/<ssid>.txt y contado de disco (nunca del vector).
            let r = crate::dictionary::generate_dictionary(ssid.to_string(), bssid.to_string(), None);
            if !r.success {
                return Err(format!("No se pudo generar el diccionario del objetivo: {}", r.message));
            }
            emit_progress(app, attack_id, &format!("[plan] {}: {} candidatas ({})…\n", stage.label, r.lines, r.path));
            let mut args = vec!["-m".into(), "22000".into(), "-a".into()];
            if stage.kind == "dict_ssid_hybrid" {
                args.extend(["6".to_string(), "-o".to_string(), cracked_out.clone(), "--force".into(), "--potfile-disable".into(), "--status".into(), "--status-timer=10".into()]);
                args.push(hash_file.to_string());
                args.push(r.path.clone());
                args.push("?d?d?d?d".to_string());
            } else {
                args.extend(["0".to_string(), "-o".to_string(), cracked_out.clone(), "--force".into(), "--potfile-disable".into(), "--status".into(), "--status-timer=10".into()]);
                args.push(hash_file.to_string());
                args.push(r.path.clone());
            }
            let (code, so, se) = run_hashcat_retry(app, args, attack_id, cancel, deadline).await;
            if code == -3 { return Err("stage-timeout".into()); }
            check_hashcat_instance(&format!("{so}\n{se}"))?;
            ensure_hashcat_ran(code, &so, &se)?;
            if read_cracked_matching(hash_file).is_some() { return Ok((true, "Clave encontrada con el diccionario del objetivo.".into())); }
            if cancel.load(Ordering::Relaxed) { return Err("cancelado".into()); }
            Ok((false, format!("Diccionario del objetivo agotado (exit {}). {}", code, se.lines().next().unwrap_or(""))))
        }
        "hybrid_wordlist" => {
            let wl = find_wordlist("rockyou.txt").ok_or("rockyou.txt no encontrado")?;
            let mask = hybrid_mask(stage).ok_or("Máscara híbrida desconocida")?;
            emit_progress(app, attack_id, &format!("[plan] {}…\n", stage.label));
            let args = vec!["-m".into(), "22000".into(), "-a".into(), "6".into(), "-o".into(), cracked_out, "--force".into(), "--potfile-disable".into(), "--status".into(), "--status-timer=10".into(), hash_file.to_string(), wl, mask.to_string()];
            let (code, so, se) = run_hashcat_retry(app, args, attack_id, cancel, deadline).await;
            if code == -3 { return Err("stage-timeout".into()); }
            check_hashcat_instance(&format!("{so}\n{se}"))?;
            ensure_hashcat_ran(code, &so, &se)?;
            if read_cracked_matching(hash_file).is_some() { return Ok((true, "Clave encontrada con híbrido wordlist+dígitos.".into())); }
            if cancel.load(Ordering::Relaxed) { return Err("cancelado".into()); }
            Ok((false, format!("Híbrido wordlist+dígitos agotado (exit {}). {}", code, se.lines().next().unwrap_or(""))))
        }
        "external_wordlist" => {
            let ext = external_generator.ok_or("Sin wordlist externa")?;
            if !Path::new(ext).exists() { return Err("Wordlist externa no encontrada".into()); }
            emit_progress(app, attack_id, &format!("[plan] {}…\n", stage.label));
            let args = vec!["-m".into(), "22000".into(), "-a".into(), "0".into(), "-o".into(), cracked_out, "--force".into(), "--potfile-disable".into(), "--status".into(), "--status-timer=10".into(), hash_file.to_string(), ext.to_string()];
            let (code, so, se) = run_hashcat_retry(app, args, attack_id, cancel, deadline).await;
            if code == -3 { return Err("stage-timeout".into()); }
            check_hashcat_instance(&format!("{so}\n{se}"))?;
            ensure_hashcat_ran(code, &so, &se)?;
            if read_cracked_matching(hash_file).is_some() { return Ok((true, "Clave encontrada con wordlist externa.".into())); }
            if cancel.load(Ordering::Relaxed) { return Err("cancelado".into()); }
            Ok((false, format!("Wordlist externa agotada (exit {}). {}", code, se.lines().next().unwrap_or(""))))
        }
        "external_feed" => {
            let ext = external_generator.ok_or("Sin feed externo")?;
            if !Path::new(ext).exists() { return Err("Feed externo no encontrado".into()); }
            emit_progress(app, attack_id, &format!("[plan] Feed externo {}…\n", ext));
            let args = vec!["-m".into(), "22000".into(), "-a".into(), "8".into(), ext.to_string(), "-o".into(), cracked_out, "--force".into(), "--potfile-disable".into(), "--status".into(), "--status-timer=10".into(), hash_file.to_string()];
            let (code, so, se) = run_hashcat_retry(app, args, attack_id, cancel, deadline).await;
            if code == -3 { return Err("stage-timeout".into()); }
            check_hashcat_instance(&format!("{so}\n{se}"))?;
            ensure_hashcat_ran(code, &so, &se)?;
            if se.contains("Unknown option") || se.contains("Invalid attack mode") || se.contains("No such file or directory") && se.contains("feed") {
                return Err("hashcat no soporta este feed -a 8 en esta instalación (etapa omitida).".into());
            }
            if read_cracked_matching(hash_file).is_some() { return Ok((true, "Clave encontrada con feed externo.".into())); }
            if cancel.load(Ordering::Relaxed) { return Err("cancelado".into()); }
            Ok((false, format!("Feed externo agotado (exit {}). {}", code, se.lines().next().unwrap_or(""))))
        }
        "external_slow" | "external" => {
            let ext = external_generator.ok_or("Sin generador externo")?;
            if !Path::new(ext).exists() { return Err("Generador externo no encontrado".into()); }
            emit_progress(app, attack_id, &format!("[plan] Generador externo {}…\n", ext));
            let args = vec!["-m".into(), "22000".into(), "-a".into(), "0".into(), "--slow-candidates".into(), "-o".into(), cracked_out, "--force".into(), "--potfile-disable".into(), "--status".into(), "--status-timer=10".into(), hash_file.to_string(), ext.to_string()];
            let (code, so, se) = run_hashcat_retry(app, args, attack_id, cancel, deadline).await;
            if code == -3 { return Err("stage-timeout".into()); }
            check_hashcat_instance(&format!("{so}\n{se}"))?;
            ensure_hashcat_ran(code, &so, &se)?;
            if se.contains("Unknown option") || se.contains("--slow-candidates") {
                return Err("hashcat no soporta --slow-candidates: exporta las candidatas a .txt (PassGAN/PassGPT) o usa un feed -a 8 (etapa omitida).".into());
            }
            if read_cracked_matching(hash_file).is_some() { return Ok((true, "Clave encontrada por generador externo.".into())); }
            if cancel.load(Ordering::Relaxed) { return Err("cancelado".into()); }
            Ok((false, format!("Generador externo agotado (exit {}). {}", code, se.lines().next().unwrap_or(""))))
        }
        _ => Err("Tipo de etapa desconocido".into()),
    }
}

#[command]
pub async fn crack_plan_preview(hash_file: String, ssid: String, bssid: String, external_generator: Option<String>) -> Result<CrackPlan, String> {
    if !Path::new(&hash_file).exists() {
        return Err(format!("No existe el hash: {}", hash_file));
    }
    Ok(build_plan(&hash_file, &ssid, &bssid, external_generator.as_deref()))
}

#[command]
pub async fn crack_plan_run_bg(
    app: AppHandle,
    _state: State<'_, AppState>,
    hash_file: String,
    ssid: String,
    bssid: String,
    external_generator: Option<String>,
    bounded: Option<bool>,
) -> Result<serde_json::Value, String> {
    let bounded = bounded.unwrap_or(false);
    if !Path::new(&hash_file).exists() {
        return Err(format!("No existe el hash: {}", hash_file));
    }
    // M-08a: pcap_to_22000 escribe el fichero aunque no encuentre PMKID/EAPOL.
    // No lanzar 8 etapas de hashcat contra un .22000 sin hashes (medido:
    // "No hashes loaded" en todas las etapas del plan del log 2026-11-23).
    let valid = count_hashes(&hash_file);
    if valid == 0 {
        return Err("El .22000 no contiene líneas WPA*01/WPA*02 válidas: no hay material crackeable (no se lanza hashcat).".into());
    }
    // .cracked de OTRO material en la misma ruta (p. ej. clave rotada y
    // recaptura): si su hash no está en el .22000 actual, se borra; si no,
    // el plan lo daría por crackeado sin probar nada (cont. 72).
    let cracked_file = cracked_path(&hash_file);
    if cracked_file.exists() && read_cracked_matching(&hash_file).is_none() {
        let _ = std::fs::remove_file(cracked_file); // `.cracked` ajeno/obsoleto/malformado
    }
    let attack_id = "crack_plan".to_string();
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    {
        // 1.0.107 anti-solape: un segundo plan mientras corre otro pisaba
        // PLAN_CANCEL y los waiters por id se cruzaban (doble plan tras el
        // timeout del auto-crack). Se rechaza con error accionable.
        let mut g = PLAN_CANCEL.lock().unwrap();
        if g.is_some() {
            return Err("Ya hay un plan de crack en curso: espera a que termine o pulsa Detener antes de lanzar otro (no se solapan dos planes).".into());
        }
        *g = Some(cancel.clone());
    }
    let _ = app.emit("attack-started", serde_json::json!({ "id": attack_id, "bg": true, "cmdline": "[plan] crack_plan_run_bg" }));
    let plan = build_plan(&hash_file, &ssid, &bssid, external_generator.as_deref());
    let stages_count = plan.stages.len();
    let attack_id_ret = attack_id.clone();
    let app2 = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut cracked = false;
        let mut won_stage: Option<String> = None;
        let mut lines: Vec<String> = Vec::new();
        if plan.cracked_already {
            cracked = true;
            lines.push(format!("Ya crackeado: {}", read_cracked_matching(&hash_file).unwrap_or_default()));
        } else {
            let started = std::time::Instant::now();
            // E0-41: perfil y veredicto de rendición también en el run (no solo
            // en el preview). Informativo: el plan sigue con sus etapas.
            if let Some(p) = &plan.profile {
                let ks = p.keyspace.map(|k| format!("~{k} candidatas")).unwrap_or_else(|| "keyspace desconocido".into());
                let line = format!("[plan] Perfil {} ({}): {} — {}", p.vendor, p.matched_by, p.verdict, ks);
                emit_progress(&app2, &attack_id, &format!("{}\n", line));
                lines.push(line);
            }
            if let Some(s) = &plan.surrender {
                let line = if s.surrender {
                    format!("[plan] RENDICIÓN: {} {}", s.reason, s.recommendation)
                } else {
                    format!("[plan] Rendición: no — {}", s.reason)
                };
                emit_progress(&app2, &attack_id, &format!("{}\n", line));
                lines.push(line);
            }
            for (st_idx, st) in plan.stages.iter().enumerate() {
                // Progreso visible en la UI: etapa actual, total y tiempo.
                let _ = app2.emit("attack-stage", serde_json::json!({
                    "id": attack_id,
                    "index": st_idx + 1,
                    "total": stages_count,
                    "label": st.label,
                    "elapsed": started.elapsed().as_secs(),
                }));
                if cancel.load(Ordering::Relaxed) {
                    lines.push("Plan cancelado.".into());
                    break;
                }
                if !st.enabled {
                    let reason = st.skip_reason.clone().unwrap_or_else(|| "omitida".into());
                    let msg = format!("[plan] SKIP {} — {}", st.label, reason);
                    emit_progress(&app2, &attack_id, &format!("{}\n", msg));
                    lines.push(msg);
                    continue;
                }
                // 1.0.112: cap por etapa solo en modo acotado (auto-crack).
                let stage_deadline = if bounded {
                    Some(std::time::Instant::now() + std::time::Duration::from_secs(stage_budget_secs(st.keyspace)))
                } else { None };
                match run_stage(StageCtx {
                    app: &app2, attack_id: &attack_id, stage: st, hash_file: &hash_file,
                    ssid: &ssid, bssid: &bssid, external_generator: external_generator.as_deref(),
                    cancel: &cancel, deadline: stage_deadline,
                }).await {
                    Ok((true, msg)) => {
                        let line = format!("[plan] OK {} — {}", st.label, msg);
                        emit_progress(&app2, &attack_id, &format!("{}\n", line));
                        lines.push(line);
                        crack_ledger::record_cracked(&bssid, &st.id, st.keyspace, stage_material(st, &ssid, &bssid, external_generator.as_deref()));
                        cracked = true;
                        won_stage = Some(st.id.clone());
                        break;
                    }
                    Ok((false, msg)) => {
                        let line = format!("[plan] -- {} — {}", st.label, msg);
                        emit_progress(&app2, &attack_id, &format!("{}\n", line));
                        lines.push(line);
                        // E0-33: agotada de verdad (no cancelada) => no se repite
                        // para este AP mientras el material no cambie.
                        crack_ledger::record_exhausted(&bssid, &st.id, st.keyspace, stage_material(st, &ssid, &bssid, external_generator.as_deref()));
                    }
                    Err(e) if e == "stage-timeout" => {
                        // 1.0.112: etapa acotada en modo auto: NO se agotó (no
                        // va al ledger) y el plan sigue con la siguiente.
                        let line = format!("[plan] TIMEOUT {} — acotado en modo automático; no agotada, se sigue.", st.label);
                        emit_progress(&app2, &attack_id, &format!("{}\n", line));
                        lines.push(line);
                    }
                    Err(e) if e.contains("FALSO NEGATIVO EVITADO") => {
                        // No lanzar más etapas: todas caerían por el mismo lock
                        // y el plan parecería "agotado" cuando no probó nada.
                        let line = format!("[plan] ABORTADO {} — {}", st.label, e);
                        emit_progress(&app2, &attack_id, &format!("{}\n", line));
                        lines.push(line);
                        break;
                    }
                    Err(e) if e == "cancelado" => {
                        lines.push("Plan cancelado.".into());
                        break;
                    }
                    Err(e) => {
                        let line = format!("[plan] !! {} — {}", st.label, e);
                        emit_progress(&app2, &attack_id, &format!("{}\n", line));
                        lines.push(line);
                    }
                }
            }
        }
        let pw = read_cracked_matching(&hash_file);
        let summary = if cracked {
            format!("CRACKED: {}\nEtapa: {}\n\n{}", pw.clone().unwrap_or_default(), won_stage.clone().unwrap_or_else(|| "previo".into()), lines.join("\n"))
        } else if cancel.load(Ordering::Relaxed) {
            format!("Plan cancelado.\n\n{}", lines.join("\n"))
        } else {
            format!("Sin resultado: todas las etapas agotadas u omitidas.\n\n{}", lines.join("\n"))
        };
        // Limpieza defensiva del child
        {
            let st = app2.state::<crate::AppState>();
            let _ = st.running_attacks.lock().unwrap().remove(&attack_id);
        }
        let _ = app2.emit("attack-completed", serde_json::json!({
            "id": attack_id,
            "success": cracked,
            "stdout": summary,
            "stderr": "",
            "exit_code": if cracked { 0 } else { 1 }
        }));
        // 1.0.107: solo limpiar si el handle sigue siendo el de ESTE plan
        // (antes un plan tardío borraba el handle de un plan más nuevo).
        clear_plan_cancel_if_current(&cancel);
    });
    Ok(serde_json::json!({ "attack_id": attack_id_ret, "stages": stages_count }))
}

#[command]
pub async fn crack_plan_cancel() -> CmdResponse {
    if request_plan_cancel() {
        CmdResponse { success: true, output: "Cancelación del plan solicitada.".into(), stderr: String::new(), exit_code: Some(-1) }
    } else {
        CmdResponse { success: false, output: "No hay plan en ejecución.".into(), stderr: String::new(), exit_code: None }
    }
}

/// Cancela el plan en curso (lo usa también `cancel_attack` con el «■ Detener»
/// global, que si no solo mataba el proceso y el plan podía anotar como
/// «agotada» una etapa que en realidad se interrumpió).
pub fn request_plan_cancel() -> bool {
    let g = PLAN_CANCEL.lock().unwrap();
    if let Some(c) = g.as_ref() {
        c.store(true, Ordering::Relaxed);
        true
    } else {
        false
    }
}

/// Limpia `PLAN_CANCEL` solo si el handle registrado sigue siendo el de
/// `cancel` (1.0.107): la terminación tardía de un plan viejo no debe
/// borrar el handle de un plan lanzado después.
fn clear_plan_cancel_if_current(cancel: &std::sync::Arc<AtomicBool>) {
    let mut g = PLAN_CANCEL.lock().unwrap();
    if g.as_ref().is_some_and(|cur| std::sync::Arc::ptr_eq(cur, cancel)) {
        *g = None;
    }
}

/// Igual para la fuerza bruta numérica (también durante el enfriado, cuando no
/// hay proceso hashcat hijo que matar).
pub fn request_bruteforce_cancel() -> bool {
    let g = BF_CANCEL.lock().unwrap();
    if let Some(c) = g.as_ref() {
        c.store(true, Ordering::Relaxed);
        true
    } else {
        false
    }
}

/// E0-33: borra el registro persistente de etapas agotadas por AP.
#[command]
pub async fn crack_ledger_clear() -> CmdResponse {
    match crack_ledger::clear() {
        Ok(n) => CmdResponse {
            success: true,
            output: format!("Registro de etapas agotadas borrado ({n} entradas). Las etapas vuelven a estar disponibles."),
            stderr: String::new(),
            exit_code: Some(0),
        },
        Err(e) => CmdResponse {
            success: false,
            output: String::new(),
            stderr: format!("No se pudo borrar el registro: {e}"),
            exit_code: None,
        },
    }
}

// E0-34 (C1): fuerza bruta numérica POR TANDAS con control térmico.
//
// Medido en este equipo (2026-11-23/24): una corrida de `?d×9` sin control
// acabó en un reinicio por `Kernel-Power 41` (estrés térmico). La solución que
// funcionó fue trocear el espacio + `--hwmon-temp-abort` + esperar a que la GPU
// enfríe entre tandas. Aquí queda como comando cableado (antes vivía en un
// script suelto de %TEMP% que no estaba en el repo).
//
// Cada tanda fija el prefijo decimal y deja 8 dígitos libres (=10^8 ≈ 3-4 min
// a ~490 kH/s). El progreso se guarda en `<hash>.bf<N>d.json`, así que cancelar
// o apagar NO pierde el avance: al relanzar continúa por la tanda siguiente.
static BF_CANCEL: once_cell::sync::Lazy<Mutex<Option<std::sync::Arc<AtomicBool>>>> =
    once_cell::sync::Lazy::new(|| Mutex::new(None));

/// Temperatura actual de la primera GPU NVIDIA, si `nvidia-smi` existe.
fn gpu_temp_c() -> Option<u32> {
    let exe = std::env::var("WINDIR")
        .map(|w| format!("{w}\\System32\\nvidia-smi.exe"))
        .unwrap_or_else(|_| r"C:\Windows\System32\nvidia-smi.exe".into());
    if !Path::new(&exe).exists() { return None; }
    let out = crate::process_util::hidden_command(&exe)
        .args(["--query-gpu=temperature.gpu", "--format=csv,noheader,nounits"])
        .output().ok()?;
    String::from_utf8_lossy(&out.stdout).lines().next()?.trim().parse().ok()
}

fn bf_state_path(hash_file: &str, digits: u32) -> PathBuf {
    PathBuf::from(format!("{}.bf{}d.json", hash_file, digits))
}

/// FNV-1a de 32 bits: sufijo estable por hash para nombrar las sesiones .restore.
fn fnv1a(s: &str) -> u32 {
    let mut h: u32 = 0x811c9dc5;
    for b in s.as_bytes() {
        h ^= *b as u32;
        h = h.wrapping_mul(0x01000193);
    }
    h
}

/// 10^digits sin overflow (u64 soporta hasta 19 dígitos).
fn digits_keyspace(digits: u32) -> Option<u64> {
    if !(1..=12).contains(&digits) { return None; }
    10u64.checked_pow(digits)
}

/// Espera (sin bloquear el runtime) a que la GPU baje a `target_c`.
/// Devuelve false si se pidió cancelar.
async fn wait_cooldown(app: &AppHandle, attack_id: &str, cancel: &std::sync::Arc<AtomicBool>, target_c: u32) -> bool {
    for i in 0..180 { // techo: 30 min
        if cancel.load(Ordering::Relaxed) { return false; }
        match gpu_temp_c() {
            Some(t) if t <= target_c => return true,
            // Log cada 60 s (no cada 10 s): el enfriamiento puede durar minutos.
            Some(t) if i % 6 == 0 => emit_progress(app, attack_id, &format!("[bruta] GPU a {} °C; enfriando hasta ≤{} °C antes de la siguiente tanda…\n", t, target_c)),
            Some(_) => {}
            None => return true, // sin nvidia-smi: decide --hwmon-temp-abort
        }
        tokio::time::sleep(std::time::Duration::from_secs(10)).await;
    }
    true
}

/// Fuerza bruta numérica (`?d × digits`) por tandas, reanudable y con control
/// térmico. Éxito SOLO con `.cracked` real. Al agotar todo el espacio se anota
/// en el registro E0-33 para que el plan no lo repita en este AP.
#[command]
pub async fn crack_bruteforce_digits(
    app: AppHandle,
    hash_file: String,
    digits: u32,
    bssid: Option<String>,
    ssid: Option<String>,
    temp_abort: Option<u32>,
) -> Result<serde_json::Value, String> {
    if !Path::new(&hash_file).exists() {
        return Err(format!("No existe el hash: {}", hash_file));
    }
    if count_hashes(&hash_file) == 0 {
        return Err("El .22000 no contiene líneas WPA*01/WPA*02 válidas: no hay material crackeable.".into());
    }
    let keyspace = digits_keyspace(digits)
        .ok_or_else(|| format!("Dígitos fuera de rango (1..=12): {}", digits))?;
    // WPA-PSK exige ≥8 caracteres: una clave de 7 dígitos no puede existir y
    // hashcat descarta la máscara ("smaller than the minimum password length").
    if digits < 8 {
        return Err(format!("Una clave WPA tiene al menos 8 caracteres: {} dígitos no es posible.", digits));
    }
    if read_cracked(&hash_file).is_some() {
        return Ok(serde_json::json!({ "already_cracked": true, "cracked": read_cracked(&hash_file) }));
    }
    // E0-33 aplicado a la bruta: si este espacio ya se agotó para este AP con
    // la MISMA máscara, no se vuelve a gastar GPU (hasta que se borre el
    // registro). Es la misma regla que usa el plan dirigido.
    let stage_id = format!("brute_{}d", digits);
    let material = format!("mask:?d×{}", digits);
    if let Some(e) = crack_ledger::exhausted_entry(bssid.as_deref().unwrap_or(""), &stage_id, Some(&material)) {
        return Ok(serde_json::json!({
            "already_exhausted": true,
            "keyspace": keyspace,
            "message": format!(
                "?d×{} ya se agotó para este AP el {} ({} candidatas). No se relanza; window.crackLedgerClear() borra el registro si quieres repetirlo.",
                digits, e.at, keyspace
            )
        }));
    }

    // Tanda = 10^8 candidatas (8 dígitos libres). Con 8 dígitos o menos: una
    // sola tanda con el espacio completo.
    let free = digits.min(8);
    let prefix_len = digits - free;
    let chunk_keyspace = 10u64.pow(free);
    let chunks_total = 10u64.pow(prefix_len);
    let abort_c = temp_abort.unwrap_or(78).clamp(60, 95);

    let state_path = bf_state_path(&hash_file, digits);
    let mut next = std::fs::read_to_string(&state_path).ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("next").and_then(|n| n.as_u64()))
        .filter(|n| *n < chunks_total)
        .unwrap_or(0);

    let attack_id = "crack_bruteforce".to_string();
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    { *BF_CANCEL.lock().unwrap() = Some(cancel.clone()); }
    let _ = app.emit("attack-started", serde_json::json!({
        "id": attack_id, "bg": true,
        "cmdline": format!("[bruta] ?d×{} por tandas ({} tandas de {})", digits, chunks_total, chunk_keyspace)
    }));

    let app2 = app.clone();
    let attack_id2 = attack_id.clone();
    let hash_file2 = hash_file.clone();
    let tools_dir = hashcat_prog().ok()
        .and_then(|p| Path::new(&p).parent().map(|q| q.to_path_buf()))
        .unwrap_or_default();
    tauri::async_runtime::spawn(async move {
        let mut done = next;
        let mut won = false;
        let mut msg = String::new();
        let started = std::time::Instant::now();
        let mut tempaborts = 0u32;
        while next < chunks_total {
            if cancel.load(Ordering::Relaxed) { msg = "Cancelado (progreso guardado).".into(); break; }
            // Enfriar antes de cada tanda si la GPU está caliente.
            if !wait_cooldown(&app2, &attack_id2, &cancel, 70).await {
                msg = "Cancelado (progreso guardado).".into(); break;
            }
            let prefix = if prefix_len == 0 {
                String::new()
            } else {
                format!("{:0width$}", next, width = prefix_len as usize)
            };
            let mask = format!("{}{}", prefix, "?d".repeat(free as usize));
            let pct = (next as f64 / chunks_total as f64) * 100.0;
            let eta_min = if next > 0 {
                let per_chunk = started.elapsed().as_secs_f64() / (next as f64);
                Some(((chunks_total - next) as f64 * per_chunk / 60.0).round() as u64)
            } else { None };
            emit_progress(&app2, &attack_id2, &format!(
                "[bruta] tanda {}/{} ({:.1}%) máscara={} {}…\n", next + 1, chunks_total, pct, mask,
                eta_min.map(|m| format!("· ETA ≈ {} min", m)).unwrap_or_default()));
            // Sesión por tanda Y POR HASH: el .restore de un hash no debe
            // reanudarse como si fuera de otro (hashcat restauraría el comando
            // original: otro fichero, otro .cracked). El sufijo FNV de la ruta
            // del hash lo distingue.
            let session = format!("uifipill_bf{}d_{:08x}_p{}", digits, fnv1a(&hash_file2), next);
            let restore = tools_dir.join(format!("{}.restore", session));
            let args: Vec<String> = if restore.exists() {
                emit_progress(&app2, &attack_id2, &format!("[bruta] reanudando la tanda {} desde checkpoint…\n", next + 1));
                vec!["-m".into(), "22000".into(), "--session".into(), session.clone(),
                     "--restore".into(), "--force".into()]
            } else {
                vec![
                    "-m".into(), "22000".into(), "-a".into(), "3".into(),
                    "-o".into(), format!("{}.cracked", hash_file2),
                    "--force".into(), "--potfile-disable".into(),
                    "-w".into(), "1".into(),
                    format!("--hwmon-temp-abort={}", abort_c),
                    "--restore-timer=30".into(),
                    "--session".into(), session.clone(),
                    "--status".into(), "--status-timer=15".into(),
                    hash_file2.clone(), mask.clone(),
                ]
            };
            let (code, so, se) = run_hashcat(&app2, args, &attack_id2, &cancel, None).await;
            if let Err(e) = check_hashcat_instance(&format!("{so}\n{se}")) { msg = e; break; }
            if read_cracked(&hash_file2).is_some() {
                won = true;
                msg = format!("✅ Clave encontrada (máscara {}).", mask);
                break;
            }
            if cancel.load(Ordering::Relaxed) { msg = "Cancelado (progreso guardado).".into(); break; }
            // Un exit code 1 NO basta para dar la tanda por probada: eso es lo
            // que devuelve hashcat al agotar, pero también un proceso MATADO
            // (p.ej. «Detener» global hace cancel_attack -> child.kill()).
            // Marcar como agotada una tanda matada a medias sería un falso
            // negativo permanente. Se exige la evidencia de hashcat.
            let exhausted = so.contains("Status...........: Exhausted")
                || so.contains("Approaching final keyspace") && code == 1;
            let temp_abort = se.contains("Temperature limit")
                || se.contains("Temperature abort")
                || so.contains("Temperature limit");
            if exhausted {
                next += 1;
                done = next;
                let _ = std::fs::remove_file(&restore);
                let st = serde_json::json!({ "digits": digits, "next": next, "updated": chrono::Local::now().to_rfc3339() });
                let _ = std::fs::write(&state_path, st.to_string());
            } else if temp_abort {
                // Abortado por temperatura: NO se cuenta como probado. Se
                // enfría y se repite la MISMA tanda (o se reanuda el .restore).
                tempaborts += 1;
                let t = gpu_temp_c().map(|t| format!("{} °C", t)).unwrap_or_else(|| "?".into());
                emit_progress(&app2, &attack_id2, &format!(
                    "[bruta] tanda {} abortada por temperatura (GPU {}) — se reintenta\n", next + 1, t));
                if tempaborts >= 6 { msg = "Abortado 6 veces por temperatura. Progreso guardado; deja enfriar la GPU y relanza.".to_string(); break; }
                if !wait_cooldown(&app2, &attack_id2, &cancel, 58).await { msg = "Cancelado (progreso guardado).".into(); break; }
            } else {
                // Parada externa (kill) o error de hashcat: no se afirma nada.
                msg = format!(
                    "Detenido en la tanda {}/{} (exit {}). NO se marca como agotada: el espacio no se ha probado entero. Progreso guardado. {}",
                    next + 1, chunks_total, code,
                    se.lines().next().unwrap_or("").trim());
                break;
            }
        }
        // Veredicto honesto
        if won {
            if let Some(b) = bssid.as_deref() {
                crack_ledger::record_cracked(b, &format!("brute_{}d", digits), Some(keyspace), Some(format!("mask:?d×{}", digits)));
            }
            let _ = std::fs::remove_file(&state_path);
        } else if done >= chunks_total && !cancel.load(Ordering::Relaxed) {
            if let Some(b) = bssid.as_deref() {
                crack_ledger::record_exhausted(b, &format!("brute_{}d", digits), Some(keyspace), Some(format!("mask:?d×{}", digits)));
            }
            let _ = std::fs::remove_file(&state_path);
            msg = format!("Espacio completo ?d×{} agotado sin coincidencia ({:.0} min).", digits, started.elapsed().as_secs_f64() / 60.0);
        } else if msg.is_empty() {
            msg = format!("Interrumpido en la tanda {}/{} (progreso guardado).", done, chunks_total);
        }
        { *BF_CANCEL.lock().unwrap() = None; }
        {
            let st = app2.state::<AppState>();
            let _ = st.running_attacks.lock().unwrap().remove(&attack_id2);
        }
        let _ = app2.emit("attack-completed", serde_json::json!({
            "id": attack_id2,
            "success": won,
            "stdout": msg,
            "stderr": "",
            "exit_code": if won { 0 } else { 1 }
        }));
    });

    Ok(serde_json::json!({
        "attack_id": attack_id,
        "digits": digits,
        "keyspace": keyspace,
        "chunk_keyspace": chunk_keyspace,
        "chunks_total": chunks_total,
        "start_chunk": next,
        "ssid": ssid.unwrap_or_default(),
    }))
}

#[command]
pub async fn crack_bruteforce_cancel() -> CmdResponse {
    let g = BF_CANCEL.lock().unwrap();
    if let Some(c) = g.as_ref() {
        c.store(true, Ordering::Relaxed);
        CmdResponse { success: true, output: "Cancelación de la fuerza bruta solicitada (el progreso queda guardado).".into(), stderr: String::new(), exit_code: Some(-1) }
    } else {
        CmdResponse { success: false, output: "No hay fuerza bruta en ejecución.".into(), stderr: String::new(), exit_code: None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // Los tests que fijan UIFIPILL_LEDGER_PATH tocan una variable de proceso:
    // deben turnarse o se pisan entre sí (los tests corren en paralelo).
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn matching_cracked_line_after_stale_lines_counts_as_already() { // F11 cont.88
        let dir = std::env::temp_dir().join(format!("uifipill_cracked_multi_plan_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let hash = dir.join("h.22000");
        let valid_hash = "WPA*01*pmkid*aa*bb*ssid";
        std::fs::write(&hash, format!("{valid_hash}\n")).unwrap();
        std::fs::write(cracked_path(hash.to_str().unwrap()), "WPA*02*otra*bb*ssid*nonce*frame*00:vieja\nWPA*01*pmkid*aa*bb*ssid:secreta\n").unwrap();
        let hs = hash.to_string_lossy().into_owned();
        assert!(read_cracked_matching(&hs).unwrap().starts_with(&format!("{valid_hash}:"))); // matching se conserva
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cracked_already_requires_matching_current_hash() { // F12 cont.88
        let dir = std::env::temp_dir().join(format!("uifipill_cracked_already_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let hash = dir.join("h.22000");
        let valid_hash = "WPA*02*mic*112233445566*aabbccddeeff*4d69*nonce*eframe*00";
        std::fs::write(&hash, format!("{valid_hash}\n")).unwrap();
        let hs = hash.to_string_lossy().into_owned();
        let cp = cracked_path(&hs);
        std::fs::write(&cp, "WPA*02*otra*bb*ssid*nonce*frame*00:vieja\nWPA*02*mic*112233445566*aabbccddeeff*4d69*nonce*eframe*00:secreta\n").unwrap();
        let p = build_plan(&hs, "Red", "AA:BB:CC:DD:EE:FF", None);
        assert!(p.cracked_already); // no basta first-non-empty; hay matching más abajo
        std::fs::write(&cp, "WPA*02*otra*bb*ssid*nonce*frame*00:vieja\n").unwrap();
        let p2 = build_plan(&hs, "Red", "AA:BB:CC:DD:EE:FF", None);
        assert!(!p2.cracked_already); // `.cracked` ajeno no cuenta
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plan_cancel_clear_only_clears_own_handle() {
        // 1.0.107: la limpieza tardía de un plan viejo no debe borrar el
        // handle de un plan más nuevo registrado después.
        let a = std::sync::Arc::new(AtomicBool::new(false));
        let b = std::sync::Arc::new(AtomicBool::new(false));
        { *PLAN_CANCEL.lock().unwrap() = Some(a.clone()); }
        clear_plan_cancel_if_current(&b);
        assert!(PLAN_CANCEL.lock().unwrap().is_some(), "un plan ajeno no debe limpiar el handle vigente");
        clear_plan_cancel_if_current(&a);
        assert!(PLAN_CANCEL.lock().unwrap().is_none(), "el dueño sí debe limpiar su handle");
    }

    #[test]
    fn mask_keyspace_basic() {
        assert_eq!(mask_keyspace("?d?d?d?d"), Some(10_000));
        assert_eq!(mask_keyspace("?d?d?d?d?d?d?d?d"), Some(100_000_000));
        assert_eq!(mask_keyspace("A?d?d"), Some(100));
        assert!(mask_keyspace("?x").is_none());
        assert!(mask_keyspace("").is_none());
    }

    #[test]
    fn hashcat_instance_busy_detected() {
        // 1.0.118: el reintento acotado solo debe activarse con el lock real
        // de instancia única, no con cualquier stderr.
        assert!(is_hashcat_instance_busy("Already an instance of hashcat is running on pid 123"));
        assert!(is_hashcat_instance_busy("running on pid 456"));
        assert!(!is_hashcat_instance_busy("No hashes loaded"));
        assert!(!is_hashcat_instance_busy(""));
        // Y el veredicto honesto se mantiene tras agotar los reintentos.
        assert!(check_hashcat_instance("Already an instance of hashcat is running on pid 1")
            .unwrap_err().contains("ya está en uso"));
        assert!(check_hashcat_instance("No hashes loaded").is_ok());
    }

    #[test]
    fn preview_skips_stage_already_exhausted() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // E0-33: con un registro real (fichero temporal) y el MISMO material,
        // build_plan deshabilita la etapa con motivo; otro AP no se ve afectado.
        let dir = std::env::temp_dir().join(format!("uifipill_e033_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let ledger = dir.join("ledger.json");
        std::env::set_var("UIFIPILL_LEDGER_PATH", &ledger);
        let hash = dir.join("h.22000");
        std::fs::write(&hash, "WPA*02*mic*112233445566*aabbccddeeff*4d69*nonce*eframe*00\n").unwrap();
        let hash_s = hash.to_string_lossy().into_owned();
        let had_rockyou = find_wordlist("rockyou.txt").is_some();

        let before = build_plan(&hash_s, "MIWIFI_APUM", "88:0F:A2:49:39:A5", None);
        let st = before.stages.iter().find(|s| s.id == "rockyou").expect("etapa rockyou");
        assert_eq!(st.enabled, had_rockyou, "sin registro la etapa depende de que exista rockyou");

        if had_rockyou {
            let mat = stage_material(st, "MIWIFI_APUM", "88:0F:A2:49:39:A5", None);
            crack_ledger::record_exhausted("88:0F:A2:49:39:A5", "rockyou", st.keyspace, mat);
            let after = build_plan(&hash_s, "MIWIFI_APUM", "88:0F:A2:49:39:A5", None);
            let st2 = after.stages.iter().find(|s| s.id == "rockyou").unwrap();
            assert!(!st2.enabled, "etapa agotada => deshabilitada");
            assert!(st2.skip_reason.as_deref().unwrap_or("").contains("ya agotada"));
            // Mismo material en OTRO AP: no se salta (la clave no es la misma).
            let other = build_plan(&hash_s, "MIWIFI_APUM", "AA:BB:CC:DD:EE:FF", None);
            assert!(other.stages.iter().find(|s| s.id == "rockyou").unwrap().enabled);
        }
        std::env::remove_var("UIFIPILL_LEDGER_PATH");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stage_material_mask_identity() {
        let st = PlanStage {
            id: "mask_0".into(), label: "Máscara: ?d?d?d?d".into(), kind: "mask".into(),
            keyspace: Some(10_000), why: String::new(), enabled: true, skip_reason: None, path: None,
        };
        // La identidad depende de la máscara, no del índice: cambiar de máscara
        // reactiva la etapa aunque el id coincida.
        assert_eq!(stage_material(&st, "", "", None).as_deref(), Some("mask:?d?d?d?d"));
    }

    #[test]
    fn derive_masks_has_universal() {
        let m = derive_masks("MiRed");
        assert!(m.iter().any(|(x, _)| x == "?d?d?d?d?d?d?d?d"));
        assert!(m.iter().any(|(x, _)| x.starts_with("MiRed")));
    }

    #[test]
    fn derive_masks_rejects_unsafe_ssid() {
        let m = derive_masks("bad;ssid");
        assert!(!m.iter().any(|(x, _)| x.contains("bad")));
        assert!(!m.is_empty());
    }

    #[test]
    fn plan_covers_five_network_shapes() {
        // E0-34: formas reales de SSID de routers domésticos. Antes solo se
        // probaba la red del usuario a mano; ninguna de estas debe quedarse sin
        // vías de ataque cableadas.
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("uifipill_5nets_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::env::set_var("UIFIPILL_LEDGER_PATH", dir.join("ledger.json"));
        let hash = dir.join("h.22000");
        std::fs::write(&hash, "WPA*02*mic*112233445566*aabbccddeeff*4d69*nonce*eframe*00\n").unwrap();
        let hs = hash.to_string_lossy().into_owned();
        let cases = [
            ("MIWIFI_APUM", "88:0F:A2:49:39:A5"),
            ("Livebox-1234", "34:8A:AE:11:22:33"),
            ("Jazztel_1A2B", "00:1A:2B:11:22:33"),
            ("WIFI_4F2A", "AA:BB:CC:11:22:33"),
            ("ThomsonA1B2C3", "00:14:7F:11:22:33"),
        ];
        for (ssid, bssid) in cases {
            let p = build_plan(&hs, ssid, bssid, None);
            let dict = p.stages.iter().find(|s| s.id == "dict_ssid").expect("dict_ssid");
            assert!(dict.enabled, "{}: dict_ssid debe estar habilitado", ssid);
            assert!(p.stages.iter().any(|s| s.kind == "mask" && s.enabled), "{}: sin máscaras", ssid);
            // Toda etapa omitida debe decir POR QUÉ (nada de huecos sin motivo).
            for s in &p.stages {
                if !s.enabled {
                    assert!(s.skip_reason.as_deref().map(|r| !r.trim().is_empty()).unwrap_or(false),
                        "{}: etapa {} omitida sin motivo", ssid, s.id);
                }
            }
            // El keygen solo aparece si el SSID es de un modelo con algoritmo público.
            if ssid.starts_with("Jazztel") {
                assert!(p.stages.iter().any(|s| s.id == "keygen_comtrend" && s.enabled), "{}: falta keygen", ssid);
            }
            if ssid.starts_with("Thomson") {
                assert!(p.stages.iter().any(|s| s.id == "keygen_thomson" && s.enabled), "{}: falta keygen", ssid);
            }
        }
        // Patrón del propio SSID (sufijo variable) presente donde toca.
        let p = build_plan(&hs, "Livebox-1234", "34:8A:AE:11:22:33", None);
        assert!(p.stages.iter().any(|s| s.label.contains("Livebox-?d?d?d?d")));
        // PCFG: visible con su coste REAL y fuera del plan automático (15 h).
        let pcfg = p.stages.iter().find(|s| s.kind == "pcfg").expect("pcfg");
        assert_eq!(pcfg.keyspace, Some(26_386_266_585));
        assert!(!pcfg.enabled);
        std::env::remove_var("UIFIPILL_LEDGER_PATH");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ssid_pattern_masks_targets_variable_suffix() {
        // Sufijo decimal: se sustituye por ?d (10^4), no se concatena SSID+?d×8.
        let m = ssid_pattern_masks("Livebox-1234");
        assert!(m.iter().any(|(x, _)| x == "Livebox-?d?d?d?d"), "got {:?}", m);
        // Sufijo hexadecimal con letras a-f → ?h (16^4).
        let h = ssid_pattern_masks("WIFI_4F2A");
        assert!(h.iter().any(|(x, _)| x == "WIFI_?h?h?h?h"), "got {:?}", h);
        // Sin sufijo numérico/hex no se inventa nada.
        assert!(ssid_pattern_masks("MIWIFI_APUM").is_empty());
        // Prefijo demasiado corto o SSID sin patrón: nada.
        assert!(ssid_pattern_masks("abc1").is_empty() || ssid_pattern_masks("abc1").iter().all(|(x, _)| x.contains("?d")));
    }

    #[test]
    fn count_hashes_ignores_empty_and_comments() {
        let dir = std::env::temp_dir().join(format!("uifipill_hashcount_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let f = dir.join("x.22000");
        std::fs::write(&f, "WPA*01*aa*11*22*ssid\n#comentario\nWPA*02*bb*33*44*ssid\n").unwrap();
        assert_eq!(count_hashes(&f.to_string_lossy()), 2);
        std::fs::write(&f, "").unwrap();
        assert_eq!(count_hashes(&f.to_string_lossy()), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plan_prioritizes_wordlists_and_bounds_masks() {
        let plan = build_plan("C:/no_existe_test.22000", "MiRed", "AA:BB:CC:DD:EE:FF", None);
        let first_mask = plan.stages.iter().position(|s| s.kind == "mask").unwrap_or(usize::MAX);
        if let Some(wl) = plan.stages.iter().position(|s| s.kind == "wordlist" || s.kind == "wordlist_rule") {
            assert!(wl < first_mask, "los diccionarios deben ir antes que las máscaras");
        }
        for s in plan.stages.iter().filter(|s| s.kind == "mask") {
            if s.enabled {
                assert!(s.keyspace.map(|k| k <= 100_000_000).unwrap_or(false));
            } else {
                assert!(s.skip_reason.as_deref().unwrap_or("").contains("10^8"),
                    "las máscaras demasiado grandes deben explicar por qué se saltan");
            }
        }
    }

    #[test]
    fn stage_budget_scales_and_caps() {
        // 1.0.112: best64 se capa a 90 s. 1.0.121: rockyou necesita
        // arranque (~6 s) + crack (~30 s) ⇒ 50 s; una máscara trivial
        // necesita el suelo de 50 s para sobrevivir a la primera
        // compilación del kernel -a 3 en frío (medida: 35 s total).
        assert_eq!(stage_budget_secs(None), 60);
        assert_eq!(stage_budget_secs(Some(14_344_391)), 50);
        assert_eq!(stage_budget_secs(Some(918_040_064)), 90);
        assert_eq!(stage_budget_secs(Some(500)), 50);
        assert_eq!(stage_budget_secs(Some(65_536)), 50);
        // Ninguna etapa con keyspace debe tener menos que el arranque
        // medido: un presupuesto menor mata hashcat antes de probar
        // ni una candidata en frío.
        for ks in [10u64, 65_536, 1_000_000, 14_344_391] {
            assert!(stage_budget_secs(Some(ks)) >= 50, "keyspace {ks}");
        }
    }

    #[test]
    fn plan_orders_cheap_targeted_stages_before_best_rules() {
        // 1.0.112: dict_ssid / máscara del SSID / rockyou / híbrido 1d ANTES
        // que best64/best66 (918 M): el auto-crack de 5 min debe alcanzar
        // las etapas con patrón (medido en WIFI2, 2026-12-11).
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("uifipill_order_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::env::set_var("UIFIPILL_LEDGER_PATH", dir.join("ledger.json"));
        let hash = dir.join("h.22000");
        std::fs::write(&hash, "WPA*02*mic*112233445566*aabbccddeeff*4d69*nonce*eframe*00\n").unwrap();
        let p = build_plan(&hash.to_string_lossy(), "Livebox-1234", "34:8A:AE:11:22:33", None);
        let pos = |id: &str| p.stages.iter().position(|s| s.id == id);
        let best64 = pos("rockyou_best64").expect("best64 presente");
        assert!(pos("dict_ssid").expect("dict_ssid") < best64, "dict_ssid antes que best64");
        assert!(pos("rockyou").expect("rockyou") < best64, "rockyou antes que best64");
        assert!(pos("hybrid_rockyou_1d").expect("hybrid1d") < best64, "híbrido 1d antes que best64");
        let mask_ssid = p.stages.iter().position(|s| s.id.starts_with("mask_ssid"));
        assert!(mask_ssid.map(|m| m < best64).unwrap_or(false), "máscara del SSID antes que best64: {:?}", mask_ssid);
        assert!(pos("rockyou_best66").expect("best66") > pos("rockyou").expect("rockyou"), "best66 al final");
        std::env::remove_var("UIFIPILL_LEDGER_PATH");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plan_includes_bundled_seclists_wordlists() {
        // 1.0.113: las wordlists bundled en tools/wordlists/ (SecLists)
        // aparecen como etapas wordlist_path detectadas. Si faltan los
        // ficheros en el repo este test debe fallar ruidosamente.
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("uifipill_wl_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::env::set_var("UIFIPILL_LEDGER_PATH", dir.join("ledger.json"));
        let hash = dir.join("h.22000");
        std::fs::write(&hash, "WPA*02*mic*112233445566*aabbccddeeff*4d69*nonce*eframe*00\n").unwrap();
        let p = build_plan(&hash.to_string_lossy(), "WIFI2", "58:B6:33:31:98:78", None);
        for id in [
            "wl_probable_v2_wpa_top4800_txt",
            "wl_probable_v2_top_12000_txt",
            "wl_pwdb_top_1000000_txt",
            "wl_darkweb2017_top_10000_txt",
            "wl_spanish_pwdb_common_password_list_top_150_txt",
        ] {
            let st = p.stages.iter().find(|s| s.id == id);
            assert!(st.map(|s| s.enabled).unwrap_or(false),
                "etapa bundled {} debe existir y estar habilitada (ids: {:?})", id,
                p.stages.iter().map(|s| s.id.clone()).collect::<Vec<_>>());
        }
        std::env::remove_var("UIFIPILL_LEDGER_PATH");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn skips_infeasible_rule_and_keeps_best66() {
        let plan = build_plan("C:/no_existe_test.22000", "MiRed", "AA:BB:CC:DD:EE:FF", None);
        if let Some(dive) = plan.stages.iter().find(|s| s.id == "rockyou_dive") {
            assert!(!dive.enabled);
            assert!(dive.skip_reason.as_deref().unwrap_or("").contains("10^9"));
        }
        if let Some(b66) = plan.stages.iter().find(|s| s.id == "rockyou_best66") {
            assert!(b66.keyspace.map(|k| k <= 1_000_000_000).unwrap_or(false));
        }
    }

    #[test]
    fn detects_stale_hashcat_instance() {
        let se = "Already an instance D:\\tools\\hashcat.exe running on pid 2068\n";
        assert!(check_hashcat_instance(se).is_err());
        assert!(check_hashcat_instance("").is_ok());
        assert!(check_hashcat_instance("No hashes loaded").is_ok());
    }

    #[test]
    fn spawn_failure_is_not_exhausted() {
        // code -1 = spawn fallido: la etapa no probó nada y no debe marcarse
        // agotada en el ledger (revisión profunda 2026-12-10).
        assert!(ensure_hashcat_ran(-1, "", "").is_err());
        assert!(ensure_hashcat_ran(-2, "", "").is_err());
        assert!(ensure_hashcat_ran(0, "", "").is_ok());
        assert!(ensure_hashcat_ran(1, "Status...........: Exhausted", "").is_ok());
        // Fallos fatales conocidos tampoco son "agotada" (cont. 72).
        assert!(ensure_hashcat_ran(1, "", "No hashes loaded").is_err());
        assert!(ensure_hashcat_ran(1, "No devices found", "").is_err());
        assert!(ensure_hashcat_ran(1, "", "Unknown option").is_err());
    }

    #[test]
    fn cancel_and_stage_timeout_are_not_false_negatives() {
        // 1.0.120: -2 (cancelado) y -3 (tope de etapa) tienen su propio
        // camino; antes salían como «FALSO NEGATIVO EVITADO» y el plan
        // imprimía ABORTADO (medido 2026-12-12 21:31, exit -2).
        assert_eq!(ensure_hashcat_ran(-2, "", "").unwrap_err(), "cancelado");
        assert_eq!(ensure_hashcat_ran(-3, "", "").unwrap_err(), "stage-timeout");
        let spawn = ensure_hashcat_ran(-1, "", "").unwrap_err();
        assert!(spawn.contains("FALSO NEGATIVO EVITADO"));
    }

    #[test]
    fn supports_pcfg_versions() {
        assert!(!supports_pcfg(None));
        assert!(!supports_pcfg(Some(7)));
        assert!(supports_pcfg(Some(8)));
        assert!(supports_pcfg(Some(9)));
    }

    #[test]
    fn plan_uses_vendor_profile_without_duplicating_masks() {
        // E0-41: el perfil TP-Link aporta la máscara de 8 dígitos delante y
        // sin duplicar la genérica; Sagemcom no tiene keyspace → rendición.
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("uifipill_e041_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::env::set_var("UIFIPILL_LEDGER_PATH", dir.join("ledger.json"));
        let hash = dir.join("h.22000");
        std::fs::write(&hash, "WPA*02*mic*112233445566*aabbccddeeff*4d69*nonce*eframe*00\n").unwrap();
        let hs = hash.to_string_lossy().into_owned();

        let p = build_plan(&hs, "TP-Link_4F2A", "AA:BB:CC:DD:EE:FF", None);
        let prof = p.profile.as_ref().expect("perfil TP-Link");
        assert_eq!(prof.id, "tplink_numeric");
        let pmask = p.stages.iter().find(|s| s.id == "mask_profile_0").expect("máscara del perfil");
        assert_eq!(pmask.kind, "mask");
        assert!(pmask.why.contains("TP-Link"));
        assert!(pmask.enabled);
        let n = p.stages.iter().filter(|s| s.label == "Máscara: ?d?d?d?d?d?d?d?d").count();
        assert_eq!(n, 1, "la máscara de 8 dígitos no debe duplicarse");
        assert!(!p.surrender.as_ref().map(|s| s.surrender).unwrap_or(false));

        let s = build_plan(&hs, "sagemcomDEF0", "44:D4:54:BC:DE:F7", None);
        assert_eq!(s.profile.as_ref().map(|p| p.id.as_str()), Some("sagemcom_es"));
        assert!(s.surrender.as_ref().map(|x| x.surrender).unwrap_or(false));

        std::env::remove_var("UIFIPILL_LEDGER_PATH");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn generated_rules_stage_is_seeded_and_stable() {
        // E0-42: la etapa -g depende de rockyou; su material incluye
        // count/seed/func min-max y el hash de la wordlist, y es estable.
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("uifipill_e042_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::env::set_var("UIFIPILL_LEDGER_PATH", dir.join("ledger.json"));
        let hash = dir.join("h.22000");
        std::fs::write(&hash, "WPA*02*mic*112233445566*aabbccddeeff*4d69*nonce*eframe*00\n").unwrap();
        let hs = hash.to_string_lossy().into_owned();
        let (count, seed, fmin, fmax) = gen_rules_params();
        let p = build_plan(&hs, "MiRed", "AA:BB:CC:DD:EE:FF", None);
        let st = p.stages.iter().find(|s| s.id == "rules_generated").expect("etapa rules_generated");
        assert_eq!(st.kind, "rules_generated");
        assert_eq!(st.keyspace, Some(14_344_391u64 * count));
        assert!(st.why.contains(&seed.to_string()), "la semilla debe verse en el porqué: {}", st.why);
        let m1 = stage_material(st, "MiRed", "AA:BB:CC:DD:EE:FF", None).expect("material");
        let m2 = stage_material(st, "MiRed", "AA:BB:CC:DD:EE:FF", None).expect("material");
        assert_eq!(m1, m2, "el material debe ser estable entre previews");
        assert!(m1.contains(&format!("genrules:{}:{}:{}:{}", count, seed, fmin, fmax)), "material: {m1}");
        std::env::remove_var("UIFIPILL_LEDGER_PATH");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn markov_args_use_bundled_hcstat2() {
        // E0-42: si el hcstat2 bundled existe, se pasa; el umbral configurado
        // siempre se pasa. Si el asset faltara, el helper no debe paniquear.
        let args = markov_args();
        if find_hashcat_asset("hashcat.hcstat2").is_some() {
            assert!(args.iter().any(|a| a.starts_with("--markov-hcstat2=")), "args: {:?}", args);
        }
        assert!(args.iter().any(|a| a.starts_with("--markov-threshold=")), "args: {:?}", args);
    }

    #[test]
    fn mask_stages_note_markov() {
        let p = build_plan("C:/no_existe_test.22000", "MiRed", "AA:BB:CC:DD:EE:FF", None);
        if !markov_args().is_empty() {
            let mask = p.stages.iter().find(|s| s.kind == "mask").expect("máscara");
            assert!(mask.why.contains("Markov"), "why: {}", mask.why);
        }
    }
}
