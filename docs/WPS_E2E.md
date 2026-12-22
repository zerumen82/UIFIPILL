# WPS (E0-46) - estado de implementación

## Qué funciona (confirmado en código/pruebas reales)
- Asociación 802.11 y TX de gestión/EAPOL por AIC8800D80 (WinUSB, sin Npcap).
- Intercambio WPS por aire: Identity + M1 enviados y respuesta del AP recibida (M2D/M2 según sesión del registrador). El flujo EAPOL/WSC va y vuelve.
- Bucle PIN por mitades (P1/P2) con tope, delay y timeout configurables (`config/uifipill.json`).
- Modo PBC (Push Button): `pin=pbc` / DevPasswordID PBC, password PBC `00000000`.
- Manejo de M2D/M3-M8, confirmación de PIN por M4+M6 y extracción de PSK solo desde credencial M8 real.
- Reintentos de M8 con el PIN confirmado y reintentos ante Inconclusive (M2D/timeout), sin marcar PIN como incorrecto por fallos transitorios.
- Mensajes de resultado accionables (M2D = registrador no activo en ese momento; no es fallo del PIN ni del código; sin respuesta al inicio WPS/Identity se distingue de M2D).
- UI de ataque: el flujo WPS solo (auto/WPS) ya no lanza `ReferenceError` tras el intento y muestra el motivo real (asociación, M2D, timeout de Identity, bloqueo o PSK).
- Progreso del bucle: los intentos inconclusos con reintento indican «reintento N del mismo PIN; no se marca como incorrecto» en vez de «bucle detenido».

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
