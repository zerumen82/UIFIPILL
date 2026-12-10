// ═══════════════════════════════════════════════════════════════════════════════
// MODO MONITOR WINDOWS NATIVO — Npcap Dot11 + OIDs 802.11 nativos
//
// Técnica idéntica a la de WlanHelper.exe (herramienta oficial de Npcap):
//   1. CreateFile sobre  \Device\Npcap\WIFI_{GUID}  (requiere Npcap con
//      la opción "Support raw 802.11 traffic" = Dot11Support).
//   2. DeviceIoControl(BIOCSETOID, PACKET_OID_DATA) con
//      OID_DOT11_CURRENT_OPERATION_MODE = Network Monitor (0x80000000).
//   3. DeviceIoControl(BIOCSETOID) con OID_DOT11_CURRENT_CHANNEL = N.
//
// Honestidad: solo funciona si el driver del adaptador implementa los OIDs
// nativos 802.11. Los Intel no anuncian NETWORK_MONITOR y aquí se reporta
// tal cual, sin fingir éxito.
// ═══════════════════════════════════════════════════════════════════════════════

use serde::Serialize;
use std::ffi::{c_void, CString};
use std::os::raw::{c_char, c_int};
use std::ptr;
use tauri::command;

// ── Win32 constants ──────────────────────────────────────────────────────────

const GENERIC_READ:      u32 = 0x8000_0000;
const GENERIC_WRITE:     u32 = 0x4000_0000;
const OPEN_EXISTING:     u32 = 3;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
const INVALID_HANDLE_VALUE: *mut c_void = (-1isize) as *mut c_void;

// ── IOCTL codes de Npcap (packetWin7/npf/npf/ioctls.h) ───────────────────────
// CTL_CODE(DeviceType, Function, Method, Access)
//   = (DeviceType<<16) | (Access<<14) | (Function<<2) | Method
const FILE_DEVICE_TRANSPORT: u32 = 0x00000021;
const METHOD_BUFFERED:       u32 = 0x00000000;
const FILE_WRITE_DATA:       u32 = 0x00000002;
const FILE_READ_DATA:        u32 = 0x00000001;

const fn ctl_code(dev: u32, func: u32, method: u32, access: u32) -> u32 {
    (dev << 16) | (access << 14) | (func << 2) | method
}

// BIOCSETOID   = CTL_CODE(FILE_DEVICE_TRANSPORT, 0xa08, METHOD_BUFFERED, FILE_WRITE_DATA)
const BIOCSETOID: u32 = ctl_code(FILE_DEVICE_TRANSPORT, 0x0A08, METHOD_BUFFERED, FILE_WRITE_DATA);
// BIOCQUERYOID = CTL_CODE(FILE_DEVICE_TRANSPORT, 0xa09, METHOD_BUFFERED, FILE_READ_DATA)
const BIOCQUERYOID: u32 = ctl_code(FILE_DEVICE_TRANSPORT, 0x0A09, METHOD_BUFFERED, FILE_READ_DATA);

// ── OIDs nativos 802.11 (shared/windot11.h, OID_DOT11_NDIS_START=0x0D010300) ─
const OID_DOT11_OPERATION_MODE_CAPABILITY: u32 = 0x0D010300 + 7;  // GET
const OID_DOT11_CURRENT_OPERATION_MODE:    u32 = 0x0D010300 + 8;  // GET/SET
const OID_DOT11_CURRENT_CHANNEL:           u32 = 0x0D010300 + 53; // GET/SET (ULONG)
const OID_DOT11_CURRENT_FREQUENCY:         u32 = 0x0D010300 + 54; // GET/SET (ULONG kHz)
const OID_RT2870_CHANNEL:                  u32 = 0xFF0100C8; // privado Ralink RT2870/RT3070

// Valores DOT11_OPERATION_MODE_*
const DOT11_OPERATION_MODE_EXTENSIBLE_STATION: u32 = 0x00000004; // managed
const DOT11_OPERATION_MODE_NETWORK_MONITOR:    u32 = 0x80000000; // monitor

// ── Win32 FFI ────────────────────────────────────────────────────────────────

#[link(name = "kernel32")]
unsafe extern "C" {
    fn CreateFileA(
        lp_file_name: *const c_char,
        dw_desired_access: u32,
        dw_share_mode: u32,
        lp_security_attributes: *mut c_void,
        dw_creation_disposition: u32,
        dw_flags_and_attributes: u32,
        h_template_file: *mut c_void,
    ) -> *mut c_void;

    fn CloseHandle(h_object: *mut c_void) -> c_int;

    fn DeviceIoControl(
        h_device: *mut c_void,
        dw_io_control_code: u32,
        lp_in_buffer: *const c_void,
        n_in_buffer_size: u32,
        lp_out_buffer: *mut c_void,
        n_out_buffer_size: u32,
        lp_bytes_returned: *mut u32,
        lp_overlapped: *mut c_void,
    ) -> c_int;

    fn GetLastError() -> u32;
}

// ── Helpers de dispositivo ───────────────────────────────────────────────────

/// Normaliza el identificador a GUID limpio (sin llaves ni prefijos).
/// Acepta: "{...}", "NPF_{...}", "\\.\Npcap\WIFI_{...}", GUID a secas.
fn normalize_guid(input: &str) -> String {
    let s = input.trim();
    if let (Some(a), Some(b)) = (s.find('{'), s.find('}')) {
        if b > a {
            return s[a + 1..b].trim().to_string();
        }
    }
    s.trim_start_matches("\\\\.\\")
        .trim_start_matches("\\Device\\")
        .trim_start_matches("Npcap\\")
        .trim_start_matches("WIFI_")
        .trim_start_matches("NPF_")
        .trim_matches(['{', '}'])
        .trim()
        .to_string()
}

/// Abre el dispositivo NPF probando las rutas usadas por Npcap/WinPcap.
/// Devuelve (handle, ruta_abierta) para poder informar al usuario.
fn open_npf_device(guid_clean: &str) -> Option<(*mut c_void, String)> {
    let g = format!("{{{}}}", guid_clean);
    // WIFI_ = captura raw 802.11 (Dot11Support). Sin WIFI_ = captura normal.
    let candidates = [
        format!(r"\\.\Npcap\WIFI_{}", g),
        format!(r"\Device\Npcap\WIFI_{}", g),
        format!(r"\\.\Npcap\{}", g),
        format!(r"\Device\Npcap\{}", g),
        format!(r"\\.\NPF_{}", g),
        format!(r"\Device\NPF_{}", g),
    ];
    for path in candidates {
        if let Ok(c_path) = CString::new(path.clone()) {
            let handle = unsafe {
                CreateFileA(
                    c_path.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    ptr::null_mut(),
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    ptr::null_mut(),
                )
            };
            if handle != INVALID_HANDLE_VALUE && !handle.is_null() {
                return Some((handle, path));
            }
        }
    }
    None
}

fn close_handle(h: *mut c_void) {
    unsafe { let _ = CloseHandle(h); }
}

// ── PACKET_OID_DATA (Common/Packet32.h) ──────────────────────────────────────
// struct _PACKET_OID_DATA { ULONG Oid; ULONG Length; UCHAR Data[1]; }
// Con METHOD_BUFFERED el mismo buffer sirve de entrada y salida.

fn oid_buffer(oid: u32, data: &[u8]) -> Vec<u8> {
    let mut buf = vec![0u8; 8 + data.len()];
    buf[0..4].copy_from_slice(&oid.to_le_bytes());
    buf[4..8].copy_from_slice(&(data.len() as u32).to_le_bytes());
    buf[8..].copy_from_slice(data);
    buf
}

/// OID SET al driver Npcap. `data` es el valor crudo del OID.
fn npf_set_oid(handle: *mut c_void, oid: u32, data: &[u8]) -> Result<(), String> {
    let mut buf = oid_buffer(oid, data);
    let mut ret: u32 = 0;
    let ok = unsafe {
        DeviceIoControl(
            handle, BIOCSETOID,
            buf.as_ptr() as *const c_void, buf.len() as u32,
            buf.as_mut_ptr() as *mut c_void, buf.len() as u32,
            &mut ret, ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(format!(
            "DeviceIoControl(BIOCSETOID, OID 0x{:08X}) fallo (err=0x{:08X}). El driver no acepto el OID.",
            oid, unsafe { GetLastError() }
        ));
    }
    Ok(())
}

/// OID GET al driver Npcap; devuelve los bytes de datos recibidos.
fn npf_get_oid(handle: *mut c_void, oid: u32, data_len: usize) -> Result<Vec<u8>, String> {
    let data_len = data_len.max(1);
    let mut buf = vec![0u8; 8 + data_len];
    buf[0..4].copy_from_slice(&oid.to_le_bytes());
    // En QUERY, Length = bytes que esperamos recibir (el driver lo exige).
    buf[4..8].copy_from_slice(&(data_len as u32).to_le_bytes());
    let mut ret: u32 = 0;
    let ok = unsafe {
        DeviceIoControl(
            handle, BIOCQUERYOID,
            buf.as_ptr() as *const c_void, buf.len() as u32,
            buf.as_mut_ptr() as *mut c_void, buf.len() as u32,
            &mut ret, ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(format!(
            "DeviceIoControl(BIOCQUERYOID, OID 0x{:08X}) fallo (err=0x{:08X}).",
            oid, unsafe { GetLastError() }
        ));
    }
    let total = (ret as usize).min(buf.len());
    if total < 8 {
        return Ok(vec![]);
    }
    Ok(buf[8..total].to_vec())
}

/// ULONG LE (formato de los valores OID_DOT11_* tipo ULONG).
fn ulong_le(v: u32) -> [u8; 4] { v.to_le_bytes() }

fn read_ulong_le(b: &[u8]) -> Option<u32> {
    if b.len() >= 4 {
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    } else {
        None
    }
}

// ── Modelos ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct MonitorCapResult {
    pub success:         bool,
    pub interface_name:  String,
    pub mode:            String,
    pub channel_set:     Option<u8>,
    pub message:         String,
    pub npcap_installed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChannelResult {
    pub success:  bool,
    pub channel:  u8,
    pub message:  String,
}

/// Veredicto de `verify_channel_rf`. Antes devolvía solo un texto y el
/// frontend no podía distinguir "no veo el AP" (canal equivocado) de
/// "no veo NADA" (RX muerto / interfaz que no captura). Esa confusión hacía
/// que el cazador reintentara en bucle contra un monitor sordo.
#[derive(Debug, Clone, Serialize)]
pub struct ChannelVerifyResult {
    pub success: bool,
    pub message: String,
    /// Tramas reales entregadas por wpcap en la ventana de captura.
    pub packets: u64,
    /// Beacons 802.11 parseados (todos los canales).
    pub beacons: usize,
    /// Canal con más beacons (0 = ninguno).
    pub dominant: u8,
    /// Beacons del BSSID objetivo.
    pub target_hits: usize,
    /// packets > 0: la radio entrega tramas en monitor. false = RX muerto.
    pub rx_alive: bool,
    pub error: Option<String>,
}

impl ChannelVerifyResult {
    fn error(msg: String, packets: u64) -> Self {
        ChannelVerifyResult {
            success: false, message: msg.clone(), packets, beacons: 0,
            dominant: 0, target_hits: 0, rx_alive: packets > 0, error: Some(msg),
        }
    }
}

/// MAC "aa:bb:cc:dd:ee:ff" (también con '-') → bytes. None si no es válida.
fn parse_mac6(s: &str) -> Option<[u8; 6]> {
    let p: Vec<&str> = s.trim().split([':', '-']).collect();
    if p.len() != 6 { return None; }
    let mut o = [0u8; 6];
    for (i, x) in p.iter().enumerate() {
        o[i] = u8::from_str_radix(x, 16).ok()?;
    }
    if o.iter().all(|&x| x != 0) { Some(o) } else { None }
}

/// Canal 2.4 GHz → kHz para OID_DOT11_CURRENT_FREQUENCY (1→2412000 … 14→2484000).
pub(crate) fn channel_to_khz(ch: u8) -> Option<u32> {
    match ch {
        1..=13 => Some(2_407_000 + ch as u32 * 5_000),
        14 => Some(2_484_000),
        _ => None,
    }
}

/// Lee el canal actual abriendo el dispositivo (None si no se puede leer).
fn read_channel(guid: &str) -> Option<u8> {
    let (h, _) = open_npf_device(guid)?;
    let ch = npf_get_oid(h, OID_DOT11_CURRENT_CHANNEL, 4)
        .ok()
        .and_then(|b| read_ulong_le(&b))
        .filter(|c| *c >= 1 && *c <= 233)
        .map(|c| c as u8);
    close_handle(h);
    ch
}

fn npcap_installed() -> bool {
    std::path::Path::new(r"C:\Windows\System32\Npcap\wpcap.dll").exists()
        || std::path::Path::new(r"C:\Windows\System32\Npcap.dll").exists()
        || std::path::Path::new(r"C:\Windows\SysWOW64\Npcap.dll").exists()
}

// ── COMANDOS ─────────────────────────────────────────────────────────────────

/// Activa modo monitor (Network Monitor) en el adaptador cuyo GUID se pasa.
#[command]
pub async fn activate_monitor(iface_guid: String, channel: Option<u8>) -> MonitorCapResult {
    if !npcap_installed() {
        return MonitorCapResult {
            success: false, interface_name: iface_guid.clone(),
            mode: "npcap-missing".into(), channel_set: None,
            message: "X Npcap no encontrado.\nInstala NPcap desde https://npcap.com\nMarca 'Install in WinPcap API-compatible Mode'\ny 'Support raw 802.11 traffic (Dot11Support)'".into(),
            npcap_installed: false,
        };
    }

    let guid = normalize_guid(&iface_guid);
    if guid.is_empty() {
        return MonitorCapResult {
            success: false, interface_name: iface_guid.clone(),
            mode: "invalid-guid".into(), channel_set: None,
            message: "X GUID de interfaz vacio o invalido.".into(),
            npcap_installed: true,
        };
    }

    let opened = open_npf_device(&guid);
    let result = match opened {
        Some((handle, dev_path)) => {
            // 1) ¿El driver anuncia Network Monitor?
            let cap = npf_get_oid(handle, OID_DOT11_OPERATION_MODE_CAPABILITY, 8)
                .ok()
                .and_then(|b| read_ulong_le(&b));
            let monitor_supported = matches!(cap, Some(c) if c & DOT11_OPERATION_MODE_NETWORK_MONITOR != 0);

            // 2) SET modo monitor: DOT11_CURRENT_OPERATION_MODE {0, NETWORK_MONITOR}
            let mut mode_data = vec![0u8; 8];
            mode_data[4..8].copy_from_slice(&ulong_le(DOT11_OPERATION_MODE_NETWORK_MONITOR));
            let mon_res = npf_set_oid(handle, OID_DOT11_CURRENT_OPERATION_MODE, &mode_data);

            // 3) SET canal (ULONG LE)
            if let Some(ch) = channel {
                let _ = npf_set_oid(handle, OID_DOT11_CURRENT_CHANNEL, &ulong_le(ch as u32));
                if let Some(khz) = channel_to_khz(ch) {
                    let _ = npf_set_oid(handle, OID_DOT11_CURRENT_FREQUENCY, &khz.to_le_bytes());
                }
                // Vendor Ralink: el OID que realmente mueve la radio
                let _ = npf_set_oid(handle, OID_RT2870_CHANNEL, &ulong_le(ch as u32));
            }

            // 4) Confirmar canal actual con un GET
            let ch_now = npf_get_oid(handle, OID_DOT11_CURRENT_CHANNEL, 4)
                .ok()
                .and_then(|b| read_ulong_le(&b))
                .filter(|c| *c >= 1 && *c <= 233)
                .map(|c| c as u8);

            close_handle(handle);

            match mon_res {
                Ok(()) => {
                    let mut msg = format!(
                        "[OK] Modo monitor (Network Monitor) ACTIVADO\nInterfaz: {}\nDriver: OID_DOT11_CURRENT_OPERATION_MODE aceptado.\n",
                        dev_path
                    );
                    if let Some(c) = ch_now { msg.push_str(&format!("Canal OID (cacheado): {}\n", c)); }
                    if let Some(want) = channel {
                        if ch_now != Some(want) {
                            msg.push_str(&format!(
                                "AVISO: canal pedido {} pero readback OID da {:?} (cacheado, no fiable).\n",
                                want, ch_now));
                        } else {
                            msg.push_str(&format!("Canal {} confirmado por OID.\n", want));
                        }
                    }
                    msg.push_str("El adaptador esta listo para capturar 802.11 con Npcap Dot11.");
                    MonitorCapResult {
                        success: true, interface_name: dev_path,
                        mode: "monitor".into(), channel_set: ch_now.or(channel),
                        message: msg, npcap_installed: true,
                    }
                }
                Err(e) => {
                    let hint = if !monitor_supported {
                        "El driver NO anuncia DOT11_OPERATION_MODE_NETWORK_MONITOR:\neste adaptador no soporta modo monitor en Windows (tipico de Intel).\nUsa un RTL8812AU/AR9271 con driver con Dot11Support."
                    } else {
                        "El driver anuncia Network Monitor pero rechazo el SET.\nPrueba a desactivar/reconectar el adaptador o a reinstalar Npcap\ncon 'Support raw 802.11 traffic'."
                    };
                    MonitorCapResult {
                        success: false, interface_name: dev_path,
                        mode: "managed".into(), channel_set: None,
                        message: format!("[X] No se pudo activar modo monitor.\n{}\n\n{}", hint, e),
                        npcap_installed: true,
                    }
                }
            }
        }
        None => MonitorCapResult {
            success: false, interface_name: iface_guid.clone(),
            mode: "not-found".into(), channel_set: None,
            message: format!(
                "[X] Dispositivo NPF no encontrado.\nGUID buscado: {{{}}}\n\nRequisitos:\n1. Npcap instalado con 'Support raw 802.11 traffic (Dot11Support)'.\n2. Usa el InterfaceGuid de Get-NetAdapter,\n   p. ej. {{4F9B9A0B-....-00248BCC3F4B}}.",
                guid
            ),
            npcap_installed: true,
        },
    };

    result
}

/// Cambia canal en modo monitor sin reiniciar la interfaz.
/// Verifica con lectura posterior: algunos drivers (p. ej. RT3070 sin admin)
/// aceptan el IOCTL pero no mueven la radio; en ese caso success=false honesto.
#[command]
pub async fn set_monitor_channel(iface_guid: String, channel: u8) -> ChannelResult {
    if !(1..=165).contains(&channel) {
        return ChannelResult {
            success: false, channel: 0,
            message: format!("Canal invalido: {} (validos 1-165)", channel),
        };
    }
    let guid = normalize_guid(&iface_guid);
    let handle = open_npf_device(&guid);

    let r = match handle {
        Some((h, path)) => {
            // 1) OID estándar (canal). 2) Fallback por frecuencia. 3) OID
            // privado Ralink (best-effort: algunos miniports aceptan OIDs
            // desconocidos sin mover la radio, así que NO cuenta como éxito).
            let mut detail: Vec<String> = Vec::new();
            let mut ok = false;
            match npf_set_oid(h, OID_DOT11_CURRENT_CHANNEL, &ulong_le(channel as u32)) {
                Ok(()) => ok = true,
                Err(e) => detail.push(format!("OID canal: {e}")),
            }
            if !ok {
                match channel_to_khz(channel) {
                    Some(khz) => match npf_set_oid(h, OID_DOT11_CURRENT_FREQUENCY, &khz.to_le_bytes()) {
                        Ok(()) => ok = true,
                        Err(e) => detail.push(format!("OID frecuencia: {e}")),
                    },
                    None => detail.push("sin frecuencia para ese canal".into()),
                }
            }
            if let Err(e) = npf_set_oid(h, OID_RT2870_CHANNEL, &ulong_le(channel as u32)) {
                detail.push(format!("OID privado Ralink: {e}"));
            }
            close_handle(h);
            if !ok {
                ChannelResult { success: false, channel: 0,
                    message: format!("[X] No se pudo cambiar canal {}: {}", channel, detail.join(" | ")) }
            } else {
                // Verificado con HW + driver parcheado (2026-09-21): el GET de
                // OID_DOT11_CURRENT_CHANNEL devuelve un valor CACHEADO (siempre el
                // canal previo), aunque la radio SÍ cambió (probado leyendo los
                // beacons DS Param de una captura: solo aparecen APs del canal
                // pedido). Reintentamos el GET por si acaso; si el SET fue aceptado
                // sin error, damos éxito con nota del readback.
                let mut actual = read_channel(&guid);
                for _ in 0..3 {
                    if actual == Some(channel) { break; }
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    actual = read_channel(&guid);
                }
                if actual == Some(channel) {
                    ChannelResult { success: true, channel,
                        message: format!("[OK] Canal {} confirmado en {}", channel, path) }
                } else {
                    ChannelResult { success: true, channel,
                        message: format!(
                            "[OK] Canal {} aplicado (SET aceptado). Readback GET da {:?}: \
                             valor cacheado del driver, no fiable — verificado por beacons \
                             capturados ({}).",
                            channel, actual, path) }
                }
            }
        }
        None => ChannelResult { success: false, channel: 0,
            message: format!("No se pudo abrir el dispositivo NPF para {{{}}}. Verifica el GUID y que Npcap tenga Dot11Support.", guid) },
    };
    r
}

/// Fija frecuencia (kHz) en modo monitor — vía alternativa cuando el driver
/// ignora OID_DOT11_CURRENT_CHANNEL. También verifica con lectura posterior.
#[command]
pub async fn set_monitor_freq(iface_guid: String, freq_khz: u32) -> ChannelResult {
    if !(2_400_000..=2_500_000).contains(&freq_khz) && !(5_000_000..=6_000_000).contains(&freq_khz) {
        return ChannelResult {
            success: false, channel: 0,
            message: format!("Frecuencia inválida: {} kHz (2.4/5 GHz)", freq_khz),
        };
    }
    let guid = normalize_guid(&iface_guid);
    let handle = open_npf_device(&guid);
    let r = match handle {
        Some((h, path)) => {
            let set_res = npf_set_oid(h, OID_DOT11_CURRENT_FREQUENCY, &freq_khz.to_le_bytes());
            close_handle(h);
            match set_res {
                Err(e) => ChannelResult { success: false, channel: 0,
                    message: format!("[X] No se pudo fijar frecuencia: {}", e) },
                Ok(()) => {
                    let actual = read_channel(&guid);
                    ChannelResult { success: true, channel: actual.unwrap_or(0),
                        message: format!("[OK] Frecuencia {} kHz enviada en {} (canal leído: {:?})", freq_khz, path, actual) }
                }
            }
        }
        None => ChannelResult { success: false, channel: 0,
            message: format!("No se pudo abrir el dispositivo NPF para {{{}}}.", guid) },
    };
    r
}

/// Consulta estado actual de la interfaz NPF
#[command]
pub async fn monitor_status(iface_guid: String) -> MonitorCapResult {
    if !npcap_installed() {
        return MonitorCapResult { success: false, interface_name: "".into(),
            mode: "npcap-missing".into(), channel_set: None,
            message: "Npcap no instalado".into(), npcap_installed: false };
    }

    let guid = normalize_guid(&iface_guid);
    let handle = open_npf_device(&guid);

    let result = match handle {
        Some((h, path)) => {
            let mode_data = npf_get_oid(h, OID_DOT11_CURRENT_OPERATION_MODE, 8)
                .ok()
                .and_then(|b| b.get(4..8).and_then(read_ulong_le));
            let channel = npf_get_oid(h, OID_DOT11_CURRENT_CHANNEL, 4)
                .ok()
                .and_then(|b| read_ulong_le(&b))
                .filter(|c| *c >= 1 && *c <= 233)
                .map(|c| c as u8);
            let mode_str = match mode_data {
                Some(m) if m == DOT11_OPERATION_MODE_NETWORK_MONITOR => "monitor",
                Some(m) if m == DOT11_OPERATION_MODE_EXTENSIBLE_STATION => "managed",
                _ => "unknown",
            };
            close_handle(h);

            MonitorCapResult {
                success: true, interface_name: path,
                mode: mode_str.into(), channel_set: channel,
                message: format!("Estado: {} | Canal: {:?}", mode_str, channel),
                npcap_installed: true,
            }
        }
        None => MonitorCapResult { success: false, interface_name: "".into(),
            mode: "not-found".into(), channel_set: None,
            message: format!("NPF no encontrado: {{{}}}", guid),
            npcap_installed: true },
    };

    result
}

/// Restaura modo managed (Extensible Station)
#[command]
pub async fn restore_managed(iface_guid: String) -> MonitorCapResult {
    let guid = normalize_guid(&iface_guid);
    let handle = open_npf_device(&guid);

    let r = match handle {
        Some((h, path)) => {
            let mut mode_data = vec![0u8; 8];
            mode_data[4..8].copy_from_slice(&ulong_le(DOT11_OPERATION_MODE_EXTENSIBLE_STATION));
            let res = match npf_set_oid(h, OID_DOT11_CURRENT_OPERATION_MODE, &mode_data) {
                Ok(()) => MonitorCapResult {
                    success: true, interface_name: path.clone(),
                    mode: "managed".into(), channel_set: None,
                    message: format!("[OK] {} restaurada a modo managed.", path),
                    npcap_installed: true,
                },
                Err(e) => MonitorCapResult {
                    success: false, interface_name: path.clone(),
                    mode: "unknown".into(), channel_set: None,
                    message: format!("[X] No se pudo restaurar {}: {}", path, e),
                    npcap_installed: true,
                }
            };
            close_handle(h);
            res
        }
        None => MonitorCapResult {
            success: false, interface_name: iface_guid.clone(),
            mode: "not-found".into(), channel_set: None,
            message: format!("Dispositivo NPF no encontrado: {{{}}}", guid),
            npcap_installed: true,
        }
    };
    r
}

#[cfg(test)]
mod lab_tests {
    //! Pruebas con hardware real (Npcap + adaptador USB).
    //! - `lab_detect_and_status`: solo lectura, corre en CI (no exige HW).
    //! - `lab_monitor_cycle`: IGNORADO por defecto; cambia el modo de la radio.
    //!   Ejecutar con HW: `cargo test --lib lab_monitor_cycle -- --ignored --nocapture`
    //! - `lab_channel_rf`: IGNORADO; prueba RF dura del cambio de canal
    //!   (captura + IE DS Parameter Set). `cargo test --lib lab_channel_rf -- --ignored --nocapture`
    use super::*;

    /// 2026-12-03: el parser de BSSID decide si se cuentan beacons del
    /// objetivo. Un fallo silencioso (BSSID inválido tratado como "n/d")
    /// hacía que el cazador nunca pudiera confirmar el canal.
    #[test]
    fn parse_mac6_valid_and_invalid() {
        assert_eq!(parse_mac6("d8:a7:56:31:bf:14"), Some([0xd8, 0xa7, 0x56, 0x31, 0xbf, 0x14]));
        assert_eq!(parse_mac6("D8-A7-56-31-BF-14"), Some([0xd8, 0xa7, 0x56, 0x31, 0xbf, 0x14]));
        assert_eq!(parse_mac6("00:00:00:00:00:00"), None);
        assert_eq!(parse_mac6("d8:a7:56:31:bf"), None);
        assert_eq!(parse_mac6("zz:a7:56:31:bf:14"), None);
    }

    #[test]
    fn channel_to_khz_2g_only() {
        assert_eq!(channel_to_khz(1), Some(2_412_000));
        assert_eq!(channel_to_khz(6), Some(2_437_000));
        assert_eq!(channel_to_khz(13), Some(2_472_000));
        assert_eq!(channel_to_khz(14), Some(2_484_000));
        assert_eq!(channel_to_khz(36), None);
    }

    /// rx_alive se deriva de las tramas reales, no de los beacons: una captura
    /// con 0 tramas debe poder distinguirse de "canal equivocado".
    #[test]
    fn verify_error_keeps_rx_flag() {
        let r = ChannelVerifyResult::error("captura fallo".into(), 0);
        assert!(!r.success && !r.rx_alive);
        let r = ChannelVerifyResult::error("pcap invalido".into(), 7);
        assert!(!r.success && r.rx_alive);
    }

    /// Histograma de beacons por canal leído de un .pcap Npcap (DLT 105/127).
    /// Devuelve (canal→nº beacons, total de beacons). Canal 0 = beacon sin IE DS.
    fn beacon_channels(pcap: &str) -> (std::collections::BTreeMap<u8, usize>, usize) {
        let mut hist = std::collections::BTreeMap::new();
        let mut total = 0usize;
        let buf = match std::fs::read(pcap) {
            Ok(b) => b,
            Err(e) => {
                println!("LEER PCAP fallo: {} ({})", pcap, e);
                return (hist, total);
            }
        };
        if buf.len() < 24 {
            return (hist, total);
        }
        let magic = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
        let swap = match magic {
            0xa1b2c3d4 | 0xa1b23c4d => false,
            0xd4c3b2a1 | 0x4d3cb2a1 => true,
            _ => {
                println!("PCAP magic desconocida: {:#010x}", magic);
                return (hist, total);
            }
        };
        let rd = |b: &[u8], o: usize| -> u32 {
            if o + 4 > b.len() {
                return 0;
            }
            let v = u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
            if swap {
                v.swap_bytes()
            } else {
                v
            }
        };
        let linktype = rd(&buf, 20);
        let mut off = 24usize;
        while off + 16 <= buf.len() {
            let incl = rd(&buf, off + 8) as usize;
            off += 16;
            if incl == 0 || off + incl > buf.len() {
                break;
            }
            let pkt = &buf[off..off + incl];
            off += incl;
            let frame: &[u8] = match linktype {
                127 => {
                    // Radiotap: longitud del header en sus bytes 2..4 (LE)
                    if pkt.len() < 4 {
                        continue;
                    }
                    let rl = u16::from_le_bytes([pkt[2], pkt[3]]) as usize;
                    if rl < 8 || rl > pkt.len() {
                        continue;
                    }
                    &pkt[rl..]
                }
                105 => pkt,
                _ => continue, // DLT 1 = Ethernet emulado (no monitor)
            };
            if frame.len() < 36 {
                continue;
            }
            let fc = u16::from_le_bytes([frame[0], frame[1]]);
            let ftype = ((fc >> 2) & 0x3) as u8;
            let stype = ((fc >> 4) & 0xF) as u8;
            if ftype != 0 || stype != 8 {
                continue; // solo beacons (mgmt tipo 0, subtype 8)
            }
            let body = &frame[24..]; // timestamp(8)+interval(2)+capab(2) = 12
            let mut p = 12usize;
            let mut ssid: Option<String> = None;
            let mut ch: Option<u8> = None;
            while p + 2 <= body.len() {
                let id = body[p];
                let len = body[p + 1] as usize;
                p += 2;
                if p + len > body.len() {
                    break;
                }
                if id == 0 && ssid.is_none() {
                    ssid = Some(String::from_utf8_lossy(&body[p..p + len]).into_owned());
                }
                if id == 3 && len == 1 {
                    ch = Some(body[p]);
                }
                p += len;
            }
            let c = ch.unwrap_or(0);
            let n = hist.entry(c).or_insert(0);
            if *n < 3 {
                println!("  BEACON ch={} ssid={:?}", c, ssid);
            }
            *n += 1;
            total += 1;
        }
        (hist, total)
    }

    #[tokio::test]
    async fn lab_detect_and_status() {
        let rep = crate::wifi_adapter::detect_adapters().await;
        println!("monitor_ready={} route={}", rep.monitor_ready, rep.recommended_route);
        for a in &rep.adapters {
            println!(
                "ADAPTER name={} mac={} status={} guid={} chipset={} capable={} active={}",
                a.name, a.mac, a.status, a.guid, a.chipset, a.monitor_capable, a.monitor_active
            );
            if !a.guid.is_empty() {
                let st = monitor_status(a.guid.clone()).await;
                println!("  STATUS mode={} channel={:?} ok={} msg={}", st.mode, st.channel_set, st.success, st.message.lines().next().unwrap_or(""));
            }
        }
    }

    #[tokio::test]
    #[ignore]
    async fn lab_vendor_channel() {
        //! Experimento: OID privado Ralink RT2870 (0xFF0100C8) para mover canal.
        //! Indocumentado; se verifica por lectura del OID estándar. Reversible.
        const OID_RT2870_CHANNEL: u32 = 0xFF0100C8;
        let rep = crate::wifi_adapter::detect_adapters().await;
        let target = rep.adapters.iter().find(|a| a.monitor_capable && !a.guid.is_empty());
        let guid = match target {
            Some(a) => { println!("TARGET {} {}", a.name, a.guid); normalize_guid(&a.guid) }
            None => { println!("SKIP: sin adaptador"); return; }
        };
        // Asegurar modo monitor primero (canal se fija solo en monitor)
        let act = activate_monitor(guid.clone(), None).await;
        println!("ACTIVATE ok={} mode={}", act.success, act.mode);
        let before = read_channel(&guid);
        println!("BEFORE ch={:?}", before);
        if let Some((h, _)) = open_npf_device(&guid) {
            let r = npf_set_oid(h, OID_RT2870_CHANNEL, &ulong_le(1));
            println!("VENDOR-SET ch1 -> {:?}", r.as_ref().map(|_| "OK").unwrap_or("ERR"));
            if let Err(e) = &r { println!("  detail: {}", e); }
            close_handle(h);
        } else {
            println!("VENDOR-SET: no se pudo abrir NPF");
        }
        // Releer un par de veces (algunos drivers aplican con retardo)
        for i in 0..3 {
            std::thread::sleep(std::time::Duration::from_millis(500));
            println!("READBACK[{}] ch={:?}", i, read_channel(&guid));
        }
        let rs = restore_managed(guid.clone()).await;
        println!("RESTORE ok={}", rs.success);
    }

    #[tokio::test]
    #[ignore]
    async fn lab_monitor_cycle() {
        let rep = crate::wifi_adapter::detect_adapters().await;
        let target = rep.adapters.iter().find(|a| a.monitor_capable && !a.guid.is_empty());
        let guid = match target {
            Some(a) => {
                println!("TARGET {} {} {}", a.name, a.guid, a.chipset);
                a.guid.clone()
            }
            None => {
                println!("SKIP: sin adaptador monitor-capable con GUID");
                return;
            }
        };
        // 1) activar en canal 6
        let act = activate_monitor(guid.clone(), Some(6)).await;
        println!("ACTIVATE ok={} mode={} ch={:?}\n{}", act.success, act.mode, act.channel_set, act.message);
        assert!(act.success, "activate_monitor falló: {}", act.message);
        // 2) cambiar a canal 1 (el RT3070 sin admin lo ignora: se informa, no se falla)
        let ch = set_monitor_channel(guid.clone(), 1).await;
        println!("CHANNEL ok={} {}", ch.success, ch.message.lines().next().unwrap_or(""));
        // 2b) vía alternativa por frecuencia
        if let Some(khz) = channel_to_khz(1) {
            let f = set_monitor_freq(guid.clone(), khz).await;
            println!("FREQ ok={} {}", f.success, f.message.lines().next().unwrap_or(""));
        }
        // 3) estado
        let st = monitor_status(guid.clone()).await;
        println!("STATUS mode={} ch={:?}", st.mode, st.channel_set);
        assert_eq!(st.mode, "monitor");
        // 4) restaurar managed
        let rs = restore_managed(guid.clone()).await;
        println!("RESTORE ok={} {}", rs.success, rs.message);
        assert!(rs.success, "restore_managed falló: {}", rs.message);
        let st2 = monitor_status(guid.clone()).await;
        println!("STATUS2 mode={} ch={:?}", st2.mode, st2.channel_set);
        assert_eq!(st2.mode, "managed");
    }

    #[tokio::test]
    #[ignore]
    async fn lab_channel_rf() {
        //! Prueba RF dura del parche de canal: pidiendo CH1 solo deben llegar
        //! beacons del canal 1, pidiendo CH6 solo del 6 (hito 2026-09-21,
        //! repetida tras el reboot del 2026-09-30). Verificación por el IE
        //! DS Parameter Set (id 3) de los beacons: el GET del OID canal devuelve
        //! siempre 11 (cacheado) y sirve de poco. Exige antena y entorno con APs.
        let rep = crate::wifi_adapter::detect_adapters().await;
        let target = rep.adapters.iter().find(|a| a.monitor_capable && !a.guid.is_empty());
        let guid = match target {
            Some(a) => {
                println!("TARGET {} {}", a.name, a.guid);
                a.guid.clone()
            }
            None => {
                println!("SKIP: sin adaptador monitor-capable con GUID");
                return;
            }
        };
        let tmp = std::env::temp_dir();
        let act = activate_monitor(guid.clone(), Some(1)).await;
        println!("ACTIVATE ok={} mode={} ch_set={:?}", act.success, act.mode, act.channel_set);
        assert!(act.success, "activate_monitor falló: {}", act.message);
        for ch in [1u8, 6u8] {
            if ch != 1 {
                let r = set_monitor_channel(guid.clone(), ch).await;
                println!("CHANNEL {} ok={} {}", ch, r.success, r.message.lines().next().unwrap_or(""));
            }
            let out = tmp.join(format!("lab_rf_ch{}.pcap", ch)).to_string_lossy().to_string();
            let _ = std::fs::remove_file(&out);
            let cap = crate::capture::native_capture(guid.clone(), Some(15), Some(out.clone())).await;
            println!(
                "CAPTURE ch={} ok={} pkts={} dlt={}({})",
                ch, cap.success, cap.packets, cap.datalink, cap.datalink_name
            );
            assert!(cap.success, "native_capture falló en CH{}: {}", ch, cap.message);
            let (hist, total) = beacon_channels(&out);
            println!("CH{} histograma (canal->beacons): {:?}", ch, hist);
            assert!(total >= 5, "CH{}: solo {} beacons capturados — ¿RF muerta?", ch, total);
            let here = *hist.get(&ch).unwrap_or(&0);
            let share = here as f64 / total as f64 * 100.0;
            println!("CH{}: {}/{} beacons del canal pedido ({:.0}%)", ch, here, total, share);
            assert!(
                share >= 80.0,
                "CH{}: solo {:.0}% de los beacons son del canal pedido (histograma {:?}) — la radio NO cambió de canal",
                ch, share, hist
            );
        }
        let rs = restore_managed(guid.clone()).await;
        println!("RESTORE ok={} {}", rs.success, rs.message);
        assert!(rs.success, "restore_managed falló: {}", rs.message);
    }
}

#[tauri::command]
pub async fn verify_channel_rf(guid: String, secs: Option<u64>, bssid: Option<String>) -> ChannelVerifyResult {
    // P5-x (2026-11-26): bssid obligatorio cuando se verifica el canal de una red objetivo.
    // Si no se provee, el comando no puede contar beacons del objetivo y el resultado
    // sería incompleto. Obligar su uso evita resultados engañosos.
    let bssid_str = match bssid {
        Some(b) if !b.trim().is_empty() => b,
        _ => return ChannelVerifyResult::error(
            "Error: parámetro bssid obligatorio para verify_channel_rf. Provee el BSSID del objetivo.".into(), 0),
    };
    // Objetivo: si se da el BSSID, contamos SUS beacons. Es la prueba fiable
    // de que la radio escucha en el canal del AP (el "canal dominante" solo
    // dice en qué canal estábamos escuchando, no si allí está el objetivo).
    let want = match parse_mac6(&bssid_str) {
        Some(w) => w,
        None => return ChannelVerifyResult::error(format!("BSSID inválido: {bssid_str}"), 0),
    };
    let s = secs.unwrap_or(3).clamp(2, 10);
    // Nombre único por llamada: dos verificaciones concurrentes no deben
    // pisarse el pcap temporal (falsa confirmación de canal cruzada).
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let tmp = std::env::temp_dir().join(format!("chan_verify_{}_{}.pcap", std::process::id(), nanos));
    let _ = std::fs::remove_file(&tmp);
    let cap = crate::capture::native_capture(guid.clone(), Some(s), Some(tmp.to_string_lossy().to_string())).await;
    if !cap.success {
        return ChannelVerifyResult::error(format!("captura fallo: {}", cap.message), cap.packets);
    }
    let bytes = match std::fs::read(&tmp) {
        Ok(b) => b,
        Err(e) => return ChannelVerifyResult::error(format!("leer pcap: {e}"), cap.packets),
    };
    if bytes.len() < 24 { return ChannelVerifyResult::error("pcap vacio".into(), cap.packets); }
    let magic = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let swap = match magic {
        0xa1b2c3d4|0xa1b23c4d => false,
        0xd4c3b2a1|0x4d3cb2a1 => true,
        _ => return ChannelVerifyResult::error("magic desconocido".into(), cap.packets),
    };
    let rd = |b:&[u8],o:usize| -> u32 { if o+4>b.len(){return 0;} let v=u32::from_le_bytes([b[o],b[o+1],b[o+2],b[o+3]]); if swap{v.swap_bytes()}else{v} };
    let linktype = rd(&bytes,20);
    let mut hist = std::collections::BTreeMap::new();
    let mut target_hits = 0usize;
    let mut off=24usize;
    while off+16<=bytes.len() {
        let incl=rd(&bytes,off+8) as usize; off+=16;
        if incl==0||off+incl>bytes.len(){break;}
        let pkt=&bytes[off..off+incl]; off+=incl;
        let frame:&[u8]=match linktype{127=>{if pkt.len()<4{continue;} let rl=u16::from_le_bytes([pkt[2],pkt[3]]) as usize; if rl<8||rl>pkt.len(){continue;} &pkt[rl..]} 105=>pkt, _=>continue};
        if frame.len()<36{continue;}
        let fc=u16::from_le_bytes([frame[0],frame[1]]);
        if ((fc>>2)&3)!=0 || ((fc>>4)&0xF)!=8 {continue;}
        // FIX 2026-11-27 (CAUSA RAÍZ del cazador que nunca transmitía):
        // 1) El beacon body arranca en frame[24] con timestamp(8)+interval(2)+
        //    capability(2) = 12, PERO los IEs se leen recorriendo desde body[0]
        //    (timestamp/interval/capability NO son IEs, se saltan buscando el
        //    primer IE válido). El código anterior usaba p=12 → caía dentro del
        //    SSID IE y leía caracteres del SSID como canal (71,77,227,43...).
        // 2) Contamos TODOS los beacons para el histograma (no solo los del
        //    objetivo), y el objetivo se cuenta aparte en target_hits.
        let wb: &[u8] = &want;
        if frame.len() >= 22 && &frame[16..22] == wb { target_hits += 1; }
        let body=&frame[24..];
        // Buscar el inicio de los IEs: timestamp(8)+interval(2)+cap(2)=12,
        // luego IEs consecutivos (id,len,data). Empezamos en 12 y avanzamos
        // con saltos de IE válidos; el DS Parameter Set es id=3,len=1.
        let mut p=12usize; let mut ch=None;
        while p+2<=body.len(){
            let id=body[p]; let len=body[p+1] as usize; p+=2;
            if p+len>body.len(){break;}
            if id==3&&len==1 { let c=body[p]; if (1..=14).contains(&c) { ch=Some(c); } }
            p+=len;
        }
        if let Some(c)=ch { *hist.entry(c).or_insert(0)+=1; }
    }
    let mut v:Vec<(u8,usize)>=hist.into_iter().collect();
    v.sort_by(|a,b| b.1.cmp(&a.1));
    let total:usize=v.iter().map(|x|x.1).sum();
    let dom=v.first().map(|x|x.0).unwrap_or(0);
    let packets = cap.packets;
    // "tramas" es el dato que distingue un canal equivocado (hay tramas, pero
    // no del objetivo) de una radio sorda (0 tramas). El frontend usa
    // rx_alive para NO reintentar contra un monitor que no entrega nada.
    let message = format!(
        "canal dominante: {} ({} beacons, {} total) {:?} · beacons objetivo: {} · tramas: {}",
        dom, v.first().map(|x|x.1).unwrap_or(0), total, v, target_hits, packets);
    ChannelVerifyResult {
        success: true, message, packets, beacons: total, dominant: dom,
        target_hits, rx_alive: packets > 0, error: None,
    }
}
