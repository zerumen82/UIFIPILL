// Loopback TX/RX en UN solo handle de la RT3070 (laboratorio).
// Emite beacons con SSID único y, entre Envios, lee el bulk IN del MISMO chip
// buscando ese SSID. Sirve para distinguir "no transmite" de "el monitor
// externo no ve lo que transmite", sin depender de otra tarjeta.
mod common;
use common::*;
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let ssid = args.get(1).cloned().unwrap_or_else(|| "SELFTXLOOP".into());
    let chan: u8 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1);
    let count: u32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(100);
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
    let _ = rx_filter_monitor(&h);
    let _ = h.clear_halt(0x81);

    let mut body = Vec::new();
    body.extend_from_slice(&[0x80, 0x00, 0x00, 0x00]);
    body.extend_from_slice(&[0xFF; 6]);
    body.extend_from_slice(&mac);
    body.extend_from_slice(&mac);
    body.extend_from_slice(&[0x00, 0x00]);
    body.extend_from_slice(&[0u8; 8]);
    body.extend_from_slice(&100u16.to_le_bytes());
    body.extend_from_slice(&0x0021u16.to_le_bytes());
    body.push(0); body.push(ssid.len() as u8); body.extend_from_slice(ssid.as_bytes());
    body.extend_from_slice(&[1, 4, 0x82, 0x84, 0x0B, 0x16]);
    body.push(3); body.push(1); body.push(chan);

    let mut payload = Vec::new();
    payload.extend_from_slice(&txwi_bytes(body.len() as u16, false, 1));
    payload.extend_from_slice(&body);
    while payload.len() % 4 != 0 { payload.push(0); }
    let total = payload.len() as u16;
    let w0: u32 = (total as u32) | (1 << 24) | (2 << 25);
    let mut frame = Vec::new();
    frame.extend_from_slice(&w0.to_le_bytes());
    frame.extend_from_slice(&payload);
    frame.extend_from_slice(&[0u8; 4]);
    let _ = reg_write(&h, USB_DMA_CFG, USB_DMA_CFG_VALUE);

    println!("LOOPBACK ssid={ssid} ch={chan} count={count} frame={}B", frame.len());
    let mut written = 0u32; let mut txdone = 0u32; let mut rx_urbs = 0u32;
    let mut rx_frames = 0u32; let mut own = 0u32; let mut first_own: Option<String> = None;
    let mut buf = vec![0u8; 8192];
    let deadline = Instant::now() + Duration::from_secs(30);

    for i in 0..count {
        if Instant::now() > deadline { break; }
        if h.write_bulk(0x01, &frame, Duration::from_millis(200)).is_ok() { written += 1; }
        for l in drain_tx_status(&h, 4) { if l.contains("TXDONE") { txdone += 1; } }
        match h.read_bulk(0x81, &mut buf, Duration::from_millis(40)) {
            Ok(n) if n > 4 => {
                rx_urbs += 1;
                for f in walk_rx(&buf[..n]) {
                    rx_frames += 1;
                    let d = f.data;
                    if d.len() > 38 {
                        let mut p = 24usize;
                        while p + 2 <= d.len() {
                            let id = d[p] as usize; let ln = d[p + 1] as usize;
                            if id == 0 && ln > 0 && ln <= 32 && p + 2 + ln <= d.len() {
                                if &d[p + 2..p + 2 + ln] == ssid.as_bytes() {
                                    own += 1;
                                    if first_own.is_none() {
                                        first_own = Some(format!("SA={} rssi={}",
                                            d[10..16].iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":"), f.rssi));
                                    }
                                }
                                break;
                            }
                            if ln == 0 { break; }
                            p += 2 + ln;
                        }
                    }
                }
            }
            _ => {}
        }
        if i % 20 == 19 {
            println!("PROGRESS i={} written={written} txdone={txdone} rx_urbs={rx_urbs} rx_frames={rx_frames} own={own}", i + 1);
        }
    }
    println!("RESULT written={written}/{count} TXDONE={txdone} RX_URBS={rx_urbs} RX_FRAMES={rx_frames} OWN_SSID={own} first={:?}", first_own);
}
