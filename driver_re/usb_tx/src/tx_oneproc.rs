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
    let w0: u32 = (0u32 << 16) | (RATE_MODE_CCK << 30);
    let qid = 1u32; let entry = 1u32;
    let pid = ((qid & 0x3) << 28) | ((entry & 0x3) << 30);
    let w1: u32 = 1u32 | (0u32 << 8) | ((wifi_len as u32 & 0x0fff) << 16) | pid;
    let mut txwi = [0u8; 20];
    txwi[0..4].copy_from_slice(&w0.to_le_bytes());
    txwi[4..8].copy_from_slice(&w1.to_le_bytes());
    txwi
}
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let chan: u8 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(1);
    let count: u32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(30);
    let ssid = args.get(3).cloned().unwrap_or_else(|| "UIFIPILL-VTX-1P".into());
    let mac = [0xDE, 0xAD, 0xBE, 0xEF, 0x13, 0x37];
    let do_resetdma = std::env::var("ONEPROC_REDMA").map(|v| v!="0").unwrap_or(true);
    let do_mcu = std::env::var("ONEPROC_MCU").map(|v| v!="0").unwrap_or(true);
    let dma_val = std::env::var("ONEPROC_DMA").unwrap_or_else(|_| "sano".into());
    println!("== tx_oneproc ch={chan} n={count} ssid={ssid} redma={do_resetdma} mcu={do_mcu} dma={dma_val} ==");
    let h = open_rt3070().expect("abrir RT3070 (WinUSB)");
    match init_radio(&h, chan, "") {
        Ok(log) => for l in log { println!("  init: {l}") },
        Err(e) => { println!("  init ERROR: {e}"); return; }
    }
    if let Err(e) = config_channel_rt3070(&h, chan) { println!("  canal err: {e:?}"); }
    let _ = enable_tx_pa(&h);

    // Linux USB_DMA_CFG: RX_BULK_AGG_TIMEOUT=128, limit=((8*2048)/1024)-3=13, RX_BULK_EN, TX_BULK_EN
    let linux_dma: u32 = (128u32) | (13u32 << 8) | (1u32 << 22) | (1u32 << 23);
    let dv = if dma_val=="linux" { linux_dma } else if dma_val=="value" { USB_DMA_CFG_VALUE } else { USB_DMA_CFG_SANO };
    if do_resetdma {
        let cur = reg_read(&h, USB_DMA_CFG).unwrap_or(0);
        let _ = reg_write(&h, USB_DMA_CFG, (cur | 0x0008_0000 | 0x0001_0000) & !0x8000_0000);
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = reg_write(&h, USB_DMA_CFG, dv);
    std::thread::sleep(Duration::from_millis(10));
    let wp = reg_read(&h, WPDMA_GLO_CFG).unwrap_or(0);
    let wp_on = wp | 0x0000_0001 | 0x0000_0004 | 0x0000_0040;
    let _ = reg_write(&h, WPDMA_GLO_CFG, wp_on);
    std::thread::sleep(Duration::from_millis(1));
    println!("  DMA cfg={dma_val} wrote=0x{dv:08x} readback=0x{:08x} WPDMA before=0x{wp:08x} on=0x{wp_on:08x} read=0x{:08x}", reg_read(&h, USB_DMA_CFG).unwrap_or(0), reg_read(&h, WPDMA_GLO_CFG).unwrap_or(0));
    let _ = reg_write(&h, MAC_SYS_CTRL, 0x0000_000c);
    let _ = rfcsr_write(&h, 1, RFCSR1_VIVO);

    let beacon = build_beacon(&ssid, chan, mac);
    let txwi = txwi20(beacon.len() as u16);
    let total = (4 + 20 + beacon.len()) as u16;
    let mut frame = Vec::new();
    let txinfo_w0: u32 = (total as u32) | (1 << 24) | (2 << 25);
    frame.extend_from_slice(&txinfo_w0.to_le_bytes());
    frame.extend_from_slice(&txwi);
    frame.extend_from_slice(&beacon);
    while frame.len() % 4 != 0 { frame.push(0); }
    println!("  frame={}B total={total} TXWI w0=0x{:08x} w1=0x{:08x}", frame.len(), u32::from_le_bytes(txwi[0..4].try_into().unwrap()), u32::from_le_bytes(txwi[4..8].try_into().unwrap()));
    let mut ok=0u32; let mut errs=0u32; let mut last=String::new();
    for i in 0..count {
        if do_mcu { mcu_cmds_november(&h); }
        match h.write_bulk(0x01, &frame, Duration::from_millis(1000)) {
            Ok(n) => { ok+=1; errs=0; if i<3 || i%10==0 { println!("  [{i}] escrito {n} bytes ✅"); } }
            Err(e) => { errs+=1; last=format!("{e:?}"); if i<5 { println!("  [{i}] ERR {e:?}"); } std::thread::sleep(Duration::from_millis(50)); if errs>=6 { println!("  [{i}] 6 errores seguidos -> corto"); break; } }
        }
        for line in drain_tx_status(&h, 8) { if !line.is_empty() { println!("  [status] {line}"); } }
        std::thread::sleep(Duration::from_millis(20));
    }
    for line in drain_tx_status(&h, 16) { println!("  [status] {line}"); }
    println!("RESULT {ok}/{count} (ultimo: {last:?}) USB_DMA_CFG=0x{:08x} TX_STA_CNT0=0x{:08x}", reg_read(&h, USB_DMA_CFG).unwrap_or(0), reg_read(&h, 0x170c).unwrap_or(0));
}
