# spec/05 - Integración UI / motor Linux (1.0.159+)

> Revisión 2026-12-29 (Fase A+B parcial): flujo Escanear -> Atacar **full auto (Kali-like)** con RF 100% `linux_*`.
> Crack: `linux.crackEngine=auto` intenta `aircrack-ng` en Linux (handshake/pcap) y fallback a hashcat Windows (PMKID/22000 o si falla). Sin instalar paquetes.

## Flujo automatizado vigente

```text
Atacar (1 botón, auto)
  -> preflight linux_engine_status (aborta si !ready)
  -> si WPS activo/no LOCKED (o PIN manual): 
     - Si la red tiene WPS conocido activo (`wpsIsKnownActive(bssid)`): **se va DIRECTO a captura handshake** (sin fase WPS/reaver/pixie).
     - Si hay PIN manual (`mx-pin` no vacío): fase WPS corta (reaver/bully, config).
     - Sin PIN manual y sin WPS medido: también directa a captura handshake.
       -> PSK encontrada -> wifi_connect -> fin
  -> captura handshake (linux_capture_pcap, rondas config)
  -> pcap_to_22000 (Windows/Rust)
  -> crack auto:
       1) aircrack-ng en Linux (pcap + wordlist)  [si crackEngine!=hashcat]
       2) fallback hashcat Windows (crack_plan_run_bg, bounded) [PMKID o si 1 falla]
  -> finally -> afterAttackPlan -> auto-caza Linux si aplica
```

1. **Scan:** `doScan` -> `linux_scan_networks` (+ medición diferida clientes/WPS si checkbox activo).
2. **Preflight:** `simpleAttack` exige `linux_engine_status.ready` antes de cualquier TX.
3. **WPS:** secuencia desde `config/uifipill.json` (`wps.pixieAuto`, `wps.pbcFirst`, `linux.reaverSeconds` / `bullySeconds` / `autoReaverSeconds`). PBC: mensaje honesto (reaver/bully Linux no hacen PBC). Salida completa: `logToolOutput` + `linux-output`.
4. **Auto (Kali-like):** sin selector Normal/WPS visible. Si la red tiene WPS conocido activo (`wpsIsKnownActive(bssid)`): **se va DIRECTO a captura handshake** (sin fase WPS/reaver/pixie). Sin WPS medido activo: intenta WPS primero cuando aplica; si no hay PSK -> captura + crack.
5. **Crack:** `linux.crackEngine=auto` (default). Intenta `aircrack-ng` en WSL (`uifipill-wps`, ya instalado) contra el pcap; si no hay clave / no handshake / sin wordlist / PMKID -> fallback a `crack_plan_*` (hashcat Windows). No se instalan paquetes.
6. **Logs:** evento `linux-output` + `logToolOutput` / export con `_lastToolOutput`.

## Config cableada (`config/uifipill.json`)

| Clave | Uso |
|-------|-----|
| `linux.autoReaver` | Fase WPS automática antes de captura |
| `linux.autoReaverSeconds` | Duración intentos WPS en preflight |
| `linux.reaverSeconds` / `bullySeconds` | Tiempos WPS completos |
| `linux.captureRoundSeconds.*` | Rondas `linux_capture_pcap` en `simpleAttack` |
| `linux.crackEngine` | `auto` (aircrack-ng Linux -> fallback hashcat Windows) / `hashcat` |
| `linux.crackSeconds` | Timeout aircrack-ng Linux |
| `linux.wordlist` | Wordlist para aircrack-ng (ruta Windows o WSL; vacío=auto) |
| `wps.pixieAuto` | Omite intentos Pixie si `false` |
| `wps.pbcFirst` | Log PBC no disponible en Linux; no bloquea PIN/Pixie |

## Hallazgos y estado

| # | Tema | Severidad | Estado |
|---|------|-----------|--------|
| I-01 | Crack `hashFile` en `simpleAttack` | P0 | **Corregido** cont.333 |
| I-02/I-03 | `afterAttackPlan` + auto-caza | P0 | **Corregido** cont.334 |
| I-04 | Legacy Npcap/AIC en `app.js` | P1 | **Hecho (cont.341):** 0 invokes `usb_raw_*`/`aic_*` en UI; rutas legacy neutras (stubs) y definiciones Windows sobreescritas por el IIFE Linux eliminadas. |
| I-05 | UI oculta antena / mx-client / auto-caza | P2 | **Resuelto (auto/Kali-like):** selector Normal/WPS oculto; auto-caza oculta (`ui-legacy`) y activa por defecto; sin mx-client/antena visibles; flujo de 1 botón. |
| I-06 | WPS `logToolOutput` | P2 | **Corregido** Fase A cont.336 |
| I-07 | Preflight motor Linux al Atacar | P2 | **Corregido** Fase A cont.336 |
| I-08 | Tiempos captura en config | P3 | **Corregido** Fase A cont.336 |
| I-09 | RF solo `linux_engine` | P0 | **Corregido** cont.335 |
| I-10 | Config WPS/autoReaver no leída en JS | P1 | **Corregido** Fase A cont.336 |
| I-11 | Crack en Linux (Fase B) | P2 | **Parcial (mejorado):** `linux_crack_aircrack` (aircrack-ng, sin instalar) + `linux.crackEngine/wordlist/crackSeconds`; busca wordlists comunes en WSL y acepta ruta config; fallback hashcat Windows para PMKID/fallo. Hashcat en Linux queda pendiente (requiere decisión/instalación). |

## Contrato Tauri

- `linux_crack_aircrack`: `pcapPath`, `bssid`, `wordlist?`, `seconds?` -> `{success,found,password,key_found_line,message,output,engine,wordlist}`. `success` solo es `true` si hay clave real (`KEY FOUND!`/`KEYFILE`).
- `crack_plan_preview` / `crack_plan_run_bg`: `hashFile`, `ssid`, `bssid`, `externalGenerator?`, `bounded?`.
- `crack_custom`: `hashFile`, `attack` (u8).
- `inspect_hash`: `hashPath`.

## Verificación

- `npm run lint` + `npx vite build`.
- `cargo build --release` (0 warnings).
- Manual: target WPS -> preflight WPS -> PSK o captura -> aircrack-ng -> fallback hashcat; Detener -> `linux_cancel`.
