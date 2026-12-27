# spec/02 — REQUISITOS (historias con criterios verificables)

> Épica principal **E0 «Windows nativo»**: que en Windows funcione el pipeline
> RF completo en Windows (scan → monitor → RX → TX → captura → crack).
> Formato: historia → criterios de aceptación (CA) medibles → estado.
> Evidencia de cada historia cerrada: sesión correspondiente en `../memory.md` §1.

## Épica E0 — Windows nativo (pipeline RF completo)

| ID | Historia | CA (criterios de aceptación) | Estado |
|---|---|---|---|
| E0-01 | Scan de redes | `scan_wifi` (netsh) devuelve SSID/BSSID/CH/seuridad reales; fallback automático a scan USB crudo si netsh da 0 | ✅ 2026-10-01 (11 redes + RSN/SAE parseado) |
| E0-02 | Modo monitor con cambio de canal | `activate_monitor` + `set_monitor_channel` muevan la radio (beacons SOLO del canal pedido en captura) | ✅ 2026-09-21 (RT3070, CH1 vs CH6) · ✅ 2026-10-06 (RT73: CH1 99% / CH6 92%, SIN parche de driver — `hw_channel_rf`) |
| E0-03 | RX cruda por WinUSB | ≥500 frames/15 s y ≥3 APs por EP 0x81 con parser FC@20, sin kick FIRMWARE(8) | ✅ 2026-10-01 (524/3) |
| E0-04 | TX cruda al aire | Beacon/deauth con `TXDONE` y beacon visible desde otro dispositivo | ✅ 2026-09-25. Re-medición 2026-12-14 (cont. 116–123): en esta unidad el beacon no se ve en `netsh`; TXDONE o atasco a 2 URB. El hito de septiembre no describe el dongle de diciembre. |
| E0-05 | Scan hopping sostenido | ≥100 frames/30 s en ≥5 canales con ≥10 redes, sin degradación del chip | ✅ 2026-10-01 (247/10 y 225/12) |
| E0-06 | Captura pasiva nativa Npcap + `.22000` | `native_capture` ≥1 pkt real; `pcap_to_22000` extrae PMKID/EAPOL sin hcxpcapngtool | ✅ 2026-09-14 |
| E0-07 | Crack end-to-end en Windows | hashcat escribe `.cracked` (no parseo de stdout); `wifi_connect` conecta con perfil netsh | ✅ 2026-09-17 |
| E0-08 | wash E2E en Windows | `wash -i \Device\NPF_WIFI_{GUID} -c N -F` en monitor ≥1 fila WPS real; `parse_wash` laclava | ✅ 2026-10-01 (7 filas) |
| E0-09 | UI «flujo por red» sin jerga | Héroe con veredicto por `profile_target`; 0 ids/handlers/invokes huérfanos; lint+vite+26 tests | ✅ 2026-10-05 |
| E0-10 | Instalador abre la app | NSIS instala `uifipill.exe` (15,7 MB) y la app queda viva (título UIFIPILL) | ✅ 2026-10-01 |
| E0-11 | Sniff sostenido largo (USB crudo) | ≥5 min de sniff continuo con watchdog/cancel, frames contados >0 y pcap creciendo; radio restaurada al cierre | ⬜ infraestructura ✅ (300 s, PROGRESS, restore, schtasks). Bloqueo medido 2026-10-06: RT3070 RX sordo en AMBAS antenas (0 frames con aire confirmado por RT73: 7 redes, ch3 100%). Sospecha: puerto USB 3.0 xHCI / paquete WinUSB oem180 → probar puerto USB 2.0 |
| E0-12 | PMKID/handshake por RX cruda | Sniff crudo produce pcap con EAPOL/PMKID → `pcap_to_22000` → hashcat `.cracked`, todo en Windows | ⬜ abierto (RX ya dada; falta pipeline) |
| E0-13 | WPS sin Npcap | documentada en la app O TX cruda; veredicto honesto si Windows no puede asociar | ⬜ abierta. Npcap #85 sigue sin TX (repro 2026-12-13, cont. 112). Ruta nativa E0-46: código escrito (1.0.127); **asoc OTA raw confirmada** (cont.187/189/193) pero EAPOL/WPS no completa (TX data no sale al aire; SM_CONNECT sin estado; D-04). |
| E0-14 | efuse/EEPROM (tx power/LNA por canal) | lectura/escritura con verificación de valor; comparación RFCSR23=0x09 vs 0x00 | ⬜ opcional (idea de sesión 10-01) |
| E0-15 | Veredicto dual (Fase 7) | Tabla final Windows crudo vs Npcap con evidencia por flujo; marcada en memory §2 Fase 7 | ⬜ |
| E0-16 | Pipeline de candidatas dirigido (offline) | `crack_plan_preview` devuelve etapas ordenadas (keygen→máscaras→rockyou→reglas→externo; actual keygen→wordlists/reglas→híbridos→máscaras→PCFG por M-10/E0-34) con keyspace/motivo; `crack_plan_run_bg` ejecuta en orden, detiene en `.cracked` real (hashcat), salta etapas no disponibles con hint, cancelable; UI ultra-simple en pestaña Ataque | ✅ infra implementada + verde (`crack_plan`, E0-17, E0-33, E0-34; `cargo test --lib`); verificación E2E parcial, restos D-07 |
| E0-17 | Candidatas PCFG/ML-compatibles + flujo Pwnagotchi->crack | `crack_plan`: PCFG nativo hashcat v8+ (-a 4) + `hints` con SSID seguro (omitido con motivo si <v8), diccionarios extra (`tools/`, `tools/wordlists/`, `dive.rule`) y candidatas auto-detectadas (`candidates*/passgan*/passgpt*/generated*/samples*/wordgen*.txt`), externo tipado (`.txt`->`-a 0`, feed `-a 8` v8+, ejecutable `--slow-candidates` con fallback honesto). `simpleAttack` acepta `.22000` o `.pcap/.pcapng` existente (omite captura/conversión según material, p.ej. Pwnagotchi). `gen_pwnagotchi_kit` genera guia/config/snippets sin ejecución remota ni cambios de driver/RF. 0 huérfanos UI<->backend. **2026-11-19**: implementado; lint/vite/cargo check+test lib verdes; hashcat v7.1.2 => PCFG skip justificado entonces; **actual 2026-12-06 hashcat v8.1.0 empaquetado (E0-34/D-16); `pcfg_default` visible deshabilitada**; E2E `.cracked` real medido; restos D-07. |
| E0-18 | Modo IA (tool-calling total) como alternativa al ataque determinista | **Dos modos separados**: interruptor «Modo IA» en la barra de Ataque, OFF por defecto; OFF = flujo determinista actual sin cambios (guardia de regresión). ON = `simpleAttack` consulta `ollama_tools` con el objetivo real (BSSID/SSID/canal/adaptador/material) y ejecuta SOLO herramientas de una lista blanca centralizada; `wps_pin` excluida; `deauth` Npcap medido inútil pero `deauth_burst` (RT3070/AIC8800D80) y `aic_*` están en la lista blanca; `trigger_handshake`/`wifi_probe_trigger` retirados; `pmkid_probe` experimental; `experimental` bloqueado salvo `allowExperimental`. Cada paso propuesto se valida (nombre, tipos, rangos, formato GUID/BSSID, rutas permitidas) y se muestra en la UI con validación + `iaConfirm`. **REALIDAD 2026-11-27/2026-12-06 (memory):** `iaConfirm` resuelve `true` AUTO; no hay modal real por paso; `IA_CONFIG.confirm=false`; `_attackAwaitingConfirm=false`; log `[IA-CONFIRM] ... AUTO`; lista blanca + `iaValidateTool` siguen activas. Si se restaura confirmación real, `iaConfirm` vuelve interactivo. Detener cancela. Sin fallback determinista: si el modelo no devuelve tool_calls válidos o falla, se informa y se detiene con lock liberado. Límite de pasos y watchdog; 0 ids/handlers/invokes huérfanos; lint+vite+cargo build 0 warnings+cargo tests verdes; evidencia real de `tool_calls` de `hermes3:8b` + clic real; **confirmación real histórica 2026-11-22, superada 2026-11-27 por `iaConfirm` AUTO** en `memory.md`. | ✅ **2026-11-22**: implementada y verificada. Prompt estricto obligatorio (sin él `hermes3:8b` devuelve texto y 0 tool_calls); sustitución de rutas de marcador por `output_file` real; confirmación modal real por paso (histórico 2026-11-22; superado 2026-11-27 por `iaConfirm` AUTO); lista blanca (10 + `deauth_burst` + `aic_*` + `usb_raw_*` + `pmkid_probe` experimental + `verify_channel_rf`...); sin fallback. Evidencia CDP: 4 tool calls ejecutadas, 2886 paquetes/60 s, lock liberado, managed restaurada. Detalle en `memory.md` §1 sesión 2026-11-22 (cont.). **2026-11-22 cont. 3**: re-scan automático si el objetivo está obsoleto, reintento si el plan trae <2 pasos y veredicto honesto (`Plan SIN RESULTADOS` si 0 pasos OK). **cont. 4**: inyección de contexto real (GUID/SSID/BSSID/canal) en los argumentos que el modelo deja como marcadores, además de las rutas -> 8/8 pasos ejecutados en el arnés del caso reportado. **cont. 5**: watchdog pausado mientras espera confirmación (flag `_attackAwaitingConfirm`). **cont. 18/20**: plan mínimo obligatorio con herramienta de GENERACIÓN DE TRÁFICO (`deauth_burst`; `trigger_handshake` retirado 2026-12-03; AIC `aic_handshake`) cuando no hay material, sin reintento a Ollama, y `set_monitor_channel` tras activar monitor y antes de capturar (evita capturar en CH1). Prompt actualizado: ya no prohíbe deauth. |
| E0-19 | Consola de texto con tool-calling real | La Consola (`#console-input`) NO debe caer en `ollama_chat` de charla cuando el modelo propone herramientas: ejecutar `tool_calls` de `ollama_tools` con la misma lista blanca/validación/confirmación que E0-18 y devolver resumen real. Prompt con contexto + formato estricto (medido: sin él el modelo responde «no puedo usar herramientas de ataque»). Frases de intención de ataque («usa las tools para atacar», «ataca») encienden el Modo IA y llaman a `iaAttack()` (pipeline validado), no al chat. Sin ejecución sin confirmación; sin inventar éxito. Verificación: transcripción real en `memory.md` + lint/vite/cargo verdes. | ✅ **2026-11-22**: implementada y verificada. La Consola ejecuta `tool_calls` (antes los descartaba y caía en chat, de ahí el rechazo del modelo); intención de ataque en lenguaje natural → `iaAttack()`; orquestador mínimo local si el modelo calla. Evidencia CDP: `✓ scan_networks` + `✓ detect_adapters` con redes/GUID reales en 8-10 s y marcador `IAATTACK_CALLED` para «usa las tools para atacar». Detalle en `memory.md` §1 sesión 2026-11-22 (cont. 2). |

| E0-20 | Deauth real por WinUSB + bucle hasta `.22000` válido (tres radios) | **Fase 1 (seguridad TX, hacer primero)**: (a) `parse_pmf` (`pmf::parse_pmf`; `probe_pmf` nombre histórico) captura beacons del BSSID con el RT73 en monitor, parsea RSN IE (tag 48) Capabilities u16 LE: bit6=MFPR, bit7=MFPC, y detecta AKM SAE (00-0F-AC:8); devuelve `mfpc/mfpr/sae/beacons`, **fail-closed** si no hay beacon (`unknown` = bloquear). UI: **bloquear** Atacar (no solo log) si MFPR=1 o `unknown`, con motivo visible «PMF obligatorio: no atacable con la vía Windows actual» (decisión del usuario 2026-11-22: **sin ruta externa**; la vía PMF-aware se investiga en E0-21); MFPC=1/MFPR=0 permite seguir. (b) `usb_raw_tx_preflight` fija el canal del RT3070 (WinUSB) al del objetivo **antes de cada ráfaga**, lee el canal de vuelta (RFCSR2) y lo compara con el canal real del monitor RT73; si difieren, aborta sin transmitir. **Fase 2**: herramienta IA `deauth_burst` reutilizando `rt3070_deauth` (TXINFO+TXWI+802.11, sin radiotap), reason 3→7, broadcast 8 frames / dirigido 5, 100 ms, 1 Mbps, pasadas cada 1,5 s (máx. N o hasta EAPOL), confirmación previa con BSSID/SSID/canal/clientes/PMKID visible, TXDONE por ráfaga en el log. Watcher de captura filtrando BSSID + ethertype `0x888E`: **para el deauth en cuanto aparece EAPOL** (no romper M3/M4), dedupe BSSID/STA/ANonce, conversión → validar `WPA*01*`/`WPA*02*`; si vacío, reanuda bucle. Preflight OpenCL al arrancar. Criterio de éxito = **`.22000` válido + `.pcapng` crudo guardados**, NO contraseña (D-07). Reparto: RT73=Npcap RX, RT3070=WinUSB TX, interna=M1/M2 (fuera de alcance, D-09). Reglas duras: nunca kick `FIRMWARE(8)` bajo WinUSB; puertos USB separados; `restore_netr28ux.ps1` al terminar; medir todo en `memory.md`. Sin commit sin permiso. | **FASE 1 ✅ 2026-11-22**: `parse_pmf` (tests con pcap sintético), gate bloqueante fail-closed, `usb_raw_tx_preflight` + `rt3070_chan_preflight`. Evidencia real: 39 beacons Q003 → MFPC=0/MFPR=0/PSK → botón habilitado; con radio en managed → fail-closed. **Bloqueo medido**: RT3070 en WinUSB con `open: Entity not found` (status Unknown) → read-back no medible en HW; sin power-cycle/kick. **FASE 2 ✅ 2026-11-22**: ráfaga reason 7/100 ms con TXDONE, watcher EAPOL + parada, `.22000` válido + `.pcapng`, preflight OpenCL (`ready:false` medido) y binarios usb_tx en el NSIS. Arnés CDP: 2 pasadas, parada en EAPOL, material válido; preflight fallido aborta. **TX REAL MEDIDO 2026-11-22 (cont. 9)**: con RT73 + RT3070 conectados, read-back `CH4→CH4` (N=242/R=2/K=7) y 4 ráfagas × 2 frames con **TXDONE real**; watcher 924 paquetes en CH4. **0 EAPOL porque no había STAs asociadas al BSSID** (0 MACs de cliente en el pcap). No es fallo de código: hace falta un AP con clientes o deauth dirigido. Usuario: **no quiere motor externo (todo nativo)**; ver E0-21 (test de enforcement MFPR=1 pendiente). Detalle `memory.md` §1 sesión 2026-11-22 (cont. 7). |

| E0-21 | Vía PMF-aware en Windows para AP con MFPR=1 | Investigar una alternativa Windows-native al deauth sin protección cuando el AP exige 802.11w (ej. Wacker: asociación + deauth protegido, o SAE/PMF-aware propio). Criterios: medir con un AP MFPR=1 real, sin kick `FIRMWARE(8)` y sin dejar la radio inservible; veredicto honesto si no existe vía fiable. Hasta entonces, E0-20 mantiene el gate bloqueante y NO sugiere ruta externa (decisión del usuario 2026-11-22). | **PENDIENTE** — deuda de investigación; prioridad acordada: tras cerrar E0-20 fase 2, hacer primero el **test de enforcement** MFPR=1 (ráfaga de prueba + watcher EAPOL); solo si aguanta, evaluar evil-twin PMF en Windows. Sin ruta externa (decisión del usuario 2026-11-22). |

| E0-22 | Generador de diccionarios con IA | Herramienta `generate_dictionary(ssid,bssid,hints)` disponible en tool-calling y en la consola: genera candidatos reales (SSID separado, BSSID/últimos octetos, fabricante por OUI, años, sufijos comunes, leetspeak), **dedupe**, escribe `tools/wordlists/<nombre-seguro>.txt` y devuelve ruta + número REAL de líneas (sin éxito simulado). `crack_plan` ya auto-detecta `tools/wordlists/`. Nombre saneado anti-path-traversal; 0 huérfanos; evidencia de fichero y líneas en `memory.md`. | ✅ **2026-11-22**: `generate_dictionary` escribe fichero real (`_up_/tools/wordlists/q0030207711424.txt`, **115 líneas** verificadas releyendo el archivo), herramienta disponible en tool-calling y comando de consola «diccionario»; `list_crack_assets` ya lista `tools/wordlists/*.txt`. Tests unitarios de dedupe/saneado. |
| E0-23 | Memoria de aprendizaje local de la IA |Persistencia en `%LOCALAPPDATA%\UIFIPILL\ia-learned.json` (fuera del repo): notas/preferencias/lecciones aprendidas, con comandos `ia_memory_add`/`ia_memory_list`/`ia_memory_clear`, inyectadas (top N) en el prompt de `ollama_tools`. Comandos de consola «recuerda X» / «qué sabes». Nunca guardar credenciales ni datos sensibles; el usuario puede borrar. Verificar persistencia tras reinicio. | ✅ **2026-11-22**: `ia-learned.json` en `%LOCALAPPDATA%\UIFIPILL`, comandos add/list/clear, `iaMemoryContext()` inyectado en los prompts de consola y Modo IA; «recuerda …» / «qué sabes». Verificado: nota persistente tras reinicio de la app; credenciales rechazadas. |
| E0-24 | Auto-gatillo M1/M2 con el RT73 (AP sin clientes ni PMKID) | **Fase A**: comando `wifi_probe_trigger(ssid,bssid,channel)` — perfil netsh temporal con clave falsa, asociación managed del RT73, captura ~15 s en `\Device\NPF_{GUID}` (DLT 1) filtrando ethertype `0x888E`, evento `eapol-detected`, borrado del perfil y restauración del estado previo. **Fase B**: conversor de EAPOL-Key ethernet (M1/M2) a `.22000` `WPA*02*` válido (MIC/ANonce/EAPOL blob/MAC/SSID), dedupe y validación con `inspect_hash.total>0`. **Fase C**: herramienta IA `trigger_handshake` + comando de consola; éxito = `.22000` válido + `.pcapng`, no contraseña. Restricciones: solo AP; clave falsa NO persistente; sin kick `FIRMWARE(8)`; radio restaurada al terminar. Riesgo medido a verificar: Windows puede no completar la asociación con clave errónea o el driver puede no exponer EAPOL en managed. | **IMPLEMENTADA PERO VEREDICTO NEGATIVO EN ESTE HW (2026-11-22)**: `wifi_probe_trigger` + `convert_ethernet_eapol` (DLT 1 y 127) + herramienta IA y comando «gatillo» están en código con 43 tests verdes. Medición real contra La Fory 3H: `netsh connect` OK, NPF_WIFI_ en managed capturó **336 paquetes** con **0 frames EAPOL** (solo 2 beacons del AP). El driver/stack de Windows NO expone el 4-way handshake de su propia asociación en este adaptador, así que no se puede generar `.22000` con este método. No se declara ✅: queda como intento documentado; **RETIRADO 2026-12-03**: `wifi_probe_trigger` no registrado, `trigger_handshake`/`iaTriggerHandshake` eliminados, `wpa2_trigger` eliminado en 1.0.12; `audit-wiring` anti-regresión. La vía fiable sigue siendo cliente real + deauth (`detect_clients` + `deauth_burst`/`aic_handshake`). |
| E0-25 | PMKID provocado por Association Request fabricada (sin cliente) | Fase A: binario `rt3070_assoc` (USB crudo, TXINFO+TXWI+802.11 como `deauth.rs`) que envía Authentication Request (open, seq 1) y Association Request con SSID IE y RSN IE (AKM 00-0F-AC:2, AES, PMKID count 1 en cero) desde una MAC propia, en el canal del AP. Fase B: captura con RT73 monitor de la (Re)Association Response y extracción del PMKID del RSN IE → línea `WPA*01*` válida (con ESSID y MAC del AP), dedupe y validación con `inspect_hash.total>0`. Fase C: herramienta IA `pmkid_probe` + comando de consola. Éxito = `.22000` con PMKID real + `.pcapng`, no contraseña. Sin kick `FIRMWARE(8)`, solo AP; veredicto honesto si el AP no responde o no incluye PMKID. | **IMPLEMENTADA, VEREDICTO NEGATIVO EN ESTE AP (2026-11-23)**: `rt3070_assoc` envía Auth+Assoc Request con RSN IE/TXDONE reales (incluso con ACK en TXWI y capabilities ESS+Privacy), pero la captura del RT73 solo ve ACKs del AP (**188 frames 1/13, 0 Association Response, 0 PMKID**). El conversor `convert_assoc_pmkid` y la herramienta IA `pmkid_probe` están en código con tests verdes, pero no producen material aquí. No se declara ✅. Sigue abierta la vía de cliente real / `.22000` externo. |
| E0-28 | Wordlist propuesta por la IA (Ollama genera candidatas) | Herramienta `generate_dictionary_ai(ssid,bssid,hints,model,limit)` + comando de consola `diccionario-ia`: prompt LOCAL a `127.0.0.1:11434/api/generate`, parseo de texto/JSON, filtro (3..64 chars imprimibles sin espacios, dedupe, tope), escribe `tools/wordlists/<ssid>-ia.txt` y devuelve recuento REAL releyendo el fichero; sin Ollama o sin candidatas válidas → error accionable, nunca éxito simulado. Registrada en la whitelist de `ollama_tools` y en `IA_TOOL_SPECS`. Uso autorizado (SSID propio/autorizado). | ✅ **2026-11-23**: `generate_dictionary_ai` funciona E2E en la app instalada con `hermes3:8b`: `miwifi_apum-ia.txt` con **202 líneas reales** (releídas del disco; `sagemcomdef0-ia.txt` 171/60 en pruebas previas). Prompt local con `.no_proxy()` y URL `localhost` (medido: `127.0.0.1` fallaba de forma intermitente en este equipo). Comando de consola `diccionario-ia` + herramienta IA en la whitelist. `crack_custom` con esas 202 candidatas sobre un handshake real de `MIWIFI_APUM` → **0/202 recuperados, sin `.cracked`** (veredicto honesto: la clave no está entre las candidatas generadas). |
| E-27 | Cazador automático de handshake (sin botón) | Al seleccionar objetivo se guarda y arranca un bucle `deauth+watch` en segundo plano dentro de la app; se reanuda al abrir si había objetivo. Logs `[cazador]` en la consola única, estado en `#hunter-status`, parada al capturar EAPOL o con «Detener»; un ataque manual lo detiene para no solapar TX. ✅ 2026-11-23 (verificado CDP arranque/parada). |
| E-26 | Recuperación automática de la radio cuando netsh ve 0 redes | `doScan` detecta `monitor_status.mode=monitor`, intenta `restore_managed` + reescaneo; si sigue a 0, lanza `scripts/reset_wifi.ps1` elevado (UAC) con `wifi_reset_admin`, espera y reescanea. Script empaquetado en NSIS, log en `%TEMP%\uifipill_wifi_reset.log`. Aprobada por el usuario 2026-11-23. | ✅ 2026-11-23 — implementada; reset elevado medido manualmente con 8 redes recuperadas |
| E0-29 | Cazador masivo dinámico sobre cualquier red del scan | El cazador no debe depender de una lista fija de SSIDs: al invocarse, llama a `scan_wifi`, filtra todas las redes WPA2 con BSSID y canal válidos y, para cada una, activa monitor en su canal, dispara deauth real (`detect_clients` + `deauth_burst`; `wifi_probe_trigger` retirado 2026-12-03) y convierte el EAPOL a `.22000` real. Logs `[cazador-masivo]` en la consola única, parada con Detener, y restauración a managed al terminar. Sin botón nuevo: se lanza desde la consola (`cazar todas`). Debe funcionar con cualquier red que aparezca en el scan, no con un listado hardcoded. | ✅ **2026-11-24**: `huntAllNetworks()` lee `scan_wifi` (30 redes / 28 objetivos WPA2 medidos), itera TODAS las redes sin lista fija, dispara `detect_clients` + `iaDeauthBurst`/`aic_handshake` (gatillo `wifi_probe_trigger` retirado) y convierte cada EAPOL; comando de consola `cazar todas`, parada con Detener (`_huntAllStop`) y restauración a managed. Además, tras capturar handshake se lanza **auto-crack acotado** (5 min máx por AP, con cancelación real) tanto en objetivo único como en la pasada masiva. Evidencia: `autoCrackHandshake` ejecutado sobre `Q0030207711424` → plan real, rockyou agotado, `dive.rule` en curso, corte a los 5 min por el límite. **Modo dirigido (decisión del usuario) + D-19 (2026-12-08)**: el cazador sigue solo a la última red válida; seleccionar otra cancela barrido/auto-crack y cambia el foco **pero NO inicia TX**. Para arrancar/redirigir ataque hace falta pulsar Atacar + `ensureAttackTargetAuthorized`: confirmación explícita por objetivo, SSID+BSSID+banda+canal+acción, clave `BSSID|SSID`, `_aicHuntStopRequested`, `_hunterStopRequested`, `_hunterGen`, `_aicCancelRequested`, `_huntAllStop`, `stopHunter`, `stopAicHunter`, fail-closed sin diálogo. Si `checkPmfGate` (sólo al atacar) falla por MFPR=1 confirmado, no se transmite. Evidencia histórica pre-D-19 CDP (selección arrancaba hunt; D-19 lo retira): `sagemcomDEF0` activo → `Livebox6` con gate=false sigue en `sagemcomDEF0` → `Q003` con gate=true cambia a `Q003`, siempre activo. Lint OK, vite OK, 48 tests, NSIS reinstalado. |
| E0-30 | Caza con CLIENTE REAL (sin clave falsificada) | `wifi_probe_trigger` usa una clave `WrongPass…` y su M2 lleva MIC de esa clave falsa → handshake inútil. Nuevo comando `detect_clients(ifaceGuid,bssid,durationSecs)` sobre captura en monitor (802.11 Data/QoS, addr2/addr3). El cazador: fija canal → detecta STAs del BSSID → `deauth_burst` dirigido a una MAC real → `capture_until_eapol` → `convert_ethernet_eapol` → auto-crack. Si no hay clientes, se dice honestamente y NO se fabrica material. `trigger_handshake` se retira del cazador y del plan IA. RT3070 vuelve a WinUSB para TX real (revert_winusb.ps1, UAC aprobado). | **EN CURSO (veredicto parcial 2026-11-24)**: implementado y medido: `detect_clients` halla STAs reales (tras filtrar multicast, otra BSS del mismo AP y WDS), `usb_raw_status` vuelve a `success:true` con WinUSB, y el deauth dirigido/broadcast da **TXDONE real** (40 frames en una tanda). Pero en 4 ciclos de 90 s con clientes detectados **no apareció ningún EAPOL**: esos dispositivos no se reconectan. Sin cliente que reassocie no hay handshake honesto posible; no se fabrica material. Código sin commitear. |
| M-16 | `crack_custom` con rutas relativas | hashcat se lanza desde `tools/`; un `.22000` relativo existía para la app pero no para hashcat (`No hashes loaded`) y el `.cracked` caía en `tools/`. Se resuelven a absolutos hash, wordlist y ruta de salida antes de lanzar. | ✅ 2026-11-24 implementada (memory cont.56; `crack_custom` absolutos; `.cracked` junto al hash). |
| M-15 | Gate PMF y plan IA universales (cualquier red) | Decisión del usuario al seleccionar un hotspot móvil sin beacons: (a) `checkPmfGate` reintenta 6 s + 12 s y, si RSN sigue sin confirmarse, **NO bloquea**: habilita la vía universal de handshake (solo bloquea MFPR=1 confirmado); (b) prompt de Ollama unificado: `trigger_handshake` (dos radios, sin deauth, sin clientes) como vía universal, sin `pmkid_probe`/`wps_pin` ni contradicciones; (c) `hasForced` acepta `trigger_handshake`, plan mínimo lo usa y se elimina el skip que lo descartaba. | ✅ **2026-11-24**: `checkPmfGate` con BSSID inexistente (sin beacons) devuelve `ok=true, blocked=false`, es decir ya no bloquea: habilita la vía universal. Lint OK, vite OK, NSIS reinstalado. Sin commit. |
| M-14 | `crack_custom` acepta el nombre de regla del desplegable | El constructor hashcat rellena `#crackx-rule` solo con nombres (`dive.rule`), pero `crack_custom` exigía una ruta existente y fallaba con «No existe la regla: dive.rule». Ahora resuelve el nombre con `crack_plan::find_rule` (hecho `pub(crate)`) o acepta ruta absoluta. Verificado: `crack_custom` con `rule='best66.rule'` → hashcat real, `Recovered 0/1`, `exit 1`, sin error de ruta. | ✅ 2026-11-24 implementada. |
| M-13 | Evitar bucle de crack sobre el mismo AP y regla inviable en el plan | (a) `rockyou+dive` (~1,4×10¹² combinaciones) se omite en el plan automático con motivo «usar crack_custom manual»; se añade `rockyou+best66` (coste acotado) para no perder cobertura; (b) `autoCrackHandshake` lleva `_autoCrackTried` por BSSID: un handshake nuevo del MISMO AP no relanza el plan (misma contraseña), se limpia al cambiar de objetivo. | ✅ **2026-11-24**: `crack_plan_preview` real muestra `rockyou → rockyou_best66 → (rockyou_dive SKIP con motivo) → pcfg(SKIP) → máscaras`, sin etapa de 5 min. `autoCrackHandshake` con BSSID ya en `_autoCrackTried` devuelve `null` sin lanzar plan. 50 tests, build 0 warnings, NSIS reinstalado. Sin commit. |
| M-12 | El cazador NO se queda parado tras capturar material | Al capturar handshake se usa `pauseHunterForAttack()` (pausa temporal, no `stopHunter`) y `autoCrackHandshake()` llama a `resumeHunterIfPaused()` en `finally`, de modo que la caza dirigida continúa sobre la misma red; si el usuario pulsa Detener, `stopHunter` deja `_hunterPaused=false` y no se reanuda. Aplica al cazador de una red (ramas deauth y gatillo) y a la caza masiva. | ✅ **2026-11-24**: verificados CDP los 5 estados del ciclo sobre `Q0030207711424`: `ACTIVO` → `⚡ HANDSHAKE CAPTURADO` → `PAUSADO` → `[auto-crack] plan terminado sin clave` → `reanudando…` → `ACTIVO` de nuevo (`active=true, paused=false`). Lint OK, vite OK, NSIS reinstalado. Sin commit. |
| M-11 | No dar falsos negativos cuando hashcat está ocupado | `check_hashcat_instance()` detecta `Already an instance … running on pid` en stderr y aborta la etapa con veredicto explícito («FALSO NEGATIVO EVITADO»), sin lanzar el resto del plan. Antes las 10 etapas devolvían «agotada sin coincidencia (exit -1)» aunque no hubieran probado una sola clave (pid 2068 colgado desde las 9:57, medido en el log del usuario). | ✅ **2026-11-24**: verificado con auto-crack real: `rockyou` `exit 1` auténtico y `dive.rule` ejecutándose, sin «Already an instance». 49 tests, build 0 warnings, NSIS reinstalado. Sin commit. |
| M-10 | Plan de crack: priorizar wordlists y acotar máscaras + watchdog vivo | Decisión del usuario 2026-11-24 tras ver el log de `sagemcomDEF0` (horas en `?d×10` antes de rockyou): (a) orden estable keygen → wordlists/reglas → PCFG → máscaras; (b) máscaras del plan limitadas a 10^8 con motivo explícito de salto para 10^9/10^10 (seguen disponibles manualmente vía `crack_custom`); (c) watchdog se rearma con `attack-stage`/`attack-progress` de `crack_plan`, para que una etapa larga no libere el lock de UI mientras hashcat sigue corriendo. Test de orden/cota. | ✅ **2026-11-24**: `crack_plan_preview` devuelve 6 etapas en orden `wordlist → wordlist_rule → pcfg → mask`, con máscaras >10^8 marcadas `enabled=false` y motivo explícito. Watchdog se rearma con eventos reales. `npm run lint` OK, `vite build` OK, `cargo test --lib` 48 passed / 0 failed / 8 ignored, `cargo build --release` 0 warnings, NSIS reinstalado. |
| M-09 | El cazador NO se reanuda solo al abrir la app / tras reiniciar Windows | Decisión del usuario 2026-11-23: al cargar la app se borra el objetivo guardado y `maybeAutoHunter` NO llama a `startHunter`; el cazador arranca solo cuando el usuario selecciona una red. Además, al cerrar la app (`beforeunload`) se borra el objetivo y se detiene el cazador, para que no quede ataques pendientes tras un reinicio. Guardia en `audit-wiring.cjs`. | ✅ **2026-11-23**: verificado con CDP en la app instalada: al arrancar `stored=null, active=false`; después de sembrar `uifipill_hunter_target` con un objetivo y recargar, `stored=null, active=false, status=""` (no se reanuda). `npm run lint` + guardia nueva OK, `vite build` OK, `cargo test --lib` 47 passed, NSIS reinstalado. |
| M-08 | Tres fallos del plan IA del log 2026-11-23 | (a) `crack_hash` NO se lanza cuando `convert_pcap` dio `hash_count=0` (se omite con motivo, sin contarse como fallo); (b) `wifi_probe_trigger` elige el adaptador cliente (no el de monitor) y pasa `interface=<nombre>` a `netsh wlan connect` — obligatorio con dos radios; (c) `iaDeauthBurst` consulta `usb_raw_status` antes del preflight y aborta con aviso accionable si el RT3070 sigue en netr28ux, sin cambiar el driver automáticamente. | ✅ **2026-11-23**: (a) `crack_plan_run_bg` rechaza un `.22000` sin líneas `WPA*01/WPA*02` con mensaje accionable (evidencia: error devuelto antes de lanzar hashcat) y el orquestador IA omite `inspect_hash`/`crack_hash` si `hash_count=0`; (b) `wifi_probe_trigger` elige el adaptador NO monitor, normaliza el nombre corto (`Wi-Fi 5`) y pasa `name=`/`interface=` sin comillas literals → **`conectar=true`** medido, antes daba «Faltan uno o varios parámetros»; (c) `iaDeauthBurst` aborta con aviso RT3070/netr28ux y el cazador cambia al gatillo de dos radios; conversor EAPOL arreglado para QoS Data (subtipo 8), EAPOL-Key tipo 3 y versiones 1/2 → **2 handshakes `WPA*02` reales convertidos** (`npcap_capture_1795464419_eth.22000` / `1795464302_eth.22000`, `inspect_hash.total=1`). |
| M-07 | Consola única (verbose + historial + IA) | Un solo panel de 560 px con barra de herramientas y una entrada; se conservan los IDs `#live-cv`, `#cv`, `#console-lines`, `#console-term`, `#console-input`; 0 huérfanos; verificado en CDP (`panels:1`, `height:560`, funciones IA intactas) | ✅ 2026-11-22 |

## Historias de mantenimiento (M)

| ID | Historia | CA | Estado |
|---|---|---|---|
| M-01 | Puesta en orden de docs + spec/ | Docs sin contradicciones; `spec/00..04` existen; sesión 2026-10-06 en memory | ✅ 2026-10-06 |
| M-02 | Trabajo 10-01/10-05 commiteado | `git status` limpio (o solo ignorados) tras aprobación explícita del usuario | ✅ 2026-10-06 (`64bb5d0`, `d193a30`, `33b2b6b`, push `a1b5ba3`) |
| M-03 | Basura de raíz eliminada | `1` y `yye` fuera del repo (eran dumps de captura, ~1,2 MB) | ✅ 2026-10-06 (borrados; logs → `.gitignore`) |
| M-04 | Verificación completa post-docs | lint + vite + cargo build 0 warnings + cargo test --lib 35 passed / 0 failed / 8 ignored | **CERRADA 2026-11-19**: cargo test --lib = 35 passed (vs 30/8 de 2026-11-18). E0-16/E0-17 implementadas. M-04 queda verde.
| M-05 | UI Ataque minimalista con tabla de resultados | Tab Ataque reducido a barra (objetivo + Iniciar/Detener + Kit Pwnagotchi) + tabla de resultados (flex:1) con columnas Red/BSSID/Canal/Estado/Evidencia/Clave; logs colapsables; bloque avanzado oculto intacto; 0 ids/handlers/invokes huérfanos | En curso 2026-11-20 |
| M-06 | Logs en tiempo real + anti-bloqueo en ataques automatizados | Flush inmediato con tab activo; acumulación si oculto y pintado al volver; techo de cola; progreso granular por paso; watchdog 10 min libera lock | En curso 2026-11-20 |

## Reglas de aceptación transversales
- Cualquier CA hardware exige salida real pegada en `memory.md` (fechas arriba).
- Nueva historia → añadir fila aquí ANTES de implementar (SDD).
- CA imposible en Windows (Npcap #85, etc.) → se documenta el límite medido y
  la historia documenta el límite medido; no se declara ✅ con workaround no probado.

## Addendum 2026-11-27 — E0-30 / veredicto 5 GHz (AIC8800D80)
Historia E0-30 sigue **EN CURSO**, pero el bloqueo de captura ya no es "no hay clientes
que reassocien" sino **RX de monitor inexistente en este dongle Windows**: medido 0 tramas
con dos drivers WHQL (6.40.60.214 y 14.46.40.668), ch1/6/11/36/100, ambos nombres Npcap,
`pcap_geterr` vacío y `pktmon`/NDIS a 0; en managed el mismo chip entrega 802.11 real.
El parche Linux `ggorbi99-dev/aic8800-monitor-injection` corrige inyección/vif, **no RX**.
Deuda D-10 abierta en `spec/03-PENDIENTES.md`; detalle completo y rollback del driver en
`memory.md` sesión 2026-11-27 (cont. 4). Vía para CA: sin ruta Windows nativa.
RT3070+RT73 en 2.4 GHz sin verificación en este HW. WSL2 caído (D-11).

**Addendum 2 (2026-11-27, cont. 5):** el mismo dongle AIC8800 **sí captura EAPOL en modo
managed** durante un reconnect (451 tramas / 4 mensajes, MIC verificado) y el hash
`.22000` resultante fue crackeado por hashcat (1/1, `.cracked` real). Se corrigió además
`pcap_convert.rs`, que escribía el MIC a ceros y hacía imposible crackear cualquier
handshake generado por la app (D-12). Esto habilita la CA de E0-30 para la red,
pero **no sustituye** al modo monitor para objetivos ajenos (sigue en D-10).

**Addendum 3 (2026-12-01):** corregido el ESSID vacío en `pcap_convert.rs` para hashes
PMKID y EAPOL. El conversor extrae el SSID de beacon/probe response/(re)assoc request del
pcap y usa el valor del caller como prioridad. Evidencia real: captura managed 1084/1002
paquetes, 1 PMKID + 1 handshake, `.22000` con `La Fory 3H`, hashcat **2/2 Cracked**
`987654321@@`. La vía validada sigue siendo managed reconnect -> Npcap -> `.22000` ->
hashcat; el RX monitor del AIC8800 permanece cerrado (D-10).

**Addendum 4 (2026-12-01, cont. 2):** power-cycle físico confirmó 8D80 ROM bajo WinUSB,
pero `DBG_MEM_READ`/la carga U02 oficial dieron Timeout y el 8D83 no respondió por
bulk IPC después del rebind. `aicloadfw` sí pudo cargar el firmware y devolver el
dispositivo a 8D83 managed: 31 redes visibles. El objetivo de monitor/RX/TX por
WinUSB sigue bloqueado hasta obtener ACK real de ROM/IPC; no se considera resuelto.

**Addendum 5 (2026-12-01):** corregidos dos errores del cliente WinUSB en `aic_fw.rs`.
`ME_CONFIG_MONITOR_REQ` es `LMAC_FIRST_MSG(TASK_ME) + 17` (`0x1411`), según el enum
Linux; el valor anterior `85` no era su ID. Además, el lector de EP81 ahora separa
`USB_TYPE_CFG_CMD_RSP` de los paquetes RX y no los interpreta como CFM. En una prueba
pasiva reversible, con hot-rebind mientras la radio escaneaba y `AIC_NOHALT=1`, el
firmware contestó CFM `0x1412`; monitor en 2412 MHz recibió **25 tramas reales en 12 s**
(23 management, 1 data, 1 control). El rollback dejó activo el driver COMFAST
`oem410.inf`, 8D83. Esto confirma RX monitor raw en canal 1; no demuestra EAPOL/PMKID,
5 GHz, captura sostenida ni TX. No se ejecutó `FIRMWARE(8)`.

**Addendum 6 (2026-12-01):** el test corto anterior no demostraba recepción sostenida.
En una escucha de 60 s con `MM_SET_FILTER=0x7fffffc` solo se contaron 2 tramas de control.
El driver Linux tiene `CONFIG_RWNX_MON_RXFILTER=n` por defecto y no aplica ese filtro
raw. Quitando únicamente esa escritura y manteniendo el mismo CFM/canal, el test
continuo recibió **2976 tramas en 60 s** (1754 management, 1006 data, 216 control;
0 EAPOL). Se confirma RX monitor sostenida por WinUSB en canal 1. Todavía no se mide
otro canal, 5 GHz ni captura EAPOL/PMKID. También se corrigió el test de rollback para
esperar el driver final 8D83 (`aicusbwifi/oem410.inf`), no aceptar como final el PID
ROM 8D80; el dispositivo quedó verificado en managed. Sin TX ni `FIRMWARE(8)`.

**Addendum 7 (2026-12-01):** `aic_fw.exe monmulti 2412,2437,5180 12` configuró
cada frecuencia mediante CFM `0x1412` sin reinicializar el LMAC entre canales.
Recepción pasiva medida durante 12 s/canal: 2412 MHz **1342** frames, 2437 MHz
**565**, 5180 MHz **306**; suma **2213** (1579 management, 426 data, 208 control),
EAPOL=0. Confirma RX monitor WinUSB en canales 1/6 de 2.4 GHz y canal 36 de 5 GHz.
El script reversible verificó la restauración de `oem410.inf`, servicio
`aicusbwifi`, estado OK y scan managed. Se corrigió el test para usar una sola
monitor vif y reconfigurar canal con `ME_CONFIG_MONITOR_REQ`; no se ejecutó TX ni
`FIRMWARE(8)`. Sigue pendiente validar EAPOL/PMKID y el `.22000` en el entorno.

## Addendum 2026-12-01 - E0-31: AIC8800D80 TX por WinUSB (`aic_fw`)

| ID | Historia | Criterio verificable | Estado |
|---|---|---|---|
| E0-31 | Habilitar TX/deauth en el driver propio AIC8800D80 WinUSB (`driver_re/usb_tx/src/aic_fw.rs`), no reutilizar TXWI RT3070. | `aic_fw aic_deauth <BSSID> [count] [DA|broadcast] [reason] [delay_ms] [freq]` construye 802.11 deauth subtype 12 (26 B), `txdesc_api` Linux fullmac 28 B + `usb_header` 4 B + pad4 en data EP1 (`EP_DATA_OUT`, no EP2 IPC), flags `TXU_CNTRL_MGMT`, `tid=0xFF`, `staid=0xFF`, `vif_idx`; NO `MM_TX` inventado; NO `FIRMWARE(8)`. Unitarios: `cargo test --bin aic_fw` **11 passed**; `cargo build --release` **0 warnings**. EXITO REAL pendiente de HW: `TXDONE success`/monitor independiente/EAPOL; escribir USB no se declara TX al aire. | **IMPLEMENTACION INICIAL, NO PASS RF.** Fuente Linux revisada `aicwf_usb_bus_txdata` + `ipc_shared.h`; hardware no probado en esta revision; no deauth propio AIC aun medido. |

### Actualizacion 2026-12-02 - E0-31 MEDIDO (TX 5 GHz)

| ID | Historia | Criterio verificable | Estado |
|---|---|---|---|
| E0-31 | TX/deauth AIC8800D80 WinUSB (`aic_fw`) en 5 GHz | `aic_fw aic_probe <BSSID> <SSID> 5180` recibe probe responses **dirigidas a nuestra MAC** (`to_us>0`): TX al aire confirmado. `aic_fw aic_action <BSSID> 5180` y `aic_fw aic_deauth ... 5180 cfm` devuelven `USB_TYPE_CFG_DATA_CFM=0x12` con `tx_done`. `hostdesc.ac=3 (VO)`, `status_desc_addr=1<<30|rate` (OFDM 4=6M/8=24M; 0=CCK solo 2.4 GHz) o `1<<31` para pedir CFM. `cargo test --bin aic_fw` **15 passed**; build **0 warnings**. | **TX 5 GHz PASS (medido 2026-12-02)**: red `La Fory 3H`, 5180 MHz, `to_us=6/7/7`; deauth `TXDONE=true` (unicast status=1, broadcast status=9). **E2E cliente desautenticado pendiente**; sin monitor independiente 5 GHz. No `FIRMWARE(8)`. |
### Actualizacion 2026-12-02 (cont.) - E0-31 E2E deauth 5 GHz: NO efectivo aun

| ID | Historia | Criterio verificable | Estado |
|---|---|---|---|
| E0-31 | E2E deauth a cliente real en 5 GHz (AIC8800D80 WinUSB) | `aic_fw aic_deauth_client <BSSID> 5180 ...` descubre cliente, envia deauth con SA=BSSID y observa re-asociacion. `aic_rsn` lee RSN IE. `aic_spoof` prueba si el firmware transmite SA falsificada. | **TX 5 GHz PASS; deauth a cliente NO PASS (medido 2026-12-02)**: tx=5/5 `TXDONE=true` pero el cliente `20:fe:00:77:a7:57` sigue con datos (frames_after=101, data_after=28, reassoc=0). PMF descartado (`MFPC=0 MFPR=0`, AKM PSK). Bit ACK del CFM no fiable. Hipotesis: firmware descarta SA spoofed; `aic_spoof` pendiente en HW. No se declara deauth E2E funcionando. |
### Actualizacion 2026-12-02 (cont. 2) - E0-31 deauth al aire CONFIRMADO (2,4 GHz) + spoofing SA

| ID | Historia | Criterio verificable | Estado |
|---|---|---|---|
| E0-31 | Deauth AIC8800D80 por WinUSB (`aic_fw`) | `aic_authspoof` demuestra SA falsificada al aire (respuesta del AP a esa MAC). `aic_deauth_client <BSSID> <freq> ... [vifmac|bssid] [reason]` desautenta y observa re-asociacion. | **DEAUTH 2,4 GHz PASS (medido 2026-12-02)**: victima RT73 `00:0e:2e:4d:ee:4b` en `d8:a7:56:31:bf:13` ch1: 10/10 deauth, `assoc/reassoc (st=0)` 16 ms despues, `reassoc=1`, ping `45/42/3` (6% perdido). **Spoofing SA CONFIRMADO** (`auth_rsp=45 to_sa=44`). TX 5 GHz PASS; deauth 5 GHz mismo path pero **falta victima en 5 GHz**. Bit ACK del CFM no fiable. No `FIRMWARE(8)`. |
### Actualizacion 2026-12-02 (cont. 3) - E0-31 DEAUTH 5 GHz PASS

| ID | Historia | Criterio verificable | Estado |
|---|---|---|---|
| E0-31 | Deauth AIC8800D80 por WinUSB en 5 GHz | `aic_deauth_client <BSSID> 5180 ... [vifmac\|bssid] [reason]` envia deauth con SA=BSSID y observa una Reassociation Request del cliente al BSSID 5 GHz. | **DEAUTH 5 GHz PASS (medido 2026-12-02)**: BSSID `d8:a7:56:31:bf:14` (5180 MHz), cliente `42:81:41:55:4f:69`: 10/10 deauth, `assoc/reassoc (st=2) -> AP` 22 ms despues, `reassoc=1`. Segunda corrida (`98:54:1b:3d:46:b8`) quedo sin tramas. Junto a: TX 5 GHz PASS, spoofing SA PASS, deauth 2,4 GHz PASS (RT73). Pendiente: integracion en la app. No `FIRMWARE(8)`. |
### Actualizacion 2026-12-02 (cont. 4) - E0-31 DEAUTH 5 GHz CON VICTIMA (movil) PASS

| ID | Historia | Criterio verificable | Estado |
|---|---|---|---|
| E0-31 | Deauth AIC8800D80 por WinUSB en 5 GHz con victima | `aic_kick_flood <BSSID> <freq> <client> <flood_secs>` desautenta un cliente y se observan Authentication + Association de vuelta. | **PASS (medido 2026-12-02)**: movil `42:81:41:55:4f:69` en `d8:a7:56:31:bf:14` (5180 MHz): `aic_kick_flood ... 10 1 10` -> 210 frames enviados; `auth (st=11)` x3, `assoc/reassoc (st=0)` x4, `data=0` durante el flood, `max_gap_ms=14272`; `FLOOD CONFIRMADO`. El deauth puntual (`aic_deauth_client`, x10) NO basto: los moviles re-asocian rapido. Junto a: TX 5 GHz PASS, spoofing SA PASS, deauth 2,4 GHz PASS. Pendiente: integracion en la app. No `FIRMWARE(8)`. |
### E0-32 APROBADA 2026-12-02 - Integracion del deauth AIC8800D80 en la app

| ID | Historia | Criterio verificable | Estado |
|---|---|---|---|
| E0-32 | Como usuario, quiero desautenticar mi propio cliente en 5/2,4 GHz desde la app UI sin salir de UIFIPILL, sobre el AIC8800D80, con rebind WinUSB reversible y restauracion del driver vendor. | Comando Tauri `aic_deauth` (registrado `usb_raw::aic_deauth`; nombre confirmado 2026-12-06) que: 1) comprueba binding vendor `aicusbwifi/oem410.inf`, 2) rebind a WinUSB (`UpdateDriverForPlugAndPlayDevices` o pnputil, con UAC), 3) invoca `aic_fw.exe aic_kick_flood <BSSID> <freq> <client> <flood_secs> <reason>`, 4) restaura vendor en `finally`, 5) reporta `assoc`/`auth`/`max_gap_ms`/honesto sin simular. UI: seleccion de cliente + confirmacion. | **APROBADA / IMPLEMENTADA** (lint+vite+cargo 0 warnings+58+18 tests; script E2E rebind+restauracion PASS `result=0`; efecto al aire medido E0-31; packaging NSIS `aic_fw.exe`+`aic_deauth.ps1`+`aic_winusb_pkg` empaquetado (D-14 cerrada); E2E al aire condicional `success=result==0&&(assoc>0||auth>0)`; D-17 abierta para revalidar M1+M2; ver memory cont. 25/26/27 + 1.0.83). |
### E0-32x APROBADA 2026-12-04 - Handshake AIC 1 paso + cazador automatico + retarget + UI robusta
Historia: con AIC8800D80 (sin Npcap monitor), conseguir material crackeable
(PCAP EAPOL M1+M2 -> `.22000` -> hashcat) de forma automatica, robusta y honesta.

Criterios de aceptacion (verificados lint + NSIS; evidencia en memory.md cont. 11-18):
1. UAC una sola vez al arrancar; no re-pedir durante la sesion.
2. Handshake 1 paso `aic_handshake` (deauth + flood bidireccional + captura EAPOL +
   M1/M2/M3 + PMKID-KDE + clientless auth->M1 + doble banda hermana misma SSID
   OUI +-8b + convertir + hashcat) integrado en cualquier ataque.
3. Banda 5 GHz vs 2.4 GHz explicita en logs/UI; distinguir en deauth.
4. Serializacion `aic_lock` + `_aicBusy`; no dos rebinds WinUSB; `.result.code`
   real; reintento; pcap len>24; no lanzar crack sobre `.22000` vacio; mensajes
   honestos (candidates=0/no PMKID/no M2 no es bug; no se inventa m2/crack).
5. MODO AUTOMATICO `_autoHunt`: cazador AIC en bucle hasta material o Detener.
6. CAMBIO DE OBJETIVO reinicia todo hacia el nuevo; no heredar material de otra red.
7. Boton rescan; `F5`/`Ctrl+R` rescan no recarga; contextmenu sin Recargar;
   logs persistidos `localStorage` `uifipill.log.v1`; no reiniciar UI ni borrar
   logs; limpiar solo explicito.

### E0-32y APROBADA 2026-12-04 (cont. 28) - Restauracion vendor al arrancar + anti-fakes
Historia: si una captura AIC anterior se cerro/mato antes del `finally` de
`aic_deauth.ps1`, el dongle queda en WinUSB y la antena deja de ser WiFi (netsh=0).
Ademas, algunos logs afirmaban exito sin evidencia real.

Criterios de aceptacion (verificados lint + vite + cargo 0 warnings + 61 tests):
1. Al arrancar (app ya elevada), `aic_vendor_restore` ejecuta `aic_restore_vendor.ps1`
   y ESPERA su `OK:` real (binding verificado con Get-PnpDeviceProperty); idempotente;
   sin UAC extra. Se ejecuta ANTES del auto-scan.
2. `aic_restore_vendor.ps1` empaquetado en `resources` (NSIS).
3. Anti-fakes: `usb_raw_init` solo loguea "OK" si `success`; Modo IA cuenta `✓`/
   "paso correcto" y `executed` solo si `res.success !== false` (nuevo contador
   `failed`); restauración a managed no se afirma sin verificar; eliminados
   hardcodes `~21.8M` y `6/8 frames`.


### E0-33 APROBADA 2026-12-05 - La captura AIC no se queda en el rockyou suelto

Historia: como usuario, cuando `aic_handshake` captura EAPOL y genera un
`.22000` valido, el crack debe ejecutarse con el pipeline dirigido
(`crack_plan`: keygens -> wordlists/reglas -> PCFG -> mascaras) y NO con un
`rockyou` aislado; ademas la app no debe volver a gastar GPU en etapas que ya
se agotaron para ESE AP con el MISMO material.

Evidencia del problema (log 2026-12-05 07:55-07:58): `.22000` real de
`MIWIFI_APUM` (1 hash, `Parsed 1/1`), `hashcat -a 0 rockyou` suelto ->
`Exhausted 0/1` y mensaje "no crackeado con la wordlist". El plan bueno nunca
vio ese hash. `best66` sobre el mismo AP ya constaba agotado desde
2026-11-23 (memory cont. 37) y `_autoCrackTried` vive solo en memoria.

Criterios de aceptacion:
1. `aic_handshake` NO lanza hashcat; devuelve `hash22000`, `hash_count` real y
   `crack_delegated=true`. `success=true` solo si hay >=1 linea WPA*01/WPA*02
   (o `.cracked` previo); nunca se declara clave sin `.cracked`.
2. La UI (`runAicHandshake` y `usbRawHandshake`) encadena
   `autoCrackHandshake` (techo 5 min, `_autoCrackTried` por BSSID) cuando hay
   material real.
3. Registro persistente `%LOCALAPPDATA%\UIFIPILL\crack_ledger.json`:
   `{BSSID:{stage_id:{outcome,keyspace,at,material}}}`. Solo `outcome=exhausted`
   (nunca cancelado/falso negativo) permite omitir una etapa, y solo si el
   `material` coincide (ruta+tamano+mtime / mascara / version PCFG).
4. `crack_plan_preview` muestra esas etapas con `enabled=false` y
   `skip_reason` "ya agotada el <fecha> (N candidatas)". Comando
   `crack_ledger_clear` + `window.crackLedgerClear()` para reintentar.
5. Mensaje honesto en el auto-crack: etapas probadas vs omitidas.

Estado: **APROBADA / IMPLEMENTADA 2026-12-05** (verificacion en memory.md,
sesion 2026-12-05).

### E0-34 APROBADA 2026-12-05 - Crack para CUALQUIER red: municion real, varias vias y bruta cableada

Historia: como usuario, el crack de una red NO debe depender de una unica forma
(rockyou suelto) ni de material que el instalador no lleva. Cada red debe tener
varias vias cableadas y verificables, y el panel de assets debe decir la verdad.

Problemas medidos el 2026-12-05 (auditoria del PAQUETE instalado, no del repo):
1. `%LOCALAPPDATA%\UIFIPILL\_up_\tools` tenia 28 reglas y **0 wordlists**
   (`rockyou.txt` no existia): en el instalador las etapas `rockyou` y
   `rockyou+best66` se omitian SIEMPRE. El crack real quedaba en keygens+macaras.
2. `best64.rule` no existia en ninguna parte -> la etapa `rockyou_best64` era una
   referencia muerta (hashcat v7 y v8 no la distribuyen).
3. `list_crack_assets` contaba `env!("CARGO_MANIFEST_DIR")` grabado en
   compilacion: en el PC de desarrollo "veia 15 wordlists" que el paquete NO
   lleva; en otro PC veia 0.
4. La fuerza bruta numerica por tandas con control termico vivia en un script
   suelto de `%TEMP%` (fuera del repo, sin comando ni boton).
5. `pcfg_hints` pasaba `hintwords=...` a hashcat: hashcat v8 NO tiene esa opcion
   (el segundo posicional de `-a 4` es un RULESET) -> etapa muerta que fallaba.

Criterios de aceptacion:
1. El instalador lleva `tools/rockyou.txt` (14.344.391 lineas), `tools/wordlists/*`,
   `tools/rules/*` (incluida `best64.rule`) y TODO lo que hashcat v8 necesita en
   runtime: `hashcat-8.1.dll`, `liblzma/zstd/zlib1`, `bridges/`, `tunings/`,
   `tables/`, `tokensets/`, `pcfg/`, `feeds/`, `OpenCL/`, `modules/`.
2. `list_crack_assets` solo informa de rutas de RUNTIME (carpeta del hashcat que
   se ejecuta, `_up_/tools`, `_up_/tools/wordlists`, dirs de instalacion). Nunca
   rutas de compilacion.
3. Plan dirigido (`crack_plan`) con vias para cualquier red:
   - `dict_ssid`: diccionario generado del SSID/BSSID/pistas (`dictionary.rs`).
   - `dict_ssid_hybrid`: esas candidatas + 4 digitos (`-a 6`).
   - `mask_ssid_*`: patron del propio SSID (sufijo decimal -> `?d`, hex -> `?h`),
     keyspace <=10^6. Ej.: `Livebox-1234` -> `Livebox-?d?d?d?d`.
   - `hybrid_rockyou_1d`: `rockyou + ?d` (143 M, ~5 min), habilitada;
     `hybrid_rockyou_2d` (1,43 G, ~48 min) visible y fuera del plan automatico.
   - `pcfg_default`: visible con su coste REAL medido (26.386.266.585 candidatas
     = ~15 h en esta GPU) y deshabilitada; se lanza a mano con `crack_custom`
     modo 4 (nuevo en la UI). `pcfg_hints` eliminada (no existe en hashcat v8).
4. `crack_bruteforce_digits` (nuevo comando) + panel «Fuerza bruta numerica (por
   tandas)»: `?d x N` (8..12), tandas de 10^8, `--hwmon-temp-abort` configurable,
   `-w 1`, enfriado a <=70 C antes de cada tanda, checkpoint `.restore` por tanda
   si hashcat llego a escribirlo, estado `<hash>.bf<N>d.json` (reanudable), y al
   agotar el espacio se anota `exhausted` en el registro E0-33.
5. Nada de esta historia declara exito sin `.cracked` real (exit 0 de hashcat).

Estado: **APROBADA / IMPLEMENTADA 2026-12-05** (v1.0.81; verificacion detallada
en `memory.md`, sesion 2026-12-05 cont. 31). Deuda: E2E en la app instalada (D-15).

### E0-35 APROBADA 2026-12-07 - Clientes conectados por red en la UI (recuento pasivo)

Historia: como usuario, quiero ver en la tabla de escaneo cuantos clientes se
ven en CADA red (no solo en el objetivo), para elegir donde merece la pena
capturar un handshake sin atacar a ciegas.

Decisiones del usuario (2026-12-07): **1b** medir automaticamente tras cada
escaneo; **2a** ruta automatica (monitor Npcap si existe; si no AIC8800D80 por
WinUSB); **3b** numero + lista de MACs al hacer clic; **4a** aplicar tambien los
arreglos del review.

Criterios de aceptacion:
1. Columna «Clientes» en `#net-tbody` (7 columnas) con `–` cuando la red no se
   midio: NUNCA un 0 inventado. `0` significa «ningun STA transmitio en la
   ventana», no «sin clientes» absoluto (se indica en tooltip y detalle).
2. Tras cada escaneo netsh se lanza un recuento pasivo en segundo plano
   (`scan_clients_all`) sin bloquear el pintado; se omite si hay ataque/captura
   en curso. Boton «Contar clientes» para repetirlo a mano.
3. Una sola captura por ejecucion: `aic_lock` serializa AIC y `_aicBusy` cubre
   tambien monitor/deauth/scan de clientes; dos rebinds WinUSB nunca a la vez.
4. Ruta monitor: `activate_monitor` + `set_monitor_channel` por canal +
   `native_capture`, y `restore_managed` al terminar. Si no entrega ni una trama
   se reintenta por AIC (reutiliza `aic_mon_capture`, `aic_fw monmulti`, un UAC)
   y se dice en el mensaje.
5. El parser acepta DLT 127 (radiotap/Npcap), **105** (802.11 crudo del AIC) y 1.
   Atribuye cada STA a su BSSID con las reglas medidas (ToDS/FromDS, sin
   multicast, sin otra BSS del mismo router, umbral `minFrames`).
6. Sin TX y sin fakes: `success=false` si no hay tramas o si el vendor no se
   restauro (`result=2`); el pcap real se devuelve como evidencia.
7. Config unica en `config/uifipill.json` (`clientsScan.secondsPerFreq=4`,
   `minFrames=3`, `maxFreqs=8`); sin constantes dispersas.
8. Clic en el numero -> `#clients-detail` con las MACs y la ventana; `#sab-meta`
   muestra «👥 N» sin acumular texto al repetir la medicion.

Estado: **APROBADA / IMPLEMENTADA 2026-12-07**. Verificacion: lint 93/82, vite,
cargo release 0 warnings, `cargo test --lib` 74 passed (2 tests nuevos: DLT 105
y umbral/multicast), test-ia 25. E2E al aire pendiente de aceptar UAC (D-18).

### E0-36 APROBADA 2026-12-07 - Honestidad del recuento (canal real) + progreso y cancelacion

Historia: como usuario, no quiero que una red que la antena NO pudo escuchar
aparezca con «0 clientes» (falso 0); quiero ver «no medido» con el motivo, poder
seguir el avance del recuento y poder detenerlo sin dejar la radio en monitor.

Contexto: review 2026-12-07 de E0-35. `native_capture` devuelve `success=true`
aunque capture 0 tramas y `set_monitor_channel` devuelve un `ChannelResult` que
E0-35 ignoraba; con un monitor 2,4 GHz, una red de 5 GHz quedaba marcada como
medida con 0 clientes.

Criterios de aceptacion:
1. Un canal solo cuenta como MEDIDO si el cambio de canal fue aceptado
   (`ChannelResult.success`) y se oyeron tramas de ESE canal (campo CHANNEL del
   radiotap). Si no, la red queda `–` con motivo; nunca «0».
2. Cada trama se atribuye al canal pedido leyendo el radiotap (DLT 127); las
   tramas de otro canal se cuentan aparte (`off_channel`) y se informan.
   DLT 105 (AIC) y DLT 1 no llevan radiotap: se aceptan tal cual (no se puede
   verificar el canal, se dice en el mensaje).
3. El resultado incluye `skipped[]` (BSSID + motivo: canal no sintonizable,
   0 tramas, pcap ilegible, fuera de `maxFreqs`) y la UI lo pinta en el tooltip
   de `–` y en `#clients-detail`.
4. El fallback AIC entra si NO se pudo muestrear ningun canal (antes solo si
   `packets == 0`), no si ya hay canales medidos.
5. Progreso por canal por evento `clients-progress` (fase, canal, hechos/total)
   y cancelacion con `clients_scan_cancel` + campo `cancelled`. Cancelar restaura
   managed antes de salir y no lanza el fallback AIC.
6. El recuento automatico NO se dispara en el auto-scan de arranque; hay un
   checkbox «medir clientes tras escanear» persistido en `localStorage`.
7. Sin TX ni fakes: `success` sigue exigiendo tramas reales + vendor restaurado
   (`result=0`). Configuracion en `config/uifipill.json > clientsScan`.
8. Tests: parseo del canal radiotap, filtro por canal (tramas de otro canal no
   atribuyen clientes), DLT 105 sin radiotap sigue aceptandose y round-trip
   canal<->frecuencia.

Estado: **APROBADA / IMPLEMENTADA 2026-12-07**. Verificacion en `memory.md`
(cont. 41). E2E al aire sigue pendiente de aceptar UAC (D-18).

## Corrección 2026-12-10 — estados superseded y E0-37 (revisión profunda v1.0.92)

- **E0-36 / D-18**: E2E verificado el 2026-12-08 (cont. 51); la frase «E2E al
  aire sigue pendiente» de arriba queda superada. D-18 se mantiene como cota
  inferior honesta (0 = sin clientes visibles en ventana, no absoluto).
- **E0-16 / E0-17**: los «restos D-07» están cerrados (hashcat v8.1.0 E2E,
  D-16/D-07 en spec/03). E0-32 ya no exige confirmación por objetivo: los
  avisos de propiedad se eliminaron (cont. 60); se mantiene que seleccionar
  una red NO inicia TX.
- **E0-37 — RX AIC por URB completo**: `aic_fw::RxFrames` recorre todas las
  tramas de cada URB agregada (data `pkt_len + RX_HRL`, config
  `4 + roundup(pkt_len,4)`, cont. 66); rutas CFM/control también recorren
  paquetes (`urb_packet_at`, cont. 68). CA: tests sintéticos multi-paquete +
  diagnóstico `AIC_RX_URBS … short/truncated`; medida al aire cont. 67
  (`max_per_urb=1`: en esta build no hubo agregación USB en RX).
- **E0-38 — Honestidad de procesos y éxitos (revisión 2026-12-10)**:
  `scan_airodump` con watchdog por duración; watchdog BG con generación por
  id (no mata ejecuciones posteriores); éxitos WPS solo con PIN parseado;
  `.cracked` obsoleto borrado antes de crackear; ledger E0-33 no se envenena
  ante spawn fallido de hashcat. CA: `cargo test --lib` 84 passed (cont. 68).
- **Corrección 2026-12-10 (tarde) — columnas Clientes/WPS tras escanear**:
  el criterio 6 de E0-36 («el recuento NO se dispara en el auto-scan de
  arranque») queda **superado por decisión del usuario**: tras CADA escaneo
  (incluido el de arranque) se miden clientes y, en orden, WPS pasivo por AIC
  si esa es la radio; el checkbox «medir clientes» lo desactiva todo. El
  cazador AIC usa captura fresca siempre (`forceFresh`) y loguea latido,
  resumen por intento y pausa (cont. 69). **Ajuste cont. 70**: WPS se parsea
  del mismo pcap de la sesión de clientes (sin segunda sesión WinUSB) y
  Atacar precancela la auto-medición en vez de rechazarse.
- **Modo IA eliminado (2026-12-10, cont. 72)**: E0-18 (tool-calling), E0-19
  (consola IA) y E0-23 (memoria IA) quedan **retirados por decisión del
  usuario** — sin toggle, sin `ia.js`, sin comandos `ollama_*`/`ia_memory_*`/
  `generate_dictionary_ai` (127 comandos). El ataque es solo el flujo
  determinista; el auditor guarda una anti-regresión para que no vuelva.
- **E0-39 - Maximizar éxito de ataques (2026-12-11, cont. 92; plan aprobado
  por el usuario tras la captura TP-Link de las 00:06)**: la captura AIC
  funciona cuando el cliente responde en ventana; el éxito se pierde en
  (a) un solo intento sin variación por Atacar, (b) deauth solo al cliente
  #1 candidato, (c) flood tardío tras 3 ciclos, (d) `.22000` compartido en
  TEMP pisado por la siguiente captura, (e) M-13 marcaba el AP «analizado»
  antes de lanzar el plan (timeout/detenido = nunca reintenta en sesión),
  (f) la etapa 5 relanzaba el plan completo tras un auto-crack sin éxito.
  CA: reintentos variados en simpleAttack/cazador (count/observe/scan por
  intento + canal refrescado de lastNets), multi-candidato (hasta 3) y
  flood temprano tras el ciclo 1 en `aic_deauth_client`, archivado del
  material por BSSID junto a la captura, M-13 solo tras plan completado,
  `crack_attempted` anti-doble-plan y detalle SKIP (con fecha del ledger)
  en el log del auto-crack. Verificación HW pendiente (lógica por tests).
- **E0-40 - Presupuesto de etapa con arranque de hashcat (2026-12-13, cont. 106)**:
  el presupuesto de 1.0.112 (suelo 20 s, solo `keyspace/473_000`) no cubría el
  arranque de hashcat: warm ≈6 s y el primer kernel `-a 3` en frío ≈35 s, así
  que las máscaras triviales morían a mitad de compilación (la caché nunca se
  escribía y cada auto-crack repetía el TIMEOUT) y rockyou (30 s) no llegaba a
  agotarse en modo acotado. CA: `stage_budget_secs = (20 + ks/473_000).clamp(50, 90)`,
  sin keyspace 60 s; `-3` sigue siendo `stage-timeout` y **no** se registra en el
  ledger como `exhausted`; test `stage_budget_scales_and_caps` ampliado (rockyou
  y máscaras → 50, bucle que exige ≥ 50). Verificado: lint 88/86/127, vite,
  `cargo test` completo, `cargo test --lib` 109 passed / 8 ignored, build y
  clippy 0 warnings; NSIS 1.0.121 instalado (`ProductVersion=1.0.121`).
  Verificación al aire pendiente (D-24).

- **E0-41 - Triaje OUI/SSID → keyspace y perfil de rendición (2026-12-13, cont. 107)**:
  el plan offline podía gastar horas a ciegas sobre una clave de etiqueta sin
  keyspace público. Nueva pieza **aditiva** que identifica al fabricante por OUI
  y/o patrón de SSID, estima su keyspace y emite un veredicto
  (`deterministic|feasible|lottery|infeasible|unknown`) con recomendación. Si no
  hay keyspace (`unknown`) o no cabe en la rendición, `surrender=true` y el plan
  recomienda la vía no-hash (etiqueta/panel autorizado) en vez de fingir fuerza
  bruta. Tabla **curada y bundled** en `config/keyspace.json` (`include_str!`):
  Comtrend, Thomson, TP-Link numérico y Sagemcom ES (**sin** keyspace público:
  no se inventa). Umbrales en `config/uifipill.json` → `crack.rateHashesPerSec=473000`,
  `crack.maxStageHours=2`, `crack.surrenderHours=24` (cero números mágicos).
  `CrackPlan` gana `profile` y `surrender` (aditivos, `skip_serializing_if`);
  las máscaras del perfil entran delante de las genéricas y sin duplicarlas; la
  UI del preview las pinta. Verificado: lint 88/86/127, vite, `cargo test`
  completo, `cargo test --lib` **117 passed / 8 ignored**, build y clippy 0
  warnings; NSIS 1.0.122 instalado (`ProductVersion=1.0.122`).

- **E0-42 - Reglas generadas reproducibles + markov (2026-12-13, cont. 108)**:
  dos piezas **nativas** de hashcat, sin binarios externos (decisión del
  usuario; no se bundlean `rulegen`/`hcstat2gen`). (1) Etapa
  `rules_generated`: `-a 0 -g <count> --generate-rules-seed=<seed>
  --generate-rules-func-min/max` sobre rockyou; **no es adaptativa al hash**
  (hashcat genera reglas aleatorias) y se etiqueta así. `count/seed/func`
  viven en `config/uifipill.json` (`crack.generatedRules`); el material del ledger
  incluye count+seed+func min/max+hash de la wordlist, así que cambiar la
  semilla reactiva la etapa. Orden: tras best64/best66; keyspace
  `14.344.391 × count` acotado por `crack.maxStageHours` (50 reglas ≈ 717 M ≈
  25 min); el timeout sigue siendo `stage-timeout`, nunca `exhausted`.
  (2) **Markov** aplicado a TODAS las máscaras (`--markov-hcstat2=<ruta del
  hcstat2 bundled>` + `--markov-threshold`): reordena por probabilidad, **no**
  amplía el espacio; se anota en el `why`. Medido con `--stdout -a 3 ?d?d`:
  markov empieza `12 02 22 32 92 42 52 82`, sin markov `00 10 20 30…` (mismo
  conjunto, distinto orden); el flag explícito coincide con el default de
  hashcat. Se descartó una etapa `mask_markov` separada porque duplicaría el
  mismo keyspace. Verificado: lint 88/86/127, vite, `cargo test` completo,
  `cargo test --lib` **120 passed / 8 ignored**, build y clippy 0 warnings;
  NSIS 1.0.123 instalado (`ProductVersion=1.0.123`).

- **E0-43 - Detección WPS accionable (2026-12-13, cont. 109)**: la detección
  WPS (AIC DLT105 y monitor DLT127) solo leía versión (`0x104a`) y AP Setup
  Locked (`0x1057`). Se añaden al `WashEntry`, **solo si el IE los trae**:
  `ConfigMethods` (`0x1008`), `DevicePasswordID` (`0x1012`), `WPS State`
  (`0x1044`) y `SelectedRegistrar` (`0x1041`); el parseo se unifica en
  `apply_wps_attr`/`apply_wps_attrs` (usb_raw) para que ambas rutas expongan
  lo mismo, y `merge_wps_entry` los fusiona rellenando huecos. La UI
  (`wpsDetail`) traduce el bitmap a «PIN etiqueta/pantalla/teclado», «solo PBC
  (botón)», «sin configurar/configurado» y lo pinta en la tabla wash, en el
  log de `wash_scan`/`aic_wps_scan` y en el resumen del flujo. Lo que el AP no
  anuncie queda `None`/`false`: no se inventa. Sigue **sin TX**.
  Verificado: lint **89/87/128**, vite, `cargo test` completo, `cargo test
  --lib` **121 passed / 8 ignored**, `cargo test --bin aic_fw` **30 passed**,
  build y clippy 0 warnings.

- **E0-43b - Sonda WPS nativa con gate (E0-44, 2026-12-13,
  cont. 109)**: se expone el prototipo `aic_wps_probe` como acción explícita,
  no automática. (1) `driver_re/usb_tx/src/aic_fw.rs`: se retiró el bloque de
  diagnóstico que hacía deauth a un cliente **hardcodeado**
  (`20:FE:00:77:A7:57`) de una medición concreta; no queda ninguna MAC fija en
  el flujo. (2) Comando Tauri `aic_wps_probe(bssid, freq, ssid, pin)` en
  `usb_raw.rs`: valida MAC/BSSID/frecuencia (2412–5865)/SSID (1–32 B)/PIN
  (7 u 8 dígitos, checksum si 7), lanza el worker elevado en `-Mode wpsprobe`
  bajo `aic_lock`, y **lee solo la línea real** `AIC_WPS_PROBE_RESULT`
  (`parse_wps_probe_result`: `assoc`, `identity`, `m1..m4`, `cfg_error`,
  `eap_fail`, `error=`). Honestidad: `success` exige `m4 && cfg_error==0`,
  que solo prueba la **mitad 1** del PIN (el worker no implementa M5–M8, así
  que no hay PSK); sin asociación devuelve «asociación NO completada» y no
  infiere PIN; si el AP rechaza o no hay M2/M3 se dice con su estado.
  (3) UI: sección «WPS nativo — 1 intento» en el panel AIC con
  checkbox obligatorio, PIN y botón `aicWpsProbe()`;
  registra el objetivo con `ensureAttackTargetAuthorized` y enmascara el PIN
  en el log. (4) Test `wps_probe_result_parses_only_real_tokens` (M4 OK,
  sin assoc, ConfigError, arg inválido, sin línea). Sin verificación al aire
  todavía: la asociación 802.11 del AIC sigue siendo el bloqueo medido
  (cont. 98); si no completa, la UI lo reporta y no se promete PIN.

- **E0-45 - Cobertura real de la medición de clientes (2026-12-13, cont. 110)**:
  síntoma del usuario «sale 0 o – habiendo clientes». Dos causas raíz medidas
  sobre los pcaps de la pasada 19:22–19:24: (1) la ruta monitor Npcap/RT73
  captura muy pocas tramas por canal (17–41 en 6 s; la sintonía es correcta
  —las etiquetas DS coinciden— pero escucha poco), y la AIC solo la respaldaba
  en canales no muestreados o si *todos* daban 0: un canal muestreado por la
  monitor con 0 clientes nunca pasaba por la AIC si otro canal sí tenía
  clientes. Ahora `aic_freqs_plan(sampled, freqs, freqs_with_clients)` cubre
  lo no muestreado **y** lo muestreado sin clientes; solo se prescinde de la
  AIC si todo se muestreó y cada frecuencia aportó algún cliente. (2) El
  umbral plano `>=3` tramas descartaba clientes con solo 2 tramas Data/
  BlockAck, que prueban asociación más fuerte que un auth: `sta_of_frame`
  clasifica (gestión/data/control) y `evidence_passes(total, strong, min)`
  exige el mínimo o bien ≥2 tramas con la suma ponderada (fuertes ×2); un
  frame suelto sigue sin contar y `min_frames=1` en config se respeta.
  Sin cambios de honestidad: lo no visto sigue yendo a `skipped[]` con motivo
  (p. ej. WIFI2 no aparece en RX pasivo de ninguna radio). Verificado:
  `cargo test` completo (**122 passed / 8 ignored** + 2 integración),
  `cargo test --lib client_scan` 22 passed, build y clippy 0 warnings.
  Pendiente de re-medición al aire con la build nueva.

- **E0-46 - WPS PIN nativo completo (ruta C, 2026-12-13, cont. 112-127)**:
  reapertura explícita de D-04 por decisión del usuario tras la repro elevada
  de Reaver/Npcap (cont. 112: `Sending authentication request` sin respuesta en
  130 s; el bloqueo es el TX de Npcap, no el binario). Objetivo: enrollee WPS
  PIN **M1–M8 completo** (éxito = PSK parseada del Credential de M8; la «mitad
  1» de E0-44 no cuenta como éxito). El plan original pedía transporte RT3070
  crudo; las mediciones movieron el intento también al AIC. **Estado por fase
  (2026-12-16):**
  - **F0 hecha.** Esta spec y la reapertura de D-04.
  - **F1 hecha, solo offline.** `wps_proto`: DH/KDF/M1–M8, AES-128-CBC
    Encrypted Settings, KeyWrapAuth/Authenticator. MessageType on-wire
    0x04–0x0c y Version de 1 byte (el prototipo AIC los tenía mal, cont. 113).
    Tests sintéticos enrollee↔registrador. Ningún AP real participó.
  - **F2 no superada.** Puerta: AssocResp status=0 contra un AP propio. RX
    crudo RT3070 recuperado al escribir RFCSR1=0xF1 (cont. 115). El TX crudo
    no irradia (cont. 116–123: beacon invisible o atasco a 2 URB). Sin esa
    puerta no hay F3 sobre RT3070.
  - **F3 no superada.** No hay un PIN completo M1–M8 al aire. AIC por vif
    monitor: el AP no acepta el AssocReq porque la vif no ACKea en SIFS
    (cont. 123). AIC `SM_CONNECT`: el firmware aborta antes de autenticar
    (cont. 124–125). La vía «assoc stale» obtuvo Identity una vez y no se
    repitió (cont. 126).
  - **F4 escrita, sin aire.** Bucle por mitades que reutiliza un enlace ya
    asociado: parada ante lockout ConfigError 15/18, tope `wps.maxAttempts`,
    cancelación por fichero, progreso `wps-progress`, comandos
    `aic_wps_pin_loop` / `aic_wps_cancel`, UI de rango P1/P2 y gate de red
    . Límites en `config/uifipill.json`
    (`wps.pinDelayMs` / `stepTimeoutMs` / `maxAttempts`). El worker informa
    `unassociated`, cancelado o lockout. No hay E2E.
  **Pixie:** (actualización 22/12: implementado offline en 1.0.136, ver más
  abajo) el 16/12 no estaba implementada. Hace falta M1/M2 real sobre un enlace
  asociado; no se simula. Nada de éxito sin PSK real parseada.

   **Plan siguiente (criterio del proyecto, 2026-12-16; documentado, pendiente de ejecutar):**
   - **Criterio:** priorizar antenas softmac que ya funcionaron en Linux para WPS (RT3070 primaria, RT73 secundaria). AIC8800D80 queda en segundo plano por ser fullmac (MLME en firmware, SM_CONNECT aborta). No se toma Npcap/reaver.exe como camino principal mientras la inyeccion dependa de Npcap #85.
   - **Objetivo inmediato (F2 real):** demostrar TX 802.11 **radiada al aire** desde RT3070/WinUSB crudo (beacon o auth req visible en un sniffer/AP de control), no solo TXDONE/URB completado. Sin esta prueba no se intenta WPS.
   - **Ruta A (recomendada):** depurar TX WinUSB crudo RT3070 hasta radiacion. Metodo: capturar USBPcap del driver vendor/Linux-good vs nuestro envio para el mismo frame; comparar TXD/TXWI, colas DMA, estado BBP/RF/MAC en el momento del TX y secuencia de inicializacion (calibracion RF, PA/LNA, potencia, canal). Hipotesis a verificar con evidencia: descriptor/cola mal programada, frame no encolado en la cola correcta, TX apagado por estado RF/BBP pese a RFCSR1=0xF1, o falta de handshake MCU/firmware para TX. Exito = frame visto en aire.
   - **Ruta B (alternativa):** exponer inyeccion monitor usable por userspace (reaver) modificando driver/capa Windows (netr28ux o backend propio). Requiere definir interfaz de inyeccion y validar con aireplay/reaver. Mayor superficie de RE.

   **Actualizacion 2026-12-16 (cont.130-136, Ruta A ejecutada):** Ruta A probada 6 veces (WinUSB crudo RT3070): RX OK; TX falla siempre (2 URBs aceptados -> timeout, `TX_STA_CNT0` sin exito, `USB_DMA_CFG` termina TX_BUSY). No es RX-URB, no batching async, no WPDMA (reg no aplica en USB), no DMA mode. Formato TXINFO/TXWI coincide con vendor. Pcaps guardados en `C:\Users\Public\rt3070_*`. Conclusion: WinUSB crudo no transmite en esta unidad/stack hoy. **Pivot recomendado: Ruta B.**

   **Actualizacion 2026-12-17 (cont.138, paso 7 Ruta A + vendor pcap):** TXWI de 16 B (WCID=0xff, PACKETID=0) + TX_PWR_CFG vendor aplicados; TX sigue en 2/120 URBs y 6 Timeout, sin TXDONE, witness netsh 0 hits. El pcap vendor ground-truth (
t3070_vendor_scan.pcap) demuestra que netr28ux escribe TODO con SINGLE_WRITE 16-bit (dos por registro 32-bit), wakeup mailbox 0x01030200+0x31, BBP siempre por MCU (H2M_BBP_AGENT), RFCSR7=0x71, RFCSR24/31=0x0b, TX_RTS_CFG=0x01ffff07 y TX con TXINFO 0x05000060/TXWI 16B. Paso 8 = replicar estilo vendor completo en un solo proceso (A/B SINGLE_WRITE vs MULTI_WRITE, wakeup vendor, BBP via MCU) + drenaje RX; si persiste, Ruta B1b (RE netr28ux send path). USBPcap1 es ciego al trafico del RT3070 tras el hub Realtek (cont.138).

**Ruta B (plan concreto):** B1a parchear Npcap (npcap.sys) para permitir `pcap_sendpacket` en monitor (err 31 #85) sobre netr28ux parcheado; B1b parchear netr28ux send path NDIS si el bloqueo esta abajo. Prueba de exito: `aireplay-ng --test` o reaver obtiene TX aceptada + respuesta en red. B2 (backend TX alternativo en reaver) bloqueada hasta tener TX real. B3 (Linux passthrough) viable pero no prioritaria por decision usuario.
   **Actualizacion 2026-12-18 (cont. 153-154, 1.0.127 + sondas SM_CONNECT al aire):**
  - Commits: `72c48c5` (1.0.127) integra WPS PIN nativo en `simpleAttack`
    (`900414eb`) + docs/tests. `3548be6` (cont.154): init AIC alineado al driver
    Linux (`ME_CONFIG_REQ`/`ME_CHAN_CONFIG_REQ` + `MM_START` uapsd/lp_clk +
    `MM_SET_RF_CALIB` + `MM_SET_TXPWR_IDX_LVL v3`, CFM OK) y smprobe single-session
    (sin reset monitor->STA), RSN real desde `SCANU_RESULT_IND`, MAC efuse
    consultada (`00:1d:43:10:0e:69`, igual a STA_M).
  - Sondas al aire (UAC, `La Fory 3H` 2.4/5 GHz, sm4-sm14, logs `C:\Users\Public\wps_live_sm*.log`):
    sm4-5 (antes del fix) CFM connect=0 pero 40 s sin IND. sm6 (con ME_CONFIG/
    CHAN_CONFIG) -> ya llega `SM_CONNECT_IND status=1` (~700 ms, sin assoc IEs).
    sm7 RSN real AP / sm8 5 GHz / sm9 `MM_SET_CHANNEL` / sm10-11 RF_CALIB+TXPWR
    +BSS fresca / sm12 MAC efuse / sm13 single-session / sm14 flujo limpio ->
    mismo `status=1`, `ap_idx=0 aid=0 eapol_ap=0 identity=false`. Vendor restaurado.
  - **F3 sigue no superada.** `SM_CONNECT_REQ` verificado **byte-identico** al
    del vendor pcap exitoso (`aic_boot.pcap`). Descartado: REQ/RSN/PMF/banda/
    canal/BSS cache/doble reset/MAC/calib+txpwr defaults. Persiste: MLME aborta
    auth/assoc (status=1) sin mgmt frames. Siguiente: USBPcap de conexión vendor
    exitosa completa (secuencia OUT/IN) o calib RF real del chip. Ruta A/B siguen
    bloqueadas (Npcap 0x8034201F; RT3070 TX crudo sin radiación). Detalle cont. 153-154.
  - **Ruta C (AIC, diferida):** solo si A se agota; requiere que SM_CONNECT asocie o un modo TX monitor con ACK real. No es reaver clasico.
   - **Puertas de evidencia (orden):** (1) TX radiada visible al aire; (2) Auth/Assoc real (AssocResp status=0) contra AP; (3) EAPOL-Start/Identity/M1-M3 observado; (4) M1-M8 completo con PSK real parseada de M8. Cada puerta se registra en memory.md con captura/log.
   - **No hacer:** no declarar exito por TXDONE/ACK firmware; no simular Pixie; no kick FIRMWARE(8) en RT3070/AIC (RT73 solo excepcion ya documentada).

   **Actualización 2026-12-22 (cont.208-252, 1.0.135-1.0.139):**
   - **Asociación 802.11 raw CONFIRMADA OTA (AIC8800D80):** vif monitor +
     `TXU_CNTRL_MGMT` + `staid=0xFF` + AssocReq con IE WPS completo + RSN y
     `AIC_SM_NO_SCAN` → `assoc_ok=true` (cont.208-215/239/242); el scan rompe
     el assoc. `SM_CONNECT` (F2/F3) sigue sin emitir Auth/Assoc (IND status=1,
     cont.153/154) y no es el camino usado.
   - **Live enrollee/registrador:** sagemcomDEF0 2.4 (PIN de prueba 12345670)
     asocia y envía WSC_Start/M1, pero el AP responde M2D (cfg_error 0) y no
     concede M4/M6/M8/PSK; _Plus 2.4/5G y La Fory .13 no asocian. Sin PSK real.
   - **1.0.135:** resends EAPOL-Start/M1, refresh AssocReq, reintentos Auth/
     Assoc y `retry_inconclusive` sin reintentar el PIN sin EAP. **1.0.136:**
     Pixie offline (`wps_proto::pixie_recover_pin`, worker `pixie`, Tauri
     `aic_wps_pixie`, UI; test sintético M1-M8/PIN 12345670 OK; live sin PSK;
     extracción M5/M7/AuthKey/KEK small-DH pendiente). **1.0.137:**
     `RegistrarSession` (rol registrador M2/M4/M6/M8 y M1/M3/M5/M7; test
     loopback/Pixie) + `wps_registrar_attempt`. **1.0.138:** wiring
     `aic_wps_registrar`, `-Mode wpsreg`, Tauri `aic_wps_registrar_probe` y UI
     `aicWpsRegistrar`. **1.0.139:** setup de asociación completo en el branch
     registrar (RSN IE real de beacon/probe con fallback genérico, vif STA +
     `MM_SET_CHANNEL`, raw Auth/Assoc hasta 3 intentos, `SM_CONNECT_FW`,
     `WpsLink` con `sta`/`rsn_ie`/`assoc_ie`. Validación live 22/12: asocia
     (intento 2, `status=Some(0)`) con RSN genérico; el AP registrador no
     envía M1–M7/PSK; `assoc=Some(0)` parseado y reportado.
   - **Evidencia:** `memory.md` cont.208-253; detalle en `docs/WPS_E2E.md`.
     Verificación 22/12: lint 93/91/132, vite OK, cargo test 126 lib + 2
     integración (8 ignored), aic_fw 70, rt3070_wps 28, release/clippy 0
     warnings. Sin instalador nuevo; D-04 abierta (bloqueo AP-side).


   **Actualización 2026-12-23 (flujo automático WPS, local):**
   - M2D del AP ya no se reintenta: WSC_ACK y fin del intento; el bucle
     aborta con razón `M2D …` y Auto continúa con el handshake. Gate de
     respuesta EAP (`wps.responseTimeoutMs`, default 6000) corta con
     `sin_respuesta_eap` si el AP no muestra Identity/WSC_Start/M2/M2D.
   - El mismo PIN solo se reintenta con progreso real (M2/M4/M6/M8).
   - Auto lanza WPS solo si la red tiene WPS activo, no bloqueado y métodos
     usables (PIN/PBC o sin medir); ConfigMethods 0x0000 sigue al handshake.
   - Se retira de la UI el botón/comando manual «Pixie offline» (el core
     `pixie_recover_pin` y el worker `pixie` siguen). No cambia D-04: el
     bloqueo sigue siendo AP-side (M2D sin M4/M6/M8/PSK).
   - Pixie a full (23/12, pedido del usuario): `wps_proto` gana la busqueda
     de semilla del PRNG del AP (`PixiePrng` sha256/mt con MT19937 real,
     `pixie_recover_from_seeds`, `RegistrarSession::set_pin` y
     `pixie_recover_pin_from_seeds`); `aic_fw` corre la busqueda tras M3
     (`AIC_WPS_PIXIE_SEEDS`, config `wps.pixieSeedCount`/`pixieSeedWindowSecs`/
     `pixiePrng`), el CLI acepta `pin=pixie`, `aic_wps_registrar_probe` acepta
     PIN vacio y Auto lanza la fase Pixie tras el WPS enrollee. Tests
     sinteticos de M1+M3 -> semilla -> PIN -> M4-M7. Sin AP vulnerable no se
     puede validar al aire; no se simula PSK.

## 2026-12-27 — 1.0.148: RF solo Linux (WSL2)

- **E0-46 / D-04:** el bloqueo AP-side (M2D sin M4/M6/M8/PSK) sigue vigente;
  el motor Linux usa reaver/wash/airodump/aireplay-ng. Las rutas Windows nativas
  (AIC WinUSB/Npcap/USB raw) ya no son el camino ni quedan registradas.
- **Alcance RF:** scan, WPS, clientes, captura/deauth, PMF y reaver en Linux;
  `linux_airplay` para aireplay-ng. PBC/beacon/rogue sin implementación Linux
  se retiran del UI (no se simulan). Windows solo UI/control, crack/keygen.
- **Verificación 27/12:** lint 87/91/79 OK, vite OK, cargo build/clippy 0
  warnings, test lib compile OK (harness preexistente). Sin E2E al aire en este
  entorno; pendiente hardware. memory.md cont.324.

## 2026-12-27 — 1.0.149: scan Linux en monitor + UI mínima

- `linux_scan_networks` pasa de `SET_MANAGED` a `SET_MONITOR`; el AIC8800
  escanea 66 redes al aire en monitor (prueba manual WSL 27/12). La tabla de
  la pestaña Escanear se pobla con el auto-scan/retry; las columnas Clientes/
  WPS se rellenan con la medición automática.
- UI simplificada: se ocultan botones/barras extra; quedan lista + Escanear,
  modo Auto/WPS/Handshake, Atacar/Detener y consola. Sin opciones avanzadas
  visibles. memory.md cont.325.

## 2026-12-27 — 1.0.150: UI simple + scan por defecto

- App abre en Escanear; `renderScan` definido; paneles avanzados/Linux ocultos.
  Tabla automática; ataque WPS o handshake. La tabla vacía por `-110` de antena
  es hardware/degradación, no la UI. memory.md cont.326.
