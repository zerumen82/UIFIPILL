# WPS (E0-46) - estado de implementación

## Qué funciona (confirmado en código/pruebas reales)
- Asociación 802.11 y TX de gestión/EAPOL por AIC8800D80 (WinUSB, sin Npcap).
- Intercambio WPS por aire: Identity + M1 enviados y respuesta del AP recibida (M2D/M2 según sesión del registrador). El flujo EAPOL/WSC va y vuelve.
- Bucle PIN por mitades (P1/P2) con tope, delay y timeout configurables (`config/uifipill.json`).
- Modo PBC (Push Button): `pin=pbc` / DevPasswordID PBC, password PBC `00000000`.
- Manejo de M2D/M3-M8, confirmación de PIN por M4+M6 y extracción de PSK solo desde credencial M8 real.
- Reintentos de M8 con el PIN confirmado y reintentos ante Inconclusive con progreso EAP (M2D/timeout), sin marcar PIN como incorrecto por fallos transitorios; sin Identity/M1/M2/EAP-fail/config_error no se repite el mismo PIN (1.0.135).
- Reenvío periódico de EAPOL-Start (cada 1 s) durante la espera de EAP-Request/Identity cuando el AP aún no ha iniciado EAP (sin Identity/Start/M1): cubre el estado HELD tras un M2D y APs que ignoran los primeros inicios.
- 1.0.135 (worker, commiteado en `3b5279d`/1.0.136): refresco de AssocReq WPS cada 3 s mientras no haya actividad EAP; reenvío de M1 cada 2 s si el AP no responde M2; reintentos de Auth/Assoc raw (hasta 3) con log 	ry=; no reintenta el mismo PIN cuando el AP no inició EAP (sin Identity/M1/M2/EAP-fail/config_error), evitando quemar timeout en barridos; AIC_WPS_IE_STD=1 (opt-in) fuerza IE AssocReq mínimo estándar (default sigue full).
- Mensajes de resultado accionables (M2D = registrador no activo en ese momento; no es fallo del PIN ni del código; sin respuesta al inicio WPS/Identity se distingue de M2D).
- UI de ataque: el flujo WPS solo (auto/WPS) ya no lanza `ReferenceError` tras el intento y muestra el motivo real (asociación, M2D, timeout de Identity, bloqueo o PSK).
- Progreso del bucle: los intentos inconclusos con reintento indican «reintento N del mismo PIN; no se marca como incorrecto» en vez de «bucle detenido».
- Registrador nativo live (1.0.137-1.0.139): `RegistrarSession`/`wps_registrar_attempt`, modo `aic_wps_registrar`, script `-Mode wpsreg`, Tauri `aic_wps_registrar_probe` y UI `aicWpsRegistrar`; 1.0.139 añade setup de asociación completo (RSN IE de beacon/probe, vif STA + canal, raw Auth/Assoc hasta 3 intentos, `SM_CONNECT_FW`, `WpsLink` con `rsn_ie`/`assoc_ie`). Pendiente validación live; live previo sigue M2D/sin PSK.
- Pixie offline (22/12): `wps_proto::pixie_recover_pin` recupera el PIN desde AuthKey/PKE/PKR/E-Hash1/2/E-S1/E-S2 (10k+1k+fallback); worker `pixie` y test sintético M1-M8/PIN 12345670 OK. El botón UI y el comando Tauri `aic_wps_pixie` se retiraron el 23/12 (era una entrada manual de 7 valores); el core y el worker siguen disponibles. No es PSK y los APs actuales no dan M3/M5/M7/AuthKey.

## 2026-12-23 - Flujo automático (local, sin commit)

- M2D ya no se reintenta: el worker contesta WSC_ACK y el intento termina
  con razón `M2D …`; el bucle aborta y en Auto se cae al handshake.
- Gate de respuesta EAP: si el AP no muestra Identity/WSC_Start/M2/M2D en
  `wps.responseTimeoutMs` (6000; env `AIC_WPS_RESPONSE_TIMEOUT_MS`) desde el
  EAPOL-Start, se corta con `sin_respuesta_eap`. `stepTimeoutMs` sigue
  aplicando una vez hay flujo EAP.
- El mismo PIN solo se reintenta con progreso real (M2/M4/M6/M8).
- Auto lanza WPS solo si la red tiene WPS activo, no bloqueado y métodos
  usables (PIN/PBC o sin medir); ConfigMethods 0x0000 sigue al handshake.
- Retirados el botón y comando manual «Pixie offline» de la UI. Verificación:
  lint 92/90/131, vite OK, cargo test 126 lib + 2 integración, aic_fw 77,
  clippy lib 0, release 0 warnings.
- Medido al aire 23/12 (La Fory 3H 2412, build nueva): assoc try=1
  status=Some(0); M2D → WSC_ACK y `AIC_WPS_LOOP_STOP attempts=1 reason=M2D`
  en ~2 ms (sin los 3 reintentos previos); vendor restaurado, result=0.
- Decisión 23/12: Pixie sigue automático dentro de cada intento con
  material (M4/M6 enrollee; M1/M3/M5/M7 registrador); el disparo del modo
  registrador («Pixie live») queda manual como diagnóstico y no se
  automatiza en Auto (medido sin M1–M7 contra APs registradores).
- Revisión posterior 23/12 (pedido del usuario: Pixie a full): implementada
  la búsqueda de semilla del PRNG del AP (`pixie_recover_from_seeds`, modelos
  sha256/mt) y `RegistrarSession::set_pin`; el worker corre la búsqueda tras
  M3 (`AIC_WPS_PIXIE_SEEDS`) y Auto lanza la fase Pixie tras el WPS enrollee.
  `aic_wps_registrar_probe` acepta PIN vacío/«pixie». Sin AP vulnerable no se
  puede validar al aire; no se simula PSK.

## 2026-12-23 - Revisión de integración UI/automatización (cont.257)

- La fase Pixie se ejecuta también en el modo solo WPS y se salta si el bucle
  se canceló o ya hay PIN; `wps.pixieAuto` (default true) la habilita.
- Detener funciona durante la fase: mismo fichero de cancelación que el bucle,
  botón activo mientras corre y búsqueda por trozos de 500 semillas
  (`AIC_WPS_REG pixie_progress`).
- Retirado `aic-wps-own` (elemento inexistente) de la sonda y del bucle.
- PBC primero (`wps.pbcFirst`, default true): la sonda PBC se intenta antes
  del bucle PIN cuando el AP anuncia PBC (o no se midieron métodos); si
  obtiene PIN/PSK no se lanza el bucle. Desactivable por config.
- Verificación: lint 92/90/131, vite OK, 126/8 lib, aic_fw 80, clippy 0,
  release 0 warnings.

## Qué falta para obtener PSK
- El registrador WPS del AP debe estar en sesión activa (PBC o PIN) en la ventana de intento. Si responde M2D, no concede enrolamiento en ese momento.
- El éxito solo se declara con credencial/PSK real de M8. El PIN confirmado (M4+M6) se reporta como parcial, no como éxito.

## Componentes
- `driver_re/usb_tx/src/aic_fw.rs`: probe/bucle WPS, TX/rate, manejo M1-M8/M2D, PBC.
- `driver_re/usb_tx/src/wps_proto.rs`: crypto/IE WPS (M1, PBC, KDF, atributos).
- `src-tauri/src/usb_raw.rs`: comandos Tauri, parseo de resultado, mensajes.

## Notas
- Sin simulación de éxito. Sin dependencias externas para el flujo nativo AIC.
- La obtención de PSK depende de que el AP conceda la sesión WPS (M8).

## 2026-12-22 - Pixie offline implementado (sin PSK live)

- Core `wps_proto::pixie_recover_pin` + helpers (equivalent a pixiewps; sin
  dependencias externas) y test sintético M1-M8/PIN 12345670 OK.
- Worker `aic_fw.exe pixie <pke> <pkr> <ehash1> <ehash2> <authkey> <es1> <es2>`
  (hex) -> `PIXIE_PIN=` / `PIXIE_NONE=no_match`; Tauri `aic_wps_pixie` (offline,
  sin AIC/Npcap) + UI botón "Pixie offline" (`aicWpsPixie`, prompt de los 7
  valores, resultado/PIN; no loguea secrets).
- Live ejecutada 15:29-15:30: M2D cfg_error=0 en el intento 1; 2 reintentos;
  abortó 'sin M1 (timeout esperando Identity/ventana EAP)'; result=0; vendor
  restaurado; sin PSK. El modo Pixie es offline de 7 valores; la extracción
  de M5/M7/AuthKey/KEK (small-DH) no está implementada. No hay PSK real. Sin
  commit/push/instalador/bump.

## Release 1.0.136 (22/12)

- Bump manifests; commit/push (este commit; ver git log). Pixie offline
  core/CLI/UI; live M2D/sin PSK; modo offline 7 valores; extracción
  M5/M7/AuthKey/KEK (small-DH) pendiente.

## Release 1.0.137 (22/12)

- Bump manifests; commit/push (este commit; ver git log). `RegistrarSession`
  + test loopback/Pixie (M1-M8, 12345670) y `wps_registrar_attempt`
  (AIC registrador live, M2D/sin M7 honesto). Pendiente: modo `wpsreg`/
  script/Tauri/UI; `build_m4/build_m6` usan el PIN para R-Hash1/2
  (known-PIN/test); PIN desconocido requiere captura pasiva + AuthKey,
  sin simulacion. Live sigue M2D/sin PSK.

## Release 1.0.138 (22/12)

- Bump manifests; commit/push (este commit; ver git log). Wiring live:
  `aic_wps_registrar` (asociación minimal/associated + `wps_registrar_attempt`),
  `-Mode wpsreg`, `aic_wps_registrar_probe`/`lib.rs`, UI
  `aicWpsRegistrar`/botón. build/clippy 0, driver 70/28, lint 93/91/132,
  vite OK. Pendiente: asociación completa en el branch registrar (el actual
  es minimal/associated); validación live known-PIN; PIN desconocido requiere
  captura pasiva + AuthKey, sin simulacion. Live sigue M2D/sin PSK.

## Release 1.0.139 (22/12)

- Commit `d29042b`: bump manifests + setup de asociación completo en el
  branch `aic_wps_registrar` de `aic_fw.rs` (RSN IE real de beacon/probe con
  fallback genérico, vif STA + `MM_SET_CHANNEL`, raw Auth/Assoc hasta 3
  intentos con `raw_assoc assoc_ok`, `SM_CONNECT_FW` en vif STA, `WpsLink`
  con `sta`/`rsn_ie`/`assoc_ie`). Pendiente validación live; live previo
  sigue M2D/sin PSK.
- Revisión 22/12 (memory cont.252): docs sincronizadas a 1.0.139; fix worker
  `aic_fw.rs` (`let mut rng` duplicado + warning `assoc_ok`; log start con
  `sta` real). Verificación local: lint 93/91/132, vite OK, cargo test 125
  lib + 2 integración (8 ignored), aic_fw 70, rt3070_wps 28, clippy --lib 0,
  release builds 0 warnings. Sin instalador nuevo; sin commit/push.
- Validación live 22/12 (memory cont.253, `sagemcomDEF0` 2412 MHz, PIN
  12345670): 1.0.139 inicial `raw_assoc assoc_ok=true` pero reportaba
  `assoc=None` y `rsn=generica`; con canal antes del RSN + `ME_MONITOR` +
  RSN real en el AssocReq falló 3/3 (0 AssocResp). Control `wpsprobe`:
  `rsn=generica`, asocia en intento 2 (`status=Some(0)`) y el AP responde M2D
  (cfg_error=0). Fix `aic_wps_registrar`: mismo orden probado que `wps_probe`
  (RSN scan antes de fijar canal, `MM_SET_CHANNEL`, `ME_MONITOR`, raw
  Auth/Assoc con RSN genérico siempre), código de AssocResp capturado y
  pasado a `rep.assoc_status`; `WpsRegSummary.assoc`/`parse_wps_reg_result`
  parsean `assoc=Some(n)` y `associated` refleja `Some(0)`; test unitario
  (cargo test --lib 126). Live final 23:44: `raw_assoc try=2 assoc_ok=true
  status=Some(0)`, `AIC_WPS_REG_RESULT assoc=Some(0) m1..m7=false
  pixie_none=sin_m7 inconclusive=Some("sin M7")`, result=0, vendor
  restaurado (`aicusbwifi/oem410.inf`). Sin PSK: el AP es registrador (no
  enrollee), no envía M1–M7. Sin commit/push ni instalador nuevo.

## 2026-12-25 (cont.310) - Reintento M2D en sonda manual (working, sin bump)

- Sonda manual `aic_wps_probe`: tras WSC_ACK de M2D, reintenta el mismo PIN con
  sesión WPS nueva (nonce/UUID nuevo) hasta `wps.m2dRetries` (default 2) y
  `wps.m2dRetryDelayMs` (default 1000 ms). Log `AIC_WPS_M2D_RETRY`, token
  `m2d_retries` en `AIC_WPS_PROBE_RESULT` y message que cuenta los reintentos.
  El bucle PIN/Auto sigue cortando en M2D (decisión 23/12). Helper
  `wps_m2d_retry_should_continue` + test `m2d_retry_stops_without_m2d_or_budget`.
- Verificación: aic_fw 81 pass (80 anteriores + nuevo); app release build 0
  warnings; app lib clippy 0. `cargo test --lib` compila pero el harness sale
  `0xc0000139` (subsystem GUI preexistente); app_config no se ejecuta por
  harness, JSON validado (`m2dRetries=2`, `m2dRetryDelayMs=1000`). aic_fw
  clippy tiene lints previos (wps_proto/aic_fw) sin nuevos.
- Hardware pendiente: AP de control propio (BSSID/canal/método) para M8; sagemcom
  12345670 sin PBC/panel y M2D antes de PIN. Sin bump/instalador hasta
  validación.

## 2026-12-26 (cont.313) - AIC USBIP/VBoxUSB: no desconectar; hint/routing

- `usbipd list`: AIC 3-2 y RT73 3-3 `Shared (forced)`. WSL USB/IP attach sin
  desconectar: AIC 3-2 → wlan0 (monitor 5 GHz OK; 2,4 `set channel` disabled
  en este build), RT73 3-3 → wlan1 (rt2x00 built-in; `set channel` EBUSY/
  disabled en este env). El binding host `VBoxUSB/oem367.inf` bloquea el probe
  nativo Windows, no el uso WSL. No hace falta desconectar físicamente para el
  Motor Linux.
- Código 1.0.147+: `wps_binding_hint` detecta VBoxUSB/Binding vendor y devuelve
  mensaje a Motor Linux (WSL)/RT73 sin forzar rebind; test añadido. app release
  build 0 warnings; app lib clippy 0; app lib tests compilan (`--no-run`; harness
  0xc0000139 preexistente). Siguiente: rutear WPS nativo → Motor Linux cuando
  VBoxUSB/USBIP y validar reaver/wash con AP de control (AIC 5 GHz; RT73 2,4
  tras arreglar canal en este kernel). No forzar rebind.

## 2026-12-26 (cont.314) - Ruteo WPS VBoxUSB/USBIP → Linux reaver (working)

- `linux_reaver_antenna` (sets/restores `LINUX_ANTENNA`), `freq_to_channel`,
  `aic_windows_native` (PowerShell service aicusbwifi/WinUSB) y ruteo en
  `aic_wps_probe`: si no es vendor/WinUSB y el PIN es 7/8 dígitos, corre
  `linux_reaver` con RT73 2,4 / AIC 5 GHz (90 s, sin Pixie) y mapea a
  `AicWpsProbeResult` (éxito solo con PSK; PIN sin M8 no es PSK). PBC devuelve
  mensaje: reaver Linux no hace PBC. Tests freq/service; app lib compila/clippy
  0/build 0 warnings; app lib harness 0xc0000139 preexistente; aic_fw 81.
- Live: WSL USBIP AIC wlan1/RT73 wlan0; RT73 reaver falla `Failed to retrieve
  a MAC address` y wash no ve APs (RX USBIP/kernel limitado en este env); no
  hay PSK. El ruteo está implementado; validación live pendiente en el entorno
  del usuario/app. No se simuló éxito.

## 2026-12-26 (cont.315) - RT73 reaver monitor MAC fix + AP NACK

- RT73 wlan0 monitor necesita MAC fijado mientras down/managed antes de
  monitor; con `ip link set address` reaver funciona: asocia sagemcomDEF0,
  recibe M1/M3/M4 y responde WSC NACK 0x0012 al PIN 12345670; no hay PSK.
  `reaver_blocking` ahora usa `SET_MONITOR_MAC` (sets address before monitor).
  Tests/build; live NACK. D-04 sigue AP-side para ese PIN; necesita PIN
  real/otro AP.

## 2026-12-26 (cont.316) - Auto WPS: salto nativo en USBIP + reaver auto antena

- `wps_aic_binding_state` (Tauri) devuelve native/usbip/unknown; app.js Auto
  WPS salta PBC/PIN loop y Pixie registrar Windows cuando usbip y va a
  `linux_reaver_auto`; `choose_reaver_antenna` usa RT73 2,4 / AIC 5 GHz.
  Sonda manual sigue enrutando a Linux reaver con PIN (cont.314). Lint 99/98/
  124, vite OK, app clippy/build 0; harness preexistente; aic_fw 81.
- Live RT73 monitor con MAC fijado: reaver asocia sagemcomDEF0, M1/M3/M4 y
  WSC NACK 0x0012 para 12345670, sin PSK. Auto/sonda con PIN real/otro AP
  pendiente. PBC sigue sin ruta Linux (reaver upstream no -S). cont.316.

## 2026-12-26 (cont.317) - Post-reboot RT73 reaver + SET_MONITOR_MAC corrected

- Tras reinicio: AIC/RT73 Shared (forced) OK, WSL stopped; USB/IP reattach
  los devuelve (wlan0 RT73 2,4 / wlan1 AIC). `SET_MONITOR_MAC` tenía managed/up
  antes de monitor (EBUSY/stay managed); corregido a down/address/monitor/up
  (secuencia que sí funciona). Reaver post-reboot: asocia sagemcomDEF0, M1/M3/
  M4, NACK 0x0012 y luego rate-limit 60 s; no PSK. Build/clippy 0; harness
  preexistente. cont.317.

## 2026-12-26 (cont.319) - D-04 cerrado como AP-side

- Decisión del usuario: cerrar D-04 como AP-side para los APs/PINs probados.
  Scan 2,4/5 GHz; La Fory 3H Pixie/default PIN no da PSK; sagemcom test PIN
  NACK 0x0012/rate-limit. Código D-04: ruteo USBIP→Linux reaver, RT73
  MAC/monitor fix, Auto skip/auto antenna, M2D retry; sin PSK. PBC Linux y
  mode switch Windows no implementados. Reabrir con PIN real/AP/PBC. cont.319.
