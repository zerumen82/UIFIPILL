// Diagnostico de potencia de TX de la RT3070 (entorno).
//   rt3070_txdiag            -> lee los registros de potencia y los contadores TX
//   rt3070_txdiag set        -> escribe TX_PWR_CFG_0..4 al maximo y BBP R1 ctrl=0
//                               (solo red propia) y vuelve a leer
//   rt3070_txdiag clear      -> pulso TX_CLEAR|PHY_CLEAR y reescribe el DMA sano
//   rt3070_txdiag wake       -> manda MCU_WAKEUP (0x31/0xff/0/2) como Linux en
//                               STATE_RADIO_ON (rt2800usb.c) sin tocar nada mas:
//                               si el TX se desatasca tras esto, faltaba el wake.
// Objetivo: comprobar si la causa de "TXDONE pero nada en el aire" es que la
// potencia de TX esta a cero (nunca programamos TX_PWR_CFG_*).
mod common;
use common::*;
use rusb::UsbContext;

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
        ("TX_BAND_CFG", TX_BAND_CFG),
        ("WPDMA_GLO_CFG", WPDMA_GLO_CFG),
        ("TX_STA_FIFO", TX_STA_FIFO),
        ("TX_BASE_PTR0", 0x0230),
        ("TX_MAX_CNT0", 0x0234),
        ("TX_CTX_IDX0", 0x0238),
        ("TX_DTX_IDX0", 0x023c),
        ("TXOP_CTRL_CFG", 0x1340),
        ("MAC_STATUS_CFG", 0x1200),
        ("INT_SOURCE_CSR", 0x0200),
        ("INT_MASK_CSR", 0x0204),
        ("PBF_CFG", 0x0408),
        ("PBF_MAX_PCNT", 0x040c),
        ("PBF_CTRL", 0x0410),
        ("PBF_INT_STA", 0x0414),
        ("PBF_DBG", 0x043c),
        ("TXRXQ_PCNT", 0x0438),
        ("MAC_ADDR_DW0", 0x1008),
        ("MAC_ADDR_DW1", 0x100c),
        ("MAC_BSSID_DW0", 0x1010),
        ("MAC_BSSID_DW1", 0x1014),
        ("TX_SW_CFG0", 0x1330),
        ("TX_SW_CFG1", 0x1334),
        ("TX_SW_CFG2", 0x1338),
        ("TX_RTS_CFG", 0x1344),
        ("EXP_ACK_TIME", 0x1380),
        ("TXOP_HLDR_ET", 0x1608),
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
    let wake = args.iter().any(|a| a == "wake");
    let reset = args.iter().any(|a| a == "reset");
    let desc = args.iter().any(|a| a == "desc");
    let h = open_rt3070().expect("abrir RT3070");
    if desc {
        // Descriptor real del chip tal como lo ve Windows: los endpoints mandan
        // (rt2x00usb_find_endpoints asigna los TX por orden de descriptor).
        println!("== DESCRIPTORES ==");
        if let Ok(ctx) = rusb::Context::new() {
            if let Ok(devs) = ctx.devices() {
                for d in devs.iter() {
                    let dd = match d.device_descriptor() { Ok(x) => x, Err(_) => continue };
                    if dd.vendor_id() != VID_RALINK || dd.product_id() != PID_RT3070 { continue; }
                    println!("  bus={} addr={} speed={:?} class={:#04x}",
                        d.bus_number(), d.address(), d.speed(), dd.class_code());
                    if let Ok(cfg) = d.active_config_descriptor() {
                        println!("  config {}: nif={} self_powered={}", cfg.number(), cfg.num_interfaces(), cfg.self_powered());
                        for itf in cfg.interfaces() {
                            for descr in itf.descriptors() {
                                println!("   iface {} alt {} eps={}", itf.number(), descr.setting_number(), descr.num_endpoints());
                                for ep in descr.endpoint_descriptors() {
                                    println!("     ep {:#04x} dir={:?} type={:?} mps={} interval={}",
                                        ep.address(), ep.direction(), ep.transfer_type(), ep.max_packet_size(), ep.interval());
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    println!("== ANTES ==");
    dump(&h);

    if reset {
        // Recuperar un DMA de TX atascado sin tocar cable ni driver:
        // libusb_reset_device (port reset) fuerza re-enumeracion del chip.
        // MEDIDO 2026-12-14 (cont.123): una escritura mala de USB_DMA_CFG con
        // PHY_CLEAR=1 (bug `301<<8` sin mascara) dejo TX_BUSY pegado y todos
        // los bulk OUT en NAK. Esto es el intento de limpiarlo por software.
        println!("\n== USB RESET (libusb_reset_device) ==");
        match h.reset() {
            Ok(()) => println!("  reset ok"),
            Err(e) => println!("  reset ERR {e}"),
        }
        std::thread::sleep(std::time::Duration::from_millis(800));
        println!("  USB_DMA_CFG tras reset = 0x{:08x}", reg_read(&h, USB_DMA_CFG).unwrap_or(0));
        println!("  MAC_SYS_CTRL tras reset = 0x{:08x}", reg_read(&h, MAC_SYS_CTRL).unwrap_or(0));
        println!("\n== DESPUES DEL RESET ==");
        dump(&h);
    }

    if args.iter().any(|a| a == "mcunop") {
        // ¿El "MCU vivo" es real? Se manda un comando basura (0xF0) y luego
        // MCU_CURRENT: si el hardware limpia OWNER por su cuenta, los dos
        // "se consumen" igual y la lógica de init_radio sería un falso vivo.
        // Si 0xF0 NO se consume y MCU_CURRENT SÍ, hay firmware atendiendo.
        println!("\n== MCU NOP (firmware vivo de verdad?) ==");
        for (n, a) in [
            ("H2M_MAILBOX_CSR", H2M_MAILBOX_CSR),
            ("H2M_MAILBOX_STATUS", H2M_MAILBOX_STATUS),
            ("H2M_MAILBOX_CID", H2M_MAILBOX_CID),
            ("HOST_CMD_CSR", HOST_CMD_CSR),
        ] {
            println!("  {n:<18} = 0x{:08x}", reg_read(&h, a).unwrap_or(0));
        }
        for cmd in [0xF0u8, 0xF1, MCU_CURRENT] {
            let r = mcu_request_wait(&h, cmd, 0, 0, 0, 400);
            println!("  cmd 0x{cmd:02x}: {r:?}  (OWNER=0x{:08x})",
                reg_read(&h, H2M_MAILBOX_CSR).unwrap_or(0) & 0xff00_0000);
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
    }

    if wake {        // Linux: STATE_RADIO_ON -> rt2800usb_set_state(STATE_AWAKE) ->
        // rt2800_mcu_request(MCU_WAKEUP, token 0xff, arg0 0, arg1 2) y msleep(1)
        // ANTES de USB_DMA_CFG/enable_radio. Nuestro init_radio nunca lo mandaba.
        println!("\n== MCU_WAKEUP ==");
        for (n, a) in [
            ("MCU_CMD_REG", MCU_CMD_REG),
            ("MCU_KICK_REG", MCU_KICK_REG),
            ("H2M_MAILBOX_CSR", H2M_MAILBOX_CSR),
            ("HOST_CMD_CSR", HOST_CMD_CSR),
        ] {
            println!("  {n:<16} = 0x{:08x}", reg_read(&h, a).unwrap_or(0));
        }
        match mcu_request_wait(&h, MCU_WAKEUP, 0xff, 0, 2, 800) {
            Ok(true) => println!("  MCU_WAKEUP consumido por el MCU (OWNER volvio a 0)"),
            Ok(false) => println!("  MCU_WAKEUP NO consumido en 800 ms (OWNER sigue a 1)"),
            Err(e) => println!("  MCU_WAKEUP ERR {e}"),
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
        for (n, a) in [
            ("MCU_CMD_REG", MCU_CMD_REG),
            ("H2M_MAILBOX_CSR", H2M_MAILBOX_CSR),
            ("HOST_CMD_CSR", HOST_CMD_CSR),
            ("USB_DMA_CFG", USB_DMA_CFG),
            ("MAC_SYS_CTRL", MAC_SYS_CTRL),
        ] {
            println!("  {n:<16} = 0x{:08x}", reg_read(&h, a).unwrap_or(0));
        }
        println!("\n== DESPUES ==");
        dump(&h);
    }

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
