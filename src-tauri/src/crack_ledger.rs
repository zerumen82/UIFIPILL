// E0-33: registro persistente de etapas de crack ya AGOTADAS por BSSID.
//
// Motivación medida (2026-12-05): `aic_handshake` lanzaba un `rockyou` suelto y
// `_autoCrackTried` vivía solo en memoria, así que cada arranque volvía a
// gastar GPU en etapas que ya se habían agotado días antes para el MISMO AP
// (best66 sobre MIWIFI_APUM, agotado el 2026-11-23 y otra vez hoy).
//
// Reglas duras:
//  - Solo se registra `exhausted` cuando hashcat terminó de verdad (no en
//    cancelaciones ni en falsos negativos): un corte no prueba nada.
//  - El salto exige que el material sea EL MISMO (`material` = ruta+tamaño+mtime
//    o máscara): si la wordlist crece o cambia la regla, la etapa vuelve.
//  - Sin BSSID no se registra ni se salta nada (no se puede atribuir).
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LedgerEntry {
    /// "exhausted" | "cracked"
    pub outcome: String,
    pub keyspace: Option<u64>,
    /// Fecha legible del intento (hora local).
    pub at: String,
    /// Identidad del material probado (ruta+tamaño+mtime, máscara, versión…).
    pub material: Option<String>,
}

/// bssid (MAYÚSCULAS) -> stage_id -> entrada
pub type Ledger = BTreeMap<String, BTreeMap<String, LedgerEntry>>;

static LEDGER_LOCK: Mutex<()> = Mutex::new(());

fn ledger_path() -> PathBuf {
    // Override para tests/E2E: no ensuciar el registro real del usuario.
    if let Ok(p) = std::env::var("UIFIPILL_LEDGER_PATH") {
        if !p.trim().is_empty() { return PathBuf::from(p); }
    }
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("UIFIPILL")
        .join("crack_ledger.json")
}

fn norm_bssid(bssid: &str) -> Option<String> {
    let b = bssid.trim().to_uppercase();
    if b.is_empty() { None } else { Some(b) }
}

fn now_human() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M").to_string()
}

pub fn load() -> Ledger {
    let p = ledger_path();
    let txt = match std::fs::read_to_string(&p) { Ok(t) => t, Err(_) => return Ledger::new() };
    // Un JSON corrupto no debe romper el crack: se ignora (se sobrescribe al
    // registrar la siguiente etapa).
    serde_json::from_str::<Ledger>(&txt).unwrap_or_default()
}

fn save(l: &Ledger) -> Result<(), String> {
    let p = ledger_path();
    if let Some(dir) = p.parent() { std::fs::create_dir_all(dir).map_err(|e| e.to_string())?; }
    let txt = serde_json::to_string_pretty(l).map_err(|e| e.to_string())?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, txt).map_err(|e| e.to_string())?;
    // Windows: rename falla si el destino existe.
    let _ = std::fs::remove_file(&p);
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

fn record(bssid: &str, stage_id: &str, outcome: &str, keyspace: Option<u64>, material: Option<String>) {
    let b = match norm_bssid(bssid) { Some(b) => b, None => return };
    let _g = LEDGER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut l = load();
    l.entry(b).or_default().insert(stage_id.to_string(), LedgerEntry {
        outcome: outcome.to_string(),
        keyspace,
        at: now_human(),
        material,
    });
    let _ = save(&l);
}

/// Etapa terminada SIN coincidencia tras recorrer su espacio completo.
pub fn record_exhausted(bssid: &str, stage_id: &str, keyspace: Option<u64>, material: Option<String>) {
    record(bssid, stage_id, "exhausted", keyspace, material);
}

/// Etapa que encontró la clave.
pub fn record_cracked(bssid: &str, stage_id: &str, keyspace: Option<u64>, material: Option<String>) {
    record(bssid, stage_id, "cracked", keyspace, material);
}

/// ¿Esta etapa ya se agotó para este BSSID con ESTE material?
pub fn exhausted_entry(bssid: &str, stage_id: &str, material: Option<&str>) -> Option<LedgerEntry> {
    exhausted_entry_in(&load(), bssid, stage_id, material)
}

/// Variante pura (sin disco) para tests y para reutilizar un ledger ya cargado.
pub(crate) fn exhausted_entry_in(l: &Ledger, bssid: &str, stage_id: &str, material: Option<&str>) -> Option<LedgerEntry> {
    let b = norm_bssid(bssid)?;
    let e = l.get(&b)?.get(stage_id)?;
    if e.outcome != "exhausted" { return None; }
    // Material distinto (wordlist ampliada, regla nueva, máscara cambiada) =>
    // la etapa vuelve a estar viva: no se salta.
    if e.material.as_deref() != material { return None; }
    Some(e.clone())
}

/// Borra el registro completo. Devuelve cuántas entradas había.
pub fn clear() -> Result<usize, String> {
    let _g = LEDGER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let l = load();
    let n: usize = l.values().map(|m| m.len()).sum();
    let p = ledger_path();
    if p.exists() { std::fs::remove_file(&p).map_err(|e| e.to_string())?; }
    Ok(n)
}

/// Identidad del material de una etapa: "{ruta}#{bytes}#{mtime}". Si el
/// fichero no existe se usa solo la ruta (el registro seguirá siendo válido
/// para "ese nombre", pero un fichero nuevo con el mismo nombre y tamaño
/// distinto no coincidirá por el mtime).
pub fn file_material(path: &str) -> String {
    let p = Path::new(path);
    let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let mtime = std::fs::metadata(p).ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{}#{}#{}", path.replace('\\', "/").to_lowercase(), size, mtime)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(outcome: &str, material: Option<&str>) -> LedgerEntry {
        LedgerEntry { outcome: outcome.into(), keyspace: Some(10), at: "2026-12-05 08:00".into(), material: material.map(|s| s.to_string()) }
    }

    #[test]
    fn skips_only_exhausted_with_same_material() {
        let mut l = Ledger::new();
        l.entry("88:0F:A2:49:39:A5".into()).or_default()
            .insert("rockyou_best66".into(), entry("exhausted", Some("rockyou#1#2")));
        // mismo BSSID (case-insensitive) + mismo material => se salta
        assert!(exhausted_entry_in(&l, "88:0f:a2:49:39:a5", "rockyou_best66", Some("rockyou#1#2")).is_some());
        // material distinto (wordlist ampliada) => NO se salta
        assert!(exhausted_entry_in(&l, "88:0f:a2:49:39:a5", "rockyou_best66", Some("rockyou#9#9")).is_none());
        // otro AP => NO se salta
        assert!(exhausted_entry_in(&l, "aa:bb:cc:dd:ee:ff", "rockyou_best66", Some("rockyou#1#2")).is_none());
        // otra etapa => NO se salta
        assert!(exhausted_entry_in(&l, "88:0f:a2:49:39:a5", "rockyou", Some("rockyou#1#2")).is_none());
    }

    #[test]
    fn cancelled_or_cracked_never_skip() {
        let mut l = Ledger::new();
        let m = l.entry("88:0F:A2:49:39:A5".into()).or_default();
        m.insert("mask_0".into(), entry("cracked", None));
        m.insert("mask_1".into(), entry("cancelled", None));
        assert!(exhausted_entry_in(&l, "88:0F:A2:49:39:A5", "mask_0", None).is_none());
        assert!(exhausted_entry_in(&l, "88:0F:A2:49:39:A5", "mask_1", None).is_none());
    }

    #[test]
    fn empty_bssid_never_skips() {
        let mut l = Ledger::new();
        l.entry("88:0F:A2:49:39:A5".into()).or_default().insert("mask_0".into(), entry("exhausted", None));
        assert!(exhausted_entry_in(&l, "", "mask_0", None).is_none());
        assert!(exhausted_entry_in(&l, "   ", "mask_0", None).is_none());
    }

    #[test]
    fn file_material_changes_with_size() {
        let dir = std::env::temp_dir().join(format!("uifipill_ledger_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let f = dir.join("wl.txt");
        std::fs::write(&f, "uno\n").unwrap();
        let a = file_material(f.to_string_lossy().as_ref());
        std::fs::write(&f, "uno\ndos\n").unwrap();
        let b = file_material(f.to_string_lossy().as_ref());
        assert_ne!(a, b);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
