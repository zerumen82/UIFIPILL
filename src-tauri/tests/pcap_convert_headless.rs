// Headless tests for the .pcap → .22000 conversion pipeline (no hardware).
// Build a synthetic DLT105 pcap (raw 802.11) with a beacon carrying the ESSID
// and an EAPOL M1 carrying a PMKID-KDE, then validate the public conversion API.
// This replaces stale tests that imported a pre-refactor `pcap_convert` crate API.

use uifipill_lib::pcap_convert::convert_pcap_to_22000_with_ssid;

const AP: [u8; 6] = [0xd8, 0xa7, 0x56, 0x31, 0xbf, 0x14];
const STA: [u8; 6] = [0x00, 0x1d, 0x43, 0x10, 0x0e, 0x69];
const ESSID: &[u8] = b"La Fory 3H";
const ESSID_HEX: &str = "4c6120466f7279203348";

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("runtime tokio")
        .block_on(f)
}

fn temp_path(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "uifipill_pcap_test_{}_{}",
        std::process::id(),
        name
    ))
}

/// Global header de un .pcap clásico little-endian.
fn pcap_global_header(network: u32) -> Vec<u8> {
    let mut h = Vec::new();
    h.extend_from_slice(&0xa1b2c3d4u32.to_le_bytes()); // magic LE
    h.extend_from_slice(&2u16.to_le_bytes()); // version major
    h.extend_from_slice(&4u16.to_le_bytes()); // version minor
    h.extend_from_slice(&0i32.to_le_bytes()); // thiszone
    h.extend_from_slice(&0u32.to_le_bytes()); // sigfigs
    h.extend_from_slice(&65535u32.to_le_bytes()); // snaplen
    h.extend_from_slice(&network.to_le_bytes()); // DLT 105 = 802.11 crudo
    h
}

fn push_pkt(pcap: &mut Vec<u8>, frame: &[u8]) {
    pcap.extend_from_slice(&0u32.to_le_bytes()); // ts_sec
    pcap.extend_from_slice(&0u32.to_le_bytes()); // ts_usec
    pcap.extend_from_slice(&(frame.len() as u32).to_le_bytes()); // incl_len
    pcap.extend_from_slice(&(frame.len() as u32).to_le_bytes()); // orig_len
    pcap.extend_from_slice(frame);
}

/// Beacon 802.11 (subtype 8) con IE SSID: da el ESSID que hashcat exige.
fn beacon_frame() -> Vec<u8> {
    let mut f = vec![0u8; 24 + 12 + 2 + ESSID.len()];
    f[0] = 0x80; // mgmt + beacon
    f[1] = 0x00;
    f[4..10].copy_from_slice(&[0xff; 6]); // DA broadcast
    f[10..16].copy_from_slice(&AP); // SA
    f[16..22].copy_from_slice(&AP); // BSSID
    // params fijos 24..36 a cero
    f[36] = 0x00; // IE SSID
    f[37] = ESSID.len() as u8;
    f[38..38 + ESSID.len()].copy_from_slice(ESSID);
    f
}

/// EAPOL M1 (AP→STA, FromDS) con PMKID-KDE en el key_data.
fn eapol_m1_with_pmkid(pmkid: [u8; 16]) -> Vec<u8> {
    const EAPOL_KEY_LEN: usize = 119; // key frame mínimo + key_data (24 B)
    let mut f = vec![0u8; 24 + 8 + 4 + EAPOL_KEY_LEN];
    // FC: data (tipo 2) + FromDS (bit 9)
    f[0] = 0x08;
    f[1] = 0x02;
    f[4..10].copy_from_slice(&STA); // A1 = DA (cliente)
    f[10..16].copy_from_slice(&AP); // A2 = SA (AP)
    f[16..22].copy_from_slice(&AP); // A3 = BSSID
    // LLC/SNAP EAPOL
    f[24..32].copy_from_slice(&[0xAA, 0xAA, 0x03, 0x00, 0x00, 0x00, 0x88, 0x8E]);

    let eapol_off = 32;
    f[eapol_off] = 0x02; // versión EAPOL
    f[eapol_off + 1] = 0x03; // EAPOL-Key
    f[eapol_off + 2..eapol_off + 4].copy_from_slice(&(EAPOL_KEY_LEN as u16).to_be_bytes());

    let key_off = eapol_off + 4;
    f[key_off] = 0x02; // descriptor WPA2
    // key_info M1: Pairwise (0x0008) + Ack (0x0080), sin Install ni MIC.
    f[key_off + 1..key_off + 3].copy_from_slice(&0x0088u16.to_be_bytes());
    f[key_off + 3..key_off + 5].copy_from_slice(&16u16.to_be_bytes()); // key length
    for b in &mut f[key_off + 13..key_off + 13 + 32] {
        *b = 0x5a; // ANonce
    }
    // key_data_len en +93, key_data en +95.
    f[key_off + 93..key_off + 95].copy_from_slice(&24u16.to_be_bytes());
    let kd = key_off + 95;
    f[kd] = 0xDD; // IE vendor
    f[kd + 1] = 0x14; // len 20
    f[kd + 2..kd + 6].copy_from_slice(&[0x00, 0x0F, 0xAC, 0x04]); // OUI + PMKID KDE
    f[kd + 6..kd + 6 + 16].copy_from_slice(&pmkid);
    f
}

#[test]
fn pmkid_m1_is_converted_to_valid_22000_with_essid() {
    let pmkid = [0xAB; 16];
    let mut pcap = pcap_global_header(105);
    push_pkt(&mut pcap, &beacon_frame());
    push_pkt(&mut pcap, &eapol_m1_with_pmkid(pmkid));

    let input = temp_path("in.pcap");
    let output = temp_path("out.22000");
    std::fs::write(&input, &pcap).expect("escribir pcap sintético");

    let res = block_on(convert_pcap_to_22000_with_ssid(
        input.to_string_lossy().to_string(),
        output.to_string_lossy().to_string(),
        None,
    ));

    let text = std::fs::read_to_string(&output).unwrap_or_default();
    let _ = std::fs::remove_file(&input);
    let _ = std::fs::remove_file(&output);

    assert!(res.success, "messages: {:?}", res.messages);
    assert_eq!(res.pmkid_count, 1, "messages: {:?}", res.messages);
    assert_eq!(res.hash_count, 1, "messages: {:?}", res.messages);

    let line = text.lines().next().unwrap_or("");
    let f: Vec<&str> = line.split('*').collect();
    assert_eq!(f.len(), 9, "línea .22000 mal formada: {line}");
    assert_eq!(f[0], "WPA");
    assert_eq!(f[1], "01");
    assert_eq!(f[2], "abababababababababababababababab"); // PMKID [0xAB;16]
    assert_eq!(f[3], "d8a75631bf14"); // MAC AP
    assert_eq!(f[4], "001d43100e69"); // MAC STA
    assert_eq!(f[5], ESSID_HEX); // ESSID tomado del beacon
}

#[test]
fn missing_pcap_is_reported_as_failure() {
    let input = temp_path("does_not_exist.pcap");
    let output = temp_path("never.22000");
    let _ = std::fs::remove_file(&input);

    let res = block_on(convert_pcap_to_22000_with_ssid(
        input.to_string_lossy().to_string(),
        output.to_string_lossy().to_string(),
        None,
    ));

    assert!(!res.success);
    assert_eq!(res.hash_count, 0);
    assert!(res.messages.iter().any(|m| m.contains("Error leyendo")));
}
