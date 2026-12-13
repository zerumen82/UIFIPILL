//! E0-41: triaje OUI/SSID -> keyspace y perfil de rendicion.
//!
//! LOCAL-FIRST: la tabla vive en `config/keyspace.json` (bundled con
//! `include_str!`), para que backend y tests usen los mismos patrones y no haya
//! listas magicas en Rust.
//!
//! Honestidad (regla 2 del proyecto): solo se incluyen patrones documentados o
//! ya implementados (keygen Comtrend/Thomson, TP-Link numerico, Sagemcom sin
//! keyspace publico). Cuando no hay keyspace, el perfil lo dice y el plan
//! recomienda la via no-hash (etiqueta/panel autorizado) en vez de fingir que
//! la fuerza bruta puede.

use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};

pub const KEYSPACE_JSON: &str = include_str!("../../config/keyspace.json");

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawMatch {
    #[serde(default)]
    oui: Vec<String>,
    #[serde(default)]
    ssid_regex: Option<String>,
    #[serde(default)]
    ssid_prefix: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawPattern {
    id: String,
    vendor: String,
    #[serde(rename = "match")]
    match_rules: RawMatch,
    #[serde(default)]
    masks: Vec<String>,
    #[serde(default)]
    keyspace: Option<u64>,
    #[serde(default = "default_confidence")]
    confidence: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    source: Option<String>,
}

fn default_confidence() -> String {
    "none".into()
}

#[derive(Debug, Deserialize)]
struct RawTable {
    #[allow(dead_code)]
    #[serde(default)]
    version: u32,
    #[allow(dead_code)]
    #[serde(default)]
    note: String,
    #[serde(default)]
    patterns: Vec<RawPattern>,
}

struct CompiledPattern {
    raw: RawPattern,
    ssid_re: Option<regex::Regex>,
}

struct Table {
    patterns: Vec<CompiledPattern>,
}

static TABLE: Lazy<Result<Table, String>> = Lazy::new(|| {
    let raw: RawTable = serde_json::from_str(KEYSPACE_JSON)
        .map_err(|e| format!("config/keyspace.json invalido: {e}"))?;
    let mut patterns = Vec::with_capacity(raw.patterns.len());
    for p in raw.patterns {
        let ssid_re = match &p.match_rules.ssid_regex {
            Some(r) => Some(
                regex::Regex::new(r)
                    .map_err(|e| format!("regex invalida en '{}': {e}", p.id))?,
            ),
            None => None,
        };
        patterns.push(CompiledPattern { raw: p, ssid_re });
    }
    Ok(Table { patterns })
});

/// Numero de patrones cargados, o el error de parseo. Solo lo usan los tests
/// (para fallar ruidosamente si la tabla bundled se rompe).
#[cfg(test)]
pub fn table_status() -> Result<usize, String> {
    let table: &Result<Table, String> = &TABLE;
    match table {
        Ok(t) => Ok(t.patterns.len()),
        Err(e) => Err(e.clone()),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct VendorProfile {
    pub id: String,
    pub vendor: String,
    pub matched_by: String,
    pub confidence: String,
    /// Candidatas del keyspace del fabricante (None = desconocido).
    pub keyspace: Option<u64>,
    /// Mascaras de fabricante que el plan puede insertar delante.
    pub masks: Vec<String>,
    /// deterministic | feasible | lottery | infeasible | unknown
    pub verdict: String,
    /// Segundos estimados a la tasa configurada, para 1 digest. Orientativo.
    pub estimated_seconds: Option<u64>,
    pub note: String,
    pub source: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Surrender {
    pub surrender: bool,
    pub reason: String,
    pub recommendation: String,
}

fn normalize_oui(s: &str) -> String {
    let hex: String = s
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if hex.len() >= 6 {
        format!("{}:{}:{}", &hex[0..2], &hex[2..4], &hex[4..6])
    } else {
        hex
    }
}

fn masks_keyspace(masks: &[String]) -> Option<u64> {
    let mut total: u64 = 0;
    let mut any = false;
    for m in masks {
        if let Some(k) = crate::crack_plan::mask_keyspace(m) {
            any = true;
            total = total.saturating_add(k);
        }
    }
    if any {
        Some(total)
    } else {
        None
    }
}

fn rate() -> u64 {
    crate::lab_config::num("crack.rateHashesPerSec", 473_000).max(1)
}

fn max_stage_secs() -> u64 {
    crate::lab_config::num("crack.maxStageHours", 2).max(1) * 3600
}

fn surrender_secs() -> u64 {
    crate::lab_config::num("crack.surrenderHours", 24).max(1) * 3600
}

/// Clasifica un keyspace segun la tasa y los presupuestos configurados.
/// `deterministic` = menos de un minuto; `feasible` = cabe en una etapa;
/// `lottery` = cabe en la rendicion pero no en una etapa; `infeasible` = ni eso.
fn verdict_for(keyspace: Option<u64>) -> (String, Option<u64>) {
    let Some(k) = keyspace else {
        return ("unknown".into(), None);
    };
    if k == 0 {
        return ("unknown".into(), None);
    }
    let secs = (k / rate()).max(1);
    let verdict = if secs <= 60 {
        "deterministic"
    } else if secs <= max_stage_secs() {
        "feasible"
    } else if secs <= surrender_secs() {
        "lottery"
    } else {
        "infeasible"
    };
    (verdict.into(), Some(secs))
}

/// Perfil del fabricante para un objetivo, o None si ningun patron coincide.
/// Se evalua la tabla en orden: gana el primer patron.
pub fn profile_for(ssid: &str, bssid: &str) -> Option<VendorProfile> {
    let table: &Result<Table, String> = &TABLE;
    let table = match table {
        Ok(t) => t,
        Err(_) => return None,
    };
    let oui = if bssid.trim().is_empty() {
        None
    } else {
        Some(normalize_oui(bssid))
    };
    for p in &table.patterns {
        let matched_by = p
            .raw
            .match_rules
            .oui
            .iter()
            .find(|o| oui.as_deref().map(|x| normalize_oui(o) == x).unwrap_or(false))
            .map(|o| format!("OUI {}", normalize_oui(o)))
            .or_else(|| {
                p.ssid_re
                    .as_ref()
                    .filter(|re| re.is_match(ssid))
                    .map(|re| format!("SSID ~ {}", re.as_str()))
            })
            .or_else(|| {
                p.raw
                    .match_rules
                    .ssid_prefix
                    .as_ref()
                    .filter(|pfx| ssid.to_lowercase().starts_with(&pfx.to_lowercase()))
                    .map(|pfx| format!("SSID prefijo «{}»", pfx))
            });
        let Some(matched_by) = matched_by else {
            continue;
        };
        let keyspace = p.raw.keyspace.or_else(|| masks_keyspace(&p.raw.masks));
        let (verdict, estimated_seconds) = verdict_for(keyspace);
        return Some(VendorProfile {
            id: p.raw.id.clone(),
            vendor: p.raw.vendor.clone(),
            matched_by,
            confidence: p.raw.confidence.clone(),
            keyspace,
            masks: p.raw.masks.clone(),
            verdict,
            estimated_seconds,
            note: p.raw.note.clone(),
            source: p.raw.source.clone(),
        });
    }
    None
}

fn fmt_keyspace(k: Option<u64>) -> String {
    match k {
        Some(k) => format!("~{k}"),
        None => "desconocido".into(),
    }
}

/// Veredicto de rendicion. Solo cuando hay perfil: un fabricante desconocido no
/// se declara inviable (el plan generico sigue teniendo sentido).
pub fn surrender_for(profile: Option<&VendorProfile>) -> Option<Surrender> {
    let p = profile?;
    let (surrender, reason, recommendation) = match p.verdict.as_str() {
        "unknown" => (
            true,
            format!(
                "{}: sin keyspace publico verificado en la tabla local (clave de etiqueta, no un patron corto).",
                p.vendor
            ),
            "Usa la etiqueta del router o el panel de administracion con acceso autorizado; el crackeo offline de una clave alfanumerica de etiqueta (8-12 caracteres) es inviable.".to_string(),
        ),
        "infeasible" => (
            true,
            format!(
                "{}: keyspace documentado {} > presupuesto de rendicion ({} h a {} cand/s).",
                p.vendor,
                fmt_keyspace(p.keyspace),
                crate::lab_config::num("crack.surrenderHours", 24),
                rate()
            ),
            "No merece la pena seguir a ciegas: usa la etiqueta o el panel (acceso autorizado).".to_string(),
        ),
        "lottery" => (
            false,
            format!(
                "{}: keyspace documentado {} (lotería: supera el presupuesto de una etapa pero cabe en la rendicion).",
                p.vendor,
                fmt_keyspace(p.keyspace)
            ),
            "Lanzalo a mano si te interesa; si la clave es de etiqueta, ve directo al panel/etiqueta.".to_string(),
        ),
        "feasible" | "deterministic" => (
            false,
            format!(
                "{}: keyspace {} factible con el plan.",
                p.vendor,
                fmt_keyspace(p.keyspace)
            ),
            String::new(),
        ),
        _ => return None,
    };
    Some(Surrender {
        surrender,
        reason,
        recommendation,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_parses_and_has_patterns() {
        let n = table_status().expect("config/keyspace.json debe parsear");
        assert!(n >= 3, "tabla con al menos 3 patrones, got {n}");
    }

    #[test]
    fn sagemcom_target_is_unknown_and_surrenders() {
        let p = profile_for("sagemcomDEF0", "44:D4:54:BC:DE:F7").expect("perfil sagemcom");
        assert_eq!(p.id, "sagemcom_es");
        assert_eq!(p.verdict, "unknown");
        assert!(p.masks.is_empty());
        let s = surrender_for(Some(&p)).expect("surrender");
        assert!(s.surrender);
        assert!(s.recommendation.to_lowercase().contains("etiqueta"));
    }

    #[test]
    fn sagemcom_matches_by_oui_without_ssid_hint() {
        let p = profile_for("La Fory 3H", "D8:A7:56:31:BF:10").expect("perfil por OUI");
        assert_eq!(p.id, "sagemcom_es");
        assert!(p.matched_by.starts_with("OUI"));
    }

    #[test]
    fn tplink_numeric_is_feasible_and_has_mask() {
        let p = profile_for("TP-Link_4F2A", "AA:BB:CC:DD:EE:FF").expect("perfil tplink");
        assert_eq!(p.id, "tplink_numeric");
        assert_eq!(p.masks, vec!["?d?d?d?d?d?d?d?d".to_string()]);
        assert_eq!(p.keyspace, Some(100_000_000));
        assert_eq!(p.verdict, "feasible");
        let s = surrender_for(Some(&p)).expect("surrender info");
        assert!(!s.surrender);
    }

    #[test]
    fn comtrend_is_deterministic() {
        let p = profile_for("Jazztel_1A2B", "00:1A:2B:11:22:33").expect("perfil comtrend");
        assert_eq!(p.id, "comtrend");
        assert_eq!(p.verdict, "deterministic");
        assert!(!surrender_for(Some(&p)).unwrap().surrender);
    }

    #[test]
    fn unknown_vendor_has_no_profile() {
        assert!(profile_for("MiRedCasa", "AA:BB:CC:11:22:33").is_none());
        assert!(surrender_for(None).is_none());
    }

    #[test]
    fn verdict_thresholds_are_monotonic() {
        let r = rate();
        assert_eq!(verdict_for(Some(1)).0, "deterministic");
        assert_eq!(verdict_for(Some(r * 120)).0, "feasible");
        assert_eq!(verdict_for(Some(r * max_stage_secs() + r)).0, "lottery");
        assert_eq!(verdict_for(Some(r * surrender_secs() + r)).0, "infeasible");
        assert_eq!(verdict_for(None).0, "unknown");
    }
}
