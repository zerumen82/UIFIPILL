// Volcado completo de registros de la RT3070 para comparar estados
// (laboratorio). Uso: rt3070_dumpregs <salida.txt>
//   MAC   0x1000..0x17fc   (MULTI_READ, 4 B)
//   BBP   0..127
//   RFCSR 0..63
// Formato: "MAC 0x1004 0x0000000c" / "BBP 7 0x2f" / "RF 2 0x50"
mod common;
use common::*;
use std::io::Write;
use std::time::Duration;

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "regs.txt".into());
    let h = open_rt3070().expect("abrir RT3070");
    let mut s = String::new();
    s.push_str(&format!("# dump {}\n", out));

    for addr in (0x1000u16..=0x17fcu16).step_by(4) {
        if let Ok(v) = reg_read(&h, addr) {
            s.push_str(&format!("MAC 0x{addr:04x} 0x{v:08x}\n"));
        }
    }
    for r in 0u8..128 {
        if let Ok(v) = bbp_read(&h, r) {
            s.push_str(&format!("BBP {r} 0x{v:02x}\n"));
        }
        if r % 16 == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    for r in 0u8..64 {
        if let Ok(v) = rfcsr_read(&h, r) {
            s.push_str(&format!("RF {r} 0x{v:02x}\n"));
        }
    }
    let mut f = std::fs::File::create(&out).expect("crear salida");
    f.write_all(s.as_bytes()).unwrap();
    println!("escrito {out} ({} lineas)", s.lines().count());
}
