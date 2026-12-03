#!/usr/bin/env python3
"""Extrae escrituras de registros (MULTI_WRITE) de una captura USBPcap del
driver vendor RT3070. Sirve para saber que valores reales programa el vendor
en TX_PWR_CFG_0..4 / BBP / RFCSR, sin adivinar.

Uso: python parse_vendor_regs.py <vendor.pcap> [addr_min] [addr_max]
"""
import struct
import sys
from collections import OrderedDict


def usbpcap_packets(path):
    with open(path, 'rb') as f:
        gh = f.read(24)
        magic = struct.unpack('<I', gh[:4])[0]
        if magic not in (0xa1b2c3d4, 0xd4c3b2a1):
            raise SystemExit(f'no es pcap clasico: {magic:#x}')
        while True:
            ph = f.read(16)
            if len(ph) < 16:
                return
            _, _, cap, _ = struct.unpack('<IIII', ph)
            data = f.read(cap)
            if len(data) < cap:
                return
            yield data


def main():
    path = sys.argv[1]
    lo = int(sys.argv[2], 0) if len(sys.argv) > 2 else 0
    hi = int(sys.argv[3], 0) if len(sys.argv) > 3 else 0xFFFF
    writes = OrderedDict()
    seen = 0
    for pkt in usbpcap_packets(path):
        if len(pkt) < 27:
            continue
        hlen = struct.unpack('<H', pkt[0:2])[0]
        if hlen < 27 or hlen > len(pkt):
            continue
        endpoint = pkt[21]
        transfer = pkt[22]
        dlen = struct.unpack('<I', pkt[23:27])[0]
        body = pkt[hlen:hlen + dlen]
        # control OUT a endpoint 0
        if transfer != 2 or endpoint != 0x00 or len(body) < 8:
            continue
        bm, breq, wval, widx, wlen = struct.unpack('<BBHHH', body[:8])
        if breq != 6:  # MULTI_WRITE
            continue
        payload = body[8:]
        if len(payload) < 4:
            continue
        value = struct.unpack('<I', payload[:4])[0]
        seen += 1
        writes[widx] = (value, wlen)
    print(f'# MULTI_WRITE encontrados: {seen}, registros distintos: {len(writes)}')
    for addr in sorted(writes):
        if lo <= addr <= hi:
            val, wlen = writes[addr]
            print(f'0x{addr:04x} = 0x{val:08x}   (wlen={wlen})')
    print('\n# --- todos, orden de primera escritura ---')
    for addr, (val, wlen) in writes.items():
        print(f'0x{addr:04x} = 0x{val:08x}')


if __name__ == '__main__':
    main()
