// Diagnóstico C: ¿abre rusb el AIC8800 tras el rebind a WinUSB?
// Lee descriptores, prueba control transfers y lista endpoints. Solo redes propias/autorizadas.
use rusb::{Context, UsbContext};
use std::time::Duration;

fn main() {
    let ctx = match Context::new() { Ok(c) => c, Err(e) => { eprintln!("Context: {e:?}"); return; } };
    let mut found = false;
    let devices = match ctx.devices() { Ok(d) => d, Err(e) => { eprintln!("devices: {e:?}"); return; } };
    for dev in devices.iter() {
        let d = match dev.device_descriptor() { Ok(d) => d, Err(_) => continue };
        if d.vendor_id() != 0xA69C || d.product_id() != 0x8D83 { continue; }
        found = true;
        println!("AIC8800 encontrado: VID={:04x} PID={:04x} bus={} addr={}", d.vendor_id(), d.product_id(), dev.bus_number(), dev.address());
        let h = match dev.open() { Ok(h) => h, Err(e) => { eprintln!("open FALLÓ: {e:?}"); return; } };
        println!("open OK");
        h.set_auto_detach_kernel_driver(true).ok();
        println!("set_active_configuration(1) -> {:?}", h.set_active_configuration(1));
        println!("claim_interface(0) -> {:?}", h.claim_interface(0));
        let n = d.num_configurations();
        println!("configuraciones: {n}");
        for cfg in 0..n {
            if let Ok(c) = dev.config_descriptor(cfg) {
                for iface in c.interfaces() {
                    for desc in iface.descriptors() {
                        print!("  iface {}: ", desc.interface_number());
                        for ep in desc.endpoint_descriptors() {
                            print!("EP{:#04x} {:?} {:?} max={} ", ep.address(), ep.direction(), ep.transfer_type(), ep.max_packet_size());
                        }
                        println!();
                    }
                }
            }
        }
        // Control transfer genérico: GET_DESCRIPTOR(device) estándar
        let mut buf = [0u8; 18];
        match h.read_control(0x80, 6, 0x0100, 0, &mut buf, Duration::from_millis(1000)) {
            Ok(n) => println!("GET_DESCRIPTOR -> {n} bytes: {}", buf[..n.min(18)].iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ")),
            Err(e) => println!("GET_DESCRIPTOR ERR: {e:?}"),
        }
    }
    if !found { println!("AIC8800 NO encontrado por rusb (¿driver incorrecto?)"); }
}
