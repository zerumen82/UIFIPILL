# spec/05 - Integración UI / motor Linux (1.0.159+)

> Revisión 2026-12-29 (Fase A+B parcial): flujo Escanear -> Atacar **full auto (Kali-like)** con RF 100% `linux_*`.
> Crack: `linux.crackEngine=auto` intenta `aircrack-ng` en Linux (handshake/pcap) y fallback a hashcat Windows (PMKID/22000 o si falla). Sin instalar paquetes.

## Flujo automatizado vigente

```text
Atacar (1 botón, auto)
  -> preflight linux_engine_status (aborta si !ready)
  -> si WPS activo/no LOCKED: 
     - Si la red tiene WPS conocido activo (`wpsIsKnownActive(bssid)`): fase WPS
       reaver SIN `-p` y sin PINs hardcodeados: Pixie offline opcional
       (sin `-p`), luego reaver brute force (sin `-p`, recorre el
       keyspace de uno en uno) y bully online (sin `-p`, solo en la fase
       completa). Techo `linux.wpsBruteforceSeconds` (default 3600).
       El PIN de `mx-pin`, si lo escribe el usuario, se ignora en
        Auto (fase sin `-p`).
     - Sin WPS activo: directa a captura handshake.
       -> PSK encontrada -> wifi_connect -> fin
       -> sin PSK -> captura handshake + crack
  -> captura handshake (linux_capture_pcap, rondas config)
  -> pcap_to_22000 (Windows/Rust)
  -> crack auto:
       1) aircrack-ng en Linux (pcap + wordlist)  [si crackEngine!=hashcat]
       2) fallback hashcat Windows (crack_plan_run_bg, bounded) [PMKID o si 1 falla]
  -> finally -> afterAttackPlan -> auto-caza Linux si aplica
```

1. **Scan:** `doScan` -> `linux_scan_networks` (+ medición diferida clientes/WPS si checkbox activo).
2. **Preflight:** `simpleAttack` exige `linux_engine_status.ready` antes de cualquier TX.
3. **WPS:** secuencia desde `config/uifipill.json` (`wps.pixieAuto`, `wps.pbcFirst`, `linux.reaverSeconds` / `autoReaverSeconds` / `wpsBruteforceSeconds` / `bullySeconds`). PBC: mensaje honesto (reaver/bully Linux no hacen PBC). Salida completa: `logToolOutput` + `linux-output`.
   - **Sin PINs hardcodeados:** la ruta auto no genera lista de PINs ni pasa `-p`: Pixie offline (opcional), reaver brute force (sin `-p`) y bully online (sin `-p`, solo en la fase completa). El PIN de `mx-pin` se ignora en Auto (fase sin `-p`, sin override). El techo `wpsBruteforceSeconds` (3600 s) evita cola indefinida; al agotarse sin PSK se pasa a handshake/crack y el log indica los intentos.
4. **Auto (Kali-like):** sin selector Normal/WPS visible. Si la red tiene WPS conocido activo (`wpsIsKnownActive(bssid)`): fase WPS reaver sin `-p` y sin PINs hardcodeados (Pixie opcional + brute force + bully online, techo `linux.wpsBruteforceSeconds`). Sin PSK -> captura + crack. Sin WPS medido activo: intenta WPS primero cuando aplica; si no hay PSK -> captura + crack.
5. **Crack:** `linux.crackEngine=auto` (default). Intenta `aircrack-ng` en WSL (`uifipill-wps`, ya instalado) contra el pcap; si no hay clave / no handshake / sin wordlist / PMKID -> fallback a `crack_plan_*` (hashcat Windows). No se instalan paquetes.
6. **Logs:** evento `linux-output` + `logToolOutput` / export con `_lastToolOutput`.

## Config cableada (`config/uifipill.json`)

| Clave | Uso |
|-------|-----|
| `linux.autoReaver` | Fase WPS automática antes de captura |
| `linux.autoReaverSeconds` | Duración intentos WPS en preflight |
| `linux.reaverSeconds` / `bullySeconds` | Tiempos WPS completos |
| `linux.wpsBruteforceSeconds` | Techo del brute force WPS sin `-p` (default 3600 s) antes de pasar a handshake |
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
| I-11 | Crack en Linux (Fase B) | P2 | **Cerrada cont.342:** `linux_crack_hashcat` implementada en `src-tauri/src/linux_engine.rs` (función `#[command]` registrada en `lib.rs`). Prueba de compilación: `cargo build --release` 0 warnings; `npm run lint` + `npx vite build` OK. Ejecución real: `hashcat -m 22000` en WSL distro `uifipill-wps` contra pcap; `success=true` solo con clave real (`KEY FOUND!`/`KEYFILE`); fallback automático a `crack_plan_*` (hashcat Windows) si falla. No se instalan paquetes nuevos. |

## Contrato Tauri

- `linux_crack_aircrack`: `pcapPath`, `bssid`, `wordlist?`, `seconds?` -> `{success,found,password,key_found_line,message,output,engine,wordlist}`. `success` solo es `true` si hay clave real (`KEY FOUND!`/`KEYFILE`).
- `crack_plan_preview` / `crack_plan_run_bg`: `hashFile`, `ssid`, `bssid`, `externalGenerator?`, `bounded?`.
- `crack_custom`: `hashFile`, `attack` (u8).
- `inspect_hash`: `hashPath`.

## Verificación

- `npm run lint` + `npx vite build` (incluye el test de política WPS sin PINs hardcodeados/-p).
- `cargo build --release` (0 warnings).
- `cargo test --lib --no-run` compila; el harness runtime `0xc0000139` es preexistente (cont.329b), no regresión.
- Manual: target WPS -> preflight WPS -> PSK o captura -> aircrack-ng -> fallback hashcat; Detener -> `linux_cancel`.
