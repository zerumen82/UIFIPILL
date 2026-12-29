//! Configuración única (`config/uifipill.json`).
//! LOCAL-FIRST: un solo fichero para backend Tauri, frontend y driver.
//! Expuesto al frontend con el comando `get_app_config`.

use serde_json::Value;

pub const CONFIG_JSON: &str = include_str!("../../config/uifipill.json");

pub fn parse() -> Result<Value, String> {
    serde_json::from_str(CONFIG_JSON).map_err(|e| e.to_string())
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

/// Valor de texto de un path ("a.b.c"), con fallback si falta.
pub fn text(path: &str, default: &str) -> String {
    let Ok(v) = parse() else { return default.to_string() };
    let mut cur = &v;
    for p in path.split('.') {
        match cur.get(p) {
            Some(x) => cur = x,
            None => return default.to_string(),
        }
    }
    cur.as_str().map(|s| s.to_string()).unwrap_or_else(|| default.to_string())
}

#[tauri::command]
pub fn get_app_config() -> Value {
    parse().unwrap_or_else(|e| serde_json::json!({ "error": e }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_config_keys_present() {
        assert_eq!(num("clientsScan.secondsPerFreq", 0), 6);
        assert_eq!(num("clientsScan.minFrames", 0), 3);
        assert_eq!(num("clientsScan.maxFreqs", 0), 20);
        assert_eq!(num("driver.mcuCmdEnable", 0), 0x111c);
        // E0-41: triaje de keyspace y perfil de rendicion.
        assert_eq!(num("crack.rateHashesPerSec", 0), 473_000);
        assert_eq!(num("crack.maxStageHours", 0), 2);
        assert_eq!(num("crack.surrenderHours", 0), 24);
        // E0-42: reglas generadas y markov.
        assert_eq!(num("crack.generatedRules.count", 0), 50);
        assert_eq!(num("crack.generatedRules.seed", 0), 20_261_213);
        assert_eq!(num("crack.generatedRules.funcMin", 0), 1);
        assert_eq!(num("crack.generatedRules.funcMax", 0), 4);
        assert_eq!(num("crack.markov.threshold", 0), 1000);
        assert_eq!(text("crack.markov.hcstat2", ""), "hashcat.hcstat2");
        // E0-46 F4: l�mites WPS PIN (delay, timeout por paso y tope de intentos).
        assert_eq!(num("wps.pinDelayMs", 0), 200);
        assert_eq!(num("wps.stepTimeoutMs", 0), 15000);
        assert_eq!(num("wps.maxAttempts", 0), 100);
        assert_eq!(num("wps.inconclusiveRetries", 0), 3);
        // 1.0.141: ventana corta de respuesta EAP inicial (gate de Auto).
        assert_eq!(num("wps.responseTimeoutMs", 0), 6000);
        // 1.0.148: reintentos M2D solo en la sonda manual (sesión WPS nueva).
        assert_eq!(num("wps.m2dRetries", 0), 2);
        assert_eq!(num("wps.m2dRetryDelayMs", 0), 1000);
        // Pixie por semilla PRNG.
        assert_eq!(num("wps.pixieSeedCount", 0), 3600);
        assert_eq!(num("wps.pixieSeedWindowSecs", 0), 3600);
        assert_eq!(text("wps.pixiePrng", ""), "sha256");
        assert_eq!(parse().unwrap()["wps"]["pixieAuto"], serde_json::json!(true));
        assert_eq!(parse().unwrap()["wps"]["pbcFirst"], serde_json::json!(true));
        // Motor Linux (WSL2): distro y antena USB.
        assert_eq!(text("linux.distro", ""), "uifipill-wps");
        assert_eq!(text("linux.antennaId", ""), "a69c:8d83");
        assert_eq!(num("linux.reaverSeconds", 0), 300);
        assert_eq!(parse().unwrap()["linux"]["autoReaver"], serde_json::json!(true));
        assert_eq!(text("wps.noExiste", "fallback"), "fallback");
    }
}
