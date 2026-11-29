// Diagnostico de potencia de TX de la RT3070 (laboratorio).
//   rt3070_txdiag            -> lee los registros de potencia y los contadores TX
//   rt3070_txdiag set        -> escribe TX_PWR_CFG_0..4 al maximo y BBP R1 ctrl=0
//                               (solo lab, red propia) y vuelve a leer
// Objetivo: comprobar si la causa de "TXDONE pero nada en el aire" es que la
// potencia de TX esta a cero (nunca programamos TX_PWR_CFG_*).
mod common;
use common::*;

const TX_PWR_CFG: [(&str, u16); 5] = [
    ("TX_PWR_CFG_0", 0x1314),
    ("TX_PWR_CFG_1", 0x1318),
    ("TX_PWR_CFG_2", 0x131c),
    ("TX_PWR_CFG_3", 0x1320),
    ("TX_PWR_CFG_4", 0x1324),
];

fn dump(h: &rusb::DeviceHandle<rusb::Context>) {
    for (n, a) in [
        ("MAC_SYS_CTRL", MAC_SYS_CTRL),
        ("BCN_TIME_CFG", BCN_TIME_CFG),
        ("TX_PIN_CFG", TX_PIN_CFG),
        ("USB_DMA_CFG", USB_DMA_CFG),
        ("WPDMA_GLO_CFG", WPDMA_GLO_CFG),
        ("TX_STA_FIFO", TX_STA_FIFO),
        ("TX_STA_CNT0", 0x170c),
        ("TX_STA_CNT1", 0x1710),
        ("TX_STA_CNT2", 0x1714),
        ("RX_STA_CNT0", 0x1700),
        ("RX_STA_CNT1", 0x1704),
        ("RX_STA_CNT2", 0x1708),
    ] {
        match reg_read(h, a) {
            Ok(v) => println!("  {n:<14} (0x{a:04x}) = 0x{v:08x}"),
            Err(e) => println!("  {n:<14} (0x{a:04x}) = ERR {e:?}"),
        }
    }
    for (n, a) in TX_PWR_CFG {
        match reg_read(h, a) {
            Ok(v) => println!("  {n:<14} (0x{a:04x}) = 0x{v:08x}"),
            Err(e) => println!("  {n:<14} (0x{a:04x}) = ERR {e:?}"),
        }
    }
    for r in [1u8, 49, 50, 63] {
        match bbp_read(h, r) {
            Ok(v) => println!("  BBP R{r:<2}                = 0x{v:02x}"),
            Err(e) => println!("  BBP R{r:<2}                = ERR {e:?}"),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let set = args.iter().any(|a| a == "set");
    let clear = args.iter().any(|a| a == "clear");
    let h = open_rt3070().expect("abrir RT3070");
    println!("== ANTES ==");
    dump(&h);

    if clear {
        println!("\n== PULSO TX_CLEAR|PHY_CLEAR ==");
        let cur = reg_read(&h, USB_DMA_CFG).unwrap_or(0);
        let pulse = (cur | 0x0008_0000 | 0x0001_0000) & !0x8000_0000;
        let _ = reg_write(&h, USB_DMA_CFG, pulse);
        std::thread::sleep(std::time::Duration::from_millis(20));
        let base = USB_DMA_CFG_VALUE;
        let _ = reg_write(&h, USB_DMA_CFG, base);
        std::thread::sleep(std::time::Duration::from_millis(20));
        println!("  pulse=0x{pulse:08x} -> base=0x{base:08x}");
        println!("  ahora  =0x{:08x}", reg_read(&h, USB_DMA_CFG).unwrap_or(0));
    }

    if set {
        println!("\n== ESCRIBIENDO TX_PWR_CFG_0..4 = 0xffffffff (indice max por tasa) ==");
        for (n, a) in TX_PWR_CFG {
            match reg_write(&h, a, 0xffff_ffff) {
                Ok(_) => println!("  {n} escrito"),
                Err(e) => println!("  {n} ERR {e:?}"),
            }
        }
        // BBP R1 bits 4-6 = TX_POWER_CTRL (0 = 0 dB de ajuste)
        match bbp_read(&h, 1) {
            Ok(v) => {
                let nv = (v & !0x70) | 0x00;
                match bbp_write(&h, 1, nv) {
                    Ok(_) => println!("  BBP R1: 0x{v:02x} -> 0x{nv:02x} (TX_POWER_CTRL=0)"),
                    Err(e) => println!("  BBP R1 ERR {e:?}"),
                }
            }
            Err(e) => println!("  BBP R1 ERR {e:?}"),
        }
        println!("\n== DESPUES ==");
        dump(&h);
    }
}
