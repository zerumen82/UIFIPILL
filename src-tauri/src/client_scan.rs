// E0-30: detección de clientes (STAs) asociados a un BSSID, a partir de una
// captura 802.11 en modo monitor. Solo lectura: no transmite nada.
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct ClientScanResult {
    pub success: bool,
    pub clients: Vec<String>,
    pub packets: u64,
    pub message: String,
}

fn mac_str(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(":")
}

/// DLT 105 = 802.11 crudo sin radiotap (lo escribe `aic_fw monmulti`).
const DLT_IEEE802_11: u32 = 105;

/// Recorre los registros de un pcap y entrega cada trama 802.11 (ya sin
/// radiotap cuando el DLT es 127) + el canal del radiotap si existe.
/// Devuelve (tramas válidas, DLT).
/// Soporta 127 (radiotap, Npcap), 105 (802.11 crudo, AIC) y 1 (Ethernet).
fn walk_pcap<F: FnMut(&[u8], Option<u16>)>(bytes: &[u8], mut on_frame: F) -> (usize, u32) {
    if bytes.len() < 24 { return (0, 0); }
    let le = bytes[0] == 0xd4;
    let rd32 = |o: usize| -> Option<u32> {
        let x = [*bytes.get(o)?, *bytes.get(o+1)?, *bytes.get(o+2)?, *bytes.get(o+3)?];
        Some(if le { u32::from_le_bytes(x) } else { u32::from_be_bytes(x) })
    };
    let dlt = rd32(20).unwrap_or(127);
    if dlt != 127 && dlt != DLT_IEEE802_11 && dlt != 1 { return (0, dlt); }
    let mut packets = 0usize;
    let mut off = 24usize;
    while off + 16 <= bytes.len() {
        let incl = rd32(off + 8).unwrap_or(0) as usize;
        let start = off + 16;
        let end = match start.checked_add(incl) { Some(e) if e <= bytes.len() => e, _ => break };
        off = end;
        let p = &bytes[start..end];
        let (w, chan) = if dlt == 127 {
            if p.len() < 10 { continue; }
            let rt = u16::from_le_bytes([p[2], p[3]]) as usize;
            if rt < 8 || rt > p.len() { continue; }
            (&p[rt..], radiotap_channel(p))
        } else { (p, None) };
        if w.len() < 24 { continue; }
        packets += 1;
        on_frame(w, chan);
    }
    (packets, dlt)
}

/// Frecuencia (MHz) declarada por el radiotap, si el header la trae.
/// E0-36: sin esto, un canal que la radio NO pudo sintonizar se marcaba como
/// «medido 0» (falso 0). El campo CHANNEL es el bit 3 del present bitmap.
fn radiotap_channel(p: &[u8]) -> Option<u16> {
    if p.len() < 8 { return None; }
    let it_len = u16::from_le_bytes([p[2], p[3]]) as usize;
    if it_len < 8 || it_len > p.len() { return None; }
    // Present bitmap (puede extenderse con el bit 31).
    let mut off = 4usize;
    let mut present0: u32 = 0;
    loop {
        if off + 4 > it_len { return None; }
        let word = u32::from_le_bytes([p[off], p[off + 1], p[off + 2], p[off + 3]]);
        if off == 4 { present0 = word; }
        off += 4;
        if word & 0x8000_0000 == 0 { break; }
    }
    let mut pos = off;
    // TSFT (bit 0): 8 bytes alineados a 8.
    if present0 & 0x01 != 0 {
        pos = (pos + 7) & !7;
        pos += 8;
    }
    // Flags (bit 1): 1 byte. Rate (bit 2): 1 byte.
    if present0 & 0x02 != 0 { pos += 1; }
    if present0 & 0x04 != 0 { pos += 1; }
    // CHANNEL (bit 3): u16 freq + u16 flags, alineado a 2.
    if present0 & 0x08 != 0 {
        pos = (pos + 1) & !1;
        if pos + 2 > it_len { return None; }
        let f = u16::from_le_bytes([p[pos], p[pos + 1]]);
        if f > 0 { return Some(f); }
    }
    None
}

/// Guardas comunes de una MAC candidata a cliente: ni ceros, ni broadcast, ni
/// multicast, ni otra BSS del mismo router (mismo OUI+prefijo del AP).
fn sta_is_client(sta: &[u8], ap: &[u8; 6]) -> bool {
    if sta.len() != 6 { return false; }
    if sta.iter().all(|x| *x == 0) || sta.iter().all(|x| *x == 0xff) { return false; }
    // Multicast/broadcast NO son clientes (p. ej. 33:33:xx = IPv6).
    if sta[0] & 0x01 != 0 { return false; }
    // Otra BSS del MISMO router (mismo OUI+prefijo, solo cambia el último byte)
    // no es un cliente: p. ej. sagemcomDEF0 vs _Plus.
    if sta[..5] == ap[..5] { return false; }
    true
}

/// Clasifica una trama 802.11 respecto a un AP concreto.
/// Devuelve `(clase, MAC del STA)` o `None` si la trama no prueba un cliente
/// de ese AP. Clase: 0 = gestión (auth/(re)assoc), 1 = data, 2 = control
/// (HE Trigger/BlockAckReq/BlockAck). La evidencia data/control prueba
/// asociación más fuerte que un auth suelto (ver `evidence_passes`).
/// Mismas reglas medidas en 2026-11-26 (ver comentarios de abajo).
fn sta_of_frame<'a>(w: &'a [u8], ap: &[u8; 6]) -> Option<(u8, &'a [u8])> {
    let fc = u16::from_le_bytes([w[0], w[1]]);
    let ftype = (fc >> 2) & 3;
    let fsub = (fc >> 4) & 15;
    let a1 = &w[4..10];
    let a2 = &w[10..16];
    let a3 = &w[16..22];
    // Control: HE Trigger (2) / BlockAckReq (8) / BlockAck (9). En 5 GHz
    // (11n/ac/ax) casi todo el unicast viaja en A-MPDU y el `rx_frame` de
    // `aic_fw` NO lo decodifica: lo único que llega son beacons, probe
    // responses y BlockAck. Un BlockAck entre el AP y una STA prueba que esa
    // STA está asociada y transmitiendo; antes se ignoraba → "0 clientes" con
    // el AP con tráfico (medido 2026-12-09: 2928 BlockAck de cc:b1:1a:0b:f8:b4
    // y 0 data unicast). En control NO hay ToDS/FromDS: se decide por addr1/2.
    if ftype == 1 {
        if !matches!(fsub, 2 | 8 | 9) { return None; }
        let sta: &'a [u8] = if a1 == ap && a2 != ap {
            a2
        } else if a2 == ap && a1 != ap {
            a1
        } else {
            return None;
        };
        return sta_is_client(sta, ap).then_some((2, sta));
    }
    // (Re)Association Request / Authentication del STA al AP también prueba
    // cliente real, aunque aún no haya enviado datos (acaba de asociarse).
    if ftype == 0 && matches!(fsub, 0 | 2 | 11) && a1 == ap && a2 != ap {
        return sta_is_client(a2, ap).then_some((0, a2));
    }
    // FIX 2026-11-26: un móvil CONECTADO pero en idle envía frames
    // Null (subtype 4) / QoS Null (subtype 12) para power-save (PS-Poll),
    // no Data (0/8). Antes se descartaban → "0 STAs candidatos" aunque
    // hubiera un cliente real asociado. Ahora también cuentan.
    if ftype != 2 || (fsub != 0 && fsub != 4 && fsub != 8 && fsub != 12) { return None; }
    let to_ds = (fc >> 8) & 1 == 1;
    let from_ds = (fc >> 9) & 1 == 1;
    // Solo tramas verdaderamente asociadas (STA↔AP): exactamente uno de
    // ToDS/FromDS. Descarta WDS/mesh y frames de otros APs con addr3 igual.
    if to_ds == from_ds { return None; }
    if a1 != ap && a2 != ap && a3 != ap { return None; }
    // Dirección del STA, MEDIDA 2026-11-26 contra pcaps reales:
    //   ToDS=1:   a1=BSSID(AP), a2=STA, a3=DA (destino cableado/multicast)
    //   FromDS=1: a1=DA(STA), a2=BSSID(AP), a3=SA (origen cableado)
    // Antes se contaban a1/a2/a3 y salían como "clientes" hosts cableados
    // (p. ej. 48:22:54:88:29:D6: era el SA de downlink, no un STA) mientras
    // el deauth iba dirigido a ese MAC inútil.
    let sta: &[u8] = if to_ds {
        if a1 == ap && a2 != ap { a2 } else { return None; }
    } else {
        if a2 == ap && a1 != ap { a1 } else { return None; }
    };
    if sta_is_client(sta, ap) { Some((1, sta)) } else { None }
}

/// Umbral de evidencia de cliente (E0-45): `total` tramas clasificadas,
/// `strong` de ellas data/control. Un ajuste negociado (BlockAck) o datos
/// unicast STA↔AP solo existen con asociación real, así que pesan doble:
/// con `min_frames=3` bastan 2 tramas fuertes, o 1 fuerte + 1 de gestión.
/// Sigue exigiendo ≥2 tramas en total: un frame suelto no basta.
fn evidence_passes(total: usize, strong: usize, min_frames: usize) -> bool {
    total >= min_frames.max(1) || (total >= 2 && total + strong >= min_frames)
}

/// Extrae MACs de tramas Data/QoS cuyo BSSID aparece en addr1/addr2/addr3.
/// Devuelve (clientes que pasan el umbral, número de STAs candidatos totales
/// y número de tramas Data con el BSSID). Sin inventar nada si no hay tramas.
#[allow(dead_code)]
pub fn clients_from_pcap(bytes: &[u8], bssid: &[u8; 6]) -> Vec<String> {
    let (out, _, _) = clients_from_pcap_full(bytes, bssid);
    out
}

pub fn clients_from_pcap_full(bytes: &[u8], bssid: &[u8; 6]) -> (Vec<String>, usize, usize) {
    let mut counts: std::collections::HashMap<String, (usize, usize)> =
        std::collections::HashMap::new();
    let mut data_frames = 0usize;
    walk_pcap(bytes, |w, _| {
        if let Some((kind, sta)) = sta_of_frame(w, bssid) {
            if kind == 1 { data_frames += 1; }
            let e = counts.entry(mac_str(sta)).or_insert((0, 0));
            e.0 += 1;
            if kind >= 1 { e.1 += 1; }
        }
    });
    let candidate_stas = counts.len();
    // Un solo frame suelto no prueba asociación: exigir varias tramas del
    // mismo STA hacia el AP para no cazar dispositivos transitorios (con la
    // evidencia fuerte ponderada de E0-45).
    let mut out: Vec<String> = counts.into_iter()
        .filter(|(_, (total, strong))| evidence_passes(*total, *strong, 3))
        .map(|(m, _)| m)
        .collect();
    out.sort();
    (out, candidate_stas, data_frames)
}

/// BSSIDs realmente vistos en beacon/probe-response en la frecuencia pedida.
/// `sampled` por frecuencia no implica `sampled` por BSSID (F1 cont.88).
#[cfg(test)]
fn seen_aps_from_pcap(bytes: &[u8], aps: &[[u8; 6]], freq: Option<u16>) -> Vec<String> {
    let mut out = Vec::new();
    let _ = walk_pcap(bytes, |w, chan| {
        if let (Some(want), Some(got)) = (freq, chan) {
            if got != want { return; }
        }
        let fc = u16::from_le_bytes([w[0], w[1]]);
        if (fc >> 2) & 3 != 0 { return; }
        let fsub = (fc >> 4) & 15;
        if fsub != 5 && fsub != 8 { return; } // probe-response / beacon
        let a2 = &w[10..16];
        let a3 = &w[16..22];
        let key = if aps.iter().any(|a| a.as_slice() == a2) {
            mac_str(a2)
        } else if aps.iter().any(|a| a.as_slice() == a3) {
            mac_str(a3)
        } else { return; };
        let key = key.to_uppercase();
        if !out.contains(&key) { out.push(key); }
    });
    out
}

/// (1.0.120) ¿Los tipos de radio de `netsh wlan show drivers` incluyen
/// 802.11a (5 GHz)? Se compara el token EXACTO: `802.11ac` no implica
/// 802.11a, para no dar por dual-band una radio que solo anuncie `ac`.
/// Medido 2026-12-13: la RT73 (monitor) declara `802.11b 802.11g`; pedirle
/// CH36/44/… el driver acepta el cambio pero sigue en 2,4 GHz, y los pcaps
/// salían con APs de 2,4 GHz contados como el canal de 5 GHz pedido.
#[cfg(test)]
fn radio_types_have_5ghz(line: &str) -> bool {
    line.split_whitespace().any(|t| t.trim() == "802.11a")
}

/// Valor de una línea `Etiqueta : valor` (ES/EN) si empieza por `labels`.
#[cfg(test)]
fn label_value<'a>(line: &'a str, labels: &[&str]) -> Option<&'a str> {
    for l in labels {
        if let Some(rest) = line.strip_prefix(l) {
            let rest = rest.trim_start();
            if let Some(rest) = rest.strip_prefix(':') { return Some(rest.trim()); }
        }
    }
    None
}

/// Nombre de la interfaz WLAN para un GUID (`netsh wlan show interfaces`).
/// Acepta ES/EN y GUID con o sin llaves, en mayúsculas o minúsculas.
#[cfg(test)]
fn iface_name_for_guid(text: &str, guid: &str) -> Option<String> {
    let want = guid.trim().trim_matches(|c| c == '{' || c == '}').to_lowercase();
    if want.is_empty() { return None; }
    let mut cur: Option<String> = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = label_value(line, &["Nombre", "Name"]) {
            cur = Some(rest.to_string());
            continue;
        }
        if let Some(rest) = label_value(line, &["GUID", "Identificador"]) {
            let got = rest.trim_matches(|c| c == '{' || c == '}').to_lowercase();
            if got == want {
                if let Some(n) = cur.clone().filter(|n| !n.is_empty()) { return Some(n); }
            }
        }
    }
    None
}

/// ¿Ese adaptador tiene 5 GHz según `netsh wlan show drivers`? `None` si su
/// bloque no aparece (no se asume nada: mejor intentar los canales que dar
/// por bueno un adaptador desconocido).
#[cfg(test)]
fn adapter_has_5ghz_for_name(text: &str, name: &str) -> Option<bool> {
    let want = name.trim().to_lowercase();
    if want.is_empty() { return None; }
    let mut cur: Option<String> = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(n) = label_value(line, &["Nombre de interfaz", "Nombre de la interfaz", "Interface name"]) {
            cur = Some(n.to_lowercase());
            continue;
        }
        if let Some(rest) = label_value(line,
            &["Tipos de radio admitidos", "Radio types supported", "Tipos de radio soportados"]) {
            if cur.as_deref() == Some(want.as_str()) {
                return Some(radio_types_have_5ghz(rest));
            }
        }
    }
    None
}

/// 1.0.120: ¿ese canal cuenta como medido? Solo si se oyó un AP del canal
/// (beacon/probe-resp) o un cliente suyo. «Hay tramas» NO basta: medido
/// 2026-12-13, la RT73 en CH36 entregaba tráfico de 2,4 GHz y el canal se
/// daba por medido en falso (29 redes quedaban «no medidas» sin explicación).
#[cfg(test)]
fn channel_counts_as_sampled(
    seen_aps: &[String],
    per_bssid: &std::collections::HashMap<String, Vec<String>>,
) -> bool {
    // `per_bssid` trae una entrada por AP pedido aunque no haya clientes:
    // hay que mirar si ALGUNA lista tiene clientes, no si el mapa está vacío.
    !seen_aps.is_empty() || per_bssid.values().any(|v| !v.is_empty())
}

#[cfg(test)]
#[derive(Debug, Clone, Default)]
pub struct ChannelScanStats {
    /// BSSID -> MACs que superan `min_frames`.
    pub per_bssid: std::collections::HashMap<String, Vec<String>>,
    /// Tramas del canal pedido (o todas si el pcap no trae radiotap).
    pub frames_on_freq: usize,
    /// Tramas de OTRO canal segun el radiotap: la radio no estaba donde se pidio.
    pub off_channel: usize,
}

/// Recuento de clientes para VARIOS BSSID en una sola pasada del pcap
/// (E0-35: columna «Clientes» de la tabla de escaneo). El canal de cada AP ya
/// lo elige el llamador; aqui solo se atribuye cada trama a su BSSID.
/// `freq` = canal pedido (MHz). Si el pcap trae radiotap y una trama es de
/// otro canal, NO se cuenta como medida de este (E0-36: evita el falso «0»).
#[cfg(test)]
pub fn clients_by_bssid_from_pcap(
    bytes: &[u8],
    aps: &[[u8; 6]],
    min_frames: usize,
    freq: Option<u16>,
) -> ChannelScanStats {
    let mut counts: std::collections::HashMap<[u8; 6], std::collections::HashMap<String, (usize, usize)>> =
        std::collections::HashMap::new();
    for ap in aps { counts.entry(*ap).or_default(); }
    let mut on_freq = 0usize;
    let mut off_channel = 0usize;
    let _ = walk_pcap(bytes, |w, chan| {
        if let (Some(want), Some(got)) = (freq, chan) {
            if got != want {
                off_channel += 1;
                return;
            }
        }
        on_freq += 1;
        let fc = u16::from_le_bytes([w[0], w[1]]);
        let ftype = (fc >> 2) & 3;
        let fsub = (fc >> 4) & 15;
        let a1 = &w[4..10];
        let a2 = &w[10..16];
        // BSSID candidato sin probar contra todos los APs uno por uno.
        // Cubre lo mismo que sta_of_frame (1.0.90): gestión auth/(re)assoc,
        // data unicast y control HE Trigger/BlockAckReq/BlockAck. Sin esto la
        // ruta masiva (columna Clientes) quedaba ciega a clientes 5 GHz que
        // solo ackean (revisión profunda 2026-12-10).
        let bssid_bytes: &[u8] = if ftype == 0 && (fsub == 0 || fsub == 2 || fsub == 11) {
            a1
        } else if ftype == 2 {
            let to_ds = (fc >> 8) & 1 == 1;
            let from_ds = (fc >> 9) & 1 == 1;
            if to_ds == from_ds { return; }
            if to_ds { a1 } else { a2 }
        } else if ftype == 1 && (fsub == 2 || fsub == 8 || fsub == 9) {
            // Control: el AP puede ser a1 o a2; se elige el que esté en la
            // lista (el find de abajo descarta si ninguno coincide).
            if aps.iter().any(|a| a.as_slice() == a1) { a1 } else { a2 }
        } else { return; };
        let Some(ap) = aps.iter().find(|a| a.as_slice() == bssid_bytes) else { return; };
        if let Some((kind, sta)) = sta_of_frame(w, ap) {
            // 1.0.115: una BSSID conocida del escaneo NO es cliente de
            // otra red (medido 2026-12-12: la BSSID de Q003 contada como
            // cliente de TP-Link; el guard de sta_is_client solo cubre
            // APs del mismo router).
            if aps.iter().any(|a| a.as_slice() == sta) { return; }
            let e = counts.entry(*ap).or_default().entry(mac_str(sta)).or_insert((0, 0));
            e.0 += 1;
            if kind >= 1 { e.1 += 1; }
        }
    });
    let min_frames = min_frames.max(1);
    let mut out = std::collections::HashMap::new();
    for ap in aps {
        let mut list: Vec<String> = counts.get(ap)
            .map(|m| m.iter()
                .filter(|(_, (total, strong))| evidence_passes(*total, *strong, min_frames))
                .map(|(s, _)| s.clone()).collect())
            .unwrap_or_default();
        list.sort();
        out.insert(mac_str(ap), list);
    }
    ChannelScanStats {
        per_bssid: out,
        frames_on_freq: on_freq,
        off_channel,
    }
}



/// Canal Wi-Fi -> frecuencia (MHz). Sin tablas hardcodeadas de canales.
#[cfg(test)]
fn channel_to_freq_mhz(ch: u16) -> Option<u16> {
    match ch {
        1..=13 => Some(2407 + ch * 5),
        14 => Some(2484),
        32..=177 => Some(5000 + ch * 5),
        _ => None,
    }
}

#[cfg(test)]
fn freq_to_channel(f: u16) -> Option<u8> {
    if (2412..=2472).contains(&f) && (f - 2407) % 5 == 0 {
        Some(((f - 2407) / 5) as u8)
    } else if f == 2484 {
        Some(14)
    } else if (5000..=5895).contains(&f) && (f - 5000) % 5 == 0 {
        Some(((f - 5000) / 5) as u8)
    } else {
        None
    }
}

/// Cuenta PROBE-REQ (subtype 4 de management) emitidos por STAs que buscan este BSSID.
/// Un PROBE-REQ NO prueba asociación: es un dispositivo SONDEANDO. Se usa solo para
/// diagnosticar el caso "0 clientes pero el móvil aparece en el pcap" (típico cuando
/// el móvil está en la BSS de 5 GHz del mismo router y el adaptador es solo 2.4 GHz).
#[allow(dead_code)]
pub fn probe_count_from_pcap(bytes: &[u8], bssid: &[u8; 6]) -> usize {
    let mut n = 0usize;
    walk_pcap(bytes, |w, _| {
        let fc = u16::from_le_bytes([w[0], w[1]]);
        let ftype = (fc >> 2) & 3;
        let fsub = (fc >> 4) & 15;
        let a1 = &w[4..10];
        let a3 = &w[16..22];
        // PROBE-REQ: broadcast/respuesta, addr3 = BSSID sondeado
        if ftype == 0 && fsub == 4 && a3 == bssid && a1.iter().all(|x| *x == 0xff) {
            n += 1;
        }
    });
    n
}

#[tauri::command]
pub async fn detect_clients(
    iface_guid: String,
    bssid: String,
    duration_secs: Option<u64>,
) -> ClientScanResult {
    let fail = |m: String| ClientScanResult { success: false, clients: vec![], packets: 0, message: m };
    let parts: Vec<&str> = bssid.split(':').collect();
    if parts.len() != 6 { return fail("BSSID inválido".into()); }
    let mut ap = [0u8; 6];
    for (i, p) in parts.iter().enumerate() {
        match u8::from_str_radix(p, 16) { Ok(v) => ap[i] = v, Err(_) => return fail("BSSID inválido".into()) }
    }
    let secs = duration_secs.unwrap_or(30).clamp(5, 120);
    let cap = match crate::capture::native_capture(iface_guid, Some(secs), None).await {
        c if c.success => c,
        c => return fail(format!("captura falló: {}", c.message)),
    };
    let bytes = match std::fs::read(&cap.output_file) {
        Ok(b) => b,
        Err(e) => return fail(format!("no se pudo leer {}: {e}", cap.output_file)),
    };
    let (clients, candidate_stas, data_frames) = clients_from_pcap_full(&bytes, &ap);
    let probes = probe_count_from_pcap(&bytes, &ap);
    let msg = if clients.is_empty() {
        if probes > 0 {
            // FIX honesto 2026-11-26: hay dispositivos SONDEANDO (PROBE-REQ) pero
            // NO asociados. Es la huella típica de un móvil en la BSS de 5 GHz del
            // mismo router, que el adaptador 2.4 GHz (RT73/RT3070) no puede oír como
            // cliente. NO contarlos como clientes (sería falso) — pero diagnosticarlo.
            format!(concat!(
                "Sin clientes ASOCIADOS de {} en {}s ({} paquetes, {} frames Data, {} candidatos). ",
                "SÍ hay {} PROBE-REQ sondeando este BSSID: dispositivo presente pero NO asociado en 2.4 GHz ",
                "(probablemente en la BSS de 5 GHz del router). Este adaptador es solo 2.4 GHz — ",
                "conecta el móvil a la red sin «-5G» o usa un adaptador 5 GHz (RTL8812AU/MT7612U)."
            ), bssid, secs, cap.packets, data_frames, candidate_stas, probes)
        } else {
            format!("Sin clientes de {} en {}s ({} paquetes, {} frames Data con BSSID, {} STAs candidatos). No se puede capturar un handshake real sin un cliente asociado.", bssid, secs, cap.packets, data_frames, candidate_stas)
        }
    } else {
        format!("{} cliente(s) de {}: {} ({} frames Data, {} candidatos)", clients.len(), bssid, clients.join(", "), data_frames, candidate_stas)
    };
    ClientScanResult { success: true, clients, packets: cap.packets, message: msg }
}

// ── E0-36: cancelación del recuento ──────────────────────────────────────────

static CLIENTS_CANCEL: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Pide detener el recuento en curso al terminar el canal actual.
#[tauri::command]
pub fn clients_scan_cancel() -> bool {
    CLIENTS_CANCEL.store(true, std::sync::atomic::Ordering::SeqCst);
    true
}

/// Nº de frecuencias PEDIDAS que además se muestrearon (1.0.107): el
/// contador visible debe ser la intersección, no `min(sampled, pedidas)`
/// (eso ocultaba una sustitución: 7 pedidas vistas + 1 incidental fuera
/// del cap se leía como «8/8» en vez de «7/8»).
/// Qué frecuencias debe medir la pasada AIC de respaldo (1.0.120, E0-45).
/// `None` = no hace falta. Reglas:
/// - cancelado por el usuario: nunca;
/// - ningún canal muestreado: todas;
/// - pedidas sin muestrear (p. ej. 5 GHz con una radio 2,4-only): esas;
/// - muestreadas por la monitor pero CON 0 clientes en sus APs: también
///   (E0-45: la monitor Npcap captura muy pocas tramas —medido 2026-12-13:
///   17–41 tramas/canal frente a miles en RX crudo AIC— y un «0» suyo a
///   menudo es falta de escucha, no ausencia de clientes; antes estos
///   canales quedaban en 0 sin pasar por la AIC si otro canal sí tenía
///   clientes);
/// - solo se prescinde de la AIC si TODO lo pedido se muestreó y cada
///   frecuencia muestreada aportó algún cliente.
#[cfg(test)]
fn aic_freqs_plan(
    sampled: &[u16],
    freqs: &[u16],
    freqs_with_clients: &[u16],
    cancelled: bool,
) -> Option<Vec<u16>> {
    if cancelled { return None; }
    if sampled.is_empty() { return Some(freqs.to_vec()); }
    let plan: Vec<u16> = freqs.iter().copied()
        .filter(|f| !sampled.contains(f) || !freqs_with_clients.contains(f))
        .collect();
    if plan.is_empty() { None } else { Some(plan) }
}

#[cfg(test)]
fn sampled_shown_count(sampled: &[u16], freqs: &[u16]) -> usize {
    sampled.iter().filter(|f| freqs.contains(f)).count()
}

/// Redes no medidas con su motivo (E0-36). Sin esto la UI solo podia decir «–».
/// 1.0.120: el motivo por defecto ya no culpa siempre al límite de canales;
/// distingue «fuera del presupuesto», «antena solo 2,4 GHz» y «canal sí
/// muestreado pero este AP no emitió en la ventana».
#[cfg(test)]
#[derive(Debug, Clone, Serialize)]
pub struct SkippedBssid {
    pub bssid: String,
    pub reason: String,
}

#[cfg(test)]
fn build_skipped(
    pairs: &[([u8; 6], u16, String)],
    sampled_bssids: &[String],
    reason: &std::collections::HashMap<u16, String>,
    max_freqs: usize,
    freqs: &[u16],
    sampled: &[u16],
    monitor_5ghz_only: Option<bool>,
) -> Vec<SkippedBssid> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (_, f, key) in pairs {
        let k = key.to_uppercase();
        if sampled_bssids.iter().any(|x| x.eq_ignore_ascii_case(&k)) { continue; }
        if !seen.insert(k.clone()) { continue; }
        let r = if sampled.contains(f) {
            // El canal SÍ acabó medido (p. ej. por la ruta AIC): el motivo
            // viejo del monitor ya no aplica.
            format!("canal {f} MHz medido pero este AP no emitió en la ventana")
        } else if let Some(r) = reason.get(f) {
            r.clone()
        } else if !freqs.contains(f) {
            format!("canal {f} MHz fuera del presupuesto ({max_freqs} canal(es))")
        } else if monitor_5ghz_only == Some(false) && *f >= 5000 {
            format!("canal {f} MHz: el adaptador de monitor es solo 2,4 GHz y la ruta AIC no lo midió")
        } else {
            format!("canal {f} MHz no muestreado (sin tramas válidas en la ventana)")
        };
        out.push(SkippedBssid { bssid: k, reason: r });
    }
    out
}


#[cfg(test)]
mod tests {
    use super::*;

    /// Cabecera pcap correcta: el DLT va en el offset 20 (network), NO en el
    /// snaplen. Antes los fixtures ponian el DLT en 16 y un `1` en 20, asi que
    /// "probaban" DLT 1 sin querer (y el test de DLT 105 no probaba nada).
    fn pcap_header(dlt: u32) -> Vec<u8> {
        let mut v = vec![0xd4, 0xc3, 0xb2, 0xa1, 2, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                         0xff, 0xff, 0, 0];
        v.extend_from_slice(&dlt.to_le_bytes());
        v
    }

    /// Radiotap minimo: presente = CHANNEL (bit 3) con la frecuencia dada.
    fn radiotap_with_channel(freq: u16) -> Vec<u8> {
        let mut v = vec![0, 0, 12, 0, 0x08, 0, 0, 0];
        v.extend_from_slice(&freq.to_le_bytes());
        v.extend_from_slice(&0u16.to_le_bytes());
        v
    }

    // F1 cont.88: `sampled` por frecuencia NO implica que todos los BSSID del
    // canal estén medidos. Con A visto en CH1/F, B sigue skipped si B no se vio.
    #[test]
    fn aic_plan_covers_unsampled_and_sampled_without_clients() {
        // 1.0.120 + E0-45: sin muestreo -> todos; sin muestrear (5 GHz en
        // una radio 2,4) -> esas; muestreadas SIN clientes -> también (la
        // monitor escucha poco: su 0 no es ausencia); todo muestreado y
        // cada frecuencia con clientes -> no hace falta; cancelado -> nunca.
        let freqs = [2412u16, 2437, 5180, 5200];
        let sampled = [2412u16, 2437];
        assert_eq!(aic_freqs_plan(&[], &freqs, &[], false), Some(freqs.to_vec()));
        // 2412 con clientes, 2437 muestreada sin clientes: plan = 2437 + 5 GHz.
        assert_eq!(
            aic_freqs_plan(&sampled, &freqs, &[2412], false),
            Some(vec![2437, 5180, 5200])
        );
        // Ambas muestreadas con clientes: solo las no muestreadas.
        assert_eq!(
            aic_freqs_plan(&sampled, &freqs, &[2412, 2437], false),
            Some(vec![5180, 5200])
        );
        assert_eq!(aic_freqs_plan(&freqs, &freqs, &[2412, 2437, 5180, 5200], false), None);
        // Todo muestreado pero nadie con clientes: todas (vía 1.0.117).
        assert_eq!(aic_freqs_plan(&freqs, &freqs, &[], false), Some(freqs.to_vec()));
        assert_eq!(aic_freqs_plan(&sampled, &freqs, &[2412], true), None);
        assert_eq!(aic_freqs_plan(&[], &freqs, &[], true), None);
    }

    #[test]
    fn evidence_passes_weights_strong_frames() {
        // E0-45: min=3. 1 frame suelto nunca basta; 2 fuertes sí; 1 fuerte +
        // 1 gestión sí; 2 de gestión no; 3 de gestión sí (comportamiento previo).
        assert!(!evidence_passes(1, 1, 3));
        assert!(!evidence_passes(1, 0, 3));
        assert!(evidence_passes(2, 2, 3));
        assert!(evidence_passes(2, 1, 3));
        assert!(!evidence_passes(2, 0, 3));
        assert!(evidence_passes(3, 0, 3));
        assert!(evidence_passes(4, 0, 3));
        // Con min=1 (config extrema) un frame sí basta: manda la config.
        assert!(evidence_passes(1, 1, 1));
        assert!(evidence_passes(1, 0, 1));
    }

    #[test]
    fn radio_types_5ghz_needs_exact_80211a_token() {
        // Medido 2026-12-13: RT73 = solo 2,4 GHz; AIC = dual-band.
        assert!(!radio_types_have_5ghz("802.11b 802.11g"));
        assert!(radio_types_have_5ghz("802.11a 802.11b 802.11g 802.11n 802.11ac"));
        assert!(radio_types_have_5ghz("802.11a 802.11b 802.11g"));
        // `802.11ac` NO implica 802.11a: no se inventa 5 GHz.
        assert!(!radio_types_have_5ghz("802.11b 802.11g 802.11n 802.11ac"));
    }

    #[test]
    fn iface_name_for_guid_parses_spanish_and_braces() {
        let text = "\nHay 2 interfaces en el sistema: \n\n    Nombre                   : Wi-Fi 7\n    Descripción            : RT73 USB Wireless LAN Card #4\n    GUID                   : 0975864a-d068-4efe-8cea-a544e035551e\n    Dirección       : 00:0e:2e:4d:ee:4b\n\n    Nombre                   : Wi-Fi 6\n    Descripción            : AIC8800D80 USB WiFi\n    GUID                   : 6d30d3fe-470a-453e-bcd3-19ef9f358813\n";
        assert_eq!(iface_name_for_guid(text, "{0975864A-D068-4EFE-8CEA-A544E035551E}").as_deref(), Some("Wi-Fi 7"));
        assert_eq!(iface_name_for_guid(text, "6d30d3fe-470a-453e-bcd3-19ef9f358813").as_deref(), Some("Wi-Fi 6"));
        assert_eq!(iface_name_for_guid(text, "{00000000-0000-0000-0000-000000000000}"), None);
        let en = "    Name                   : Wi-Fi\n    GUID                   : abcd\n";
        assert_eq!(iface_name_for_guid(en, "ABCD").as_deref(), Some("Wi-Fi"));
    }

    #[test]
    fn adapter_5ghz_is_matched_by_interface_name() {
        let drivers = "\nNombre de interfaz: Wi-Fi 7\n\n    Controlador                : Tarjeta LAN inalámbrica USB RT73\n    Tipos de radio admitidos    : 802.11b 802.11g\n\nNombre de interfaz: Wi-Fi 6\n\n    Controlador                : AIC8800D80 USB WiFi\n    Tipos de radio admitidos    : 802.11a 802.11b 802.11g 802.11n 802.11ac\n";
        assert_eq!(adapter_has_5ghz_for_name(drivers, "Wi-Fi 7"), Some(false));
        assert_eq!(adapter_has_5ghz_for_name(drivers, "Wi-Fi 6"), Some(true));
        assert_eq!(adapter_has_5ghz_for_name(drivers, "Wi-Fi 3"), None);
        assert_eq!(adapter_has_5ghz_for_name(drivers, ""), None);
    }

    #[test]
    fn foreign_traffic_without_ap_of_the_channel_is_not_sampled() {
        // Reproducción del fallo medido 2026-12-13: la RT73 en CH36 entregaba
        // tramas (de 2,4 GHz) y el canal se contaba como medido. Sin AP del
        // canal en beacon/probe-resp y sin cliente suyo -> NO muestreado.
        let ap = [0x44, 0xd4, 0x54, 0xbc, 0xde, 0xf6];       // AP 2,4 GHz
        let foreign = [0x48, 0x22, 0x54, 0x88, 0x29, 0xd6];  // AP de otro canal
        let mut pcap = pcap_header(127);
        // Radiotap SIN campo CHANNEL (como la RT73): walk_pcap no puede
        // demostrar el canal, así que solo vale la evidencia de beacon/cliente.
        let radiotap = vec![0u8, 0, 8, 0, 0x00, 0, 0, 0];
        for _ in 0..4 {
            let mut frame = vec![0u8; 40];
            frame[0] = 0x80; // beacon
            frame[10..16].copy_from_slice(&foreign); // addr2
            frame[16..22].copy_from_slice(&foreign); // addr3 = BSSID
            let mut pkt = radiotap.clone();
            pkt.extend_from_slice(&frame);
            pcap.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
            pcap.extend_from_slice(&(pkt.len() as u32).to_le_bytes());
            pcap.extend_from_slice(&(pkt.len() as u32).to_le_bytes());
            pcap.extend_from_slice(&pkt);
        }
        let st = clients_by_bssid_from_pcap(&pcap, &[ap], 3, Some(5180u16));
        let seen = seen_aps_from_pcap(&pcap, &[ap], Some(5180u16));
        assert!(st.frames_on_freq > 0, "hubo tramas (el falso positivo antiguo)");
        assert!(!channel_counts_as_sampled(&seen, &st.per_bssid));
        // Y con el AP del canal emitiendo, sí cuenta.
        let mut pcap2 = pcap_header(127);
        let mut frame = vec![0u8; 40];
        frame[0] = 0x80;
        frame[10..16].copy_from_slice(&ap);
        frame[16..22].copy_from_slice(&ap);
        let mut pkt = radiotap.clone();
        pkt.extend_from_slice(&frame);
        pcap2.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
        pcap2.extend_from_slice(&(pkt.len() as u32).to_le_bytes());
        pcap2.extend_from_slice(&(pkt.len() as u32).to_le_bytes());
        pcap2.extend_from_slice(&pkt);
        let st2 = clients_by_bssid_from_pcap(&pcap2, &[ap], 3, Some(5180u16));
        let seen2 = seen_aps_from_pcap(&pcap2, &[ap], Some(5180u16));
        assert!(channel_counts_as_sampled(&seen2, &st2.per_bssid));
    }

    #[test]
    fn skipped_reasons_distinguish_budget_band_and_window() {
        // 1.0.120: el motivo por defecto ya no culpa al límite de canales.
        let ap_budget = [0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0x01];
        let ap_5g = [0xbb, 0xbb, 0xbb, 0xbb, 0xbb, 0x02];
        let ap_window = [0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0x03];
        let pairs = vec![
            (ap_budget, 2437u16, mac_str(&ap_budget)),
            (ap_5g, 5180, mac_str(&ap_5g)),
            (ap_window, 2412, mac_str(&ap_window)),
        ];
        let sampled = [2412u16];
        let reason = std::collections::HashMap::new();
        let skipped = build_skipped(&pairs, &[], &reason, 2, &[2412u16, 5180], &sampled, Some(false));
        let why = |b: &[u8; 6]| skipped.iter().find(|x| x.bssid == mac_str(b)).map(|x| x.reason.clone()).unwrap_or_default();
        assert!(why(&ap_budget).contains("fuera del presupuesto"), "{}", why(&ap_budget));
        assert!(why(&ap_5g).contains("solo 2,4 GHz"), "{}", why(&ap_5g));
        assert!(why(&ap_window).contains("este AP no emitió"), "{}", why(&ap_window));
    }

    #[test]
    fn sampled_shown_counts_only_requested_and_sampled() {
        // 1.0.107: 7 pedidas muestreadas + 1 incidental fuera del cap = 7, no 8.
        let freqs = [2412u16, 2437, 2462, 2472, 5180, 5200, 5220, 5240];
        let sampled = [2412u16, 2437, 2462, 2472, 5180, 5200, 5220, 5500];
        assert_eq!(sampled_shown_count(&sampled, &freqs), 7);
        assert_eq!(sampled_shown_count(&[], &freqs), 0);
        assert_eq!(sampled_shown_count(&freqs, &freqs), 8);
    }

    #[test]
    fn shared_channel_only_marks_seen_bssids_as_sampled() {
        let ap_a = [0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0x01];
        let ap_b = [0xbb, 0xbb, 0xbb, 0xbb, 0xbb, 0x02];
        let f = 2412u16;
        let ka = mac_str(&ap_a).to_uppercase();
        let kb = mac_str(&ap_b).to_uppercase();
        let pairs = vec![(ap_a, f, ka.clone()), (ap_b, f, kb.clone())];
        let sampled_bssids = vec![ka.clone()];
        let reason = std::collections::HashMap::new();
        let skipped = build_skipped(&pairs, &sampled_bssids, &reason, 8, &[f], &[f], None);
        assert!(!skipped.iter().any(|x| x.bssid == ka), "A sí fue visto");
        assert!(skipped.iter().any(|x| x.bssid == kb), "B NO puede contar como 0 porque A emitió en el mismo canal: {skipped:?}");
    }

    #[test]
    fn extracts_sta_not_ap() {
        let ap = [0x44, 0xd4, 0x54, 0xbc, 0xde, 0xf6];
        let sta = [0x00, 0xc0, 0xca, 0x59, 0xa7, 0xd8];
        let mut frame = vec![0u8; 24];
        frame[0] = 0x08; // Data (little-endian: ToDS se codifica en el byte alto)
        frame[1] = 0x01; // ToDS=1 → cliente → AP, asociado
        frame[4..10].copy_from_slice(&ap);   // addr1 = AP
        frame[10..16].copy_from_slice(&sta); // addr2 = STA
        frame[16..22].copy_from_slice(&ap);  // addr3 = AP
        let mut pcap = pcap_header(105);
        pcap.extend_from_slice(&[0,0,0,0,0,0,0,0]);
        pcap.extend_from_slice(&(frame.len() as u32).to_le_bytes());
        pcap.extend_from_slice(&(frame.len() as u32).to_le_bytes());
        pcap.extend_from_slice(&frame);
        for _ in 0..5 {
            pcap.extend_from_slice(&[0,0,0,0,0,0,0,0]);
            pcap.extend_from_slice(&(frame.len() as u32).to_le_bytes());
            pcap.extend_from_slice(&(frame.len() as u32).to_le_bytes());
            pcap.extend_from_slice(&frame);
        }
        let got = clients_from_pcap(&pcap, &ap);
        assert_eq!(got, vec!["00:C0:CA:59:A7:D8".to_string()]);
    }

    // Medido 2026-11-26: en downlink (FromDS) addr3 = SA cableado. Antes se
    // contaba como "cliente" (48:22:54:88:29:D6) y el deauth iba a ese MAC.
    #[test]
    fn downlink_wired_sa_is_not_client_sta_is_addr1() {
        let ap = [0xd8, 0xa7, 0x56, 0x31, 0xbf, 0x13];
        let wired_sa = [0x48, 0x22, 0x54, 0x88, 0x29, 0xd6];
        let sta = [0x50, 0x8b, 0xb9, 0x61, 0x38, 0xb3];
        let build = |a1: &[u8; 6], a2: &[u8; 6], a3: &[u8; 6]| -> Vec<u8> {
            let mut pcap = pcap_header(105);
            for _ in 0..5 {
                let mut frame = vec![0u8; 24];
                frame[0] = 0x08;
                frame[1] = 0x02; // FromDS=1 → AP → STA
                frame[4..10].copy_from_slice(a1);  // DA (el STA)
                frame[10..16].copy_from_slice(a2);  // BSSID (AP)
                frame[16..22].copy_from_slice(a3); // SA (cableado)
                pcap.extend_from_slice(&[0,0,0,0,0,0,0,0]);
                pcap.extend_from_slice(&(frame.len() as u32).to_le_bytes());
                pcap.extend_from_slice(&(frame.len() as u32).to_le_bytes());
                pcap.extend_from_slice(&frame);
            }
            pcap
        };
        // Downlink broadcast con SA cableado: 0 clientes.
        let broadcast = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff];
        assert!(clients_from_pcap(&build(&broadcast, &ap, &wired_sa), &ap).is_empty());
        // Downlink unicast al STA real: ese sí es cliente (a3 cableado ignorado).
        assert_eq!(clients_from_pcap(&build(&sta, &ap, &wired_sa), &ap), vec!["50:8B:B9:61:38:B3".to_string()]);
    }

    // Medido 2026-11-26 en red real: el móvil BE:FD:76:27:52:16 conectado
    // enviaba 26 frames Null (subtype 4, ToDS=1) para power-save. Antes del fix
    // se descartaban (solo se contaban sub 0/8) → "0 STAs candidatos" aunque
    // hubiera un cliente real. Este test simula ESOS frames y exige que se detecte.
    // Medido 2026-11-26: móvil en 5 GHz emitía PROBE-REQ en 2.4 GHz (a3=BSSID)
    // pero NO estaba asociado. El diagnosticador debe contar esos probes SIN
    // confundirlos con clientes (no fabricar material falso).
    #[test]
    fn probe_req_counted_but_not_as_client() {
        let ap = [0xd8, 0xa7, 0x56, 0x31, 0xbf, 0x13];
        let phone = [0x42, 0x81, 0x41, 0x55, 0x4f, 0x69];
        let mut pcap = pcap_header(105);
        for _ in 0..4 {
            let mut frame = vec![0u8; 24];
            frame[0] = 0x40; // subtype 4 (PROBE-REQ), type 0 (management)
            frame[1] = 0x00;
            frame[4..10].copy_from_slice(&[0xff,0xff,0xff,0xff,0xff,0xff]); // a1 = broadcast
            frame[10..16].copy_from_slice(&phone);  // a2 = quien sondea
            frame[16..22].copy_from_slice(&ap);     // a3 = BSSID sondeado
            pcap.extend_from_slice(&[0,0,0,0,0,0,0,0]);
            pcap.extend_from_slice(&(frame.len() as u32).to_le_bytes());
            pcap.extend_from_slice(&(frame.len() as u32).to_le_bytes());
            pcap.extend_from_slice(&frame);
        }
        assert_eq!(probe_count_from_pcap(&pcap, &ap), 4);
        // Un PROBE-REQ NO debe contarse como cliente asociado.
        assert!(clients_from_pcap(&pcap, &ap).is_empty());
    }

    // Medido 2026-12-09 (vodafoneDEB0_5G CH48): el AP tenía un cliente activo
    // (2928 BlockAck de cc:b1:1a:0b:f8:b4) y la app reportaba "0 clientes"
    // porque solo contaba tramas Data: en 5 GHz el unicast va en A-MPDU y el
    // rx_frame de aic_fw no lo decodifica. Un BlockAck AP↔STA sí prueba cliente.
    #[test]
    fn blockack_proves_client_even_without_data_frames() {
        let ap = [0xac, 0x3b, 0x77, 0x87, 0xde, 0xb7];
        let sta = [0xcc, 0xb1, 0x1a, 0x0b, 0xf8, 0xb4];
        let other_a = [0x02, 0x11, 0x22, 0x33, 0x44, 0x55];
        let other_b = [0x02, 0x11, 0x22, 0x33, 0x44, 0x66];
        let build = |a1: &[u8; 6], a2: &[u8; 6], n: usize| -> Vec<u8> {
            let mut pcap = pcap_header(105);
            for _ in 0..n {
                let mut frame = vec![0u8; 32];
                frame[0] = 0x94; // BlockAck: type 1 (control), subtype 9
                frame[4..10].copy_from_slice(a1);
                frame[10..16].copy_from_slice(a2);
                pcap.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
                pcap.extend_from_slice(&(frame.len() as u32).to_le_bytes());
                pcap.extend_from_slice(&(frame.len() as u32).to_le_bytes());
                pcap.extend_from_slice(&frame);
            }
            pcap
        };
        // AP -> STA (a1=STA, a2=AP): el cliente es a1.
        assert_eq!(clients_from_pcap(&build(&sta, &ap, 4), &ap), vec!["CC:B1:1A:0B:F8:B4".to_string()]);
        // STA -> AP (a1=AP, a2=STA): el cliente es a2.
        assert_eq!(clients_from_pcap(&build(&ap, &sta, 4), &ap), vec!["CC:B1:1A:0B:F8:B4".to_string()]);
        // BlockAck entre otras dos MACs del canal: no es cliente de este AP.
        assert!(clients_from_pcap(&build(&other_a, &other_b, 6), &ap).is_empty());
        // Un beacon (a1=broadcast, a2=a3=AP) tampoco es un cliente.
        let mut pcap = pcap_header(105);
        for _ in 0..5 {
            let mut frame = vec![0u8; 40];
            frame[0] = 0x80; // Beacon
            frame[4..10].copy_from_slice(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
            frame[10..16].copy_from_slice(&ap);
            frame[16..22].copy_from_slice(&ap);
            pcap.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
            pcap.extend_from_slice(&(frame.len() as u32).to_le_bytes());
            pcap.extend_from_slice(&(frame.len() as u32).to_le_bytes());
            pcap.extend_from_slice(&frame);
        }
        assert!(clients_from_pcap(&pcap, &ap).is_empty());
    }

    // Regresión 2026-12-10: la ruta masiva (columna Clientes) tenía su propio
    // prefiltro que descartaba control/auth ANTES de sta_of_frame, así que el
    // fix 1.0.90 no llegaba a scan_clients_all. Con solo BlockAck debe contar.
    #[test]
    fn clients_by_bssid_counts_blockack_without_data() {
        let ap = [0xac, 0x3b, 0x77, 0x87, 0xde, 0xb7];
        let sta = [0xcc, 0xb1, 0x1a, 0x0b, 0xf8, 0xb4];
        let mut pcap = pcap_header(105);
        for i in 0..6 {
            let mut frame = vec![0u8; 32];
            frame[0] = 0x94; // BlockAck control/subtype 9
            if i % 2 == 0 {
                frame[4..10].copy_from_slice(&sta); // AP -> STA
                frame[10..16].copy_from_slice(&ap);
            } else {
                frame[4..10].copy_from_slice(&ap); // STA -> AP
                frame[10..16].copy_from_slice(&sta);
            }
            pcap.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
            pcap.extend_from_slice(&(frame.len() as u32).to_le_bytes());
            pcap.extend_from_slice(&(frame.len() as u32).to_le_bytes());
            pcap.extend_from_slice(&frame);
        }
        let st = clients_by_bssid_from_pcap(&pcap, &[ap], 3, None);
        assert_eq!(st.per_bssid.get("AC:3B:77:87:DE:B7"),
            Some(&vec!["CC:B1:1A:0B:F8:B4".to_string()]));
    }

    #[test]
    fn known_ap_bssid_is_not_counted_as_client_of_another_ap() {
        // 1.0.115: la BSSID de Q003 (otra red del escaneo) aparecía como
        // cliente de TP-Link (medido 2026-12-12 00:09): una BSSID del
        // conjunto `aps` nunca cuenta como STA de otra red del conjunto.
        let ap1 = [0x48, 0x22, 0x54, 0x88, 0x29, 0xd6];
        let ap2 = [0xca, 0xc9, 0xa3, 0x31, 0x98, 0xea];
        let sta = [0xcc, 0xb1, 0x1a, 0x0b, 0xf8, 0xb4];
        let mut pcap = pcap_header(105);
        let push = |p: &mut Vec<u8>, a1: &[u8; 6], a2: &[u8; 6], n: usize| {
            for _ in 0..n {
                let mut frame = vec![0u8; 32];
                frame[0] = 0x94;
                frame[4..10].copy_from_slice(a1);
                frame[10..16].copy_from_slice(a2);
                p.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
                p.extend_from_slice(&(frame.len() as u32).to_le_bytes());
                p.extend_from_slice(&(frame.len() as u32).to_le_bytes());
                p.extend_from_slice(&frame);
            }
        };
        // ap2 actuando de "cliente" de ap1 (BlockAck AP->ap2): NO cuenta.
        push(&mut pcap, &ap2, &ap1, 4);
        // cliente real de ap1: SÍ cuenta.
        push(&mut pcap, &sta, &ap1, 4);
        let st = clients_by_bssid_from_pcap(&pcap, &[ap1, ap2], 3, None);
        assert_eq!(st.per_bssid.get("48:22:54:88:29:D6"),
            Some(&vec!["CC:B1:1A:0B:F8:B4".to_string()]));
    }

    #[test]
    fn idle_phone_sends_null_frames_is_detected() {
        let ap = [0x44, 0xd4, 0x54, 0xbc, 0xde, 0xf6];
        let sta = [0xbe, 0xfd, 0x76, 0x27, 0x52, 0x16];
        let mut pcap = pcap_header(105);
        for _ in 0..26 {
            let mut frame = vec![0u8; 24];
            // subtype 4 (Null) = 0100 << 4 = 0x40; type Data = 0x08
            frame[0] = 0x48;
            frame[1] = 0x01; // ToDS=1 → STA → AP
            frame[4..10].copy_from_slice(&ap);   // addr1 = AP
            frame[10..16].copy_from_slice(&sta); // addr2 = STA (el móvil)
            frame[16..22].copy_from_slice(&ap);  // addr3 = AP
            pcap.extend_from_slice(&[0,0,0,0,0,0,0,0]);
            pcap.extend_from_slice(&(frame.len() as u32).to_le_bytes());
            pcap.extend_from_slice(&(frame.len() as u32).to_le_bytes());
            pcap.extend_from_slice(&frame);
        }
        assert_eq!(clients_from_pcap(&pcap, &ap), vec!["BE:FD:76:27:52:16".to_string()]);
    }

    #[test]
    fn ignores_multicast_addresses() {
        let ap = [0x44, 0xd4, 0x54, 0xbc, 0xde, 0xf6];
        let mut frame = vec![0u8; 24];
        frame[0] = 0x08;
        frame[1] = 0x01; // ToDS=1
        frame[4..10].copy_from_slice(&ap);
        frame[10..16].copy_from_slice(&[0x33, 0x33, 0, 0, 0, 0xfb]);
        frame[16..22].copy_from_slice(&ap);
        let mut pcap = pcap_header(105);
        pcap.extend_from_slice(&[0,0,0,0,0,0,0,0]);
        pcap.extend_from_slice(&(frame.len() as u32).to_le_bytes());
        pcap.extend_from_slice(&(frame.len() as u32).to_le_bytes());
        pcap.extend_from_slice(&frame);
        assert!(clients_from_pcap(&pcap, &ap).is_empty());
    }

    // E0-35: el pcap del AIC (`aic_fw monmulti`) es DLT 105 (802.11 crudo sin
    // radiotap). Antes se descartaba por completo (solo se aceptaban 127 y 1).
    #[test]
    fn dlt105_raw_80211_is_parsed_per_bssid() {
        let ap1 = [0x44, 0xd4, 0x54, 0xbc, 0xde, 0xf6];
        let ap2 = [0xd8, 0xa7, 0x56, 0x31, 0xbf, 0x13];
        let sta1 = [0x00, 0xc0, 0xca, 0x59, 0xa7, 0xd8];
        let sta2 = [0xbe, 0xfd, 0x76, 0x27, 0x52, 0x16];
        // Cabecera pcap con DLT 105.
        let mut pcap = pcap_header(105);
        let mut push = |ap: &[u8; 6], sta: &[u8; 6], n: usize| {
            for _ in 0..n {
                let mut frame = vec![0u8; 24];
                frame[0] = 0x08;
                frame[1] = 0x01; // ToDS: STA -> AP
                frame[4..10].copy_from_slice(ap);
                frame[10..16].copy_from_slice(sta);
                frame[16..22].copy_from_slice(ap);
                pcap.extend_from_slice(&[0,0,0,0,0,0,0,0]);
                pcap.extend_from_slice(&(frame.len() as u32).to_le_bytes());
                pcap.extend_from_slice(&(frame.len() as u32).to_le_bytes());
                pcap.extend_from_slice(&frame);
            }
        };
        push(&ap1, &sta1, 5);
        push(&ap2, &sta2, 4);
        let st = clients_by_bssid_from_pcap(&pcap, &[ap1, ap2], 3, None);
        assert_eq!(st.frames_on_freq, 9); // DLT 105 no trae radiotap: se acepta
        assert_eq!(st.off_channel, 0);
        assert_eq!(st.per_bssid.get("44:D4:54:BC:DE:F6"), Some(&vec!["00:C0:CA:59:A7:D8".to_string()]));
        assert_eq!(st.per_bssid.get("D8:A7:56:31:BF:13"), Some(&vec!["BE:FD:76:27:52:16".to_string()]));
    }

    #[test]
    fn clients_by_bssid_respects_min_frames_and_unknown_bssid() {
        let ap = [0x44, 0xd4, 0x54, 0xbc, 0xde, 0xf6];
        let other = [0xd8, 0xa7, 0x56, 0x31, 0xbf, 0x13];
        let sta = [0x00, 0xc0, 0xca, 0x59, 0xa7, 0xd8];
        let mut pcap = pcap_header(127);
        let mut push = |apx: &[u8; 6], n: usize| {
            for _ in 0..n {
                let mut frame = vec![0u8; 24];
                frame[0] = 0x08;
                frame[1] = 0x01;
                frame[4..10].copy_from_slice(apx);
                frame[10..16].copy_from_slice(&sta);
                frame[16..22].copy_from_slice(apx);
                // radiotap mínimo de 8 bytes (sin CHANNEL: no se puede validar).
                pcap.extend_from_slice(&[0,0,0,0,0,0,0,0]); // ts_sec + ts_usec
                let incl = (frame.len() + 8) as u32;
                pcap.extend_from_slice(&incl.to_le_bytes());
                pcap.extend_from_slice(&incl.to_le_bytes());
                pcap.extend_from_slice(&[0,0,8,0,0,0,0,0]); // radiotap (it_len=8)
                pcap.extend_from_slice(&frame);
            }
        };
        push(&ap, 2);      // 2 tramas Data (fuertes): cuentan desde E0-45
        push(&other, 5);   // AP no pedido: se ignora
        let st = clients_by_bssid_from_pcap(&pcap, &[ap], 3, None);
        assert_eq!(st.frames_on_freq, 7); // sin CHANNEL en radiotap: se aceptan
        assert_eq!(st.per_bssid.get("44:D4:54:BC:DE:F6"), Some(&vec!["00:C0:CA:59:A7:D8".to_string()]));
        // Con min_frames=5 ni la evidencia fuerte (2+2) alcanza: respeta el mínimo.
        let st5 = clients_by_bssid_from_pcap(&pcap, &[ap], 5, None);
        assert_eq!(st5.per_bssid.get("44:D4:54:BC:DE:F6"), Some(&vec![]));
    }

    // E0-36: el canal del radiotap es lo que evita el falso «0» cuando la
    // radio no pudo cambiar de canal.
    #[test]
    fn radiotap_channel_is_parsed() {
        // present = CHANNEL (bit 3); campo en offset 8 (ya alineado a 2).
        let mut hdr = vec![0, 0, 12, 0, 0x08, 0, 0, 0];
        hdr.extend_from_slice(&2412u16.to_le_bytes());
        hdr.extend_from_slice(&0u16.to_le_bytes());
        assert_eq!(radiotap_channel(&hdr), Some(2412));
        // Sin CHANNEL en el present bitmap -> None.
        let hdr2 = vec![0, 0, 8, 0, 0x00, 0, 0, 0];
        assert_eq!(radiotap_channel(&hdr2), None);
        // it_len mentiroso -> None (no se inventa un canal).
        assert_eq!(radiotap_channel(&[0, 0, 40, 0, 0x08, 0, 0, 0]), None);
    }

    #[test]
    fn frames_from_other_channel_do_not_count() {
        let ap = [0x44, 0xd4, 0x54, 0xbc, 0xde, 0xf6];
        let sta = [0x00, 0xc0, 0xca, 0x59, 0xa7, 0xd8];
        // pcap DLT 127 con radiotap que declara CH36 (5180 MHz).
        let mut pcap = pcap_header(127);
        for _ in 0..5 {
            let mut frame = vec![0u8; 24];
            frame[0] = 0x08;
            frame[1] = 0x01; // ToDS: STA -> AP
            frame[4..10].copy_from_slice(&ap);
            frame[10..16].copy_from_slice(&sta);
            frame[16..22].copy_from_slice(&ap);
            let rt = radiotap_with_channel(5180);
            let incl = (frame.len() + rt.len()) as u32;
            pcap.extend_from_slice(&[0,0,0,0,0,0,0,0]);
            pcap.extend_from_slice(&incl.to_le_bytes());
            pcap.extend_from_slice(&incl.to_le_bytes());
            pcap.extend_from_slice(&rt);
            pcap.extend_from_slice(&frame);
        }
        // Pedimos 2,4 GHz: las tramas son de 5 GHz -> NO son medida de ese canal.
        let st24 = clients_by_bssid_from_pcap(&pcap, &[ap], 3, Some(2412));
        assert_eq!(st24.frames_on_freq, 0);
        assert_eq!(st24.off_channel, 5);
        assert_eq!(st24.per_bssid.get("44:D4:54:BC:DE:F6"), Some(&vec![]));
        // Pedimos el canal real: ahora sí cuenta.
        let st5 = clients_by_bssid_from_pcap(&pcap, &[ap], 3, Some(5180));
        assert_eq!(st5.frames_on_freq, 5);
        assert_eq!(st5.off_channel, 0);
        assert_eq!(st5.per_bssid.get("44:D4:54:BC:DE:F6"), Some(&vec!["00:C0:CA:59:A7:D8".to_string()]));
    }

    #[test]
    fn channel_freq_roundtrip() {
        for ch in 1u16..=14 {
            let f = channel_to_freq_mhz(ch).unwrap();
            assert_eq!(freq_to_channel(f), Some(ch as u8), "CH{ch} -> {f} MHz");
        }
        for ch in 36u16..=177 {
            if let Some(f) = channel_to_freq_mhz(ch) {
                assert_eq!(freq_to_channel(f), Some(ch as u8), "CH{ch} -> {f} MHz");
            }
        }
        assert_eq!(channel_to_freq_mhz(0), None);
        assert_eq!(freq_to_channel(0), None);
    }
}
