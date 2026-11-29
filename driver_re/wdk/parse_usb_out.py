#!/usr/bin/env python3
"""parse_usb_out.py - Analiza un pcap de USBPcap y extrae lo que necesitamos para
replicar el TX del driver vendor (netr28ux):

  * CONTROL OUT (transfer=2, dir=OUT): peticiones vendor (bmRequest, wValue,
    wIndex, wLength) + datos -> ahi estan las escrituras de registro
    (USB_DMA_CFG, MAC_SYS_CTRL, RFCSR, BBP...).
  * BULK OUT (transfer=3, ep sin bit7): los URBs de TX reales (TXINFO+TXWI+frame).

Uso:
  python parse_usb_out.py vendor_tx.pcap [--ctrl] [--bulk] [--max N]

Formato del header USBPcap (packed, 27 bytes):
  0 headerLen(u16) 2 irpId(u64) 10 status(u32) 14 function(u16) 16 info(u8)
  17 bus(u16) 19 device(u16) 21 endpoint(u8) 22 transfer(u8) 23 dataLength(u32)
transfer: 0=iso 1=interrupt 2=control 3=bulk. info bit0 = direccion (1=IN).
Control: tras el header hay 1 byte de "stage" (0=setup,1=data,2=status).
"""
import struct
import sys

REQ_NAMES = {0x40: "OUT", 0xC0: "IN"}


def vendor_name(req_type, request):
    return f"bmReqType=0x{req_type:02x}({REQ_NAMES.get(req_type, '?')}) req=0x{request:02x}"


def main():
    path = sys.argv[1]
    want_ctrl = "--ctrl" in sys.argv
    want_bulk = "--bulk" in sys.argv
    if not (want_ctrl or want_bulk):
        want_ctrl = want_bulk = True
    maxn = 10**9
    if "--max" in sys.argv:
        maxn = int(sys.argv[sys.argv.index("--max") + 1])

    raw = open(path, "rb").read()
    magic = struct.unpack("<I", raw[0:4])[0]
    if magic == 0xA1B2C3D4:
        endian = "<"
    elif magic == 0xD4C3B2A1:
        endian = ">"
    else:
        print(f"ERROR: no es un pcap (magic=0x{magic:08x})")
        return 1
    off = 24
    n_ctrl = n_bulk_out = n_bulk_in = 0
    ctrl_seen = []      # (irpId, req, value, index, length, data)
    bulk_out = []       # bytes

    while off + 16 <= len(raw):
        ts_s, ts_u, incl, orig = struct.unpack(endian + "IIII", raw[off:off + 16])
        off += 16
        d = raw[off:off + incl]
        off += incl
        if len(d) < 27:
            continue
        hlen = struct.unpack("<H", d[0:2])[0]
        irp = struct.unpack("<Q", d[2:10])[0]
        ep = d[21]
        transfer = d[22]
        dlen = struct.unpack("<I", d[23:27])[0]
        body = d[hlen:]
        is_in = bool(d[16] & 0x01)

        if transfer == 2:  # control
            stage = body[0] if body else 0xFF
            payload = body[1:]
            if stage == 0 and len(payload) >= 8:  # setup
                bm, req, val, idx, ln = struct.unpack("<BBHHH", payload[0:8])
                n_ctrl += 1
                ctrl_seen.append([irp, bm, req, val, idx, ln, None])
            elif stage == 1 and ctrl_seen:  # data stage
                ctrl_seen[-1][6] = payload[:dlen]
        elif transfer == 3:  # bulk
            if is_in:
                n_bulk_in += 1
            else:
                n_bulk_out += 1
                bulk_out.append(body[:dlen] if dlen else body)

    print(f"# {path}")
    print(f"# control={n_ctrl}  bulk_out={n_bulk_out}  bulk_in={n_bulk_in}")

    if want_ctrl:
        # Agrupa por peticion para ver el mapa de registros que escribe el vendor
        print("\n== CONTROL OUT (peticiones vendor) ==")
        shown = 0
        for irp, bm, req, val, idx, ln, data in ctrl_seen:
            if bm == 0xC0:  # IN (lecturas)
                continue
            if shown >= maxn:
                print("  ... (corte)")
                break
            shown += 1
            ds = data.hex() if data else ""
            print(f"  {vendor_name(bm, req):40s} wValue=0x{val:04x} wIndex=0x{idx:04x} wLen={ln:4d} data={ds}")
        # Resumen de registros escritos por SINGLE_WRITE/MULTI_WRITE
        print("\n== MAPA DE ESCRITURAS (req 2/6 = SINGLE/MULTI_WRITE) ==")
        regs = {}
        for irp, bm, req, val, idx, ln, data in ctrl_seen:
            if bm != 0x40:
                continue
            if req == 2 and data and len(data) >= 4:
                regs.setdefault(val, []).append(data[:4].hex())
            elif req == 6 and data and len(data) >= 4:
                # MULTI_WRITE: wValue = direccion base, datos = N*4 bytes
                for i in range(0, len(data) - 3, 4):
                    regs.setdefault(val + i, []).append(data[i:i + 4].hex())
        interesting = [0x0208, 0x02A0, 0x1004, 0x101C, 0x1314, 0x1328, 0x1700]
        for r in sorted(regs):
            tag = " <== CLAVE" if r in interesting else ""
            vals = regs[r]
            print(f"  reg 0x{r:04x}: {len(vals):3d} escrituras, ultima=0x{vals[-1]}{tag}")

    if want_bulk:
        print(f"\n== BULK OUT (URBs de TX) ==")
        for i, p in enumerate(bulk_out[:maxn]):
            print(f"  [{i}] len={len(p)} {p.hex()}")
        if len(bulk_out) > maxn:
            print(f"  ... ({len(bulk_out) - maxn} mas)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
