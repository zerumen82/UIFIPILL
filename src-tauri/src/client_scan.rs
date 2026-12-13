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

/// Resultado de una pasada del pcap para un canal (E0-36).
#[derive(Debug, Clone, Default)]
pub struct ChannelScanStats {
    /// BSSID -> MACs que superan `min_frames`.
    pub per_bssid: std::collections::HashMap<String, Vec<String>>,
    /// Tramas del canal pedido (o todas si el pcap no trae radiotap).
    pub frames_on_freq: usize,
    /// Tramas de OTRO canal segun el radiotap: la radio no estaba donde se pidio.
    pub off_channel: usize,
}

/// Fusiona una entrada WPS en la lista por BSSID (mismo criterio que el
/// parser DLT105 de usb_raw: rellena huecos, OR en locked/registrar).
fn merge_wps_entry(list: &mut Vec<crate::commands::WashEntry>, e: crate::commands::WashEntry) {
    if let Some(idx) = list.iter().position(|x| x.bssid == e.bssid) {
        if list[idx].essid.is_empty() { list[idx].essid = e.essid; }
        if list[idx].channel.is_none() { list[idx].channel = e.channel; }
        if list[idx].wps_version.is_empty() { list[idx].wps_version = e.wps_version; }
        if list[idx].wps_config_methods.is_none() { list[idx].wps_config_methods = e.wps_config_methods; }
        if list[idx].wps_password_id.is_none() { list[idx].wps_password_id = e.wps_password_id; }
        if list[idx].wps_state.is_none() { list[idx].wps_state = e.wps_state; }
        list[idx].wps_selected_registrar |= e.wps_selected_registrar;
        list[idx].wps_locked |= e.wps_locked;
    } else {
        list.push(e);
    }
}

/// WPS + BSSIDs vistos en un pcap de la ruta monitor (DLT127 radiotap, vía
/// walk_pcap). 1.0.114: antes la ruta monitor no parseaba WPS (solo la AIC
/// DLT105) y con RT73 enchufada la app perdía la detección WPS de la
/// medición automática, medido 2026-12-11 22:53.
fn wps_from_monitor_bytes(bytes: &[u8]) -> (Vec<crate::commands::WashEntry>, Vec<String>) {
    let mut entries: Vec<crate::commands::WashEntry> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let _ = walk_pcap(bytes, |w, _chan| {
        if w.len() < 36 { return; }
        let fc = u16::from_le_bytes([w[0], w[1]]);
        if (fc >> 2) & 3 != 0 { return; }
        let sub = (fc >> 4) & 15;
        if sub != 8 && sub != 5 { return; }
        let bssid = mac_str(&w[16..22]);
        if !seen.contains(&bssid) { seen.push(bssid); }
        if let Some(e) = crate::usb_raw::wps_entry_from_beacon(w) {
            merge_wps_entry(&mut entries, e);
        }
    });
    (entries, seen)
}

/// BSSIDs realmente vistos en beacon/probe-response en la frecuencia pedida.
/// `sampled` por frecuencia no implica `sampled` por BSSID (F1 cont.88).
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
fn radio_types_have_5ghz(line: &str) -> bool {
    line.split_whitespace().any(|t| t.trim() == "802.11a")
}

/// Valor de una línea `Etiqueta : valor` (ES/EN) si empieza por `labels`.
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

/// Salida de netsh con timeout (8 s), en un hilo bloqueante para no detener
/// el runtime async. 1.0.120.
async fn netsh_text(args: &[&str]) -> Option<String> {
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let join = tauri::async_runtime::spawn_blocking(move || {
        let out = std::process::Command::new("netsh").args(&args).output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    });
    match tokio::time::timeout(std::time::Duration::from_secs(8), join).await {
        Ok(Ok(v)) => v,
        _ => None,
    }
}

/// Banda real del adaptador de monitor para un GUID de la UI.
/// `None` = no se pudo determinar (se intentan todos los canales).
async fn monitor_supports_5ghz(iface_guid: &str) -> Option<bool> {
    let text = netsh_text(&["wlan", "show", "interfaces"]).await?;
    let name = iface_name_for_guid(&text, iface_guid)?;
    let drivers = netsh_text(&["wlan", "show", "drivers"]).await?;
    adapter_has_5ghz_for_name(&drivers, &name)
}

/// 1.0.120: ¿ese canal cuenta como medido? Solo si se oyó un AP del canal
/// (beacon/probe-resp) o un cliente suyo. «Hay tramas» NO basta: medido
/// 2026-12-13, la RT73 en CH36 entregaba tráfico de 2,4 GHz y el canal se
/// daba por medido en falso (29 redes quedaban «no medidas» sin explicación).
fn channel_counts_as_sampled(
    seen_aps: &[String],
    per_bssid: &std::collections::HashMap<String, Vec<String>>,
) -> bool {
    // `per_bssid` trae una entrada por AP pedido aunque no haya clientes:
    // hay que mirar si ALGUNA lista tiene clientes, no si el mapa está vacío.
    !seen_aps.is_empty() || per_bssid.values().any(|v| !v.is_empty())
}

/// Recuento de clientes para VARIOS BSSID en una sola pasada del pcap
/// (E0-35: columna «Clientes» de la tabla de escaneo). El canal de cada AP ya
/// lo elige el llamador; aqui solo se atribuye cada trama a su BSSID.
/// `freq` = canal pedido (MHz). Si el pcap trae radiotap y una trama es de
/// otro canal, NO se cuenta como medida de este (E0-36: evita el falso «0»).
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

fn parse_mac(s: &str) -> Option<[u8; 6]> {
    let parts: Vec<&str> = s.trim().split(':').collect();
    if parts.len() != 6 { return None; }
    let mut out = [0u8; 6];
    for (i, p) in parts.iter().enumerate() {
        out[i] = u8::from_str_radix(p, 16).ok()?;
    }
    Some(out)
}

/// Canal Wi-Fi -> frecuencia (MHz). Sin tablas hardcodeadas de canales.
fn channel_to_freq_mhz(ch: u16) -> Option<u16> {
    match ch {
        1..=13 => Some(2407 + ch * 5),
        14 => Some(2484),
        32..=177 => Some(5000 + ch * 5),
        _ => None,
    }
}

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

// ── E0-35: recuento pasivo de clientes para TODAS las redes del escaneo ──────

#[derive(Debug, Clone, Serialize)]
pub struct BssidClientList {
    pub bssid: String,
    pub clients: Vec<String>,
}

/// Red que NO se pudo medir, con el motivo (E0-36). La UI la deja en «–».
#[derive(Debug, Clone, Serialize)]
pub struct SkippedBssid {
    pub bssid: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScanClientsAllResult {
    pub success: bool,
    pub message: String,
    /// "monitor" (Npcap, sin UAC), "aic" (WinUSB, un UAC) o "none".
    pub route: String,
    pub seconds_per_freq: u64,
    /// Frecuencias realmente muestreadas (no las pedidas que fallaron).
    pub freqs: Vec<u16>,
    pub packets: u64,
    pub pcap: String,
    /// Evidencia de cada canal medido (E0-36; `pcap` = el ultimo).
    pub pcaps: Vec<String>,
    pub per_network: Vec<BssidClientList>,
    /// WPS detectado en la MISMA captura pasiva (IE WPS en beacons). Ambas
    /// rutas (AIC DLT105 y monitor DLT127): sin segunda sesión (1.0.114).
    pub wps: Vec<crate::commands::WashEntry>,
    /// BSSIDs vistos (beacon/probe-resp) en la captura AIC: los que estén aquí
    /// y no en `wps` son «sin WPS medido», no «no medido» (cont. 71).
    pub wps_seen: Vec<String>,
    /// Redes sin medir y por que (canal no sintonizable, 0 tramas, limite...).
    pub skipped: Vec<SkippedBssid>,
    pub restored_vendor: bool,
    /// true = el usuario pidio detener; el resultado es parcial pero real.
    pub cancelled: bool,
}

fn merge_counts(
    acc: &mut std::collections::HashMap<String, std::collections::HashSet<String>>,
    part: std::collections::HashMap<String, Vec<String>>,
) {
    for (k, v) in part {
        acc.entry(k).or_default().extend(v);
    }
}

// ── E0-36: progreso y cancelacion del recuento ──────────────────────────────

static CLIENTS_CANCEL: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn clients_cancel_requested() -> bool {
    CLIENTS_CANCEL.load(std::sync::atomic::Ordering::SeqCst)
}

/// Pide detener el recuento en curso al terminar el canal actual.
#[tauri::command]
pub fn clients_scan_cancel() -> bool {
    CLIENTS_CANCEL.store(true, std::sync::atomic::Ordering::SeqCst);
    true
}

#[derive(Clone, Serialize)]
struct ClientsProgress {
    phase: String,
    route: String,
    channel: Option<u8>,
    freq: Option<u16>,
    done: usize,
    total: usize,
    message: String,
}

// Firma cohesiva de emisión de progreso: agruparla en un struct solo añadiría
// ruido en las 7 ramas que emiten (canal fallido, vacío, AIC, done...).
#[allow(clippy::too_many_arguments)]
fn emit_progress(
    app: &tauri::AppHandle,
    phase: &str,
    route: &str,
    ch: Option<u8>,
    freq: Option<u16>,
    done: usize,
    total: usize,
    message: String,
) {
    let p = ClientsProgress {
        phase: phase.into(), route: route.into(), channel: ch, freq,
        done, total, message,
    };
    let _ = tauri::Emitter::emit(app, "clients-progress", p);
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

fn sampled_shown_count(sampled: &[u16], freqs: &[u16]) -> usize {
    sampled.iter().filter(|f| freqs.contains(f)).count()
}

/// Redes no medidas con su motivo (E0-36). Sin esto la UI solo podia decir «–».
/// 1.0.120: el motivo por defecto ya no culpa siempre al límite de canales;
/// distingue «fuera del presupuesto», «antena solo 2,4 GHz» y «canal sí
/// muestreado pero este AP no emitió en la ventana».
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

/// Cuenta clientes vistos (cota inferior) para varias redes en UNA pasada
/// pasiva. Ruta monitor Npcap si la UI pasa `iface_guid`; si no (o si NO se
/// pudo medir ningun canal) ruta AIC8800D80 por WinUSB (`aic_fw monmulti`, un
/// solo UAC). NUNCA transmite ni inventa: un canal que la radio no sintonizo o
/// que no entrego tramas queda en `skipped[]` (la UI lo pinta «–» con motivo),
/// nunca como «0 clientes» (E0-36).
#[tauri::command]
pub async fn scan_clients_all(
    app: tauri::AppHandle,
    bssids: Vec<String>,
    channels: Vec<u16>,
    iface_guid: Option<String>,
    seconds_per_freq: Option<u64>,
    min_frames: Option<u32>,
) -> ScanClientsAllResult {
    CLIENTS_CANCEL.store(false, std::sync::atomic::Ordering::SeqCst);
    let secs = seconds_per_freq
        .unwrap_or_else(|| crate::lab_config::num("clientsScan.secondsPerFreq", 6))
        .clamp(1, 30);
    let min_frames = min_frames
        .unwrap_or_else(|| crate::lab_config::num("clientsScan.minFrames", 3) as u32)
        .max(1) as usize;
    let max_freqs = crate::lab_config::num("clientsScan.maxFreqs", 8).clamp(1, 32) as usize;

    let empty_result = |m: String| ScanClientsAllResult {
        success: false, message: m, route: "none".into(), seconds_per_freq: secs,
        freqs: vec![], packets: 0, pcap: String::new(), pcaps: vec![],
        per_network: vec![], wps: vec![], wps_seen: vec![], skipped: vec![], restored_vendor: true, cancelled: false,
    };

    // BSSID + canal válidos (los canales vienen en paralelo a los BSSID).
    let mut pairs: Vec<([u8; 6], u16, String)> = Vec::new();
    for (i, b) in bssids.iter().enumerate() {
        let Some(ap) = parse_mac(b) else { continue };
        let ch = channels.get(i).copied().unwrap_or(0);
        let Some(freq) = channel_to_freq_mhz(ch) else { continue };
        pairs.push((ap, freq, mac_str(&ap)));
    }
    if pairs.is_empty() { return empty_result("❌ sin BSSID/canal válidos para medir clientes".into()); }

    // Frecuencias únicas en el orden recibido (la UI las ordena por señal).
    let mut freqs: Vec<u16> = Vec::new();
    for (_, f, _) in &pairs {
        if !freqs.contains(f) { freqs.push(*f); }
        if freqs.len() >= max_freqs { break; }
    }

    let mut acc: std::collections::HashMap<String, std::collections::HashSet<String>> =
        std::collections::HashMap::new();
    let mut freq_reason: std::collections::HashMap<u16, String> = std::collections::HashMap::new();
    let mut sampled: Vec<u16> = Vec::new();
    // F1 cont.88: `sampled` por frecuencia NO implica que cada BSSID del
    // canal haya sido visto/muestreado. `sampled_bssids` es la clave real.
    let mut sampled_bssids: Vec<String> = Vec::new();
    let mut packets = 0u64;
    let mut route = String::new();
    let mut aic_ok = true;
    let mut pcap_path = String::new();
    let mut pcaps: Vec<String> = Vec::new();
    let mut restored_vendor = true;
    let mut cancelled = false;
    let mut notes: Vec<String> = Vec::new();
    let mut wps_found: Vec<crate::commands::WashEntry> = Vec::new();
    let mut wps_seen_found: Vec<String> = Vec::new();

    // 1.0.120: banda real del adaptador de monitor (netsh). Una radio solo
    // 2,4 GHz (RT73: 802.11b/g) acepta el OID de canal 5 GHz pero sigue
    // sintonizada en 2,4 GHz; antes se gastaban `secs` por canal y se
    // contaban como medidos con tráfico ajeno (medido 2026-12-13).
    let monitor_5ghz = match iface_guid.as_deref().map(str::trim).filter(|g| !g.is_empty()) {
        Some(g) => monitor_supports_5ghz(g).await,
        None => None,
    };

    // Ruta 1: adaptador monitor Npcap (sin UAC).
    if let Some(guid) = iface_guid.as_deref().map(str::trim).filter(|g| !g.is_empty()) {
        let first_allowed = freqs.iter()
            .find(|f| monitor_5ghz != Some(false) || **f < 5000)
            .copied()
            .unwrap_or(freqs[0]);
        let first_ch = freq_to_channel(first_allowed).unwrap_or(1);
        let act = crate::monitor_mode::activate_monitor(guid.to_string(), Some(first_ch)).await;
        if act.success {
            route = "monitor".into();
            let dir = std::env::temp_dir().join("uifipill");
            let _ = std::fs::create_dir_all(&dir);
            let total = freqs.len();
            let mut done = 0usize;
            for f in &freqs {
                if clients_cancel_requested() { cancelled = true; break; }
                let Some(ch) = freq_to_channel(*f) else { continue; };
                if monitor_5ghz == Some(false) && *f >= 5000 {
                    // No se pierden `secs` en un canal que esta radio no puede
                    // sintonizar; lo cubre la pasada AIC (dual-band).
                    done += 1;
                    let why = format!("CH{ch}: el adaptador de monitor es solo 2,4 GHz; se omite aquí (ruta AIC)");
                    notes.push(why.clone());
                    freq_reason.entry(*f).or_insert(why);
                    emit_progress(&app, "channel-skipped", "monitor", Some(ch), Some(*f), done, total,
                        format!("CH{ch}: omitido (antena 2,4 GHz)"));
                    continue;
                }
                emit_progress(&app, "capturing", "monitor", Some(ch), Some(*f), done, total,
                    format!("CH{ch} ({f} MHz): capturando {secs} s… ({}/{total})", done + 1));
                // E0-36: si el driver NO acepta el canal, la captura seria de
                // otro canal. Antes se marcaba como medida (falso «0»).
                let ch_res = crate::monitor_mode::set_monitor_channel(guid.to_string(), ch).await;
                if !ch_res.success {
                    let why = format!("CH{ch}: no se pudo fijar el canal ({})", ch_res.message);
                    notes.push(why.clone());
                    freq_reason.insert(*f, why);
                    done += 1;
                    emit_progress(&app, "channel-failed", "monitor", Some(ch), Some(*f), done, total,
                        format!("CH{ch}: canal no sintonizable"));
                    continue;
                }
                let path = dir.join(format!("clients_ch{ch}.pcap"));
                let cap = crate::capture::native_capture(
                    guid.to_string(), Some(secs), Some(path.to_string_lossy().into_owned())).await;
                done += 1;
                if !cap.success {
                    let why = format!("CH{ch}: {}", cap.message);
                    notes.push(why.clone());
                    freq_reason.insert(*f, why);
                    emit_progress(&app, "channel-failed", "monitor", Some(ch), Some(*f), done, total,
                        format!("CH{ch}: captura fallida"));
                    continue;
                }
                let aps: Vec<[u8; 6]> = pairs.iter().filter(|(_, pf, _)| pf == f).map(|(a, _, _)| *a).collect();
                match std::fs::read(&cap.output_file) {
                    Ok(bytes) => {
                        let st = clients_by_bssid_from_pcap(&bytes, &aps, min_frames, Some(*f));
                        if st.frames_on_freq > 0 {
                            packets += st.frames_on_freq as u64;
                        }
                        // 1.0.120: un canal cuenta como medido solo si se oyó
                        // un AP de ese canal (beacon/probe-resp) o un cliente
                        // suyo. Antes bastaba «hay tramas»: en CH36 con la RT73
                        // llegaban tramas de 2,4 GHz y el canal se daba por
                        // medido en falso.
                        let seen = seen_aps_from_pcap(&bytes, &aps, Some(*f));
                        let verified = channel_counts_as_sampled(&seen, &st.per_bssid);
                        if verified {
                            merge_counts(&mut acc, st.per_bssid);
                            sampled.push(*f);
                            for k in seen {
                                if !sampled_bssids.contains(&k) { sampled_bssids.push(k); }
                            }
                            pcaps.push(cap.output_file.clone());
                            pcap_path = cap.output_file;
                            // 1.0.114: WPS también en ruta monitor, del mismo
                            // pcap ya capturado (sin segunda sesión).
                            let (wps_e, wps_seen_e) = wps_from_monitor_bytes(&bytes);
                            for e in wps_e { merge_wps_entry(&mut wps_found, e); }
                            for s in wps_seen_e {
                                if !wps_seen_found.contains(&s) { wps_seen_found.push(s); }
                            }
                            emit_progress(&app, "channel-done", "monitor", Some(ch), Some(*f), done, total,
                                format!("CH{ch}: {} tramas", st.frames_on_freq));
                        } else {
                            let why = if st.off_channel > 0 {
                                format!("CH{ch}: la radio quedo en otro canal ({} tramas ajenas, 0 en {f} MHz)", st.off_channel)
                            } else if st.frames_on_freq > 0 {
                                format!("CH{ch}: {} tramas pero ningún AP de este canal (radio sin sintonizar; p. ej. 5 GHz en un adaptador 2,4 GHz)", st.frames_on_freq)
                            } else {
                                format!("CH{ch}: 0 tramas en {secs} s (sin trafico o canal no sintonizable)")
                            };
                            notes.push(why.clone());
                            freq_reason.insert(*f, why);
                            emit_progress(&app, "channel-empty", "monitor", Some(ch), Some(*f), done, total,
                                format!("CH{ch}: sin AP del canal"));
                        }
                    }
                    Err(e) => {
                        let why = format!("CH{ch}: no se pudo leer el pcap: {e}");
                        notes.push(why.clone());
                        freq_reason.insert(*f, why);
                    }
                }
            }
            // Deja la radio como estaba para que el siguiente scan netsh funcione.
            let _ = crate::monitor_mode::restore_managed(guid.to_string()).await;
        } else {
            notes.push(format!("monitor no disponible: {}", act.message));
        }
    }

    // Ruta 2: AIC8800D80 por WinUSB. 1.0.120: no siempre TODOS los canales.
    // - ningún canal muestreado -> todos;
    // - canales que la radio monitor no pudo (p. ej. 5 GHz en la RT73) ->
    //   solo esos;
    // - E0-45: canales SÍ muestreados por la monitor pero con 0 clientes en
    //   sus APs -> también (su captura es escasa: 17–41 tramas/canal medidas
    //   2026-12-13; el 0 puede ser falta de escucha). Solo se prescinde si
    //   todo está muestreado y cada frecuencia aportó algún cliente.
    // Los resultados se fusionan con la ruta monitor.
    let freqs_with_clients: Vec<u16> = {
        let mut v: Vec<u16> = Vec::new();
        for (_, f, key) in &pairs {
            if acc.get(key).map(|s| !s.is_empty()).unwrap_or(false) && !v.contains(f) {
                v.push(*f);
            }
        }
        v
    };
    let had_monitor = !sampled.is_empty();
    if let Some(aic_freqs) = aic_freqs_plan(&sampled, &freqs, &freqs_with_clients, cancelled) {
        emit_progress(&app, "aic", "aic", None, None, 0, 1,
            format!("Captura AIC por WinUSB para {} canal(es) sin medir (un UAC)…", aic_freqs.len()));
        let freq_arg = aic_freqs.iter().map(|f| f.to_string()).collect::<Vec<_>>().join(",");
        let r = crate::usb_raw::aic_mon_capture(freq_arg, Some(secs), None).await;
        if r.success || !r.pcap.is_empty() {
            route = if had_monitor { "monitor+aic".into() } else { "aic".into() };
            restored_vendor = r.restored_vendor;
            aic_ok = r.success;
            let aps: Vec<[u8; 6]> = pairs.iter().map(|(a, _, _)| *a).collect();
            match std::fs::read(&r.pcap) {
                Ok(bytes) => {
                    let st = clients_by_bssid_from_pcap(&bytes, &aps, min_frames, None);
                    // WPS en la MISMA sesión pasiva (sin segundo rebind): IE
                    // WPS parseado de los beacons ya capturados (cont. 70).
                    // 1.0.117: fusionar (en fallback puede haber ya WPS
                    // de la ruta monitor); sin monitor previo equivale a asignar.
                    for e in crate::usb_raw::parse_wps_from_raw_dlt105_pcap(&bytes) {
                        merge_wps_entry(&mut wps_found, e);
                    }
                    for s in crate::usb_raw::seen_bssids_from_raw_dlt105_pcap(&bytes) {
                        if !wps_seen_found.contains(&s) { wps_seen_found.push(s); }
                    }
                    packets += st.frames_on_freq as u64;
                    if st.frames_on_freq > 0 {
                        merge_counts(&mut acc, st.per_bssid);
                        // Honestidad por frecuencia (cont. 84): en DLT105 no hay
                        // radiotap/canal por trama; solo se marca muestreada la
                        // frecuencia de un AP VISTO (beacon/probe) en el pcap.
                        // Antes cualquier trama marcaba TODAS como muestreadas
                        // (falsos «0 clientes» en canales ni sintonizados).
                        let seen: std::collections::HashSet<&str> =
                            wps_seen_found.iter().map(|s| s.as_str()).collect();
                        for (_, f, key) in &pairs {
                            if seen.contains(key.as_str()) {
                                let k = key.to_uppercase();
                                if !sampled_bssids.contains(&k) { sampled_bssids.push(k); }
                                if !sampled.contains(f) { sampled.push(*f); }
                            } else {
                                freq_reason.entry(*f).or_insert_with(|| {
                                    format!("AIC: AP {} no visto en {} MHz en la ventana (0 beacons)", key, f)
                                });
                            }
                        }
                        pcaps.push(r.pcap.clone());
                        pcap_path = r.pcap.clone();
                        if sampled.is_empty() {
                            notes.push("AIC: tramas en el pcap pero ningún AP del escaneo visto en su frecuencia".into());
                        }
                    } else {
                        for f in &freqs {
                            freq_reason.entry(*f).or_insert_with(|| "AIC: 0 tramas en la ventana".into());
                        }
                        notes.push("AIC: pcap sin tramas (0 en la ventana)".into());
                    }
                }
                Err(e) => {
                    for f in &freqs { freq_reason.insert(*f, format!("AIC: pcap ilegible: {e}")); }
                    notes.push(format!("AIC: no se pudo leer {}: {e}", r.pcap));
                }
            }
            if !r.success { notes.push(r.message); }
        } else {
            for f in &freqs { freq_reason.insert(*f, r.message.clone()); }
            notes.push(r.message);
        }
        if clients_cancel_requested() { cancelled = true; }
    }

    if sampled.is_empty() && route.is_empty() {
        let skipped = build_skipped(&pairs, &sampled_bssids, &freq_reason, max_freqs, &freqs, &sampled, monitor_5ghz);
        let msg = format!("❌ no se pudo medir clientes (ninguna vía). {}", notes.join(" | "));
        return ScanClientsAllResult {
            success: false, message: msg, route: "none".into(), seconds_per_freq: secs,
            freqs: vec![], packets, pcap: pcap_path, pcaps, per_network: vec![],
            wps: wps_found, wps_seen: wps_seen_found, skipped, restored_vendor, cancelled,
        };
    }

    // Orden determinista y solo redes cuyo BSSID SÍ se muestreo.
    sampled.sort_unstable();
    sampled_bssids.sort_unstable();
    let mut per_network: Vec<BssidClientList> = Vec::new();
    for (_, _f, key) in &pairs {
        let k = key.to_uppercase();
        if !sampled_bssids.contains(&k) { continue; }
        if per_network.iter().any(|x| x.bssid.eq_ignore_ascii_case(key)) { continue; }
        let mut clients: Vec<String> = acc.get(key).map(|s| s.iter().cloned().collect()).unwrap_or_default();
        clients.sort();
        per_network.push(BssidClientList { bssid: k, clients });
    }
    let skipped = build_skipped(&pairs, &sampled_bssids, &freq_reason, max_freqs, &freqs, &sampled, monitor_5ghz);

    let with_clients = per_network.iter().filter(|x| !x.clients.is_empty()).count();
    // 1.0.106: `sampled` puede superar a las pedidas (AP oído de refilón en
    // un canal adyacente en la ruta AIC): el contador visible nunca supera
    // a las pedidas (antes se leía "9/8 canales").
    let sampled_shown = sampled_shown_count(&sampled, &freqs); // 1.0.107: pedidas∩muestreadas
    let mut msg = if cancelled {
        format!("⏹️ Recuento detenido: parcial {}/{} canal(es) medidos · {} red(es), {} con clientes · ruta {route}.",
            sampled_shown, freqs.len(), per_network.len(), with_clients)
    } else if sampled.is_empty() {
        format!("⚠️ Captura pasiva sin tramas ({route}, {} canal(es), {secs} s/canal); no se puede afirmar 0 clientes.", freqs.len())
    } else {
        format!("✅ Clientes vistos (cota inferior) en {} red(es) medidas · {} con clientes · {} tramas · {}/{} canal(es) × {secs} s · ruta {route}.",
            per_network.len(), with_clients, packets, sampled_shown, freqs.len())
    };
    if !skipped.is_empty() && !cancelled {
        msg.push_str(&format!(" {} red(es) sin medir (ver motivo en la tabla).", skipped.len()));
    }
    if !notes.is_empty() { msg.push_str(&format!(" Avisos: {}.", notes.join(" | "))); }
    if !restored_vendor {
        msg.push_str(" ⚠️ CRITICAL: el driver vendor de la antena NO se restauró (sigue en WinUSB); usa «Restaurar antena».");
    }
    let success = !sampled.is_empty() && restored_vendor && aic_ok && !cancelled;
    emit_progress(&app, "done", &route, None, None, sampled_shown, freqs.len(),
        msg.clone());
    ScanClientsAllResult {
        success, message: msg, route, seconds_per_freq: secs, freqs: sampled,
        packets, pcap: pcap_path, pcaps, per_network, wps: wps_found, wps_seen: wps_seen_found, skipped, restored_vendor, cancelled,
    }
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
