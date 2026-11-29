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
        let r = crate::usb_raw::run_usb_tool(&exe, &[&format!("--out={out}"), &secs.to_string()]);
        let mut packets = 0;
        if let Ok(s) = std::fs::metadata(&out).map(|m| m.len()) {
            // Cada registro = 16 bytes de cabecera + len de trama. Approximado;
            // lo real se parsea luego con convert_ethernet_eapol.
            if s >= 24 { packets = (s - 24).div_ceil(16) as u64; }
        }
        let success = r.success;
        UsbRawRxResult {
            success,
            output_file: out,
            packets,
            message: r.message.clone(),
        }
    }).await.unwrap_or_else(|e| UsbRawRxResult { success: false, output_file: String::new(), packets: 0, message: format!("join error: {e}") })
}
