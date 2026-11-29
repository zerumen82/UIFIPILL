// vendortx.rs - Replica la secuencia EXACTA observada en la captura USBPcap del
// driver vendor netr28ux (dev 30, vendor_tx.pcap):
//
//   1. read  0x308c                     -> 0x00001100 (estado MCU listo)
//   2. write 0x308c = 0x111c, 0x308e=1  (comando MCU + doorbell)
//   3. bloque BBP/RF: write 0x3090=val, 0x3092=0x94xx ; read 0x3090 -> 0x14xxxxxx
//   4. write 0x308c = 0x3e04, 0x308e=1  (comando MCU + doorbell)
//   5. write 0x308c = 0x111c, 0x308e=1
//   6. bulk OUT EP 0x01 con  | TXINFO(4) | TXWI(20) | frame |  (SIN padding)
//      TXINFO del vendor: PKT_LEN en bits 16-31 = longitud del frame 802.11,
//      bits 0-15 = 0x0002 (flags).  URB = 4 + 20 + frame_len exactos.
//   7. read  0x3070                     (el vendor lo hace tras cada TX)
//
// Uso: rt3070_vendortx <SSID> <canal> <count> [vendor|linux] [nocmd]
mod common;
use common::*;
use std::time::Duration;

fn beacon(ssid: &str, chan: u8, mac: [u8; 6]) -> Vec<u8> {
    let mut f = Vec::new();
    f.extend_from_slice(&[0x80, 0x00, 0x00, 0x00]);
    f.extend_from_slice(&[0xFF; 6]);
    f.extend_from_slice(&mac);
    f.extend_from_slice(&mac);
    f.extend_from_slice(&[0x10, 0x00]); // seq
    f.extend_from_slice(&[0u8; 8]);     // timestamp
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

fn mcu_cmd(h: &rusb::DeviceHandle<rusb::Context>, word: u16) {
    let _ = reg_write16(h, MCU_CMD_REG, word);
    let _ = reg_write16(h, MCU_KICK_REG, MCU_KICK);
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let ssid = a.get(1).cloned().unwrap_or_else(|| "VTX".into());
    let chan: u8 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(1);
    let count: u32 = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(4);
    let fmt = a.get(4).cloned().unwrap_or_else(|| "vendor".into());
    let nocmd = a.iter().any(|s| s == "nocmd");
    let mac = [0xDE, 0xAD, 0xBE, 0xEF, 0x13, 0x37u8];

    let h = open_rt3070().expect("abrir RT3070");
    let dw0 = u32::from_le_bytes(mac[0..4].try_into().unwrap());
    let dw1 = (mac[4] as u32) | ((mac[5] as u32) << 8);
    let _ = reg_write(&h, MAC_ADDR_DW0, dw0);
    let _ = reg_write(&h, MAC_ADDR_DW1, dw1);
    let _ = reg_write(&h, MAC_BSSID_DW0, dw0);
    let _ = reg_write(&h, MAC_BSSID_DW1, dw1);

    println!(
        "estado inicial: 308c=0x{:08x} 3070=0x{:08x} mac=0x{:08x} dma=0x{:08x}",
        reg_read(&h, 0x308c).unwrap_or(0),
        reg_read(&h, 0x3070).unwrap_or(0),
        reg_read(&h, MAC_SYS_CTRL).unwrap_or(0),
        reg_read(&h, USB_DMA_CFG).unwrap_or(0)
    );
    {
        let n = rfcsr_read(&h, 2).unwrap_or(0) as u8;
        let r = rfcsr_read(&h, 3).unwrap_or(0) as u8 & 0x0f;
        let k = rfcsr_read(&h, 6).unwrap_or(0) as u8 & 0x03;
        println!(
            "RF actual: n={n} r={r} k={k} -> canal {:?}",
            channel_from_rf(n, r, k)
        );
    }

    if a.iter().any(|s| s == "tune") {
        println!("tune: {:?}", config_channel_rt3070(&h, chan));
        println!("PA   : {:?}", enable_tx_pa(&h));
        std::thread::sleep(Duration::from_millis(10));
        let n = rfcsr_read(&h, 2).unwrap_or(0) as u8;
        println!(
            "  tras tune RFCSR1=0x{:02x} canal={:?} TX_PIN=0x{:08x}",
            rfcsr_read(&h, 1).unwrap_or(0),
            channel_from_rf(n, rfcsr_read(&h, 3).unwrap_or(0) as u8 & 0x0f, rfcsr_read(&h, 6).unwrap_or(0) as u8 & 0x03),
            reg_read(&h, TX_PIN_CFG).unwrap_or(0)
        );
        // RT3070 vivo (vendor): RFCSR1 = 0xf1 -> RF_BLOCK_EN=1 (bit0),
        // PLL_PD=0 (bit1), bits 7:4 = 0xf. Nuestro tune preserva el bit0 leido
        // que tras rebind puede venir a 0 -> RF apagada.
        let _ = rfcsr_write(&h, 1, RFCSR1_VIVO);
        println!("  RFCSR1 forzado -> 0x{:02x}", rfcsr_read(&h, 1).unwrap_or(0));
    }

    if a.iter().any(|s| s == "resetdma") {
        // Tras reset MAC el DMA de TX puede quedar en TX_BUSY: pulso TX_CLEAR
        // (bit19) | PHY_CLEAR (bit16) con bit31 bajo y reaplico el valor sano.
        let cur = reg_read(&h, USB_DMA_CFG).unwrap_or(0);
        let _ = reg_write(&h, USB_DMA_CFG, (cur | 0x0008_0000 | 0x0001_0000) & !0x8000_0000);
        std::thread::sleep(Duration::from_millis(10));
        let _ = reg_write(&h, USB_DMA_CFG, USB_DMA_CFG_SANO);
        std::thread::sleep(Duration::from_millis(10));
        let _ = reg_write(&h, MAC_SYS_CTRL, 0x0c);
        println!(
            "resetdma: 0x{cur:08x} -> 0x{:08x} mac=0x{:08x}",
            reg_read(&h, USB_DMA_CFG).unwrap_or(0),
            reg_read(&h, MAC_SYS_CTRL).unwrap_or(0)
        );
    }

    if !a.iter().any(|s| s == "noradio") {
        // Enciende MAC TX y luego RX (mismo orden que rt2800_enable_radio).
        let _ = reg_write(&h, MAC_SYS_CTRL, 0x04);
        std::thread::sleep(Duration::from_millis(2));
        let _ = reg_write(&h, MAC_SYS_CTRL, 0x0c);
        std::thread::sleep(Duration::from_millis(5));
        println!(
            "radio ON: mac=0x{:08x} dma=0x{:08x}",
            reg_read(&h, MAC_SYS_CTRL).unwrap_or(0),
            reg_read(&h, USB_DMA_CFG).unwrap_or(0)
        );
    }

    let body = beacon(&ssid, chan, mac);
    let frame_len = body.len() as u32;
    let mut urb = Vec::new();
    if fmt == "vendor" {
        // TXINFO: bits 0-15 = 0x0002, bits 16-31 = frame_len. Sin padding.
        let w0: u32 = 0x0002 | (frame_len << 16);
        urb.extend_from_slice(&w0.to_le_bytes());
        urb.extend_from_slice(&txwi_bytes(frame_len as u16, false, 1));
        urb.extend_from_slice(&body);
    } else {
        let mut payload = Vec::new();
        payload.extend_from_slice(&txwi_bytes(frame_len as u16, false, 1));
        payload.extend_from_slice(&body);
        while payload.len() % 4 != 0 {
            payload.push(0);
        }
        let total = payload.len() as u32;
        urb.extend_from_slice(&(total | (1 << 24) | (2 << 25)).to_le_bytes());
        urb.extend_from_slice(&payload);
        urb.extend_from_slice(&[0u8; 4]);
    }
    println!(
        "fmt={fmt} frame={frame_len}B urb={}B txinfo=0x{:08x}",
        urb.len(),
        u32::from_le_bytes(urb[0..4].try_into().unwrap())
    );

    let (c0, c1, c2) = cnt(&h);
    println!("cnt ANTES  urb={c0:#x} mpdu={c1:#x} ampdu={c2:#x}");

    let mut ok = 0u32;
    for i in 0..count {
        if !nocmd {
            mcu_cmd(&h, MCU_CMD_ENABLE);
            std::thread::sleep(Duration::from_millis(2));
            mcu_cmd(&h, MCU_CMD_MODE);
            std::thread::sleep(Duration::from_millis(2));
            mcu_cmd(&h, MCU_CMD_ENABLE);
            std::thread::sleep(Duration::from_millis(2));
        }
        match h.write_bulk(0x01, &urb, Duration::from_millis(300)) {
            Ok(_) => ok += 1,
            Err(e) => println!("  [{i}] ERR {e:?}"),
        }
        println!(
            "  [{i}] 308c=0x{:08x} 3070=0x{:08x}",
            reg_read(&h, 0x308c).unwrap_or(0),
            reg_read(&h, 0x3070).unwrap_or(0)
        );
        for l in drain_tx_status(&h, 4) {
            println!("    sta: {l}");
        }        std::thread::sleep(Duration::from_millis(60));
    }
    std::thread::sleep(Duration::from_millis(200));
    let (d0, d1, d2) = cnt(&h);
    println!("cnt DESPUES urb={d0:#x} mpdu={d1:#x} ampdu={d2:#x}");
    println!(
        "RESULT ok={ok}/{count} dMPDU={} dURB={}",
        d1.wrapping_sub(c1),
        d0.wrapping_sub(c0)
    );
}
