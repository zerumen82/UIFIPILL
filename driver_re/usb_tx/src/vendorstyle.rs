// Paso 8 (cont.139): replica EXACTA de la secuencia del vendor netr28ux
// observada en rt3070_vendor_scan.pcap (dev 26, cont.138) desde un solo
// proceso: wakeup vendor + clear CID/STATUS + MAC_SYS_CTRL/TX_RTS_CFG +
// RF/BBP por SINGLE_WRITE 16-bit + TX_PWR + TX bulk OUT vendor-format.
//
// NO ejecuta init_radio salvo VS_MODE=full. NO toca USB_DMA_CFG salvo
// VS_DMA != keep. Objetivo del A/B: ver si el chip drena bulk OUT sin el
// atasco de 2 URBs cuando el estado/registros vienen del vendor y la
// escritura es SINGLE_WRITE 16-bit como el driver Windows (no MULTI_WRITE).
//
// Uso: rt3070_vendorstyle <canal> <frames> [ssid]
// Env:
//   VS_MODE=min|full     min (def) = solo secuencia vendor; full = init_radio antes
//   VS_DMA=keep|vendor|value|sano|0xHEX   (def keep = no escribir 0x02a0)
//   VS_WAKE=vendor|linux|none (def vendor)
//   VS_BBP=auto|mcu|direct   (def auto: prueba MCU del vendor, si falla directo)
//   VS_RF=vendor|std         (def vendor = bloque RF/BBP del pcap; std = config_channel_rt3070)
//   VS_PKID=0|1              (def 0 = vendor exacto WCID=ff PACKETID=0; 1 = feedback)
//   VS_WCID=ff               (def 0xff como vendor)
//   VS_DELAY_MS=20
//   RT3070_SKIP_SETCONFIG=1  respeta open_rt3070()
mod common;

use common::*;
use std::time::{Duration, Instant};

const RF_VALS: [(u8, u8, u8, u8); 14] = [
    (1, 241, 2, 2), (2, 241, 2, 7), (3, 242, 2, 2), (4, 242, 2, 7),
    (5, 243, 2, 2), (6, 243, 2, 7), (7, 244, 2, 2), (8, 244, 2, 7),
    (9, 245, 2, 2), (10, 245, 2, 7), (11, 246, 2, 2), (12, 246, 2, 7),
    (13, 247, 2, 2), (14, 248, 2, 4),
];

fn w16(h: &rusb::DeviceHandle<rusb::Context>, a: u16, v: u16) -> Result<(), String> {
    reg_write16(h, a, v).map_err(|e| format!("w16 {a:#06x}={v:#06x}: {e:?}"))
}
fn r32(h: &rusb::DeviceHandle<rusb::Context>, a: u16) -> u32 {
    reg_read(h, a).unwrap_or(0xdead_beef)
}

/// RF write por el protocolo vendor: 0x0500 = (reg<<8)|val, 0x0502 = WRITE|BUSY
/// (0x0003), luego polling de BUSY (bit16 de 0x0500) — medido en el pcap.
fn rf_w(h: &rusb::DeviceHandle<rusb::Context>, reg: u8, val: u8) -> Result<(), String> {
    w16(h, 0x0500, ((reg as u16) << 8) | val as u16)?;
    w16(h, 0x0502, 0x0003)?;
    for _ in 0..100 {
        let w = r32_safe(h, 0x0500);
        if w & 0x0001_0000 == 0 {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    Err(format!("RF wr {reg} BUSY pegado"))
}
fn r32_safe(h: &rusb::DeviceHandle<rusb::Context>, a: u16) -> u32 {
    loop {
        match reg_read(h, a) {
            Ok(v) => return v,
            Err(_) => std::thread::sleep(Duration::from_millis(1)),
        }
    }
}

fn bbp_direct_w(h: &rusb::DeviceHandle<rusb::Context>, reg: u8, val: u8) -> Result<(), String> {
    bbp_write_direct(h, reg, val).map_err(|e| format!("bbp direct {reg}: {e:?}"))
}

/// BBP write por MCU exactamente como el vendor (H2M_BBP_AGENT + MCU_BBP_SIGNAL).
fn bbp_mcu_w(h: &rusb::DeviceHandle<rusb::Context>, reg: u8, val: u8) -> Result<(), String> {
    // agente libre
    for _ in 0..100 {
        let w = r32_safe(h, 0x7028);
        if w & 0x0002_0000 == 0 { break; }
        std::thread::sleep(Duration::from_millis(1));
    }
    w16(h, 0x7028, (val as u16) | ((reg as u16) << 8))?;
    w16(h, 0x702a, 0x000a)?;
    let _ = r32_safe(h, 0x7010);
    w16(h, 0x7010, 0x0000)?;
    w16(h, 0x7012, 0x01ff)?;
    w16(h, 0x0404, 0x0080)?;
    w16(h, 0x0406, 0x0000)?;
    let t0 = Instant::now();
    loop {
        let w = r32_safe(h, 0x7028);
        if w & 0x0002_0000 == 0 && ((w >> 8) & 0xff) as u8 == reg {
            return Ok(());
        }
        if t0.elapsed() > Duration::from_millis(250) {
            return Err(format!("BBP MCU wr {reg} timeout (0x7028=0x{w:08x})"));
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn vendor_rf_channel(h: &rusb::DeviceHandle<rusb::Context>, ch: u8, first: bool,
                     bbp_mcu: &mut bool) -> Result<(), String> {
    let idx = (ch.clamp(1, 14) - 1) as usize;
    let (_, n, _r, k) = RF_VALS[idx];
    let mut bbp_w = |reg: u8, val: u8| -> Result<(), String> {
        if *bbp_mcu {
            match bbp_mcu_w(h, reg, val) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    println!("  ⚠️ {e} → fallback BBP directo para el resto");
                    *bbp_mcu = false;
                }
            }
        }
        bbp_direct_w(h, reg, val)
    };
    // Bloque del pcap 4.702-4.712 (orden exacto)
    if first {
        bbp_w(66, 0x1c)?;
        bbp_w(4, 0x00)?;
        rf_w(h, 1, 0xf1)?;
        rf_w(h, 7, 0x70)?;
        rf_w(h, 9, 0x0f)?;
        rf_w(h, 21, 0xdb)?;
    }
    rf_w(h, 2, n)?;
    rf_w(h, 3, 0x30 | (k & 0x0f))?;
    rf_w(h, 6, 0x02)?;
    rf_w(h, 12, 0x66)?;
    rf_w(h, 13, 0x05)?;
    rf_w(h, 1, 0xf1)?;
    rf_w(h, 23, 0x09)?;
    rf_w(h, 24, 0x0b)?;
    rf_w(h, 31, 0x0b)?;
    rf_w(h, 7, 0x71)?;
    bbp_w(62, 0x37)?;
    bbp_w(63, 0x37)?;
    bbp_w(64, 0x37)?;
    bbp_w(82, 0x62)?;
    bbp_w(75, 0x46)?;
    // TX_BAND_CFG=4, TX_PIN_CFG=0x00050302 (singles vendor)
    w16(h, 0x132c, 0x0004)?;
    w16(h, 0x132e, 0x0000)?;
    w16(h, 0x1328, 0x0302)?;
    w16(h, 0x132a, 0x0005)?;
    bbp_w(66, 0x1c)?;
    for (a, v) in [
        (0x1314u16, 0x8888u16), (0x1316, 0xcccc),
        (0x1318, 0x88aa), (0x131a, 0xbbbb),
        (0x131c, 0x7799), (0x131e, 0xbbbb),
        (0x1320, 0x77aa), (0x1322, 0xaaaa),
        (0x1324, 0x6688), (0x1326, 0xcccc),
    ] {
        w16(h, a, v)?;
    }
    Ok(())
}

fn build_beacon(ssid: &str, chan: u8, mac: [u8; 6]) -> Vec<u8> {
    let mut f = Vec::new();
    f.extend_from_slice(&[0x80, 0x00]);
    f.extend_from_slice(&[0x00, 0x00]);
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

fn diag(tag: &str, h: &rusb::DeviceHandle<rusb::Context>) {
    println!("  diag[{tag}]: MAC_SYS_CTRL=0x{:08x} USB_DMA_CFG=0x{:08x} TX_RTS_CFG=0x{:08x} TX_PIN_CFG=0x{:08x}",
        r32(h, 0x1004), r32(h, 0x02a0), r32(h, 0x1344), r32(h, 0x1328));
    println!("  diag[{tag}]: TXRXQ_PCNT=0x{:08x} TX_STA_CNT0=0x{:08x} CNT1=0x{:08x} CNT2=0x{:08x} TX_STA_FIFO=0x{:08x}",
        r32(h, 0x0438), r32(h, 0x170c), r32(h, 0x1710), r32(h, 0x1714), r32(h, 0x1718));
    println!("  diag[{tag}]: TX_PWR_CFG_0=0x{:08x} _1=0x{:08x} _2=0x{:08x} _3=0x{:08x} _4=0x{:08x} MAC_ADDR=0x{:08x}:0x{:08x}",
        r32(h, 0x1314), r32(h, 0x1318), r32(h, 0x131c), r32(h, 0x1320), r32(h, 0x1324),
        r32(h, 0x1008), r32(h, 0x100c));
    println!("  diag[{tag}]: H2M_MAILBOX=0x{:08x} H2M_BBP_AGENT=0x{:08x} HOST_CMD=0x{:08x} BBP_CSR_CFG=0x{:08x} PBF_SYS_CTRL=0x{:08x}",
        r32(h, 0x7010), r32(h, 0x7028), r32(h, 0x0404), r32(h, 0x101c), r32(h, 0x0400));
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let chan: u8 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(1);
    let count: u32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(30);
    let ssid = args.get(3).cloned().unwrap_or_else(|| "UIFIPILL-VS-TEST".into());
    let mode = std::env::var("VS_MODE").unwrap_or_else(|_| "min".into());
    let dma_mode = std::env::var("VS_DMA").unwrap_or_else(|_| "keep".into());
    let wake_mode = std::env::var("VS_WAKE").unwrap_or_else(|_| "vendor".into());
    let bbp_mode = std::env::var("VS_BBP").unwrap_or_else(|_| "auto".into());
    let rf_mode = std::env::var("VS_RF").unwrap_or_else(|_| "vendor".into());
    let pkid: u32 = std::env::var("VS_PKID").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let delay_ms: u64 = std::env::var("VS_DELAY_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(20);
    if std::env::var("VS_WCID").is_ok() {
        // txwi_bytes lee RT3070_WCID; si VS_WCID está definido lo copiamos
        if let Ok(v) = std::env::var("VS_WCID") { std::env::set_var("RT3070_WCID", v); }
    }
    let mac = [0xDE, 0xAD, 0xBE, 0xEF, 0x13, 0x37];

    println!("== rt3070_vendorstyle ch={chan} n={count} ssid={ssid} mode={mode} dma={dma_mode} wake={wake_mode} bbp={bbp_mode} rf={rf_mode} pkid={pkid} delay={delay_ms} ==");
    let h = open_rt3070().expect("abrir RT3070 (WinUSB)");
    diag("inicial", &h);

    if mode == "full" {
        match init_radio(&h, chan, "") {
            Ok(log) => for l in log { println!("  init: {l}") },
            Err(e) => println!("  init ERROR: {e}"),
        }
        diag("post-init", &h);
    }

    // 1. Wakeup + limpieza CID/STATUS + MAC_SYS_CTRL + TX_RTS_CFG
    if wake_mode == "vendor" {
        println!("  wake vendor: R MAC_CSR0=0x{:08x}", r32(&h, 0x1000));
        if let Err(e) = (|| -> Result<(), String> {
            w16(&h, 0x7010, 0x0200)?; w16(&h, 0x7012, 0x0103)?;
            w16(&h, 0x0404, 0x0031)?; w16(&h, 0x0406, 0x0000)?;
            std::thread::sleep(Duration::from_millis(5));
            println!("  wake: CID=0x{:08x} STATUS=0x{:08x}", r32(&h, 0x7014), r32(&h, 0x701c));
            w16(&h, 0x701c, 0xffff)?; w16(&h, 0x701e, 0xffff)?;
            w16(&h, 0x7014, 0xffff)?; w16(&h, 0x7016, 0xffff)?;
            w16(&h, 0x1004, 0x000c)?; w16(&h, 0x1006, 0x0000)?;
            w16(&h, 0x1344, 0xff07)?; w16(&h, 0x1346, 0x01ff)?;
            Ok(())
        })() { println!("  wake vendor ERR: {e}"); }
        println!("  wake: MAC_SYS_CTRL=0x{:08x} TX_RTS_CFG=0x{:08x} TXRXQ_PCNT=0x{:08x}",
            r32(&h, 0x1004), r32(&h, 0x1344), r32(&h, 0x0438));
    } else if wake_mode == "linux" {
        let r = mcu_request_wait(&h, MCU_WAKEUP, 0xff, 0, 2, 300);
        println!("  wake linux MCU_WAKEUP: {r:?}");
        let _ = reg_write(&h, 0x1344, 0x01ff_ff07);
        let _ = reg_write(&h, 0x1004, 0x0000_000c);
    } else {
        println!("  wake none");
    }

    // 2. DMA
    match dma_mode.as_str() {
        "keep" => println!("  DMA keep: USB_DMA_CFG=0x{:08x}", r32(&h, 0x02a0)),
        "vendor" => { let _ = reg_write(&h, 0x02a0, 0x0020_1418); println!("  DMA vendor: leido=0x{:08x}", r32(&h, 0x02a0)); }
        "value" => { let _ = reg_write(&h, 0x02a0, USB_DMA_CFG_VALUE); println!("  DMA value: leido=0x{:08x}", r32(&h, 0x02a0)); }
        "sano" => { let _ = reg_write(&h, 0x02a0, USB_DMA_CFG_SANO); println!("  DMA sano: leido=0x{:08x}", r32(&h, 0x02a0)); }
        other => {
            if let Ok(v) = u32::from_str_radix(other.trim_start_matches("0x"), 16) {
                let _ = reg_write(&h, 0x02a0, v);
                println!("  DMA raw 0x{v:08x}: leido=0x{:08x}", r32(&h, 0x02a0));
            }
        }
    }

    // 3. MAC del transmisor (singles 16-bit)
    let dw0: u16 = u16::from_le_bytes([mac[0], mac[1]]);
    let dw1: u16 = u16::from_le_bytes([mac[2], mac[3]]);
    let dw2: u16 = u16::from_le_bytes([mac[4], mac[5]]);
    if let Err(e) = (|| -> Result<(), String> {
        w16(&h, 0x1008, dw0)?; w16(&h, 0x100a, dw1)?;
        w16(&h, 0x100c, dw2)?; w16(&h, 0x100e, 0x0000)?;
        w16(&h, 0x1010, dw0)?; w16(&h, 0x1012, dw1)?;
        w16(&h, 0x1014, dw2)?; w16(&h, 0x1016, 0x0000)?;
        Ok(())
    })() { println!("  MAC addr ERR: {e}"); }

    // 4. Canal: secuencia RF/BBP vendor o config_channel estándar
    if rf_mode == "vendor" {
        let mut bbp_mcu = bbp_mode != "direct";
        let first = mode != "full";
        match vendor_rf_channel(&h, chan, first, &mut bbp_mcu) {
            Ok(()) => println!("  canal {chan}: secuencia vendor OK (bbp_via_mcu={bbp_mcu})"),
            Err(e) => println!("  canal {chan}: ERROR {e}"),
        }
    } else {
        match config_channel_rt3070(&h, chan) {
            Ok(()) => println!("  canal {chan}: config_channel_rt3070 OK"),
            Err(e) => println!("  canal {chan}: ERROR {e:?}"),
        }
        let _ = enable_tx_pa(&h);
    }
    diag("post-canal", &h);

    // 5. Frame vendor: | TXINFO(4) | TXWI(16) | beacon | pad4 | endpad4 |
    let beacon = build_beacon(&ssid, chan, mac);
    let txwi = txwi_bytes(beacon.len() as u16, false, pkid);
    let mut payload = Vec::new();
    payload.extend_from_slice(&txwi);
    payload.extend_from_slice(&beacon);
    while payload.len() % 4 != 0 { payload.push(0); }
    let total = payload.len() as u16;
    let info_w0: u32 = (total as u32) | (1 << 24) | (2 << 25);
    let mut frame = Vec::new();
    frame.extend_from_slice(&info_w0.to_le_bytes());
    frame.extend_from_slice(&payload);
    frame.extend_from_slice(&[0u8; 4]);
    println!("  TXWI w0=0x{:08x} w1=0x{:08x} beacon={}B PKT_LEN=0x{:x} URB={}B",
        u32::from_le_bytes(txwi[0..4].try_into().unwrap()),
        u32::from_le_bytes(txwi[4..8].try_into().unwrap()),
        beacon.len(), total, frame.len());

    let mut ok = 0u32;
    let mut consec = 0u32;
    let mut last_err = String::new();
    for i in 0..count {
        match h.write_bulk(0x01, &frame, Duration::from_millis(1000)) {
            Ok(n) => {
                ok += 1; consec = 0;
                if i < 4 || i % 5 == 0 { println!("  [{i}] bulk OUT ok {n} B"); }
            }
            Err(e) => {
                consec += 1; last_err = format!("{e:?}");
                if i < 6 { println!("  [{i}] ERR {e:?}"); }
                if consec >= 5 {
                    println!("  [{i}] 5 errores seguidos -> corto");
                    break;
                }
                std::thread::sleep(Duration::from_millis(40));
            }
        }
        if pkid != 0 {
            for l in drain_tx_status(&h, 4) { println!("  [status] {l}"); }
        }
        std::thread::sleep(Duration::from_millis(delay_ms));
    }
    println!("  RESULT: {ok}/{count} escritos (ultimo error: {last_err:?})");
    // Drenado TX_STA_FIFO final (aunque pkid==0, por si el chip dejó entradas)
    let mut status = 0;
    for _ in 0..16 {
        match tx_sta_fifo_pop(&h) {
            Some(v) => { status += 1; if status <= 8 { println!("  FIFO legacy=0x{v:08x}"); } }
            None => break,
        }
    }
    if status > 8 { println!("  FIFO legacy total={status}"); }
    diag("final", &h);
}
