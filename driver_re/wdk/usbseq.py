#!/usr/bin/env python3
"""usbseq.py - Lista la secuencia de eventos de un pcap USBPcap de forma legible.

Uso: python usbseq.py vendor_tx.pcap [--from N] [--count N] [--out-only]

Decodifica:
  * control: setup packet (bmRequestType, bRequest, wValue, wIndex, wLength) + data
  * bulk: endpoint y longitud, con la cabecera en hexa
"""
import struct
import sys

USBP = {
    0x00: "GET_STATUS", 0x01: "CLEAR_FEATURE", 0x03: "SET_FEATURE",
    0x05: "SET_ADDRESS", 0x06: "GET_DESCRIPTOR", 0x07: "SET_DESCRIPTOR",
    0x08: "GET_CONFIGURATION", 0x09: "SET_CONFIGURATION", 0x0A: "GET_INTERFACE",
    0x0B: "SET_INTERFACE",
}


def main():
    path = sys.argv[1]
    start = 0
    count = 400
    out_only = "--out-only" in sys.argv
    if "--from" in sys.argv:
        start = int(sys.argv[sys.argv.index("--from") + 1])
    if "--count" in sys.argv:
        count = int(sys.argv[sys.argv.index("--count") + 1])

    raw = open(path, "rb").read()
    off = 24
    ev = []
    while off + 16 <= len(raw):
        ts, tu, incl, orig = struct.unpack("<IIII", raw[off:off + 16])
        off += 16
        d = raw[off:off + incl]
        off += incl
        if len(d) < 27:
            continue
        hlen = struct.unpack("<H", d[0:2])[0]
        ep = d[21]
        tr = d[22]
        dl = struct.unpack("<I", d[23:27])[0]
        body = d[hlen:]
        data = body[:dl] if dl else body
        ev.append((ts + tu / 1e6, tr, ep, data, dl))

    t0 = ev[0][0] if ev else 0
    shown = 0
    for idx, (ts, tr, ep, data, dl) in enumerate(ev):
        if idx < start:
            continue
        if shown >= count:
            break
        shown += 1
        isin = bool(ep & 0x80)
        tag = ""
        if tr == 2:
            if len(data) >= 8 and not isin:
                bm, req, val, idx_, ln = struct.unpack("<BBHHH", data[:8])
                name = USBP.get(req, "")
                if bm & 0x80:
                    name = "VENDOR_IN"
                elif (bm & 0x60) == 0x40:
                    name = "VENDOR_OUT"
                else:
                    name = name or f"req{req}"
                tag = f"CTRL {name:12s} bm=0x{bm:02x} req=0x{req:02x} wValue=0x{val:04x} wIndex=0x{idx_:04x} wLen={ln}"
                if out_only:
                    shown -= 1
                    continue
            elif len(data) == 4:
                tag = f"CTRL data=0x{struct.unpack('<I', data)[0]:08x}"
                if out_only:
                    shown -= 1
                    continue
            else:
                tag = f"CTRL len={len(data)}"
                if out_only:
                    shown -= 1
                    continue
        elif tr == 3:
            if isin:
                if out_only:
                    shown -= 1
                    continue
                tag = f"BULK IN  len={len(data):4d} {data[:16].hex()}"
            else:
                tag = f"BULK OUT len={len(data):4d} {data[:24].hex()}"
        elif tr == 1:
            if out_only:
                shown -= 1
                continue
            tag = f"INT  IN  len={len(data):4d} {data.hex()}"
        else:
            continue
        print(f"[{idx:5d}] {ts - t0:8.3f}s ep=0x{ep:02x} {tag}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
