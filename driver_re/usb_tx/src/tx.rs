// TX de beacons manuales por USB bulk OUT (EP 0x01).
// Formato del URB = EXACTO al vendor RT3070 medido en USBPcap
// (rt3070_vendor_scan.pcap, cont.138):
//   | TXINFO (4B) | TXWI (16B) | 802.11 frame | pad a 4 | end-pad USB (4B) |
//   TXINFO = PKT_LEN (bits0-15 = TXWI+frame+pad) | WIV(bit24) | QSEL=2(bits25-26)
//   TXWI   = w0=0 (CCK 1 Mbps), w1=WCID 0xff | MPDU_TOTAL=frame_len | PACKETID=0
// Despues de rt3070_init el DMA ya esta armado (USB_DMA_CFG + WPDMA_GLO_CFG en
// el init); el vendor NO hace resetdma ni pulso MCU antes de cada frame.
// A/B por entorno: RT3070_PACKETID=1 (feedback TX_STA_FIFO), RT3070_TX_REDMA=1
// (bloque resetdma antiguo), RT3070_MCU_CMDS=1 (escrituras 0x308c/0x308e RT73).
mod common;

use common::*;

// TXINFO word0 (rt2800usb.h): PKT_LEN bits0-15 = TXWI+802.11, WIV bit24,
// QSEL bits25-26 (=2, EDCA), TX_BURST bit31.
fn txinfo(total: u16) -> [u8; 4] {
    let w0: u32 = ((total as u32) & 0xFFFF)        // USB_DMA_TX_PKT_LEN: TXWI+frame
        | (1 << 24)                                 // WIV=1 (IV ya en TXWI, sin cifrar)
        | (2 << 25);                                // QSEL=2 (EDCA queue)
    w0.to_le_bytes()
}

fn build_beacon(ssid: &str, chan: u8, mac: [u8; 6]) -> Vec<u8> {
    let mut f = Vec::new();
    // 802.11 beacon: type 0, subtype 8
    f.extend_from_slice(&[0x80, 0x00]);
    f.extend_from_slice(&[0x00, 0x00]); // duration
    f.extend_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]); // DA broadcast
    f.extend_from_slice(&mac); // SA
    f.extend_from_slice(&mac); // BSSID
    f.extend_from_slice(&[0x00, 0x00]); // seq

    // Timestamp (8B, 0) + interval 100 TU + caps ESS/short-preamble
    f.extend_from_slice(&[0u8; 8]);
    f.extend_from_slice(&100u16.to_le_bytes());
    f.extend_from_slice(&0x0021u16.to_le_bytes());

    // IEs
    f.push(0); f.push(ssid.len() as u8); f.extend_from_slice(ssid.as_bytes());
    f.extend_from_slice(&[1, 4, 0x82, 0x84, 0x0B, 0x16]); // rates 1,2,5.5,11
    f.push(3); f.push(1); f.push(chan); // DS parameter set
    f
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let ssid = args.get(1).map(|s| s.clone()).unwrap_or_else(|| "UIFIPILL-TX-TEST".into());
    let chan: u8 = args.get(2).map(|s| s.parse().unwrap_or(11)).unwrap_or(11);
    let count: u32 = args.get(3).map(|s| s.parse().unwrap_or(100)).unwrap_or(100);
    let mac = [0xDE, 0xAD, 0xBE, 0xEF, 0x13, 0x37];

    let h = open_rt3070().expect("abrir RT3070 (usa rt3070_init antes)");

    // MAC/BSSID del transmisor (direcciones corregidas 0x1008/0x100C/0x1010/0x1014)
    let dw0: u32 = u32::from_le_bytes(mac[0..4].try_into().unwrap());
    let dw1: u32 = 0x0000_0000 | (mac[4] as u32) | ((mac[5] as u32) << 8);
    reg_write(&h, MAC_ADDR_DW0, dw0).unwrap();
    reg_write(&h, MAC_ADDR_DW1, dw1).unwrap();
    reg_write(&h, MAC_BSSID_DW0, dw0).unwrap();
    reg_write(&h, MAC_BSSID_DW1, dw1).unwrap();

    // Reconfigurar canal (RF real) + PA, por si init fue a otro canal
    if let Err(e) = config_channel_rt3070(&h, chan) { println!("⚠️ canal: {e:?}"); }
    let _ = enable_tx_pa(&h);

    // Frame: TXINFO + TXWI(16B) + beacon + pad a 4 + end-pad (vendor exacto)
    let beacon = build_beacon(&ssid, chan, mac);
    // Vendor: PACKETID=0 (sin feedback TX_STA_FIFO). RT3070_PACKETID=1 → feedback.
    let packet_id: u32 = std::env::var("RT3070_PACKETID").ok()
        .and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    let txwi = txwi_bytes(beacon.len() as u16, false, packet_id);
    let txwi_hex: Vec<String> = txwi.iter().map(|b| format!("{b:02x}")).collect();
    println!("  TXWI({}B) = {}", txwi.len(), txwi_hex.join(" "));
    println!("  TXWI w0=0x{:08x} w1=0x{:08x} w2=0x{:08x} w3=0x{:08x}",
        u32::from_le_bytes(txwi[0..4].try_into().unwrap()),
        u32::from_le_bytes(txwi[4..8].try_into().unwrap()),
        u32::from_le_bytes(txwi[8..12].try_into().unwrap()),
        u32::from_le_bytes(txwi[12..16].try_into().unwrap()));
    let mut payload = Vec::new();
    payload.extend_from_slice(&txwi);
    payload.extend_from_slice(&beacon);
    while payload.len() % 4 != 0 { payload.push(0); } // L2/802.11 pad
    let total = payload.len() as u16; // PKT_LEN = TXWI+beacon+pad, SIN TXINFO

    let mut frame = Vec::new();
    frame.extend_from_slice(&txinfo(total));
    frame.extend_from_slice(&payload);
    frame.extend_from_slice(&[0u8; 4]); // USB end-pad

    println!("Beacon SSID=\"{ssid}\" chan={chan} len={}", beacon.len());
    println!("Frame TX total = {} bytes → EP 0x01", frame.len());

    // resetdma antiguo: el vendor NO lo hace por TX. Solo con RT3070_TX_REDMA=1.
    if std::env::var("RT3070_TX_REDMA").map(|v| v != "0").unwrap_or(false) {
        let cur = reg_read(&h, USB_DMA_CFG).unwrap_or(0);
        let _ = reg_write(&h, USB_DMA_CFG, (cur | 0x0008_0000 | 0x0001_0000) & !0x8000_0000);
        std::thread::sleep(std::time::Duration::from_millis(10));
        let _ = reg_write(&h, USB_DMA_CFG, USB_DMA_CFG_SANO);
        std::thread::sleep(std::time::Duration::from_millis(10));
        // WPDMA_GLO_CFG: sin esto el MAC no drena TX (2 URBs -> timeout, TX_BUSY,
        // TX_STA_CNT=0). Mismo enable que init_radio() tail (cont.123/cont.133).
        let wp = reg_read(&h, WPDMA_GLO_CFG).unwrap_or(0);
        let wp_on = wp | 0x0000_0001 | 0x0000_0004 | 0x0000_0040;
        let _ = reg_write(&h, WPDMA_GLO_CFG, wp_on);
        std::thread::sleep(std::time::Duration::from_millis(1));
        let wp_read = reg_read(&h, WPDMA_GLO_CFG).unwrap_or(0);
        println!("  WPDMA_GLO_CFG: antes=0x{wp:08x} escrito=0x{wp_on:08x} leido=0x{wp_read:08x}");
        let _ = reg_write(&h, MAC_SYS_CTRL, 0x0000_000c); // TX_EN | RX_EN
        let _ = rfcsr_write(&h, 1, RFCSR1_VIVO);
    }

    const EP_TX: u8 = 0x01;
    let delay_ms: u64 = std::env::var("RT3070_TX_DELAY_MS").ok()
        .and_then(|v| v.parse().ok()).unwrap_or(20);
    let mut ok = 0;
    let mut errs_consec = 0u32;
    let mut last_err: Option<String> = None;
    for i in 0..count {
        // Receta noviembre (0x308c/0x308e = RT73, NO el RT3070): solo A/B.
        mcu_cmds_november(&h);
        match h.write_bulk(EP_TX, &frame, std::time::Duration::from_millis(1000)) {
            Ok(n) => {
                ok += 1;
                errs_consec = 0;
                if i < 3 || i % 10 == 0 {
                    println!("  [{i}] escrito {n} bytes ✅");
                }
            }
            Err(e) => {
                last_err = Some(format!("{e:?}"));
                errs_consec += 1;
                if i < 5 { println!("  [{i}] ERR {e:?}"); }
                // Un timeout aquí puede ser solo backpressure: reintentar en vez de romper
                std::thread::sleep(std::time::Duration::from_millis(50));
                if errs_consec >= 6 {
                    println!("  [{i}] 6 errores seguidos → corto (TX atascado)");
                    break;
                }
            }
        }
        // Feedback TXDONE solo si PACKETID≠0 (con 0 el vendor no lee FIFO).
        if packet_id != 0 {
            for line in drain_tx_status(&h, 8) {
                println!("  [status] {line}");
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(delay_ms));
    }
    // Drenado final
    if packet_id != 0 {
        for line in drain_tx_status(&h, 16) {
            println!("  [status] {line}");
        }
    }
    println!("\n{ok}/{count} frames escritos al chip (último error: {:?})", last_err);
    if ok > 0 {
        println!("➡️  Verifica en la OTRA tarjeta: netsh wlan show networks — debe aparecer \"{ssid}\"");
        println!("   (Las líneas [status] TXDONE success=true confirman salida real al aire)");
    }
}
