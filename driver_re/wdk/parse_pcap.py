import struct, sys, collections

path = sys.argv[1] if len(sys.argv) > 1 else r'C:\Users\INdaHouse\AppData\Local\Temp\opencode\wdk\cap_fmt.pcap'
target = bytes.fromhex('deadbeef1337')
with open(path, 'rb') as f:
    gh = f.read(24)
    magic = gh[:4]
    endian = '<' if magic in (b'\xd4\xc3\xb2\xa1', b'\x4d\x3c\xb2\xa1') else '>'
    records = []
    while True:
        ph = f.read(16)
        if len(ph) < 16: break
        ts_s, ts_u, cap, orig = struct.unpack(endian + 'IIII', ph)
        data = f.read(cap)
        if len(data) < cap: break
        records.append(data)

stats = collections.Counter()
hits = []
for data in records:
    if len(data) < 8: continue
    rt_len = struct.unpack('<H', data[2:4])[0]
    if rt_len > len(data): continue
    b = data[rt_len:]
    if len(b) < 24: continue
    fc = struct.unpack('<H', b[0:2])[0]
    typ = (fc >> 2) & 3
    sub = (fc >> 4) & 15
    da, sa, bssid = b[4:10], b[10:16], b[16:22]
    key = (typ, sub)
    stats[key] += 1
    if sa == target or bssid == target or da == target:
        ssid = ''
        if typ == 0 and sub == 8 and len(b) > 38:
            p = 38
            while p + 2 <= len(b):
                iid, ln = b[p], b[p+1]
                if iid == 0 and 0 < ln <= 32 and p+2+ln <= len(b):
                    ssid = b[p+2:p+2+ln].decode('utf-8', 'replace'); break
                if ln == 0: break
                p += 2 + ln
        hits.append((typ, sub, da.hex(':'), sa.hex(':'), bssid.hex(':'), ssid, len(b)))

print('records', len(records), 'dlt127 radiotap')
print('tipos', dict(stats))
print('HITS', len(hits))
for h in hits[:40]:
    print('typ=%d sub=%d DA=%s SA=%s BSSID=%s SSID=%r len=%d' % h)
