#!/usr/bin/env python3
"""eapol_to_22000.py - Extrae pares EAPOL M1+M2 de un pcap (Radiotap 802.11)
y emite lineas hashcat WPA*02* (.22000).

Formato WPA*02*MIC*MAC_AP*MAC_STA*ESSID_HEX*ANONCE*EAPOL*MSGPAIR
  EAPOL = trama EAPOL-Key completa con el campo MIC puesto a ceros.
  msgpair 0 = M1+M2 en orden.
"""
import struct
import sys

SNAP = bytes.fromhex("aaaa03") + bytes(3) + bytes.fromhex("888e")


def parse_eapol(frame):
    """frame = 802.11 completo. Devuelve (sa, da, eapol_bytes) o None."""
    if len(frame) < 24:
        return None
    fc = struct.unpack("<H", frame[0:2])[0]
    typ = (fc >> 2) & 3
    if typ != 2:  # solo data
        return None
    hdr_len = 24
    if fc & 0x0080:  # QoS
        hdr_len += 2
    if fc & 0x8000:  # Order/HT control
        hdr_len += 4
    # 802.11: DA@4=addr1, SA@10=addr2 siempre; addr3=BSSID/destino-final.
    da = frame[4:10]
    sa = frame[10:16]
    body = frame[hdr_len:]
    idx = body.find(SNAP)
    if idx < 0:
        idx = body.find(bytes.fromhex("888e"))
        if idx < 0:
            return None
        eapol = body[idx - 4:] if idx >= 4 else body[idx:]
        if len(eapol) < 4 or eapol[1] != 3:
            return None
        return (sa, da, eapol)
    eapol = body[idx + len(SNAP):]
    if len(eapol) < 4 or eapol[1] != 3:
        return None
    eapol_len = struct.unpack(">H", eapol[2:4])[0]
    eapol = eapol[:4 + eapol_len]
    return (sa, da, eapol)


def parse_key(eapol):
    """Devuelve dict del EAPOL-Key (802.1X hdr + key desc)."""
    if len(eapol) < 4:
        return None
    ver, typ, klen = eapol[0], eapol[1], struct.unpack(">H", eapol[2:4])[0]
    if typ != 3:
        return None
    k = eapol[4:]
    if len(k) < 95:
        return None
    kdesc = k[0]
    keyinfo = struct.unpack(">H", k[1:3])[0]
    keylen = struct.unpack(">H", k[3:5])[0]
    replay = k[5:13]
    nonce = k[13:45]
    iv = k[45:61]
    rsc = k[61:69]
    kid = k[69:77]
    mic = k[77:93]
    dlen = struct.unpack(">H", k[93:95])[0]
    data = k[95:95 + dlen]
    return {
        "kdesc": kdesc, "keyinfo": keyinfo, "keylen": keylen, "replay": replay,
        "nonce": nonce, "mic": mic, "data": data, "raw": eapol,
    }


def main():
    pcap = sys.argv[1]
    ssid = (sys.argv[2].encode() if len(sys.argv) > 2 else b"").hex()

    raw = open(pcap, "rb").read()
    magic = struct.unpack("<I", raw[0:4])[0]
    endian = "<" if magic == 0xA1B2C3D4 else ">"
    off = 24
    msgs = []  # (sa, da, keyinfo, replay, nonce, mic, eapol_full)
    while off + 16 <= len(raw):
        ts, tu, incl, orig = struct.unpack(endian + "IIII", raw[off:off + 16])
        off += 16
        d = raw[off:off + incl]
        off += incl
        # Radiotap: longitud en bytes 2-3
        rt = struct.unpack("<H", d[2:4])[0] if len(d) >= 4 else 0
        frame = d[rt:] if rt <= len(d) else d
        r = parse_eapol(frame)
        if not r:
            continue
        sa, da, eapol = r
        k = parse_key(eapol)
        if not k:
            continue
        msgs.append((sa, da, k["keyinfo"], k["replay"], k["nonce"], k["mic"], k["raw"]))

    out = []
    # Agrupa por (AP, STA, replay M1) y busca M2 que siga a un M1
    for i, m in enumerate(msgs):
        sa, da, keyinfo, replay, nonce, mic, eapol = m
        is_m2 = bool(keyinfo & 0x0100) and not bool(keyinfo & 0x0080)  # MIC + pairwise, no key-ack
        if not is_m2:
            continue
        # M2: SA=cliente, DA=AP
        mac_sta, mac_ap = sa, da
        anonce = None
        for j in range(len(msgs)):
            sa1, da1, ki1, rep1, non1, mic1, _ = msgs[j]
            if ki1 & 0x0080 and not (ki1 & 0x0100) and sa1 == mac_ap and da1 == mac_sta and rep1 == replay:
                anonce = non1
                break
        if anonce is None:
            # cae a cualquier M1 del mismo AP hacia el mismo cliente
            for sa1, da1, ki1, rep1, non1, mic1, _ in msgs:
                if ki1 & 0x0080 and not (ki1 & 0x0100) and sa1 == mac_ap and da1 == mac_sta:
                    anonce = non1
                    break
        if anonce is None:
            continue
        # EAPOL con MIC puesta a ceros
        e = bytearray(eapol)
        # localizar MIC (mismo offset que parse_key: eapol[4+77 .. +93])
        e[4 + 77:4 + 93] = bytes(16)
        line = "WPA*02*{mic}*{ap}*{sta}*{essid}*{anonce}*{eapol}*{msgpair}".format(
            mic=mic.hex(), ap=mac_ap.hex(), sta=mac_sta.hex(), essid=ssid,
            anonce=anonce.hex(), eapol=e.hex(), msgpair="00")
        out.append(line)

    seen = set()
    for line in out:
        if line not in seen:
            seen.add(line)
            print(line)
    print(f"# {len(msgs)} EAPOL-key, {len(seen)} lineas emitidas", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())
