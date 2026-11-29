// Sonda comparativa de formato de descriptor TX (laboratorio).
//   rt3070_beacon_probe <SSID> <canal> <count> <old|new>
// old = formato histórico de tx.rs (PKT_LEN incluye TXINFO, sin end-pad)
// new = formato de deauth.rs (PKT_LEN = TXWI+802.11+pad, +4 bytes end-pad)
// Drena TX_STA_FIFO tras cada frame para comparar solo el formato, sin
// que la backpressure del FIFO altere el resultado.
mod common;
use common::*;

fn txinfo_old(total: u16) -> [u8; 4] {
    (((total as u32) & 0xFFFF) | (1 << 24) | (2 << 25)).to_le_bytes()
}
fn beacon(ssid: &str, chan: u8, mac: [u8; 6]) -> Vec<u8> {
    let mut f = Vec::new();
    f.extend_from_slice(&[0x80, 0x00, 0x00, 0x00]);
    f.extend_from_slice(&[0xFF; 6]);
    f.extend_from_slice(&mac);
    f.extend_from_slice(&mac);
    f.extend_from_slice(&[0x00, 0x00]);
    f.extend_from_slice(&[0u8; 8]);
    f.extend_from_slice(&100u16.to_le_bytes());
    f.extend_from_slice(&0x0021u16.to_le_bytes());
    f.push(0); f.push(ssid.len() as u8); f.extend_from_slice(ssid.as_bytes());
    f.extend_from_slice(&[1, 4, 0x82, 0x84, 0x0B, 0x16]);
    f.push(3); f.push(1); f.push(chan);
    f
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let ssid = a.get(1).cloned().unwrap_or_else(|| "TXPROBE".into());
    let chan: u8 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(1);
    let count: u32 = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(20);
    let mode = a.get(4).cloned().unwrap_or_else(|| "old".into());
    let mac = [0xDE, 0xAD, 0xBE, 0xEF, 0x13, 0x37u8];

    let h = open_rt3070().expect("abrir RT3070");
    let dw0 = u32::from_le_bytes(mac[0..4].try_into().unwrap());
    let dw1 = (mac[4] as u32) | ((mac[5] as u32) << 8);
    reg_write(&h, MAC_ADDR_DW0, dw0).unwrap();
    reg_write(&h, MAC_ADDR_DW1, dw1).unwrap();
    reg_write(&h, MAC_BSSID_DW0, dw0).unwrap();
    reg_write(&h, MAC_BSSID_DW1, dw1).unwrap();
    let _ = config_channel_rt3070(&h, chan);
    let _ = enable_tx_pa(&h);
    let _ = reg_write(&h, USB_DMA_CFG, USB_DMA_CFG_VALUE);
    std::thread::sleep(std::time::Duration::from_millis(10));

    let body = beacon(&ssid, chan, mac);
    let mut payload = Vec::new();
    payload.extend_from_slice(&txwi_bytes(body.len() as u16, false, 1));
    payload.extend_from_slice(&body);
    while payload.len() % 4 != 0 { payload.push(0); }
    let mut frame = Vec::new();
    if mode == "old" {
        let total = (4 + 20 + body.len()) as u16;
        frame.extend_from_slice(&txinfo_old(total));
        frame.extend_from_slice(&payload);
    } else {
        let total = payload.len() as u16;
        let w0: u32 = (total as u32) | (1 << 24) | (2 << 25);
        frame.extend_from_slice(&w0.to_le_bytes());
        frame.extend_from_slice(&payload);
        frame.extend_from_slice(&[0u8; 4]);
    }
    println!("mode={mode} ssid={ssid} ch={chan} count={count} frame={}B pk_len={}", frame.len(), payload.len());

    let mut ok = 0; let mut done = 0; let mut last = String::new();
    for i in 0..count {
        match h.write_bulk(0x01, &frame, std::time::Duration::from_millis(1000)) {
            Ok(n) => { ok += 1; if i < 3 { println!("  [{i}] escrito {n}"); } }
            Err(e) => { last = format!("{e:?}"); if i < 5 { println!("  [{i}] ERR {e:?}"); } }
        }
        for l in drain_tx_status(&h, 8) { if l.contains("TXDONE") { done += 1; } if i < 3 { println!("  [status] {l}"); } }
        std::thread::sleep(std::time::Duration::from_millis(60));
    }
    for l in drain_tx_status(&h, 16) { if l.contains("TXDONE") { done += 1; } }
    println!("RESULT ok={ok}/{count} TXDONE={done} last={last}");
}
