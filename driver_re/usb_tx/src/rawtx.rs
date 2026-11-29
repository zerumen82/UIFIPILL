// rawtx.rs - Envia bytes EXACTOS a EP 0x01 (bulk OUT) sin tocar NADA mas.
// Sirve para reproducir literalmente un URB capturado del driver vendor.
//
//   rt3070_rawtx <hex> [repeticiones]
//
// Imprime contadores TX_STA_CNT0/1/2 antes y despues: si TX_MPDU_CNT sube, el
// MAC ha transmitido de verdad.
mod common;
use common::*;
use std::time::Duration;

fn cnt(h: &rusb::DeviceHandle<rusb::Context>) -> (u32, u32, u32) {
    (
        reg_read(h, 0x170c).unwrap_or(0),
        reg_read(h, 0x1710).unwrap_or(0),
        reg_read(h, 0x1714).unwrap_or(0),
    )
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let hex = a.get(1).cloned().unwrap_or_default().replace(' ', "");
    let reps: u32 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(1);
    let mut frame = Vec::new();
    let mut i = 0;
    while i + 2 <= hex.len() {
        frame.push(u8::from_str_radix(&hex[i..i + 2], 16).expect("hex"));
        i += 2;
    }
    let h = open_rt3070().expect("abrir RT3070");
    println!(
        "estado: mac=0x{:08x} dma=0x{:08x} 308c=0x{:08x} 3070=0x{:08x}",
        reg_read(&h, MAC_SYS_CTRL).unwrap_or(0),
        reg_read(&h, USB_DMA_CFG).unwrap_or(0),
        reg_read(&h, 0x308c).unwrap_or(0),
        reg_read(&h, 0x3070).unwrap_or(0)
    );
    let (c0, c1, c2) = cnt(&h);
    println!("cnt ANTES  urb={c0:#x} mpdu={c1:#x} ampdu={c2:#x}");
    println!("enviando {} B x{}", frame.len(), reps);
    let mut ok = 0;
    for i in 0..reps {
        match h.write_bulk(0x01, &frame, Duration::from_millis(400)) {
            Ok(n) => {
                ok += 1;
                println!("  [{i}] escrito {n}");
            }
            Err(e) => {
                println!("  [{i}] ERR {e:?}");
                let _ = h.clear_halt(0x01);
                std::thread::sleep(Duration::from_millis(30));
            }
        }
        for l in drain_tx_status(&h, 4) {
            println!("    sta: {l}");
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    std::thread::sleep(Duration::from_millis(300));
    let (d0, d1, d2) = cnt(&h);
    println!("cnt DESPUES urb={d0:#x} mpdu={d1:#x} ampdu={d2:#x}");
    println!(
        "RESULT ok={ok}/{reps} dURB={} dMPDU={} dAMPDU={}",
        d0.wrapping_sub(c0),
        d1.wrapping_sub(c1),
        d2.wrapping_sub(c2)
    );
}
