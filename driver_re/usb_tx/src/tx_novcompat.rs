mod common;
use common::*;
use std::time::Duration;
fn build_beacon(ssid: &str, chan: u8, mac: [u8; 6]) -> Vec<u8> {
    let mut f = Vec::new();
    f.extend_from_slice(&[0x80, 0x00, 0x00, 0x00]);
    f.extend_from_slice(&[0xFF; 6]); f.extend_from_slice(&mac); f.extend_from_slice(&mac);
    f.extend_from_slice(&[0x00, 0x00]);
    f.extend_from_slice(&[0u8; 8]);
    f.extend_from_slice(&100u16.to_le_bytes());
    f.extend_from_slice(&0x0021u16.to_le_bytes());
    f.push(0); f.push(ssid.len() as u8); f.extend_from_slice(ssid.as_bytes());
    f.extend_from_slice(&[1, 4, 0x82, 0x84, 0x0B, 0x16]);
    f.push(3); f.push(1); f.push(chan);
    f
}
fn txwi20(wifi_len: u16) -> [u8; 20] {
    // c416524: w0 MCS=0 CCK, w1 ACK|WCID=0|MPDU|PID(qid=1,entry=1)
    let w0: u32 = (0u32 << 16) | (RATE_MODE_CCK << 30);
    let qid = 1u32; let entry = 1u32; // packet_id=1 => ((1-1)%3)+1 = 1
    let pid = ((qid & 0x3) << 28) | ((entry & 0x3) << 30);
    let w1: u32 = 1u32 /*ACK*/ | (0u32 << 8) | ((wifi_len as u32 & 0x0fff) << 16) | pid;
    let mut txwi = [0u8; 20];
    txwi[0..4].copy_from_slice(&w0.to_le_bytes());
    txwi[4..8].copy_from_slice(&w1.to_le_bytes());
    txwi
}
fn txinfo_nov(total: u16) -> [u8; 4] {
    // same formula as current txinfo: PKT_LEN + WIV + QSEL
    let w0: u32 = (total as u32) | (1 << 24) | (2 << 25);
    w0.to_le_bytes()
}
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let chan: u8 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(1);
    let count: u32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(30);
    let ssid = args.get(3).cloned().unwrap_or_else(|| "UIFIPILL-TX-NOV20".into());
    let dma_mode = std::env::var("NOV_DMA").unwrap_or_else(|_| "value".into()); // value|sano|none|keep
    let mac = [0xDE, 0xAD, 0xBE, 0xEF, 0x13, 0x37];
    let h = open_rt3070().expect("abrir RT3070 (WinUSB)");
    if let Err(e) = config_channel_rt3070(&h, chan) { println!("⚠️ canal: {e:?}"); }
    let _ = enable_tx_pa(&h);
    let beacon = build_beacon(&ssid, chan, mac);
    let txwi = txwi20(beacon.len() as u16);
    let total = (4 + 20 + beacon.len()) as u16;
    let mut frame = Vec::new();
    frame.extend_from_slice(&txinfo_nov(total));
    frame.extend_from_slice(&txwi);
    frame.extend_from_slice(&beacon);
    while frame.len() % 4 != 0 { frame.push(0); }
    println!("== tx_novcompat20B ch={chan} n={count} ssid={ssid} dma={dma_mode} ==");
    println!("TXWI20 w0=0x{:08x} w1=0x{:08x} total={total} frame={}B", u32::from_le_bytes(txwi[0..4].try_into().unwrap()), u32::from_le_bytes(txwi[4..8].try_into().unwrap()), frame.len());
    match dma_mode.as_str() {
        "keep" => println!("DMA keep: 0x{:08x}", reg_read(&h, USB_DMA_CFG).unwrap_or(0)),
        "sano" => { let _ = reg_write(&h, USB_DMA_CFG, USB_DMA_CFG_SANO); println!("DMA sano -> 0x{:08x}", reg_read(&h, USB_DMA_CFG).unwrap_or(0)); }
        "none" => println!("DMA none"),
        _ => { let _ = reg_write(&h, USB_DMA_CFG, USB_DMA_CFG_VALUE); println!("DMA value -> 0x{:08x}", reg_read(&h, USB_DMA_CFG).unwrap_or(0)); }
    }
    std::thread::sleep(Duration::from_millis(10));
    let mut ok=0u32; let mut errs=0u32; let mut last=String::new();
    for i in 0..count {
        match h.write_bulk(0x01, &frame, Duration::from_millis(1000)) {
            Ok(n) => { ok+=1; errs=0; if i<3 || i%10==0 { println!("  [{i}] escrito {n} bytes ✅"); } }
            Err(e) => { errs+=1; last=format!("{e:?}"); if i<5 { println!("  [{i}] ERR {e:?}"); } std::thread::sleep(Duration::from_millis(50)); if errs>=6 { println!("  [{i}] 6 errores seguidos -> corto"); break; } }
        }
        if i % 5 == 4 { for line in drain_tx_status(&h, 8) { println!("  [status] {line}"); } }
        std::thread::sleep(Duration::from_millis(20));
    }
    for line in drain_tx_status(&h, 16) { println!("  [status] {line}"); }
    println!("{ok}/{count} escritos (ultimo error: {last:?})");
}

