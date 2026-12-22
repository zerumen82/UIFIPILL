# WPS (E0-46) - estado de implementación

## Qué funciona (confirmado en código/pruebas reales)
- Asociación 802.11 y TX de gestión/EAPOL por AIC8800D80 (WinUSB, sin Npcap).
- Intercambio WPS por aire: Identity + M1 enviados y respuesta del AP recibida (M2D/M2 según sesión del registrador). El flujo EAPOL/WSC va y vuelve.
- Bucle PIN por mitades (P1/P2) con tope, delay y timeout configurables (`config/uifipill.json`).
- Modo PBC (Push Button): `pin=pbc` / DevPasswordID PBC, password PBC `00000000`.
- Manejo de M2D/M3-M8, confirmación de PIN por M4+M6 y extracción de PSK solo desde credencial M8 real.
- Reintentos de M8 con el PIN confirmado y reintentos ante Inconclusive con progreso EAP (M2D/timeout), sin marcar PIN como incorrecto por fallos transitorios; sin Identity/M1/M2/EAP-fail/config_error no se repite el mismo PIN (1.0.135).
- Reenvío periódico de EAPOL-Start (cada 1 s) durante la espera de EAP-Request/Identity cuando el AP aún no ha iniciado EAP (sin Identity/Start/M1): cubre el estado HELD tras un M2D y APs que ignoran los primeros inicios.
- 1.0.135 (worker, no commiteado en este árbol): refresco de AssocReq WPS cada 3 s mientras no haya actividad EAP; reenvío de M1 cada 2 s si el AP no responde M2; reintentos de Auth/Assoc raw (hasta 3) con log 	ry=; no reintenta el mismo PIN cuando el AP no inició EAP (sin Identity/M1/M2/EAP-fail/config_error), evitando quemar timeout en barridos; AIC_WPS_IE_STD=1 (opt-in) fuerza IE AssocReq mínimo estándar (default sigue full).
- Mensajes de resultado accionables (M2D = registrador no activo en ese momento; no es fallo del PIN ni del código; sin respuesta al inicio WPS/Identity se distingue de M2D).
- UI de ataque: el flujo WPS solo (auto/WPS) ya no lanza `ReferenceError` tras el intento y muestra el motivo real (asociación, M2D, timeout de Identity, bloqueo o PSK).
- Progreso del bucle: los intentos inconclusos con reintento indican «reintento N del mismo PIN; no se marca como incorrecto» en vez de «bucle detenido».
- Pixie offline (22/12): `wps_proto::pixie_recover_pin` recupera el PIN desde AuthKey/PKE/PKR/E-Hash1/2/E-S1/E-S2 (10k+1k+fallback); worker `pixie`/Tauri `aic_wps_pixie`/UI botón; test sintético M1-M8/PIN 12345670 OK. No es PSK y los APs actuales no dan M3/M5/M7/AuthKey.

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
