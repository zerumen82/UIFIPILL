// TX mínimo controlado (laboratorio): NO ejecuta init_radio. Abre el chip en el
// estado en que esté, enciende MAC TX+RX, fija canal/PA y transmite beacons con
// SSID único, imprimiendo contadores del MAC antes/después para saber si el
// hardware ha transmitido de verdad (TX_MPDU_CNT) o solo ha aceptado el URB.
//   rt3070_minitx <SSID> <canal> <count> [old|new]
mod common;
use common::*;
use std::time::Duration;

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
    f.push(0);
    f.push(ssid.len() as u8);
    f.extend_from_slice(ssid.as_bytes());
    f.extend_from_slice(&[1, 4, 0x82, 0x84, 0x0B, 0x16]);
    f.push(3);
    f.push(1);
    f.push(chan);
    f
}

fn cnt(h: &rusb::DeviceHandle<rusb::Context>) -> (u32, u32, u32) {
    (
        reg_read(h, 0x170c).unwrap_or(0),
        reg_read(h, 0x1710).unwrap_or(0),
        reg_read(h, 0x1714).unwrap_or(0),
    )
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let ssid = a.get(1).cloned().unwrap_or_else(|| "MINITX".into());
    let chan: u8 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(1);
    let count: u32 = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(50);
    let mode = a.get(4).cloned().unwrap_or_else(|| "new".into());
    let mac = [0xDE, 0xAD, 0xBE, 0xEF, 0x13, 0x37u8];

    let h = open_rt3070().expect("abrir RT3070");
    let dw0 = u32::from_le_bytes(mac[0..4].try_into().unwrap());
    let dw1 = (mac[4] as u32) | ((mac[5] as u32) << 8);
    reg_write(&h, MAC_ADDR_DW0, dw0).unwrap();
    reg_write(&h, MAC_ADDR_DW1, dw1).unwrap();
    reg_write(&h, MAC_BSSID_DW0, dw0).unwrap();
    reg_write(&h, MAC_BSSID_DW1, dw1).unwrap();

    let nochan = std::env::var("NOCHAN").map(|v| v == "1").unwrap_or(false);
    if nochan {
        let n = rfcsr_read(&h, 2).unwrap_or(0) as u8;
        let r = rfcsr_read(&h, 3).unwrap_or(0) as u8 & 0x0f;
        let k = rfcsr_read(&h, 6).unwrap_or(0) as u8 & 0x03;
        println!("NOCHAN: rfcsr2={n} r={r} k={k} -> canal {:?}", channel_from_rf(n, r, k));
    } else {
        println!("canal: {:?}", config_channel_rt3070(&h, chan));
    }
    println!("PA   : {:?}", enable_tx_pa(&h));
    println!("dma  : {:?}", reg_write(&h, USB_DMA_CFG, USB_DMA_CFG_VALUE));
    // rt2800_enable_radio (Linux 6.6): WPDMA_GLO_CFG ENABLE_TX_DMA |
    // ENABLE_RX_DMA | TX_WRITEBACK_DONE. Nuestro init hace el disable_wpdma
    // (PCI) y nunca lo re-enciende: sin esto el DMA no cursa los frames.
    let wp = reg_read(&h, WPDMA_GLO_CFG).unwrap_or(0);
    let wp_new = wp | 0x0000_0001 | 0x0000_0004 | 0x0000_0040;
    let _ = reg_write(&h, WPDMA_GLO_CFG, wp_new);
    println!("wpdma: 0x{wp:08x} -> 0x{:08x}", reg_read(&h, WPDMA_GLO_CFG).unwrap_or(0));
    // Enciende MAC: TX primero, luego RX (orden de rt2800_enable_radio).
    let _ = reg_write(&h, MAC_SYS_CTRL, 0x04);
    std::thread::sleep(Duration::from_millis(2));
    let _ = reg_write(&h, MAC_SYS_CTRL, 0x0C);
    std::thread::sleep(Duration::from_millis(2));
    println!(
        "mac_sys_ctrl=0x{:08x} dma=0x{:08x}",
        reg_read(&h, MAC_SYS_CTRL).unwrap_or(0),
        reg_read(&h, USB_DMA_CFG).unwrap_or(0)
    );

    let (c0, c1, c2) = cnt(&h);
    println!("cnt ANTES  urb={c0:#x} mpdu={c1:#x} ampdu={c2:#x}");

    let body = beacon(&ssid, chan, mac);
    // Linux: txdesc->length = skb->len (incluye la cabecera de descriptores).
    // LENPLUS permite probar offsets (0, 4, 24) sin recompilar.
    let plus: u16 = std::env::var("LENPLUS").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    let mut payload = Vec::new();
    payload.extend_from_slice(&txwi_bytes(body.len() as u16 + plus, false, 1));
    payload.extend_from_slice(&body);
    while payload.len() % 4 != 0 {
        payload.push(0);
    }
    let mut frame = Vec::new();
    if mode == "old" {
        let total = (4 + payload.len()) as u32;
        frame.extend_from_slice(&(total | (1 << 24) | (2 << 25)).to_le_bytes());
        frame.extend_from_slice(&payload);
    } else {
        let total = payload.len() as u32;
        frame.extend_from_slice(&(total | (1 << 24) | (2 << 25)).to_le_bytes());
        frame.extend_from_slice(&payload);
        frame.extend_from_slice(&[0u8; 4]);
    }

    let mut ok = 0u32;
    let mut txdone = 0u32;
    for i in 0..count {
        match h.write_bulk(0x01, &frame, Duration::from_millis(300)) {
            Ok(_) => ok += 1,
            Err(e) => {
                println!("  [{i}] ERR {e:?}");
                // Un STALL del endpoint se limpia y se sigue: si el MAC está
                // transmitiendo, esto desbloquea la cola.
                let _ = h.clear_halt(0x01);
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        for l in drain_tx_status(&h, 4) {
            if l.contains("TXDONE") {
                txdone += 1;
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(200));
    let (d0, d1, d2) = cnt(&h);
    println!("cnt DESPUES urb={d0:#x} mpdu={d1:#x} ampdu={d2:#x}");
    println!(
        "RESULT ok={ok}/{count} TXDONE={txdone} dMPDU={} dURB={}",
        d1.wrapping_sub(c1),
        d0.wrapping_sub(c0)
    );
}
