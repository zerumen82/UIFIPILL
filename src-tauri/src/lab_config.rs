//! Configuración única de laboratorio (`config/lab.json`).
//! LOCAL-FIRST: un solo fichero para backend Tauri, frontend y driver.
//! Expuesto al frontend con el comando `get_lab_config`.

use serde_json::Value;

pub const LAB_JSON: &str = include_str!("../../config/lab.json");

pub fn parse() -> Result<Value, String> {
    serde_json::from_str(LAB_JSON).map_err(|e| e.to_string())
}

/// Valor numérico de un path ("a.b.c"), con fallback si falta.
pub fn num(path: &str, default: u64) -> u64 {
    let Ok(v) = parse() else { return default };
    let mut cur = &v;
    for p in path.split('.') {
        match cur.get(p) {
            Some(x) => cur = x,
            None => return default,
        }
    }
    cur.as_u64().unwrap_or(default)
}

pub fn float(path: &str, default: f64) -> f64 {
    let Ok(v) = parse() else { return default };
    let mut cur = &v;
    for p in path.split('.') { match cur.get(p) { Some(x) => cur = x, None => return default } }
    cur.as_f64().unwrap_or(default)
}

pub fn text(path: &str, default: &str) -> String {
    let Ok(v) = parse() else { return default.to_string() };
    let mut cur = &v;
    for p in path.split('.') { match cur.get(p) { Some(x) => cur = x, None => return default.to_string() } }
    cur.as_str().unwrap_or(default).to_string()
}

#[tauri::command]
pub fn get_lab_config() -> Value {
    parse().unwrap_or_else(|e| serde_json::json!({ "error": e }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lab_config_keys_present() {
        assert_eq!(num("ia.maxSteps", 0), 12);
        assert_eq!(num("ollama.numPredict", 0), 256);
        assert_eq!(text("ollama.model", ""), "hermes3:8b");
        assert_eq!(num("driver.mcuCmdEnable", 0), 0x111c);
    }
}
