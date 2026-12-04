//! Diagnostico: dump de EAPOL (tipo, keyinfo, longitud) por trama de un pcap.
use uifipill_lib::pcap_convert::{convert_pcap_to_22000_with_ssid, ConvertResult};

#[tokio::main]
async fn main() {
    let a: Vec<String> = std::env::args().collect();
    let inp = a.get(1).cloned().unwrap_or_default();
    let ssid = a.get(2).cloned();
    let c: ConvertResult = convert_pcap_to_22000_with_ssid(
        inp.clone(), "NUL".to_string(), ssid.as_deref()).await;
    println!("pcap={inp} ssid={ssid:?}");
    println!("hashes={} pmkids={} handshakes={}", c.hash_count, c.pmkid_count, c.handshake_count);
    for m in &c.messages {
        println!("  {m}");
    }
}
