//! eapol_hunt: captura 802.11 nativa (Npcap, RT73 monitor) + conversión a
//! `.22000`. Opcionalmente provoca reconexiones de un cliente Windows propio
//! (`netsh wlan connect`) para generar EAPOL M1/M2 reales. Solo redes propias/autorizadas.
//!
//! uso: eapol_hunt <guid_monitor> <segs> <out.pcap> <out.22000> [iface_cliente] [nombre_red]
use uifipill_lib::capture::native_capture;
use uifipill_lib::pcap_convert::convert_pcap_to_22000_with_ssid;

#[tokio::main]
async fn main() {
    let a: Vec<String> = std::env::args().collect();
    let guid = a.get(1).cloned().unwrap_or_default();
    let secs: u64 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(25).clamp(5, 300);
    let out_pcap = a.get(3).cloned().unwrap_or_else(|| "eapol_hunt.pcap".into());
    let out_22000 = a.get(4).cloned().unwrap_or_else(|| "eapol_hunt.22000".into());
    let client_iface = a.get(5).cloned().unwrap_or_default(); // p. ej. "Wi-Fi 6"
    let net_name = a.get(6).cloned(); // opcional; si falta, el ESSID se deriva del beacon

    if guid.is_empty() {
        eprintln!("uso: eapol_hunt <guid_monitor> <segs> <out.pcap> <out.22000> [iface_cliente] [nombre_red]");
        std::process::exit(2);
    }

    // Provocar reconexiones del cliente propio mientras capturamos.
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let kick = if !client_iface.is_empty() && net_name.is_some() {
        let iface = client_iface.clone();
        let name = net_name.clone().unwrap_or_default();
        let stop2 = stop.clone();
        let h = std::thread::spawn(move || {
            while !stop2.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = std::process::Command::new("netsh")
                    .args(["wlan", "connect", &format!("name={name}"), &format!("interface={iface}")])
                    .output();
                std::thread::sleep(std::time::Duration::from_secs(3));
            }
        });
        Some(h)
    } else { None };

    println!("capturando {secs}s en monitor GUID {guid} …");
    let cap = native_capture(guid, Some(secs), Some(out_pcap.clone())).await;
    println!("native_capture ok={} pkts={} dlt={} {}", cap.success, cap.packets, cap.datalink, cap.message.lines().next().unwrap_or(""));
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    if let Some(h) = kick { let _ = h.join(); }

    let conv = convert_pcap_to_22000_with_ssid(out_pcap.clone(), out_22000.clone(), net_name.as_deref()).await;
    println!("convert hashes={} pmkids={} hs={} -> {out_22000}", conv.hash_count, conv.pmkid_count, conv.handshake_count);
    for m in conv.messages.iter().take(5) { println!("  {m}"); }
}
