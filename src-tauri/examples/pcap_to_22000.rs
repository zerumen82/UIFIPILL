//! Utilidad de diagnostico: convierte un pcap ya capturado a .22000.
//! uso: cargo run --release --example pcap_to_22000 -- <in.pcap> <out.22000> [ssid]
use uifipill_lib::pcap_convert::convert_pcap_to_22000_with_ssid;

#[tokio::main]
async fn main() {
    let a: Vec<String> = std::env::args().collect();
    let inp = a.get(1).cloned().unwrap_or_default();
    let out = a.get(2).cloned().unwrap_or_default();
    let ssid = a.get(3).cloned();
    if inp.is_empty() || out.is_empty() {
        eprintln!("uso: pcap_to_22000 <in.pcap> <out.22000> [ssid]");
        std::process::exit(2);
    }
    let c = convert_pcap_to_22000_with_ssid(inp.clone(), out.clone(), ssid.as_deref()).await;
    println!("pcap={inp} out={out} ssid={ssid:?}");
    println!("hashes={} pmkids={} handshakes={}", c.hash_count, c.pmkid_count, c.handshake_count);
    for m in &c.messages {
        println!("  {m}");
    }
    if let Ok(txt) = std::fs::read_to_string(&out) {
        let n = txt.lines().filter(|l| !l.trim().is_empty()).count();
        println!("lineas .22000 = {n}");
        for l in txt.lines().take(3) {
            let preview: String = l.chars().take(120).collect();
            println!("  {preview}");
        }
    }
}
