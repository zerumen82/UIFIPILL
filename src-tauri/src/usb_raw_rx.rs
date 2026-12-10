// E0-Linux: RX RAW del RT73 via USB crudo (EP 0x81). El binario
// rt73_rx.exe ya dumpea tramas 802.11 (DLT 105) a un pcap; esta capa
// simplemente la ejecuta y parse la salida.
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct UsbRawRxResult {
    pub success: bool,
    pub output_file: String,
    pub packets: u64,
    pub message: String,
}

/// Cuenta registros reales de un pcap clásico (cabecera 24 B + por registro
/// 16 B + incl_len). Devuelve None si el fichero no es un pcap legible.
fn count_pcap_records(path: &str) -> Option<u64> {
    let d = std::fs::read(path).ok()?;
    if d.len() < 24 { return None; }
    let le = u32::from_le_bytes(d[0..4].try_into().ok()?) == 0xa1b2c3d4;
    let rd32 = |o: usize| -> Option<usize> {
        let b: [u8; 4] = d.get(o..o + 4)?.try_into().ok()?;
        Some(if le { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) } as usize)
    };
    let mut off = 24usize;
    let mut n = 0u64;
    while off + 16 <= d.len() {
        let incl = rd32(off + 8)?;
        off += 16;
        if off + incl > d.len() { break; }
        off += incl;
        n += 1;
    }
    Some(n)
}

/// `secs` entre 5 y 120; el exe se llama con `--out=<ruta>`.
#[tauri::command]
pub async fn usb_raw_rx(duration_secs: u32, output_path: Option<String>) -> UsbRawRxResult {
    tauri::async_runtime::spawn_blocking(move || {
        let secs = duration_secs.clamp(5, 120);
        let exe = match crate::usb_raw::usb_tx_exe("rt73_rx.exe") {
            Ok(e) => e,
            Err(e) => return UsbRawRxResult { success: false, output_file: String::new(), packets: 0, message: e },
        };
        let out = output_path.unwrap_or_else(|| {
            let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            format!("npcap_raw_{ts}.pcap")
        });
        // Sin fichero previo: el conteo debe ser de ESTA ejecución.
        let _ = std::fs::remove_file(&out);
        let r = crate::usb_raw::run_usb_tool(&exe, &[&format!("--out={out}"), &secs.to_string()]);
        // Conteo REAL de registros del pcap (nada de tamaño/16 inventado) y
        // éxito solo con evidencia: exe OK y ≥1 trama escrita.
        let packets = count_pcap_records(&out).unwrap_or(0);
        let success = r.success && packets > 0;
        let mut message = r.message.clone();
        if r.success && packets == 0 {
            message = format!("{message} (sin tramas en el pcap: RX sin evidencia)");
        }
        UsbRawRxResult {
            success,
            output_file: out,
            packets,
            message,
        }
    }).await.unwrap_or_else(|e| UsbRawRxResult { success: false, output_file: String::new(), packets: 0, message: format!("join error: {e}") })
}
