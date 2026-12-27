<div align="center">

# 🧪 UIFIPILL

### Suite WiFi profesional para Windows · autorizado

[![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11-0078D6?logo=windows)](#requisitos)
[![Stack](https://img.shields.io/badge/stack-Rust%20%2B%20Tauri%20v2-orange?logo=tauri)](#arquitectura)
[![Frontend](https://img.shields.io/badge/frontend-Vanilla%20JS-F7DF1E?logo=javascript)](#arquitectura)
[![Version](https://img.shields.io/badge/version-1.0.150-0a7)](#instalación)
[![License](https://img.shields.io/badge/license-unspecified-lightgrey)](#licencia-y-política)
[![Scope](https://img.shields.io/badge/scope-authorized)](#política-de-uso)

**Scan · modo monitor · captura PMKID/handshake · crack hashcat · WPS nativo (asociación raw OTA; PSK pendiente del AP) · keygen · deauth AIC8800D80 (WinUSB reversible)**
**Sin éxitos simulados · restauración reversible del driver**

[Funciones](#funciones) · [Qué está medido](#qué-está-confirmado-al-aire-medido) · [Deauth AIC8800D80](#deauth-en-5-ghz-con-aic8800d80) · [Build](#build) · [Instalación](#instalación) · [Arquitectura](#arquitectura) · [Política](#política-de-uso) · [Spec SDD](#documentación)

</div>

---

## ⚠️ Uso

> **UIFIPILL es una suite de pruebas de seguridad WiFi para Windows.**
> El usuario es responsable del cumplimiento de la legislación aplicable.
> El autor no asume responsabilidad por el uso que se haga de la herramienta.

Principios del proyecto (ver `AGENTS.md`, `spec/00-PRINCIPIOS.md`):

- **Sin fakes / sin stubs / sin simulación.** Éxito = **evidencia real** (`.cracked`
  escrito por hashcat, PIN parseado, `TXDONE`, **re-asociación observada**, ping
  perdido). Binario ausente → hint accionable, nunca fallo críptico ni éxito fingido.
- **Honestidad de reporte.** Si no se observó efecto, se dice. El bit ACK del
  firmware **no** se usa como prueba.
- **Reversibilidad.** Cambios de driver (WinUSB) siempre restauran el vendor.
  **No** se hace kick `FIRMWARE(8)` en RT3070/AIC; excepción medida y documentada: `rt73_init` carga firmware RT73 con kick `FIRMWARE(8)` y restaura vendor; **no** es el kick prohibido de RT3070. **No** `aicloadfw` (excepto vendor medido `aicloadfw` para restaurar AIC antes de rebind, `aic_restore_vendor`; no como solución principal).
- **Acceso mínimo.** No se toca alimentación; no se borran paquetes de driver;
  logs a `C:\Users\Public`, nunca secretos en el repo.

---

## 🎯 Qué es

**UIFIPILL** es una suite de escritorio **Windows + Rust/Tauri v2 + JS** para
pruebas de seguridad WiFi. Frontend vanilla sin framework.

```mermaid
flowchart LR
  UI[UI Vanilla JS<br/>index.html + app.js] -->|invoke camelCase| TAURI[Backend Rust Tauri v2<br/>lib.rs · commands.rs · usb_raw.rs · ...]
  TAURI --> NPCAP[Npcap / wpcap.dll<br/>Dot11 monitor + captura]
  TAURI --> NATIVE[Binarios nativos Windows<br/>airodump · aireplay · mdk3 · reaver · wash · aircrack]
  TAURI --> USB[USB crudo WinUSB<br/>rt3070_* · aic_fw.exe]
  TAURI --> HASH[hashcat -m 22000<br/>+ conversor Rust .22000 nativo]
  USB --> RT3070[RT3070 + driver parcheado<br/>monitor + canal<br/>RX/TX WinUSB: histórico y re-medido 2026-12 (ver tabla)]
  USB --> AIC[AIC8800D80<br/>vendor aicusbwifi ↔ WinUSB reversible<br/>TX 5 GHz + deauth]
  TAURI -. opcional .-> WSL[WSL2 opcional<br/>motor dual]
```

---

## ✅ Funciones

| Área | Qué hace |
|---|---|
| **Escaneo** | `scan_wifi`, airodump nativo, fallback USB crudo; selección hereda canal/BSSID |
| **Modo monitor** | activate/restore, set channel; driver netr28ux **parcheado** (canal en monitor) |
| **Captura** | pasiva Npcap; `native_capture`; **PMKID + handshake EAPOL**; auto-convierte `.22000` |
| **Crack** | hashcat `-m 22000`, **conversor `.22000` nativo en Rust** (MIC real + ESSID); éxito = `.cracked` |
| **Ataques** | deauth/disassoc/fakeauth/arp-replay/chopchop/cafe-latte/fragment-inject; beacon-flood; rogue-AP; injection-test |
| **WPS** | wash detecta (RT73 y scan AIC). Reaver/bully no pueden inyectar en Windows (Npcap #85). E0-46 nativo en código: bucle PIN por mitades + PBC + Pixie offline (1.0.136) + recuperación offline de PIN desde M4/M6 (1.0.140; sin botón manual de Pixie offline desde 23/12) + registrador `aic_wps_registrar`/UI (1.0.138) + setup de asociación completo (1.0.139). Asociación 802.11 raw confirmada OTA (cont.208-215) y validada en el modo registrador 1.0.139 (raw assoc intento 2, status 0 con RSN genérico, cont.253); el AP responde M2D (cfg_error 0) y no concede M4/M6/M8: sin PSK real todavía. En Auto el WPS solo se lanza si la red lo anuncia activo con métodos usables y se corta sin reintentos ante M2D o falta de respuesta EAP (continúa el handshake). Éxito solo con PSK real de M8 |
| **Keygen** | routers Comtrend + Thomson |
| **USB crudo RT3070** | WinUSB: init (sin kick `FIRMWARE(8)`), scan hopping, sniff/captura, preflight canal, restore. TX/deauth: hitos medidos 2026-09/10; re-medición 2026-12 de esta unidad sin TX radiante (ver tabla y D-04) |
| **AIC8800D80** | fullmac `txdesc_api` + EP1; **TX 5 GHz**; **spoofing de SA**; **deauth 2,4/5 GHz**; rebind reversible `aicusbwifi/oem410.inf` ↔ WinUSB |
| **Motor Linux (WSL2)** | Integrado: redes/WPS/clientes/reaver (`linux_engine.rs`); AIC `a69c:8d83` default, RT73 2,4 alternativa; sin fallback automático. RF exclusivamente motor Linux (WSL2); Windows solo UI/control y crack/keygen. USB raw/AIC WinUSB/Npcap retirados; VirtualHere opcional |
| **Perfilado / WPA3 / Evil Twin** | `profiler`, `wpa3`, `eviltwin` |
| **Ataque UI** | flujo único por red, auto-attack, quick-attack, `applyHardwareGates` informativo |

---

## ✅ Qué está **confirmado al aire** (medido, no promesas)

Hardware de prueba: **`La Fory 3H`** (2,4 GHz `d8:a7:56:31:bf:13` CH1/2412 ·
5 GHz `d8:a7:56:31:bf:14` CH36/5180).

| Prueba | Resultado medido |
|---|---|
| **AIC8800D80 TX 5 GHz** | `aic_probe` → probe responses dirigidas a nuestra MAC en 5180 MHz |
| **AIC8800D80 spoofing de SA** | `aic_authspoof` → respuestas del AP dirigidas a SA falsa (PMF **no** bloquea; MFPC=0 MFPR=0 AKM PSK) |
| **AIC8800D80 deauth 2,4 GHz** | estación RT73: `reassoc=1` + ping **3/45 perdidos** |
| **AIC8800D80 deauth 5 GHz** | cliente: **`assoc`/`auth` observados** tras 10 deauths (22 ms) |
| **AIC8800D80 deauth 5 GHz víctima** | móvil + `aic_kick_flood` 10 s: `auth ×3` + `assoc ×4`, `data=0`, `max_gap_ms=14272`, **FLOOD CONFIRMADO** |
| **RT3070 WinUSB** | Hitos 2026-09-25 / 2026-10-01: TX al aire (`TXDONE`) y RX (524 frames/3 APs/15 s + scan 247/30 s), sin kick `FIRMWARE(8)`. **Diciembre 2026 (cont. 115–123):** el RX volvió al forzar RFCSR1=0xF1; el TX de esta unidad no irradia (atasco a 2 URB o TXDONE con beacon invisible) |
| **PMKID/EAPOL crack** | `.22000` nativo + hashcat **crackeado 1/1** / `2/2`, clave verificada |
| **Rebind reversible** | WinUSB → prueba → **restaura `aicusbwifi/oem410.inf`** verificado `Status OK` |

**Lecciones medidas:** el deauth **puntual no basta con móviles** → **flood bidireccional**;
el bit `acknowledged` del CFM **no es fiable**; la prueba es re-asociación observada;
en 5 GHz se usa OFDM 6M (no CCK); rate 0 = 1Mbps CCK (inválido en 5 GHz).

---

## ⚡ Deauth en 5 GHz con AIC8800D80

Requiere antena `USB\VID_A69C&PID_8D83`, driver vendor `aicusbwifi/oem410.inf`,
**testsigning**, y rebind reversible a WinUSB. **Sin `FIRMWARE(8)`, sin `aicloadfw`.**

### Desde la app (E0-32)

Panel **AIC8800D80 — deauth 2,4/5 GHz (WinUSB reversible)**:

1. BSSID de la red (ej. `d8:a7:56:31:bf:14`) · Frecuencia **MHz** (`5180`=CH36, `2412`=CH1)
2. **Cliente MAC** (ej. `42:81:41:55:4f:69`) · Flood segundos · Reason
3. Botón **Deauth AIC8800D80** → aprobar **UAC** (los avisos de propiedad se eliminaron por decisión del proyecto en 2026-12-08, cont. 60)
4. Resultado honesto: `success = result==0 && (assoc>0||auth>0)` + `restored=true`

Comando Tauri subyacente:

```ts
await invoke('aic_deauth', {
  bssid: 'd8:a7:56:31:bf:14', freq: 5180, client: '42:81:41:55:4f:69',
  floodSecs: 10, reason: 1, tailSecs: 10
});
```

### CLI del binario (`aic_fw.exe`, `AIC_NOHALT=1`, tras rebind WinUSB)

```powershell
# spoofing de SA (determinista, auth 0xb0; el AP siempre responde)
aic_fw.exe aic_authspoof d8:a7:56:31:bf:14 5180 00:1d:43:10:0e:6a 00:11:22:33:44:55

# RECETA QUE FUNCIONA CON MOVILES: flood bidireccional (AP->cli, cli->AP, bcast)
aic_fw.exe aic_kick_flood d8:a7:56:31:bf:14 5180 42:81:41:55:4f:69 10 1 10

# E2E puntual: descubre cliente, SA=BSSID, observa re-asociacion
aic_fw.exe aic_deauth_client d8:a7:56:31:bf:14 5180 8 10 25 fixed none bssid 1
```

Rebind reversible y restauración: `driver_re/usb_tx/aic_deauth.ps1`
(`aicusbwifi/oem410.inf` siempre se restaura en `finally`; paquete WinUSB en
`driver_re/usb_tx/aic_winusb_pkg/`). Detalle técnico:
[`driver_re/usb_tx/AIC_TX.md`](driver_re/usb_tx/AIC_TX.md).

---

## 📦 Captura PMKID + crack (flujo)

```mermaid
sequenceDiagram
  participant U as Usuario
  participant A as UIFIPILL
  participant C as Cliente (reconexión)
  participant H as hashcat
  U->>A: escanear (red objetivo)
  A->>A: elegir BSSID/canal (hereda)
  A->>C: deauth propio (RT3070/AIC)
  C->>A: re-asociación → EAPOL M1..M4 / PMKID
  A->>A: conversor nativo .22000 (MIC real + ESSID)
  A->>H: hashcat -m 22000 + wordlist
  H-->>A: .cracked (clave verificada) → PASS honesto
```

---

## 🧱 Requisitos

**Sistema:** Windows 10/11 · PowerShell 5.1+ · derechos para UAC (rebind driver; la app
funciona no-admin; la elevación es solo por script con log absoluto).

**Drivers:** **Npcap 1.10+** (WinPcap-compatible + Dot11, monitor; medido 1.10.5/1.82, `Dot11Support=1`; `\Device\NPF_WIFI_{GUID}` DLT127 / `NPF_` DLT1, `-F`, GUID mayúsculas) · antenas con driver
Dot11 o USB crudo compatible · **AIC8800D80** vendor `aicusbwifi/oem410.inf` (+ testsigning
testsigning para rebind WinUSB) · **netr28ux parcheado** para canal en monitor en RT3070 (rollback incluido).

**Herramientas:** **hashcat v8.1.0** + wordlist (`tools/`, `rockyou.txt`; **139,9 MB / 133,4 MiB · 14.344.391 líneas**) · reaver/wash port Windows ·
airodump-ng/aireplay-ng/reaver/wash (WSL2) · hashcat/keygen/pcap_to_22000 (Windows) · **WSL2 opcional**, no obligatorio · USBPcap (investigación).

**Estado honesto hardware (resumen, 2026-12-25):** RT3070+Npcap pasiva y crack
OK, **inyección NO** (Npcap #85). RT3070+WinUSB: el RX crudo de octubre se
recuperó en diciembre al forzar RFCSR1; el TX crudo de esta unidad **no** sale
al aire. AIC8800D80: managed, TX y deauth medidos; asociación 802.11 raw por
monitor confirmada al aire (cont.208-215) con M1/M2D del AP, y en el modo
registrador 1.0.139 la asociación raw asocia en el intento 2 (status 0,
`assoc=Some(0)`, cont.253), pero el registrador WPS no concede M4/M6/M8
(M2D, cfg_error 0) y `SM_CONNECT` sigue
sin emitir Auth/Assoc (IND status=1). WPS nativo está en
código (1.0.136-1.0.140), sin PSK real todavía; la detección WPS sí funciona.
  La sonda manual reintenta M2D 2x/1 s con sesión WPS nueva; el bucle PIN/Auto
  sigue cortando en M2D. Si el AIC está `VBoxUSB/USBIP`, la app avisa y
  apunta al Motor Linux (WSL)/RT73 sin desconectar; el binding host no
  bloquea WSL. Con PIN 7/8 y AIC no vendor/WinUSB, la sonda enruta a
  `linux_reaver` (RT73 2,4/AIC 5 GHz, 90 s, sin Pixie); PBC devuelve mensaje
  (reaver Linux no hace PBC). Éxito solo con PSK real. Live: RT73 reaver falla
  MAC/USBIP y wash no ve APs en este env; sin PSK. Live RT73 con MAC fijado
  antes de monitor: reaver asocia sagemcomDEF0, M1/M3/M4 y WSC NACK 0x0012
  para 12345670, sin PSK. Auto WPS en USBIP salta nativo/Pixie Windows y usa
  `linux_reaver_auto` (RT73 2,4/AIC 5 GHz); sonda manual enruta con PIN.
  cont.316.
  Post-reboot cont.317: AIC/RT73 OK/USBIP, WSL stopped; reattach works.
  `SET_MONITOR_MAC` corregido a down/address/monitor/up; reaver asocia
  sagemcom, M1/M3/M4, NACK 0x0012 y rate-limit 60 s; sin PSK. D-04 cerrado
  como AP-side para los APs/PINs probados (cont.319); PBC Linux/mode switch
  Windows pendientes.
Motor Linux: AIC 5 GHz scan/WPS/clientes OK; reaver/AIC asocia tras el parche
MON_XMIT/carrier+RX guard (cont.301) pero el AP responde `WSC NACK`, sin
PIN/PSK; RT73 2,4 sigue validado; default AIC, sin fallback automático.
Ver `AGENTS.md` + `memory.md` cont. 208-308.

---

## 🛠️ Build

```bash
npm ci
npm run lint                                   # sintaxis + auditoría de cableado (0 huérfanos)
npx vite build                                 # dist/
cd src-tauri && cargo build --release          # backend Rust, 0 warnings
cargo test --lib                               # tests app
cd ../driver_re/usb_tx && cargo build --release && cargo test --bin aic_fw
npx tauri build --bundles nsis                 # instalador NSIS
```

Reglas del proyecto (`AGENTS.md` + `.agents/AGENTS.md`, **SDD**): no hardcode · no stub ·
no fake · local-first · **bitácora `memory.md`** · verificación tras tocar código
(`lint` + `vite build` + `cargo build --release` 0 warnings + `cargo test --lib`) ·
**no commit/push sin petición explícita**. Los builds largos en este entorno van con
`schtasks /create + /run` + log (runner ~30 s). Keep `default-run = "uifipill"` + `[[bin]]`.

---

## 📥 Instalación

Instalador **NSIS** generado en `src-tauri/target/release/bundle/nsis/`:

```
UIFIPILL_1.0.147_x64-setup.exe
```

**Nota 2026-12-27:** el código es **1.0.150** (RF solo Linux; UI simple: Escanear por defecto, tabla automática, ataque WPS/Handshake; paneles/botones extra ocultos). Instalado 1.0.150.

Último instalador generado (72.778.080 B, SHA256 `36D33BBF...`, 25/12),
**sin instalar**. Instala
`uifipill.exe` + `send_assoc.exe` + recursos (`tools/`, `driver_re/usb_tx/...`,
`aic_fw.exe`, `aic_deauth.ps1`, paquete WinUSB AIC, Npcap runtime, DLLs). NSIS
**aplana** recursos en `<inst>\_up_\...` (cubierto por `install_dirs` /
`resolve_bin_abs` / `usb_tx_root`). Instalado en esta máquina: **1.0.140**
(`e4be0bc`). La versión actual del
código es **1.0.150** (RF exclusivamente motor Linux WSL2: redes, WPS, clientes, captura/deauth/PMF y reaver desde la UI; default AIC; Windows solo UI/control y crack/keygen). Las rutas Npcap/AIC WinUSB/USB raw están retiradas/deshabilitadas. Se empaqueta con `npx tauri build --bundles nsis`.

---

## 🧬 Arquitectura

```
src-tauri/                 Backend Rust + Tauri v2
  src/lib.rs               registro de comandos invoke
  src/commands.rs          scan, captura, WPS, deauth/ataques, crack, keygen...
  src/monitor_mode.rs      Npcap FFI monitor + canal
  src/wifi_adapter.rs      adaptadores, monitor/managed
  src/capture.rs           captura pasiva wpcap.dll
  src/pcap_convert.rs      conversor .22000 nativo (PMKID + EAPOL, MIC real)
  src/usb_raw.rs           USB crudo WinUSB (RT3070) + E0-32 aic_deauth (AIC8800D80)
  src/wsl.rs               motor dual WSL2 + VirtualHere (opcional)
  src/profiler.rs / wpa3.rs / eviltwin.rs / crack.rs / keygen.rs / connect.rs / tools_detect.rs
src/app.js · index.html    Frontend vanilla (Tauri camelCase ↔ Rust snake_case)
driver_re/usb_tx/          binarios USB crudo + aic_fw.rs + drivers reversibles
  src/aic_fw.rs            AIC8800D80 fullmac TX + CFM + modos
  aic_deauth.ps1           rebind reversible AIC→WinUSB→restore (E0-32)
  aic_soft_reset.ps1       soft reset PnP (experimental; no cura -110)
  aic_winusb_pkg/          paquete WinUSB firmado (AIC)
  rt3070_*.inf/.cat        driver WinUSB RT3070; netr28ux parcheado + rollback
driver_re/aic8800_linux/   parche MON_XMIT/carrier + build/install WSL
  0001-...patch            fix carrier/RX guard para reaver/AIC
  build_install_wsl.sh     reaplica parche, build e instala ko
```

**Cableado UI↔backend:** Tauri v2 convierte a camelCase; sin `invoke` sin handler;
sin `onclick`/id huérfano; `audit-wiring.cjs` lo verifica.

---

## 📚 Documentación (SDD)

| Archivo | Contenido |
|---|---|
| `AGENTS.md` | reglas vigentes + estado actual + hardware medido + build |
| `.agents/AGENTS.md` | reglas globales de agentes |
| `memory.md` | bitácora de sesiones (evidencia medida) + roadmap + RE driver + RX WinUSB |
| `spec/00-PRINCIPIOS.md` | constitución + Definición de Listo |
| `spec/01-ARQUITECTURA.md` | procesos, contratos, módulos |
| `spec/02-REQUISITOS.md` | historias + criterios verificables (E0-01…E0-46 + E0-32x/y + E-26/E-27 + M-*) |
| `spec/03-PENDIENTES.md` | deudas declaradas + riesgos |
| `spec/04-EJERCITO.md` | agentes + flujo |
| `driver_re/usb_tx/AIC_TX.md` | AIC8800D80 TX/deauth técnico + E2E medido |


---

## 📜 Licencia

**Licencia no declarada** (no se concede ningún derecho implícito; contacta al autor).
**Sin garantías**. No afiliado a los fabricantes de adaptadores/drivers (AIC, Ralink/RT3070, Npcap, hashcat…).

---

<div align="center"><sub>UIFIPILL · Rust + Tauri v2 · Windows · sin éxitos simulados</sub></div>
