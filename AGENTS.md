# AGENTS.md — UIFIPILL Project

> **NOTA 2026-12-29 (versión 1.0.159: UI Normal/WPS only, logs reales, capture streaming):**
> UI simplificado a modos **Normal** (default) y **WPS**: eliminados
> `#more-attacks`, `#linux-engine-panel`, Pwnagotchi, Rescanar y botones de
> escaneo extra. El modo WPS fuerza el ataque y muestra input PIN opcional
> (`#mx-pin`); el modo Normal no ejecuta nada extra. Se conservan ocultos
> `#autoClientsChk`, `#auto-hunt-toggle` y `#attack-compat` (auditoría).
> Logs reales: `logToolOutput` emite la salida completa del tool (sin
> truncar a 24 líneas); `exportLogs` agrega
> `=== Salida completa: <tag> ===` + `window._lastToolOutput.text`;
> el listener `linux-output` hace `liveAppend` por línea (stdout/stderr).
> El script de captura (`capture_pcap_blocking`) ya no redirige deauth a
> fichero y corre airodump en background con watcher cancelado.
> Versión 1.0.159 en manifests; commit `004593c`, push a origin/master.
> Instalador `UIFIPILL_1.0.159_x64-setup.exe` (72.413.518 B,
> SHA256 `A1F1BD21...`, 29/12) en
> `src-tauri/target/release/bundle/nsis/`, **no instalado** (instalado
> sigue 1.0.158).

> **NOTA 2026-12-25 (versión 1.0.147: reaver/AIC OK + parche driver + soft-reset + default AIC):**
> 1.0.144 fija la causa real de «reaver con AIC no asocia»: el `aic8800_fdrv`
> estaba compilado sin `CONFIG_RWNX_MON_XMIT` y `rwnx_open()` ponía
> `netif_carrier_off` incondicional en monitor, así que el qdisc descartaba el
> TX. El parche (carrier ON en monitor + guard `RX_STAT_FORWARD` cuando
> `CONFIG_RWNX_MON_DATA=n`) está persistido en `driver_re/aic8800_linux/` con
> `README.md` y `build_install_wsl.sh`; con AIC limpio, reaver asocia a La Fory
> 3H 2,4 (cont.301) pero el AP responde `WSC NACK` (no PIN/PSK). Se añadió
> `iw dev "$iface" set channel` antes de reaver (cont.299/300).
> 1.0.145 añade `driver_re/usb_tx/aic_soft_reset.ps1` + backend/UI
> «Recuperar AIC (soft, admin)» (disable/enable PnP); probado en sesión sana
> (cont.306), no demostrado que cure un `-110` previo (power-cycle/replug es
> lo confirmado). 1.0.146 añade diagnóstico `dmesg` de `-110` y sugerencia del
> botón; 1.0.147 alinea el default de antena Linux a AIC `a69c:8d83` (backend +
> JS), con RT73 2,4 seleccionable y sin fallback automático.
> Instalador generado: `UIFIPILL_1.0.147_x64-setup.exe` (72.778.080 B,
> SHA256 `36D33BBF...`, 25/12), **no instalado**; instalado 1.0.140; código 1.0.147.
> **NOTA 2026-12-23 (versión 1.0.140 — M2D→WSC_ACK al aire + recuperación offline de PIN):**
> **Actualización 23/12 (flujo automático, commiteado en 1.0.147):** M2D ya no se
> Enrollee WPS: corregido `parse_eapol_eap` (HT Control con Order) y añadido
> `M2D → WSC_ACK` (opcode de control real, no EAP-Success). Medido al aire
> contra La Fory 3H (PBC): el AP manda M2D y el worker lo ACKea
> (`wsc_ack_sent len=60 tx=cfm(txdone=true)`); las tramas data restantes eran
> tráfico de grupo cifrado. Nuevo en `wps_proto.rs`: `brute_first_half` /
> `brute_second_half` (R-Hash1/R-Hash2 de M4/M6) y en `aic_fw.rs` se sigue con
> M5/M7 cuando el PIN es desconocido (`brute_force_recovers_pin_from_m4_m6`).
> Límite medido: sagemcomDEF0 y La Fory responden M2D porque su registrador no
> tiene sesión WPS abierta (botón/PIN del panel).
> **Actualización 23/12 (histórico, antes del commit; flujo automático):** M2D ya no se
> reintenta: tras WSC_ACK el intento termina con razón `M2D …` y el bucle
> aborta; nuevo gate de respuesta EAP (`wps.responseTimeoutMs` 6000, env
> `AIC_WPS_RESPONSE_TIMEOUT_MS`) corta con `sin_respuesta_eap` si el AP no
> muestra Identity/WSC_Start/M2/M2D en la ventana; `retry_inconclusive` solo
> repite con progreso real (M2/M4/M6/M8); se retiró el bucle de reset de 10 s
> tras M2D y el botón/comando manual «Pixie offline» de la UI (el core
> `pixie_recover_pin` y el worker `pixie` siguen). Verde: `cargo test --bin
> aic_fw` 77, `cargo test --lib` 126/8, clippy lib 0, release 0 warnings,
> lint 92 invokes / 90 onclicks / 131 handlers.

> **NOTA 2026-12-18 (estado real: 1.0.127 + sonda SM_CONNECT al aire; sustituye el estado de árbol de la nota 2026-12-17):**
> `master` = `origin/master` = `72c48c5` (pusheado), árbol de trabajo **limpio**.
> Versión en manifests **1.0.127** (`72c48c5`). Encima de `32bc521`:
> `dc5142bf` (docs/spec alineadas + tests `wps_proto`), `41e74a6b` (fix
> offsets Auth/Assoc en `rt3070_wps.rs`), `6e570b33` (fix tests WPS),
> `f736b55b` (quita regla UAC/no-admin de AGENTS), `900414eb` (E0-46:
> `simpleAttack` lanza el bucle WPS PIN nativo al pulsar Atacar si el objetivo
> tiene WPS activo), `72c48c57` (bump 1.0.127). Verificación en HEAD limpio:
> `npm run lint` OK (91 invokes / 89 onclicks / 130 handlers), `npx vite build`
> OK, `cargo test --lib` 123 passed / 8 ignored, `cargo clippy --release --lib`
> y `cargo build --release` 0 warnings. No hay instalador nuevo: el NSIS
> `UIFIPILL_1.0.126_x64-setup.exe` (13 dic 21:05, cont. 111) no incluye E0-46.
> **Prueba al aire 2026-12-18 (UAC, `La Fory 3H` 2412 MHz, `aic_deauth.ps1 -Mode
> smprobe`):** cont.153 (`wps_live_sm.log`): `SM_CONNECT_CFM status=0` a 164 ms
> pero **120 s sin `SM_CONNECT_IND`** (`assoc_status=None`, `ap_idx=0
> eapol_ap=0`); `set_filter` CFM 255 / scan CFM 1. Cont.154 (`wps_live_sm6.log`,
> `aic_fw.rs` con `ME_CONFIG_REQ`+`ME_CHAN_CONFIG_REQ`+`MM_START`
> uapsd/lp_clk en `bring_up_k`, 48 tests aic_fw OK, bin recompilado): init
> ME_CONFIG/ME_CHAN_CONFIG/START **[OK]**, scan ve el objetivo (`target_seen=true
> target_freq=2412`) y llega **`SM_CONNECT_IND status=Some(1)`** ~700 ms tras
> connect (fallo temprano, bssid/ies vacíos, sin assoc req/rsp); reintentos con
> RSN genérico = mismo status=1 (`assoc_status=Some(1) eapol_ap=0`). Vendor
> sm7-9: RSN real/5GHz/MM_SET_CHANNEL -> mismo status=1; REQ **byte-identico**
> al vendor pcap exitoso. sm10-11: con `MM_SET_RF_CALIB`+`TXPWR_IDX_LVL` (CFM ok)
> y preconnect-scan (BSS fresca) -> mismo status=1. sm12-13: MAC efuse
> (`00:1d:43:10:0e:69`, igual a la hardcodeada) y sesión única sin doble reset
> -> mismo status=1. Bloqueo D-04: MLME aborta auth/assoc (sin IEs) pese a
> init/REQ/canal/RSN/MAC/BSS correctos; falta calib real o secuencia vendor
> completa (requiere USBPcap de conexión exitosa). Detalle cont. 153-154.

> **NOTA 2026-12-17 (histórica; documentación realineada al estado real del repo):**
> `master` = `origin/master` = `32bc521` (incluye `8f77058` E0-46 F4 WIP,
> `57d82a7` docs/investigación Ruta A/B, `32bc521` E0-46 F2/F3 SM_CONNECT),
> encima de `60c10fd` (release 1.0.125). La versión en manifests es **1.0.126**.
> El instalador `UIFIPILL_1.0.126_x64-setup.exe` (13 dic 21:05) corresponde solo
> al checkpoint cont. 111; no incluye los commits E0-46 posteriores. El árbol de
> trabajo tiene cambios locales no commiteados (docs/limpieza, tests en
> `wps_proto.rs`, edición en `rt3070_wps.rs`) y basura sin seguimiento
> (`con`, `fix_wps_*.py`) pendiente de retirar; no hay instalador nuevo.

> **NOTA 2026-12-13 (versión 1.0.126 — WPS invisible + cazador relanzado; checkpoint):**
> verde `npm run lint` (89 invokes / 87 onclicks / 128 handlers),
> `npx vite build`, `cargo test` completo (**122 passed / 8 ignored** + 2 integración),
> `cargo build --release` **0 warnings**;
> NSIS `UIFIPILL_1.0.126_x64-setup.exe` (72.774.514 B) + reinstall `/S`
> (ProductVersion 1.0.126 verificada).
> El WPS se detectaba (53 con IE / 44 abiertas en el log 20:36) pero no se
> veía por red: la columna se había retirado en cont.73. Vuelve SOLO como
> detección (`wpsCell` desde `_wpsInfo`: abierta/LOCKED con métodos en el
> tooltip, «sin WPS» medido, «–» sin medir) + detalle por red en el log y
> poda de `_wpsInfo` viejo al fusionar. Sin ataques WPS nuevos. Y el cazador:
> `_simpleStop` se resetea al entrar en `simpleAttack` (un Detener anterior
> abortaba el Atacar siguiente en los bucles de espera, log 20:49:54), y los
> 3 reintentos manuales sin efecto cuentan para el mismo tope que el bucle
> del cazador (ya no se relanza tras agotar el manual). Detalle cont. 111.
> Pendiente: re-medición al aire con esta build.

> **NOTA 2026-12-16 (E0-46 F4 codigo - bucle WPS PIN por mitades; sin bump/release):**
> verde `npm run lint` (91 invokes / 89 onclicks / 130 handlers),
> `npx vite build`, `cargo test --bin aic_fw` **41 passed**,
> `cargo test --lib` **123 passed / 8 ignored**,
> `cargo clippy --release --lib -- -D warnings` y `cargo build --release` **0 warnings**.
> E0-46 F4 (solo codigo, NO medido al aire): bucle WPS PIN nativo por mitades
> (P1 0000-9999 / P2 000-999) reutilizando un enlace asociado; `aic_wps_probe auto:P1:P2`
> + `AIC_WPS_LOOP/STOP` + cancelacion por fichero; comandos Tauri
> `aic_wps_pin_loop`/`aic_wps_cancel` con limites `config/uifipill.json` (`wps.pinDelayMs/stepTimeoutMs/maxAttempts`);
> UI rango P1/P2 + progreso + Detener + gate de red; exito SOLO con PSK real de M8.
> Pixie NO implementada/no viable sin asociacion real (nunca se simula). Bloqueo real sin cambio:
> asociacion 802.11 nativa AIC/RT3070 no completada (D-04), por eso no hay E2E al aire.
> Fix menor: `scripts/audit-wiring.cjs` tolera CRLF en marcador de `simpleAttack`.
> Sin bump de version, sin commit/push. Detalle cont. 127.

> **NOTA 2026-12-13 (versión 1.0.125 — clientes que salían 0/– habiendo clientes; checkpoint):**
> verde `cargo test` completo (**122 passed / 8 ignored** + 2 integración),
> `cargo test --lib client_scan` 22 passed, `cargo build --release` **0 warnings**,
> `cargo clippy --release --lib` **0 warnings** (sin cambios JS: lint intacto
> 89/87/128); NSIS `UIFIPILL_1.0.125_x64-setup.exe` (72.811.451 B) + reinstall
> `/S` (ProductVersion 1.0.125 verificada).
> E0-45: la pasada AIC de respaldo ahora cubre también los canales que la
> monitor muestreó pero con 0 clientes (su captura Npcap/RT73 es escasa:
> 17–41 tramas/canal medidas frente a miles en RX crudo AIC; el hueco dejaba
> esos canales en 0 sin re-escucha). Y `evidence_passes`: la evidencia
> Data/BlockAck pesa doble que un auth — con min=3 bastan 2 tramas fuertes;
> 1 frame suelto sigue sin contar. Honestidad intacta: lo no visto va a
> `skipped[]` con motivo (WIFI2 no aparece en RX pasivo de ninguna radio).
> Detalle cont. 110. Pendiente: re-medición al aire con esta build + sonda
> WPS E0-44 contra La Fory 3H.

> **NOTA 2026-12-13 (versión 1.0.124 — detección WPS accionable + sonda WPS nativa con gate; checkpoint):**
> verde `npm run lint` (89 invokes / 87 onclicks / 128 handlers), `npx vite build`,
> `cargo test` completo, `cargo test --lib` **121 passed / 8 ignored**,
> `cargo test --bin aic_fw` **30 passed**, `cargo build --release` **0 warnings**,
> `cargo clippy --release --lib` **0 warnings**; NSIS `UIFIPILL_1.0.124_x64-setup.exe`
> + reinstall `/S` (ProductVersion 1.0.124 verificada).
> E0-43: `WashEntry` gana `wps_config_methods` (0x1008), `wps_password_id` (0x1012),
> `wps_state` (0x1044) y `wps_selected_registrar` (0x1041), solo si el IE WPS los
> trae; parseo único `apply_wps_attr(s)` para AIC (DLT105) y monitor (DLT127);
> la UI traduce a «PIN etiqueta/pantalla/teclado», «solo PBC», estado y LOCKED.
> E0-44: comando `aic_wps_probe` (enrollee WPS PIN, 1 intento) + panel «WPS
> nativo» con checkbox obligatorio; resultado honesto desde
> `AIC_WPS_PROBE_RESULT` (`m4 cfg_error=0` = **mitad 1** del PIN; no hay PSK
> porque el worker no implementa M5–M8). Retirada la MAC hardcodeada
> `20:FE:00:77:A7:57` del prototipo. Asociación 802.11 del AIC sigue siendo el
> bloqueo medido: sin ella la UI lo reporta y no se promete nada. Detalle cont. 109.

> **NOTA 2026-12-13 (versión 1.0.123 — reglas generadas reproducibles + markov; checkpoint):**
> verde `npm run lint` (88 invokes / 86 onclicks / 127 handlers), `npx vite build`,
> `cargo test` completo, `cargo test --lib` **120 passed / 8 ignored**,
> `cargo build --release` **0 warnings**, `cargo clippy --release --lib` **0 warnings**;
> NSIS `UIFIPILL_1.0.123_x64-setup.exe` (72.736.376 B) + reinstall `/S`
> (ProductVersion 1.0.123 verificada).
> E0-42 (solo nativo hashcat, sin binarios externos): etapa `rules_generated`
> (`-g <count> --generate-rules-seed`, config `crack.generatedRules`) — reglas
> aleatorias reproducibles, **no** adaptativas, material del ledger con
> count+seed+func+wordlist; markov (`--markov-hcstat2` bundled + `--markov-threshold`,
> config `crack.markov`) aplicado a las máscaras: reordena por probabilidad, no
> amplía (medido: `12 02 22…` vs `00 10 20…` con `--markov-disable`). Detalle cont. 108.

> **NOTA 2026-12-13 (versión 1.0.122 — triaje OUI/SSID → keyspace + perfil de rendición; checkpoint):**
> verde `npm run lint` (88 invokes / 86 onclicks / 127 handlers), `npx vite build`,
> `cargo test` completo, `cargo test --lib` **117 passed / 8 ignored**,
> `cargo build --release` **0 warnings**, `cargo clippy --release --lib` **0 warnings**;
> NSIS `UIFIPILL_1.0.122_x64-setup.exe` (72.762.724 B) + reinstall `/S`
> (ProductVersion 1.0.122 verificada).
> E0-41: `config/keyspace.json` curado + `keyspace::profile_for` infiere
> fabricante por OUI/SSID, clasifica el keyspace (`deterministic|feasible|lottery|infeasible|unknown`)
> y `surrender_for` recomienda etiqueta/panel cuando no hay vía offline (Sagemcom
> ES sin keyspace público; no se inventa). Aditivo: `CrackPlan.profile/surrender`,
> máscaras del perfil delante y sin duplicar; umbrales en `config/uifipill.json`.
> Fase B (E0-42) acordada solo con `-g` nativo + hcstat2, sin binarios externos.
> Detalle cont. 107.

> **NOTA 2026-12-13 (versión 1.0.121 — presupuesto de etapa cubre el arranque de hashcat; checkpoint):**
> verde `npm run lint` (88 invokes / 86 onclicks / 127 handlers), `npx vite build`,
> `cargo test` completo, `cargo test --lib` **109 passed / 8 ignored**,
> `cargo build --release` **0 warnings**, `cargo clippy --release --lib` **0 warnings**;
> NSIS `UIFIPILL_1.0.121_x64-setup.exe` (72.709.362 B) + reinstall `/S`
> (ProductVersion 1.0.121 verificada).
> `stage_budget_secs` = 20 s de arranque + keyspace/473 kH/s, suelo 50 s: el
> primer `-a 3` en frío compila kernel ~35 s, y con el suelo de 20 s las
> máscaras morían a mitad (caché nunca escrita) y rockyou no agotaba en modo
> acotado. `-3` sigue sin registrar `exhausted`. best64 se cortó al 25,51 %
> y su restore no se conservó (el de `tools/` es de `-a 6 rockyou ?d`, ya
> agotada): no reanudable (D-23). Detalle cont. 106.
>
> **NOTA 2026-12-13 (versión 1.0.120 — banda real en medición + mensajes de crack honestos; checkpoint):**
> verde `npm run lint` (88 invokes / 86 onclicks / 127 handlers), `npx vite build`,
> `cargo test` completo, `cargo test --lib` **109 passed / 8 ignored**,
> `cargo build --release` **0 warnings**, `cargo clippy --release --lib` **0 warnings**;
> NSIS `UIFIPILL_1.0.120_x64-setup.exe` (72.710.540 B) + reinstall `/S`
> (ProductVersion 1.0.120 verificada).
> Medición: la RT73 de monitor es solo 2,4 GHz y fingía medir 5 GHz (10/17
> canales falsos, log 23:58). Ahora: banda real por netsh, canal solo cuenta
> si se oyó su AP, AIC solo para los canales sin medir, motivos honestos.
> Crack: exit −2/−3 ya no salen como «FALSO NEGATIVO/ABORTADO»; «Plan
> cancelado» se respeta en UI. best64 sobre sagemcom en curso (~20 % al
> cerrar; resultado pendiente). Detalle cont. 105.

> **NOTA 2026-12-12 (versión 1.0.119 — cobertura de la medición de clientes; checkpoint):**
> verde `npm run lint` (88 invokes / 86 onclicks / 127 handlers), `npx vite build`,
> `cargo test` completo, `cargo test --lib` **103 passed / 8 ignored**,
> `cargo build --release` **0 warnings**, `cargo clippy --release --lib` **0 warnings**;
> NSIS `UIFIPILL_1.0.119_x64-setup.exe` (72.708.537 B) + reinstall `/S`
> (ProductVersion 1.0.119 verificada).
> `clientsScan`: `maxFreqs` 8 → **20** y `secondsPerFreq` 4 → **6** (en la zona
> hay 18 canales únicos medidos con netsh; el log 21:15 dejaba 20/30 redes sin
> medir por el límite de 8). Cobertura ≈ 20×6 = 120 s; Atacar la precancela.
> La UI lee el presupuesto de `get_app_config` (sin números mágicos). Detalle cont. 104.
>
> **NOTA 2026-12-12 (versión 1.0.118 — material por objetivo + orquestación; checkpoint):**
> verde `npm run lint` (87 invokes / 86 onclicks / 127 handlers), `npx vite build`,
> `cargo test` completo, `cargo test --lib` **103 passed / 8 ignored**,
> `cargo build --release` **0 warnings**, `cargo clippy --release --lib` **0 warnings**;
> NSIS `UIFIPILL_1.0.118_x64-setup.exe` (72.710.170 B) + reinstall `/S`
> (ProductVersion 1.0.118 verificada).
> Corregido el crack de objetivo equivocado del log 12:21: el material
> auto-rellenado (`ultra-hash`/`crack-hash`/`insp-hash`) se valida contra el
> BSSID/SSID actual (UI `_materialOrigin` + backend `material_matches_target`)
> y ya no se reutiliza/restaura el `.22000` de otra red. `selectNetwork` aborta
> el ataque manual al cambiar de objetivo y `Atacar` espera acotado a que cierre;
> hashcat reintenta si la instancia cancelada aún no soltó el lock. Detalle cont. 103.
>
> **NOTA 2026-12-12 (versión 1.0.117 — gemelas etiquetadas + fallback AIC en medición; checkpoint):**
> verde `npm run lint` (87 invokes / 86 onclicks / 127 handlers), `npx vite build`,
> `cargo test` completo, `cargo test --lib` **100 passed / 8 ignored**,
> `cargo clippy --release --lib` **0 warnings**;
> NSIS `UIFIPILL_1.0.117_x64-setup.exe` (72.721.213 B) + reinstall `/S`
> (ProductVersion 1.0.117 verificada).
> Tabla: 2ª+ aparición del mismo SSID etiquetada «↳ banda» y atenuada (gemelas
> 802.11, no duplicados). Medición: si la ruta monitor muestrea pero encuentra
> 0 clientes, se ejecuta la ruta AIC como respaldo y se fusiona (era ciega a
> solo-BlockAck; medido 01:22 vs 00:07). Detalle cont. 102.
>
> **NOTA 2026-12-12 (versión 1.0.116 — redes duplicadas con dos antenas; checkpoint):**
> verde `npm run lint` (87 invokes / 86 onclicks / 127 handlers),
> `cargo test` completo, `cargo test --lib` **99 passed / 8 ignored**,
> `cargo clippy --release --lib` **0 warnings**;
> NSIS `UIFIPILL_1.0.116_x64-setup.exe` (72.701.779 B) + reinstall `/S`
> (ProductVersion 1.0.116 verificada).
> `parse_netsh` deduplica por BSSID (netsh sin `interface=` enumera AIC+RT73
> y repetía cada red; se queda la señal más fuerte). Sin cambios JS.
> Detalle cont. 101.
>
> **NOTA 2026-12-12 (versión 1.0.115 — watchdog/Detener no liberaban ni cortaban; checkpoint):**
> verde `npm run lint` (87 invokes / 86 onclicks / 127 handlers), `npx vite build`,
> `cargo test` completo, `cargo test --lib` **98 passed / 8 ignored**,
> `cargo clippy --release --lib` **0 warnings**;
> NSIS `UIFIPILL_1.0.115_x64-setup.exe` (72.743.383 B) + reinstall `/S`
> (ProductVersion 1.0.115 verificada).
> El watchdog ya no libera la UI con una captura AIC en curso (3 variantes
> superan sus 10 min; medido 00:19:43 con el backend legítimo en vuelo), las
> esperas de antena respetan Detener al instante, y una BSSID conocida ya no
> cuenta como cliente de otra red (Q003 en la medición de TP-Link).
> Detalle cont. 100.
>
> **NOTA 2026-12-11 (versión 1.0.114 — RT73 desplazaba la ruta AIC; checkpoint):**
> verde `npm run lint` (87 invokes / 86 onclicks / 127 handlers), `npx vite build`,
> `cargo test` completo, `cargo test --lib` **97 passed / 8 ignored**,
> `cargo build --release` **0 warnings**, `cargo clippy --release --lib` **0 warnings**;
> NSIS `UIFIPILL_1.0.114_x64-setup.exe` (72.732.406 B) + reinstall `/S`
> (ProductVersion 1.0.114 verificada).
> Con AIC presente se prefiere su handshake/caza aunque haya monitor RT73 (el
> burst Npcap exigía RT3070 TX y moría; medido 22:56 contra TP-Link). WPS
> también parseado en ruta monitor (radiotap), no solo AIC. Detalle cont. 99.
>
> **NOTA 2026-12-11 (versión 1.0.113 — más diccionarios bundled SecLists; checkpoint):**
> verde `npm run lint` (87 invokes / 86 onclicks / 127 handlers), `npx vite build`,
> `cargo test` completo, `cargo test --lib` **96 passed / 8 ignored**,
> `cargo clippy --release --lib` **0 warnings**;
> NSIS `UIFIPILL_1.0.113_x64-setup.exe` (72.633.329 B) + reinstall `/S`
> (ProductVersion 1.0.113 verificada; 5 wordlists SecLists en
> `_up_\tools\wordlists\` con tamaño exacto).
> Nuevas etapas automáticas: Pwdb top-1M, probable-v2 top-12000, WPA top-4800,
> darkweb2017 top-10000 y española top-150 (wishlist corregida a nombres
> reales); ninguna contiene la clave de WIFI2 (probado, Exhausted 0/1).
> Detalle cont. 97.
>
> **NOTA 2026-12-11 (versión 1.0.112 — handshake sí, clave no: plan reordenado; checkpoint):**
> verde `npm run lint` (87 invokes / 86 onclicks / 127 handlers), `npx vite build`,
> `cargo test` completo, `cargo test --lib` **95 passed / 8 ignored**,
> `cargo build --release` **0 warnings**, `cargo clippy --release --lib` **0 warnings**;
> NSIS `UIFIPILL_1.0.112_x64-setup.exe` (69.044.390 B) + reinstall `/S`
> (ProductVersion 1.0.112 verificada).
> Diagnóstico WIFI2 con evidencia: material válido, clave fuera de rockyou
> (exhausted probado a mano, 473 kH/s) y best64 (918 M ≈ 32 min) comiéndose el
> auto-crack de 5 min. Ahora: etapas baratas/targeted primero (dict_ssid,
> máscara del SSID, rockyou), best64/best66 al final, y cap por etapa (20-90 s)
> en modo acotado sin marcar agotada. Detalle cont. 96.
>
> **NOTA 2026-12-11 (versión 1.0.111 — micro-fix PMF/latido tras log 15:19-16:14; checkpoint):**
> verde `npm run lint` (87 invokes / 86 onclicks / 127 handlers), `npx vite build`,
> `cargo test --lib` **93 passed / 8 ignored**, `cargo clippy --release --lib` **0 warnings**;
> NSIS `UIFIPILL_1.0.111_x64-setup.exe` (69.027.395 B) + reinstall `/S`
> (ProductVersion 1.0.111 verificada).
> Confirmado al aire: clientes 8/8 canales con 6 redes con clientes, variantes
> y multi-candidato visibles, captura WIFI2 con archivado por BSSID. Micro-fix:
> PMF por Npcap ya no repite el WARN en modo solo-AIC (una vez por objetivo,
> MFPR desde el beacon RSN del worker) y el latido del cazador distingue fase
> captura vs crack. Detalle cont. 95.
>
> **NOTA 2026-12-11 (versión 1.0.110 — revisión escéptica de 1.0.109 + otra antena; checkpoint):**
> verde `npm run lint` (87 invokes / 86 onclicks / 127 handlers), `npx vite build`,
> `cargo test` completo, `cargo test --lib` **93 passed / 8 ignored**,
> `cargo build --release` **0 warnings**, `cargo clippy --release --lib` **0 warnings**;
> NSIS `UIFIPILL_1.0.110_x64-setup.exe` (69.071.132 B) + reinstall `/S`
> (ProductVersion 1.0.110 verificada; `aic_fw.exe` y los 3 .ps1 idénticos SHA256).
> Reintento tras result=2 también en `aic_deauth`, `restored_vendor` honesto en
> el fail de `aic_mon_capture`, y resolución de InstanceId por VID&PID (otra
> unidad AIC/RT3070 ya no da «no presente»). Probado en vivo: monmulti 3/3
> canales y restore con InstanceId falso resuelto. Detalle cont. 94.
>
> **NOTA 2026-12-11 (versión 1.0.109 — medición de clientes muerta + antena atrapada; checkpoint):**
> verde `npm run lint` (87 invokes / 86 onclicks / 127 handlers), `npx vite build`,
> `cargo test` completo, `cargo test --lib` **93 passed / 8 ignored**,
> `cargo test --bin aic_fw` **27 passed**, `cargo build --release` **0 warnings**,
> `cargo clippy --release --lib` **0 warnings**;
> NSIS `UIFIPILL_1.0.109_x64-setup.exe` (69.025.818 B) + reinstall `/S`
> (ProductVersion 1.0.109 verificada; `aic_fw.exe` idéntico SHA256).
> Monmulti ya no aborta al primer canal sin CFM (reintentos + salta y sigue,
> resumen honesto listened=X/Y), restore reforzado con restart-device + poll
> de 30 s y retorno de UpdateDriver registrado, reintento único de restore
> tras result=2 en backend y `_ensureAdapterForAttack` en simpleAttack.
> Antena restaurada a vendor en vivo antes del release. Detalle cont. 93.
>
> **NOTA 2026-12-11 (versión 1.0.108 — E0-39 máximo éxito de ataques; checkpoint):**
> verde `npm run lint` (87 invokes / 86 onclicks / 127 handlers), `npx vite build`,
> `cargo test` completo, `cargo test --lib` **93 passed / 8 ignored**,
> `cargo test --bin aic_fw` **27 passed**, `cargo build --release` **0 warnings**,
> `cargo clippy --release --lib` **0 warnings**;
> NSIS `UIFIPILL_1.0.108_x64-setup.exe` (69.022.253 B) + reinstall `/S`
> (ProductVersion 1.0.108 verificada; `aic_fw.exe` nuevo idéntico SHA256).
> Reintentos variados en Atacar/cazador, worker multi-candidato (hasta 3) con
> flood temprano tras ciclo 1, archivado `.22000` por BSSID, M-13 solo tras
> plan completado y anti-doble-plan por `crack_attempted`. Detalle cont. 92;
> sin hardware nuevo (verificación al aire pendiente).
>
> **NOTA 2026-12-11 (versión 1.0.107 — auditoría escéptica 1.0.105/1.0.106; checkpoint):**
> verde `npm run lint` (87 invokes / 86 onclicks / 127 handlers), `npx vite build`,
> `cargo test` completo, `cargo test --lib` **92 passed / 8 ignored**,
> `cargo test --bin aic_fw` **26 passed**, `cargo build --release` **0 warnings**,
> `cargo clippy --release --lib` **0 warnings**;
> NSIS `UIFIPILL_1.0.107_x64-setup.exe` (69.013.608 B) + reinstall `/S`
> (ProductVersion 1.0.107 verificada; `aic_fw.exe` idéntico SHA256).
> Drenaje anti-doble-plan tras timeout del auto-crack + anti-solape backend,
> Detener resuelve waiters y watchdog limpia `_simpleOrchestrating`, doScan
> pospuesto se reprograma, cazador inmune a `r=null`, contador de canales =
> pedidas∩muestreadas y perfilador sin quemar presupuesto en duplicados.
> Detalle cont. 91; sin hardware nuevo.
>
> **NOTA 2026-12-11 (versión 1.0.106 — revisión log 23:55-00:07; checkpoint):**
> verde `npm run lint` (87 invokes / 86 onclicks / 127 handlers), `npx vite build`,
> `cargo test` completo, `cargo test --lib` **90 passed / 8 ignored**,
> `cargo test --bin aic_fw` **26 passed**, `cargo build --release` **0 warnings**,
> `cargo clippy --release --lib` **0 warnings**;
> NSIS `UIFIPILL_1.0.106_x64-setup.exe` (69.002.225 B) + reinstall `/S`
> (ProductVersion 1.0.106 verificada; `aic_fw.exe` idéntico SHA256).
> Single-flight + snapshot de objetivo en `simpleAttack`, `doScan` conserva
> tabla/selección con captura AIC en curso, mensaje de canales capado y adiós
> al WARN espurio de `refreshSabClients`. Detalle cont. 90; sin hardware nuevo.
>
> **NOTA 2026-12-11 (versión 1.0.105 — revisión log 22:35-23:21 + crack sin cuelgue + tope cazador; checkpoint):**
> verde `npm run lint` (87 invokes / 86 onclicks / 127 handlers), `npx vite build`,
> `cargo test` completo, `cargo test --lib` **90 passed / 8 ignored**,
> `cargo test --bin aic_fw` **26 passed**, `cargo build --release` **0 warnings**,
> `cargo clippy --release --lib` **0 warnings**;
> NSIS `UIFIPILL_1.0.105_x64-setup.exe` (68.993.372 B) + reinstall `/S`
> (ProductVersion 1.0.105 verificada; `aic_fw.exe` idéntico SHA256).
> Esperas de crack registradas antes de invocar + propagación cracked (sin doble
> plan ni cuelgue), perfilador honesto, diagnóstico MFPR/cliente/flood y tope de
> 3 intentos sin efecto en el cazador AIC. Detalle cont. 89; sin hardware nuevo.
>
> **NOTA 2026-12-10 (versión 1.0.104 — auditoría F1-F18 corregida; checkpoint):**
> verde `npm run lint` (87 invokes / 86 onclicks / 127 handlers), `npx vite build`,
> `cargo test` completo, `cargo test --lib` **89 passed / 8 ignored**,
> `cargo test --bin aic_fw` **26 passed**, `cargo build --release` **0 warnings**,
> `cargo clippy --release --lib` **0 warnings**;
> NSIS `UIFIPILL_1.0.104_x64-setup.exe` (69.039.047 B) + reinstall `/S`
> (ProductVersion 1.0.104 verificada; `aic_fw.exe` idéntico SHA256).
> Correcciones cont.88 F1-F18; sin verificación hardware/UAC/RF nueva.
>
> **NOTA 2026-12-10 (versión 1.0.103 — auditoría profunda adicional + perfilador por clave BSSID; checkpoint):**
> verde `npm run lint` (87 invokes / 127 handlers), `npx vite build`, `cargo test --lib` **84 passed**;
> NSIS `UIFIPILL_1.0.103_x64-setup.exe` (68.929.585 B) + reinstall `/S` (ProductVersion 1.0.103
> verificada; `aic_fw.exe` idéntico). Auditoría escéptica cont. 87 sin hallazgos restantes
> salvo arreglo menor: `profileTarget` reintentos por BSSID canonical `_profileRetryForKeys`
> + `_profileRetryCountsByKey`, sin flag global bloqueante. Verificación cont. 86 alt-band.
>
> **NOTA 2026-12-10 (versión 1.0.102 — muestreo AIC honesto por frecuencia + 4 s/canal en automático; checkpoint):**
> verde `npm run lint` (87 invokes / 127 handlers), `npx vite build`, `cargo test --lib` **84 passed**;
> NSIS `UIFIPILL_1.0.102_x64-setup.exe` (68.996.593 B) + reinstall `/S` (ProductVersion 1.0.102
> verificada; `aic_fw.exe` idéntico). En ruta AIC solo se marca muestreada la frecuencia de un AP
> visto en el pcap; el resto va a *skipped* con motivo (nada de falsos «0 clientes»). Detalle cont. 84.
>
> **NOTA 2026-12-10 (versión 1.0.101 — sin falsos «ya crackeado» por `.cracked` obsoleto; checkpoint):**
> verde `npm run lint` (87 invokes / 127 handlers), `npx vite build`, `cargo build --release` 0 warnings,
> `cargo test --lib` **84 passed / 8 ignored**; NSIS `UIFIPILL_1.0.101_x64-setup.exe` (68.989.976 B)
> + reinstall `/S` (ProductVersion 1.0.101 verificada; `aic_fw.exe` idéntico). El «ya crackeado»
> de `finish()` ahora exige que el hash del `.cracked` exista en el `.22000` actual (la ruta es
> compartida entre redes). Detalle cont. 81.
>
> **NOTA 2026-12-10 (versión 1.0.100 — clientes al arrancar/rescan inmediatos + detalle en el log; checkpoint):**
> verde `npm run lint` (87 invokes / 127 handlers), `npx vite build`; NSIS
> `UIFIPILL_1.0.100_x64-setup.exe` (69.003.496 B) + reinstall `/S` (ProductVersion 1.0.100
> verificada; `aic_fw.exe` idéntico). La medición de clientes arranca tras cada escaneo/
> rescan/arranque con estado visible junto al checkbox y detalle por canal y por red en el
> log de la UI. Detalle cont. 76-80.
>
> **NOTA 2026-12-10 (versión 1.0.99 — auto-medición que se pospone + cazador/Detener coherentes; checkpoint):**
> verde `npm run lint` (87 invokes / 127 handlers), `npx vite build`, `cargo build --release` 0 warnings,
> `cargo test --lib` **83 passed / 8 ignored**; NSIS `UIFIPILL_1.0.99_x64-setup.exe` (69.052.687 B)
> + reinstall `/S` (ProductVersion 1.0.99 verificada; `aic_fw.exe` idéntico). La medición de
> clientes se pospone hasta antena libre (no se pierde al atacar), re-seleccionar la misma red
> ya no apaga el cazador AIC, Atacar espera a cualquier captura en curso, y el deauth sin efecto
> se diagnostica en el mensaje. Detalle cont. 76-78.
>
> **NOTA 2026-12-10 (versión 1.0.98 — auto-medición con margen + Detener/cazador coherentes; checkpoint):**
> verde `npm run lint` (87 invokes / 127 handlers), `npx vite build`; NSIS
> `UIFIPILL_1.0.98_x64-setup.exe` (69.042.790 B) + reinstall `/S` (ProductVersion 1.0.98
> verificada; `aic_fw.exe` idéntico). La medición automática de clientes se programa a los
> 20 s de cada escaneo/rescan/arranque (2 s/canal) y Atacar la cancela o pausa al cazador
> en vez de rebotar; Detener explica el intento en curso; el perfilador reintenta con
> backoff tras restaurar la antena. Detalle cont. 74-75.
>
> **NOTA 2026-12-10 (versión 1.0.97 — WPS fuera de la UI; clientes reales verificados; checkpoint):**
> verde `npm run lint` (87 invokes / 127 handlers), `npx vite build`; NSIS
> `UIFIPILL_1.0.97_x64-setup.exe` (69.020.454 B) + reinstall `/S` (ProductVersion 1.0.97
> verificada; `aic_fw.exe` idéntico). Fuera la columna WPS y la sección de ataques WPS
> PIN/PBC/Pixie (sin ruta nativa, D-04); se queda el botón de detección (wash/AIC, al log).
> Clientes por red verificados reales sobre el pcap pasivo (cont. 73).
>
> **NOTA 2026-12-10 (versión 1.0.96 — Modo IA eliminado + auditoría de ataques; checkpoint):**
> verde `npm run lint` (87 invokes / 86 onclicks / **127 handlers**, sin test:ia),
> `npx vite build`, `cargo build --release` 0 warnings, `cargo clippy --lib` limpio,
> `cargo test --lib` **83 passed / 8 ignored**; NSIS `UIFIPILL_1.0.96_x64-setup.exe`
> (68.996.068 B) + reinstall `/S` (ProductVersion 1.0.96 verificada; `aic_fw.exe` idéntico).
> Fuera: toggle IA, `ia.js`, comandos `ollama_*`/`ia_memory_*`/`generate_dictionary_ai`
> (134→127). Arreglos de la auditoría de ataques: `.cracked` obsoleto en crack_custom/plan,
> fatales hashcat sin marcar agotada, potfile+CWD en cracks síncronos, parseo bully,
> wash solo con versión WPS, args aireplay corregidos + gate de inyección, TXDONE en
> beacon, veredicto en assoc, `WslExecResult::ok` por exit code. Detalle cont. 72.
>
> **NOTA 2026-12-10 (versión 1.0.95 — «sin WPS» medido + cazador sin tope hasta Detener; checkpoint):**
> verde `npm run lint` (95/87/29/134), `npx vite build`, `cargo build --release` 0 warnings,
> `cargo test --lib` **85 passed / 9 ignored**, `test:ia` 25 PASS; **134 comandos**;
> NSIS `UIFIPILL_1.0.95_x64-setup.exe` (71.093.756 B) + reinstall `/S` (ProductVersion
> 1.0.95 verificada; `aic_fw.exe` instalado idéntico al del repo). Los APs vistos sin IE WPS
> quedan «sin WPS» medido (no «–»); el cazador automático no finaliza hasta Detener (o
> lograr material). Detalle en `memory.md` cont. 71.
>
> **NOTA 2026-12-10 (versión 1.0.94 — auto-medición preemptible, sesión única Clientes+WPS; checkpoint):**
> verde `npm run lint` (95/87/29/134), `npx vite build`, `cargo build --release` 0 warnings,
> `cargo test --lib` **85 passed / 9 ignored**, `test:ia` 25 PASS; **134 comandos**;
> NSIS `UIFIPILL_1.0.94_x64-setup.exe` (71.082.830 B) + reinstall `/S` (ProductVersion
> 1.0.94 verificada; `aic_fw.exe` instalado idéntico al del repo). WPS se parsea del mismo
> pcap de la sesión de clientes (sin segunda sesión WinUSB) y Atacar precancela la
> auto-medición en vez de rechazarse; el perfilador reintenta al liberarse la antena.
> Detalle en `memory.md` cont. 70.
>
> **NOTA 2026-12-10 (versión 1.0.93 — cazador AIC con logs + Clientes/WPS automáticos; checkpoint):**
> verde `npm run lint` (95/87/29/134), `npx vite build`, `cargo build --release` 0 warnings,
> `cargo test --lib` **85 passed / 9 ignored**, `test:ia` 25 PASS; **134 comandos**;
> NSIS `UIFIPILL_1.0.93_x64-setup.exe` (71.098.008 B) + reinstall `/S` (ProductVersion
> 1.0.93 verificada; `aic_fw.exe` instalado idéntico al del repo). El cazador fuerza captura
> fresca (`forceFresh`), loguea latido/resumen/pausa y ya no reutiliza intentos fallidos;
> `result=` tiene fallback al log `END`. Tras CADA escaneo (incluido el de arranque) se miden
> clientes y WPS pasivo automáticamente si el checkbox está activo (se revierte E0-36.6).
> Detalle en `memory.md` cont. 69.
>
> **NOTA 2026-12-10 (versión 1.0.92 — revisión profunda de 3 auditorías; checkpoint):**
> verde `npm run lint` (95 invokes / 87 onclicks+onchange / 29 IA cmds / 134 handlers),
> `npx vite build`, `cargo build --release` 0 warnings + clippy limpio,
> `cargo test --lib` **84 passed / 9 ignored**, `cargo test --bin aic_fw` **26 passed**,
> `test:ia` 25 PASS; **134 comandos**; NSIS `UIFIPILL_1.0.92_x64-setup.exe` + reinstall `/S`
> (ProductVersion 1.0.92 verificada; `aic_fw.exe` instalado idéntico al del repo).
> Correcciones de la revisión (cont. 68): **XSS por SSID** en héroe/atributos
> (`esc()` escapa comillas) y modal por índice; `✓` IA solo con `success`;
> cola EAPOL de `capture_until_eapol` rota → fija 5 s; prefiltro de clientes que
> anulaba 1.0.90 en la ruta masiva; éxitos WPS solo con PIN parseado;
> `.cracked` obsoleto borrado antes de crackear; `scan_airodump` con watchdog;
> watchdog con generación (no mata ejecuciones ajenas); `usb_raw_rx` cuenta
> registros reales; ledger sin envenenar ante spawn fallido; BOM unificado y
> borrados `.result` dentro de `aic_lock`; panic UTF-8 en keygen; guarda 4 B en
> `RxFrames` + **CFM multi-paquete** también en rutas de control. Residuales
> documentados en cont. 68 (sin timeout en locks AIC, M1/M2 sin replay counter,
> `scan_clients_all` AIC marca canales sin radiotap, ids muertos guardados).
>
> **NOTA 2026-12-09 (versión 1.0.91 — RX por URB completo + D-22 cerrada; checkpoint):**
> verde `npm run lint` (95/83), `npx vite build`, `cargo build --release` 0 warnings,
> `cargo test --lib` **82 passed / 9 ignored**, `cargo test --bin aic_fw` **23 passed**;
> **134 comandos**; NSIS `UIFIPILL_1.0.91_x64-setup.exe` (71.080.047 B) + reinstall `/S`
> (ProductVersion 1.0.91 verificada; `aic_fw.exe` instalado idéntico al del repo).
> `aic_fw::RxFrames` recorre TODAS las tramas de cada URB RX como el vendor
> (`pkt_len + RX_HRL` para data, `4 + roundup` para config), `RX_URB_BUF=32768` y
> diagnóstico `AIC_RX_URBS urbs/max_per_urb/cfg/short/truncated`. Medido al aire
> (`monmulti 2437,5240 15`, UAC): `max_per_urb=1 cfg=0 truncated=0` en ambos canales;
> en CH48 sí llegan data uplink de clientes reales → el pcap solo-AP anterior era
> **cliente no audible**, no un descarte de parseo. D-22 cerrada; el M2 sigue
> dependiendo de oír al cliente (RF; la vía PMF-aware es D-21/E0-21).
>
> **NOTA 2026-12-09 (versión 1.0.90 — detección de clientes por control/gestión; checkpoint):**
> verde `npm run lint` (95/83), `npx vite build`, `cargo build --release` 0 warnings,
> `cargo test --lib` **82 passed / 9 ignored**, `cargo test --bin aic_fw` **19 passed**,
> `test:ia` 25 PASS; **134 comandos**; NSIS `UIFIPILL_1.0.90_x64-setup.exe` + reinstall
> `/S` (ProductVersion 1.0.90 verificado). Nuevo `aic_fw::peer_candidate()` +
> `client_scan::sta_is_client()`: **control** (HE Trigger/BlockAckReq/BlockAck) y
> **gestión** (auth/(re)assoc req) prueban cliente, no solo las tramas Data. Motivo
> medido (cont.64): un AP con cliente activo solo entregaba 2928 BlockAck y 0 data
> unicast (A-MPDU no parseada) → `candidates=0` y deauth a ciegas. Límite: el M2
> dentro de un A-MPDU sigue sin decodificarse (pendiente (b), requiere hardware).
>
> **NOTA 2026-12-09 (versión 1.0.89 — BOM del `.result` + caché del cazador + diagnósticos; checkpoint):**
> verde `npm run lint` (95/83), `npx vite build`, `cargo build --release` 0 warnings,
> `cargo test --lib` **81 passed / 9 ignored**, `test:ia` 25 PASS; **134 comandos**;
> NSIS `UIFIPILL_1.0.89_x64-setup.exe` (71.105.239 B) regenerado + reinstall `/S`
> (ProductVersion 1.0.89 verificado); commit/push `8550b21`. Cambios (cont.63):
> `read_result_text()` quita el BOM que hacía `result=None` en TODAS las capturas
> (y `Write-Ascii` sin BOM en `aic_deauth.ps1`); `aic_cache_state` solo reutiliza
> pcap con material válido (antes el cazador «intentaba» 8 veces sobre 1 captura);
> `aic_capture_diagnostics()` expone `candidates=0`/`assoc=0` en el mensaje.
> Cont.64: medido por qué no se detectan clientes (2928 BlockAck de un cliente real
> `cc:b1:1a:0b:f8:b4` y **0 data unicast**: `rx_frame` no parsea A-MPDU y los
> detectores solo miran tipo Data). Fix propuesto pendiente de aprobación.
>
> **NOTA 2026-12-09 (versión 1.0.88 — limpieza; checkpoint):** verde
> `npm run lint` (95/83), `npx vite build`, `cargo build --release` 0 warnings,
> `test-ia` 25 PASS; **134 comandos**; NSIS `UIFIPILL_1.0.88_x64-setup.exe`
> (71.105.239 B) regenerado + reinstall `/S` (ProductVersion 1.0.88 verificado);
> commit/push. Cambios: avisos de propiedad eliminados (cont.60) + mensajes y
> comentarios obsoletos alineados (cont.61/62). Ver `memory.md` cont.60–62.

> **NOTA 2026-12-08 (sin bump — avisos de propiedad ELIMINADOS):** por orden expresa del usuario (orquestador supremo), `ensureAttackTargetAuthorized` ya no muestra diálogo/`window.confirm` ni checkbox `aic-confirm` antes de atacar: auto-registra/loguea el objetivo y solo bloquea sin BSSID. Se MANTIENE que seleccionar una red no inicia TX (hace falta pulsar Atacar).

> **NOTA 2026-12-08 (versión 1.0.87 — WPS por AIC raw + columna WPS; checkpoint):** verde
> `npm run lint`, `npx vite build`, `cargo build --release`, `cargo test`, `cargo test --bin aic_fw`, `test-ia`; **134 comandos**; NSIS rebuild + reinstall; commit/push. Ver `memory.md` cont.52–58.

> **NOTA 2026-12-08 (versión 1.0.86 — `cargo test` completo + clippy):** verde
> `npm run lint` (95 invokes / 83 onclicks) + `npx vite build` +
> `cargo build --release` 0 warnings + `cargo test` completo (**78 lib + 2
> integración, 0 fallos**; el test headless pcap→22000 se reescribió contra la
> API pública con un pcap sintético DLT105) + `cargo test --bin aic_fw` 18 +
> `test-ia` 25; **134 comandos** registrados. `cargo clippy --release --lib`
> **0 warnings** (34→0: `--fix` + arreglos manuales; los 3 `too_many_arguments`
> se cerraron con `StageCtx` en `crack_plan.rs` y `#[allow]` justificado en la
> firma del comando `aic_handshake`/`emit_progress`). Con **UAC aceptado +
> hardware real** (app instalada NSIS 1.0.86 + AIC8800D80; La Fory 3H; UI Automation; ver `memory.md` cont.51 2026-12-08): **D-15 cerrada**
> (app instalada `aic_handshake` real → `.22000` 2 hashes PMKID+M1+M2 →
> `.cracked` hashcat; `.22000` restaurado/verificado; `crack_ledger`), **D-17
> cerrada** (M1+M2 en vivo + PMF; no M2 → honesto; `m2_client`/flood/banda
> alternativa verificados offline; `D-21` PMF-aware sigue), **D-18 verificada**
> (`scan_clients_all` E2E: 17 medidas/3 con clientes; `La Fory` 2 clientes;
> reproducción independiente del filtro `client_scan`; cota inferior; `off_channel`;
> `skipped[]`; `min_frames>=3`; `secondsPerFreq=4`; `maxFreqs`; 8/8 canales;
> `aicHandshake` `aicDeauth` `iaDeauthBurst` `huntAllNetworks` `runAicHandshake`
> `iaExecuteTool` `altB`. Comandos protegidos incluyen AIC; Aireplay/deauth/
> disassoc/fakeauth/ARP/chopchop/cafe-latte/fragment/interactive; PMKID; capture;
> WPS PIN/PBC/Pixie/Reaver/Bully; beacon/rogue; injection; USB raw; WSL; `aicMon`.

> **NOTA 2026-12-07 (versión 1.0.85 — E0-35 + E0-36 + revisión de bugs/fakes):** verde `npm run lint`
> (audit-wiring **94 invokes / 83 onclicks**) + `npx vite build` +
> `cargo build --release` 0 warnings + `cargo test --lib` **77 passed / 9
> ignored** + `test-ia` **25**; **133 comandos** registrados. Nueva columna
> «Clientes» por red (recuento pasivo automático tras cada escaneo; ruta monitor
> si existe, si no AIC por WinUSB; `–` = sin medir; es una cota inferior).
> **E0-36 (honestidad del recuento):** un canal que la radio NO sintonizó ya no
> se marca medido (se valida el canal del radiotap por trama; `off_channel`); las
> redes sin medir van a `skipped[]` con motivo real (tooltip de `–`); progreso por
> canal (`clients-progress`) + cancelación (`clients_scan_cancel`, «⏹ Detener»);
> el recuento automático ya NO se dispara en el auto-scan de arranque y hay
> checkbox «medir clientes» persistido (`localStorage`). El fallback AIC solo
> entra si no se midió ningún canal.
> Arreglados del review: `result=2` (vendor NO restaurado) ya no se reporta como
> éxito en `aic_handshake`/`aic_mon_capture`; pcap en `%TEMP%` sin hardcode;
> `.code` viejo borrado antes de cada ejecución; `aic_lock` también en
> `aic_deauth`/`aic_scan_clients`; `_aicBusy` en todos los botones AIC; la
> frecuencia cae al canal del objetivo (no 5180 fijo); dedupe real de MACs;
> `#sab-meta` ya no acumula «N cliente(s)». Historia E0-35/E0-36 en `spec/02` y
> deuda D-18 en `spec/03`.

> **NOTA 2026-12-06 (lee también `memory.md` cont. 11-36 + `memory.md §1 cont. revisión 1.0.84`):** versión **1.0.84**.
> **1.0.84:** revisión integral código+documentación (`memory.md` §1, 2026-12-06
> cont. revisión): verde `npm run lint` 91/79 + `npx vite build` +
> `cargo build --release` 0 warnings + `cargo test --lib` **72 passed / 9 ignored**
> + `cargo test --bin aic_fw` **18** + `test-ia` 24 (hoy **25**); **130 comandos** registrados (hoy **133**, ver nota 2026-12-07);
> `package-lock.json` stale 1.0.80→1.0.84; docs sincronizados (`AGENTS`,
> `README`, `spec/00..04`, `memory.md`); `spec/02 E0-18` refleja `iaConfirm`
> AUTO (decisión 2026-11-27); `E0-24`/`wifi_probe_trigger`/`trigger_handshake`/
> `wpa2_trigger` retirados; `E0-32 aic_deauth`; `hashcat v8.1.0` + rockyou
> 14.344.391; `src/app.js` incluye `_scheduleFlush` anti-atasco + `[rescan]`.
> **Tests:** `cargo test` completo **verde**: `cargo test --lib` 77 passed / 9
> ignored + `tests/pcap_convert_headless.rs` 2 passed (reescrito 2026-12-08
> contra la API pública real: pcap sintético DLT105 con beacon + M1/PMKID).
> `cargo clippy --release --lib` **0 warnings** (34→0; los 3
> `too_many_arguments` resueltos con `StageCtx` + `#[allow]` justificado en la
> firma del comando Tauri `aic_handshake`; sin cambio de API).
> **1.0.82** histórico:
> **1.0.82 (cont. 30-34, commit `483376d`):** E0-33 registro de etapas agotadas
> (`crack_ledger.rs`, override `UIFIPILL_LEDGER_PATH`) + crack delegado al plan
> dirigido (el `.22000` no se pisa con uno vacío; `count_wpa_lines`); E0-34 hashcat
> **v8.1.0** + `rockyou.txt` (14.344.391) + `best64.rule` empaquetados y verificados
> en la app instalada; nuevas vías de crack (dict SSID, híbridos, máscaras, bruta
> numérica por tandas reanudable); fix M1/M2 (`m2_client`, ciclos de deauth, aviso
> SAE/PMF). Verificado: lint 91/79, vite OK, cargo 0 warnings, 71 lib + 17 aic_fw tests.
> NSIS `UIFIPILL_1.0.82_x64-setup.exe` instalado. **Pendiente real (D-15/D-17):**
> validación E2E con captura AIC al aire (app auto-elevada pide UAC) y M1+M2 en vivo.
>
> **NOTA 2026-12-04 (histórica) — versión 1.0.75.**
> **1.0.75 (cont. 28):** la app **restaura el driver vendor AIC al arrancar**
> (`aic_vendor_restore` → `aic_restore_vendor.ps1`, idempotente, sin UAC extra
> porque ya va elevada): si una captura anterior dejó el dongle en WinUSB, la
> antena vuelve a ser WiFi antes del auto-scan (medido: netsh ve "Wi-Fi 6" + 43
> redes). Auditoría anti-fakes: `usb_raw_init` ya no loguea "OK" incondicional;
> Modo IA ya no pinta `✓`/"paso correcto" cuando el backend devuelve
> `success:false` (contador `failed` real); eliminados hardcodes `~21.8M`/`6-8
> frames`. Verificado: lint 88 invokes, vite OK, cargo 0 warnings, 61 tests.
> La app **se relanza elevada al abrir (un solo UAC por ejecución)**; los ataques
> ya no piden permiso. `aic_deauth_client` distingue banda (`band=2.4g|5g`), cuenta
> EAPOL/M1/M2/M3, usa **flood bidireccional** si el deauth simple no para al
> cliente (caso medido 5 GHz) y el script reintenta la **otra banda del mismo
> SSID** en la misma elevación (`-AltBssid/-AltFreq`, pcap aparte fusionado al
> `.22000`; solo si mismo OUI y BSSID a ≤8 bits). Si hay EAPOL suelto sin pareja
> M1+M2, el mensaje lo dice en vez de "pcap vacío".
> **1.0.62 (cont. 12):** las capturas AIC están **serializadas** (`aic_lock`) y
> `_aicBusy` en la UI impide lanzar dos a la vez (medido: cazador + ataque
> solapados dejaban el pcap sin generar). `aic_deauth.ps1` guarda el **exit code
> real** (`.result.code`) y reintenta una vez si el pcap no aparece; `aic_fw`
> sale con código 3 y mensaje si no puede crear pcap/vif/canal; detector M1/M2/M3
> corregido (MIC 0x0100, Install=0). Verificado: install 1.0.62, `aic_fw.exe`
> byte-idéntico, tests OK, 0 warnings. **Pendiente de medición al aire en `IEWZL`
> (5 GHz) con el UAC aceptado.** Sin commitear.
>
> **ACTUALIZACIÓN DE ESTADO 2026-12-02 (lee esto primero):** **TX y deauth del
> AIC8800D80 por USB crudo WinUSB funcionan al aire** (`driver_re/usb_tx/src/aic_fw.rs`),
> sin RT3070 y sin `FIRMWARE(8)`. Medido en la red `La Fory 3H`:
> TX 5 GHz (probe responses dirigidas a nuestra MAC), spoofing de SA
> (`aic_authspoof`), deauth determinista 2,4 GHz con la RT73 (re-asociación
> + ping 3/45 perdido) y **deauth 5 GHz con móvil** (`aic_kick_flood`:
> 3 Authentication + 4 Reassociation observados, 14,3 s sin datos). El deauth
> puntual **no** basta con móviles: hace falta flood bidireccional. Detalle en
> **`driver_re/usb_tx/AIC_TX.md`** y `memory.md` cont. 19-24; historia E0-31 en
> `spec/02-REQUISITOS.md`. **E0-32 implementada** (comando Tauri `aic_deauth`, script
> `aic_deauth.ps1`, panel UI `aic-deauth-panel`, paquete WinUSB vendor-eado);
> E2E rebind+restauracion verificado; NSIS 1.0.48 recompilado.
> **1.0.48 commiteado+pusheado (`master`, sin cambios sin commitear salvo junk);
> instalador `UIFIPILL_1.0.48_x64-setup.exe`; README público reescrito.**
> **Resto del estado 2026-11-28:** versión **1.0.35** (histórico;
> instalador NSIS `UIFIPILL_1.0.35_x64-setup.exe` generado).
> Pipeline EAPOL P1–P5
> aplicado (tail de captura, watcher concurrente, offsets PMKID, `detect_clients`,
> `verify_channel_rf`) y fix del cazador que abortaba TX cada ciclo (1.0.32).
> **Cambio sin commitear 2026-11-27:** `pcap_convert.rs` escribía el MIC a ceros en la
> línea 22000 → ningún handshake de la app era crackeable; arreglado + test (56 passed).
> **Hito medido:** EAPOL real en modo MANAGED con el AIC8800 (451 tramas, 4 EAPOL,
> MIC verificado) y crackeado por hashcat 1/1 con `.cracked`. El monitor sigue a 0.
> **Veredicto medido del AIC8800D80 (HOCO HI34):**
> el driver entrega 802.11 real en modo managed, pero **0 tramas en modo monitor**
> con DOS drivers WHQL (6.40.60.214 y 14.46.40.668, este último instalado y activo),
> todos los canales, ambos nombres Npcap, `pcap_geterr` vacío y `pktmon`/NDIS a 0.
> No es Npcap, no es la app: falta el RX de monitor en `aicusbwifi.sys`. El parche
> Linux arregla inyección/vif, **no** el RX. WSL roto (falta
> `ext4.vhdx`); RT73/RT3070 desenchufados. HEAD = `git log -1`. Detalle, rollback
> del driver y comandos de verificación en **`memory.md` — sesión 2026-11-27
> (cont. 1-4)**; deudas en `spec/03-PENDIENTES.md`.
> El resto de este archivo conserva las reglas (vigentes) y el estado histórico a
> 2026-10-06; donde choque con §6, manda §6 + `git log`.

> **Reglas, objetivos, arquitectura y estado VIGENTE** (última revisión 2026-10-06).
> La historia vive en **`memory.md`**: §1 bitácora de sesiones (2026-09-13 → 2026-10-05),
> §2 roadmap motor dual WSL2, §3 RE de netr28ux.sys, §4 investigación RX WinUSB,
> §5 por qué no funciona igual que en Windows-vs-Linux.
> README.md = overview para usuario. No commit sin petición explícita.

## Objetivo (Goal)
Windows desktop WiFi suite: scan + modo monitor + PMKID capture/convert/crack +
WPS PIN bruteforce + keygen.

**Meta en curso (épica E0 de `spec/02-REQUISITOS.md`): que todo el pipeline RF
funcione enteramente en Windows** — scan → monitor → RX → TX → captura → crack
sin salir de la máquina. Ganado y medido en su día: TX cruda al aire (09-25),
RX cruda (10-01), canal con driver parcheado (09-21), wash E2E (10-01), UI de
flujo (10-05), RT73 monitor+canal+captura sin parche (10-06), handshake y crack
por AIC (12-08, D-15/D-17). **En curso: E0-46 (WPS PIN nativo).** El protocolo
M1–M8, el bucle por mitades y el disparo desde `simpleAttack` están en el
código (1.0.127 en `8f77058`/`900414eb`/`72c48c5`; 1.0.135 resends/refresh/
retry; 1.0.136 Pixie offline; 1.0.137 `RegistrarSession`/`wps_registrar_attempt`;
1.0.138 wiring live `aic_wps_registrar`/UI; 1.0.139 setup de asociación
completo en el branch registrar). La asociación 802.11 por monitor raw ya está confirmada
OTA (cont.208-215: vif monitor + `TXU_CNTRL_MGMT` + `staid=0xFF` + AssocReq con
IE WPS completo + RSN y `AIC_SM_NO_SCAN` → `assoc_ok=true`; el scan rompe el
assoc). El eje bloqueante ya no es la asociación sino el registrador: sagemcom
DEF0 2.4 asocia y envía M1 pero responde M2D (cfg_error 0) 3x, sin M4/M6/M8
(cont.213/239/242); _Plus/La Fory .13 no asocian. El camino `SM_CONNECT` sigue
sin emitir Auth/Assoc (IND status=1, cont.153/154) y el TX crudo RT3070 no
irradia desde 2026-12-14, pero no son el camino WPS usado. E0-11 quedó en
infraestructura cuando el RX crudo estuvo sordo (2026-10-06); el 2026-12-13 ese
RX volvió al forzar RFCSR1=0xF1 (cont. 115) y el bloqueo pasó al TX. E0-12
(PMKID/handshake por RX cruda RT3070) sigue abierto. Fase 7 del motor dual
está cerrada (D-05, 2026-11-19).

## Reglas del proyecto
1. **Verificación obligatoria tras tocar código**: `npm run lint` + `npx vite build`
   + `cd src-tauri && cargo build --release` (**0 warnings**) + `cargo test --lib`
   (126 passed / 8 ignored el 2026-12-22; `cargo test` completo 126 lib + 2
   integración; `aic_fw` 77 passed; `rt3070_wps` 28 — los `hw_*` exigen HW; `cargo test`
   completo incluye 2 tests de conversión pcap→22000 y también pasa). Entorno: el runner corta a
   ~30 s y mata el árbol de procesos → builds largos con `schtasks /create + /run`
   y sondeo del log.
2. **Sin fakes/stubs**: ningún comando devuelve éxito simulado. Éxito = evidencia
   real (`.cracked` escrito por hashcat, PIN parseado, línea `TXDONE` del chip).
   Binario ausente → hint accionable (preflight en `run_bin`/`run_bin_bg`), nunca
   fallo críptico. Auditorías previas en memory §1 (rondas 2026-09-14/17/18).
3. **USB/RT3070 — reglas duras (MEDIDO, no reintentar)**:
   - **NUNCA kick `USB_DEVICE_MODE FIRMWARE(8)` bajo WinUSB** — mata el chip (5/5);
     solo el power-cycle físico (15 s) lo recupera.
   - Chip degradado (STALL, registros 0x00/0xff, timeout total) → power-cycle
     antes del siguiente test. Antena nueva (…D8:A7) se degrada más rápido.
   - Leer `MCU_CURRENT` antes de decidir cargar firmware; nunca kick con MCU vivo.
   - Vendor requests RT2800/RT3070: `SINGLE_WRITE=2, SINGLE_READ=3, MULTI_WRITE=6,
     MULTI_READ=7` (la tabla 2/3/4/5 es de RT2500/RT73).
   - `USB_DEVICE_MODE`: el modo va en **wValue** (wIndex=0); FIRMWARE=8, UNPLUG=2,
     RESET=1, AUTORUN=17. RESET antes de leer registros deja el chip sordo.
   - Constantes críticas: H2M_MAILBOX_CSR=0x7010, CID=0x7014, BBP_AGENT=0x7028,
     HOST_CMD_CSR=0x0404 (MCU_CMD va por aquí); `BBP_RW_MODE` (1<<19) en todo
     acceso BBP; USB_DMA_CFG=0x02a0 con AGG_LIMIT=**301**; MCU OWNER=0x01000000
     (no 0x80000000); AUTOWAKEUP_CFG (0x1208) antes del firmware.
    - **RX por USB crudo WinUSB: CONFIRMADA 2026-10-01** (611 URBs / 524 frames /
      3 APs en 15 s, sin kick FIRMWARE(8)). La raíz del "BBP mudo/RF sordo" era
      **nuestro port del canal**: path rf53xx (N→RFCSR8, que es el ID de versión
      del RF) en vez del path 3xxx de este chip (**N→RFCSR2, K→RFCSR3[3:0],
      R→RFCSR6[1:0]**) + RFCSR1 con PLL_PD=1 (RMW heredado) + calib BW20 no
      aplicada en RFCSR24/31. Detalle: memory §1 sesión 2026-10-01 (cont.).
      **TX por USB crudo: CONFIRMADO al aire** (hito 2026-09-25). Sniffer
      USBPcap sigue útil para cotejar contra el vendor.
4. **Windows/driver**:
   - Driver netr28ux **parcheado** (testsigning, 2026-09-21) → el canal en monitor
     SÍ cambia; el stock rechazaba (3 vías OID). TX por Npcap sigue cerrada
     (Npcap #85, err 31) — capa independiente, cerrada en RE (memory §3).
   - Con WinUSB activo la antena NO es WiFi para netsh → revertir con
     `driver_re/usb_tx/restore_netr28ux.ps1`.
   - Instalador NSIS aplana `tools/` en `<exe>\_up_\tools\` → `install_dirs`/
     `resolve_bin_abs` lo cubren + DLLs (libpcap/libwinpthread…) en `resources`.
5. **Cableado UI↔backend**: Tauri v2 convierte args a camelCase (el frontend
   habla camelCase: `durationSeconds`, `ifaceGuid`, `targetBssid`…); respuestas
   Tauri en snake_case donde aplica. Ningún `invoke` sin handler; ningún
   `onclick`/id huérfano (auditar tras tocar index.html/app.js).
6. **Rendimiento**: backend emite `attack-progress` chunked (4-8 KB, techo de
   eventos, coalescencia); frontend pinta por frame y **cero DOM con el tab
   oculto**. Nunca un evento de stdout por línea.
7. Canales: `selectedChannel()` hereda el canal del AP escaneado en todos los
   flujos. Npcap exige Dot11Support (activado en este equipo).

## Estado actual (act. 2026-12-29, 1.0.159 — RF solo Linux, UI simple)

- **Estado 2026-12-29 (1.0.159).** UI simplificada a modos **Normal** (default) y **WPS**: eliminados `#more-attacks`, `#linux-engine-panel`, Pwnagotchi, Rescanar y botones de escaneo extra (se conservan ocultos `#autoClientsChk`, `#auto-hunt-toggle`, `#attack-compat`). Logs reales: `logToolOutput` emite la salida completa del tool (sin truncar a 24 líneas), `exportLogs` agrega `=== Salida completa: <tag> ===` + `window._lastToolOutput.text`, y el listener `linux-output` hace `liveAppend` por línea (stdout/stderr). El script de captura (`capture_pcap_blocking`) ya no redirige deauth a fichero y corre airodump en background con watcher cancelado.

- **Estado 2026-12-27/28.** RF exclusivamente motor Linux WSL2 (`linux_engine.rs`): scan/WPS/clientes/captura-deauth/PMF/reaver y `linux_airplay`. Las rutas Windows (USB raw RT3070, AIC WinUSB, Npcap/monitor, aireplay/mdk3, PBC/beacon/rogue) están retiradas del UI y bloqueadas en el puente; la UI/control y crack/keygen siguen en Windows. `linux_airplay` nuevo; cazador/masivo/hardware overrides Linux; audit con blocklist/paneles ocultos y sin registros Windows. 1.0.150 commiteado (`2624dc8`, cont.326). **1.0.153 (commiteado `a1e3442`, pusheado):** `iw scan` expone WPS/station_count a la tabla; dBm→%; auto-rescan 30 s; fix `scheduleAutoMeasure`; UI modo por segmentos; limpieza de dumps TEMPORAL de debug; panel «Más ataques (Linux / motor WSL2)» (`mx*`/`linuxAirplay`); restaurado `claimAttack`/`window.attackIsBusy` (la 1.0.148 borró la definición y dejó 11 llamadas rotas) con guard de concurrencia en los ataques `mx*` y `linuxAirplay`; auto-rescan bloqueado con ataque RF en curso; Auto resuelve cliente por input→caché→pasada corta de clientes para deauth dirigido, captura en hasta 3 rondas con `.pcap` conservado, y fase WPS con PIN de `mx-pin` o Pixie + detección WPS desde `lastNets`/`_wpsInfo`. **Revisión 1.0.153 (cont.327-329): puntos 1-9, 11 y 12-14 completados en el árbol**: punto 6 `linux_cancel` corta de verdad captura/airplay/reaver (`linux_engine.rs` sondea el fichero de cancelación; la UI lo escribe en Detener/`cancelCurrentAttack`), tope 120 s en aireplay; punto 7 resultado WPS en `mxReaver*` (panel/PIN/PSK/`wifi_connect`); punto 8 validación de MAC en `mxAirplay` + tooltips; punto 9 `station_count: Option<i32>` (None → «-»; Some(0) → «0 (BSS Load)»); punto 12 retirado `linux_deauth` (unificado en `linux_airplay`); punto 13 `logToolOutput` (cabecera+cola, completo en `window._lastToolOutput`/DevTools); punto 14 `simpleAttack` reutiliza `autoSelectStrongest()`. **Punto 11 (cont.329)**: limpieza de `#attack-advanced` legacy hecha: `index.html` queda en 520 líneas con el bloque mínimo oculto `#attack-compat`, retirado el script inline legacy de monitor/VH, `renderProfile` refresca `renderTargetBar` aunque no exista `#target-verdict`, accesos a IDs retirados con optional chaining/guardas y `audit-wiring.cjs` comprueba la ausencia de paneles legacy y la presencia de `attack-compat`. **Pendiente**: E2E con hardware. Instalador 1.0.154 generado e instalado (28/12); el 1.0.159 se generó (29/12) pero no se instaló.

- **Versión / git.** Manifests en **1.0.159** (`src-tauri/tauri.conf.json`,
  `src-tauri/Cargo.toml`, `package.json`, `Cargo.lock`). Bump 1.0.159
  commiteado
  y pusheado a `origin/master` (29/12). Sobre 1.0.141 (flujo automático WPS,
  Pixie por semilla, PBC primero; cont.255-259) se suman 1.0.142 (motor
  Linux WSL2: redes/WPS/clientes/reaver + fase Linux en Auto), 1.0.143
  (AIC8800D80 dual-band en Linux, consola en vivo, MACs/WPS visuales,
  export de log), 1.0.144 (fix reaver/AIC TX monitor MON_XMIT+carrier y
  parche persistido), 1.0.145 (soft-reset AIC), 1.0.146 (diagnóstico -110)
  y 1.0.147 (default antena Linux AIC), más cont.295-307 (fallback retirado,
  parche driver, soft-reset, diagnóstico, build script y default AIC), más
  D-04 cont.310-319 (commits `804497f`, `7b01ca2`, `d7bf887`, `6e230de`,
  `0f71dee`, `1bcc989`, cierre `992062c`) sin bump/instalador; D-04 cerrado
  como AP-side. Ver memory cont.263-319.
- **Instalador.** `UIFIPILL_1.0.159_x64-setup.exe` (72.413.518 B, SHA256
  `A1F1BD21...AE88D3FA2A8`, 29/12) generado con `tauri build --bundles nsis`;
  **no instalado** (instalado sigue 1.0.158). `UIFIPILL_1.0.154` predatea
  el último cambio y ya no está vigente.
- **E0-46 (WPS nativo): asociación OTA confirmada; bloqueo pasó a M2D/registrador.**
  F1 (protocolo M1–M8 en `wps_proto.rs`), F4 (bucle PIN `aic_wps_pin_loop`/
  `aic_wps_cancel`, UI P1/P2, límites en `config/uifipill.json`) y la integración
  en `simpleAttack` están commiteados (1.0.127-1.0.133). F2/F3 (`SM_CONNECT`) no
  emiten Auth/Assoc (IND status=1, cont.153/154) y no se usan para el WPS.
  Assoc raw OTA confirmada (cont.208-215/239/242): vif monitor + `TXU_CNTRL_MGMT`
  + `staid=0xFF` + AssocReq IE WPS completo + RSN + `AIC_SM_NO_SCAN` →
  `assoc_ok=true`; el scan rompe el assoc. SagemcomDEF0 2.4 (44:D4:54:BC:DE:F6)
  con PIN 12345670: 5/5 assoc OK + M1 TX 397 B, pero el AP responde
  WSC_Start/M2D (msg 0x06, cfg_error 0) x3 y nunca M4/M6/M8/PSK; _Plus 2.4/5G
  y La Fory .13 no asocian. 1.0.136 (incluye 1.0.135: resends/refresh/retry y
  no reintenta el PIN sin EAP). E2E live 22/12 con el exe nuevo: assoc OK en
  try=2, pero el AP no devolvió EAP (`identity/m1/m2=false`, no
  M2/M4/M6/M8/PSK); el script reportó result=2 por no restaurar vendor y se
  repuso a mano con `aic_restore_vendor.ps1` (OK). Fix 22/12:
  `aic_deauth.ps1` reinicia/re-enumera el AIC tras asegurar WinUSB (incluye
  reuse; antes reutilizaba el estado de una ejecución matada y el worker
  colgaba/assoc fallaba) y el worker se reconstruyó (12:43); fix4 verificado
  12:56 (assoc OK try=1, M2D, restore 0), aunque el auto retry 12:59 colgó por
  device state tras varias ejecuciones y se restauró. Pixie offline
  implementado (cont.248/249): core/CLI/UI; live 15:29-15:30 M2D/sin PSK; modo
  offline de 7 valores (extracción M5/M7/AuthKey/KEK small-DH pendiente). No
  hay PSK real/no simulado; Pixie offline sin AP vulnerable/small-DH. La
  detección WPS sí funciona (wash RT73 + scan AIC).
  F6 (22/12): `RegistrarSession` en `wps_proto.rs` (rol registrador: M2/M4/M6/M8
  builder, M1/M3/M5/M7 procesador, DH/KEK/AuthKey, `pixie_inputs`) + test
  `registrar_session_loopback_and_pixie` que completa M1-M8 y recupera
  12345670 con `pixie_recover_pin`; `wps_registrar_attempt` en `aic_fw.rs`
  (AIC registrador live: WSC_Start/M1..M7, extracción y Pixie; M2D/sin M7
  honesto) + build 0 warnings. 1.0.138 wiring: modo `aic_wps_registrar`
  (asociación minimal/associated + registrar + `AIC_WPS_REG_RESULT`/`pixie_ok`),
  `-Mode wpsreg` en `aic_deauth.ps1`, `aic_wps_registrar_probe`/`lib.rs` y UI
  `aicWpsRegistrar`/botón. `build_m4/build_m6` usan el PIN para R-Hash1/2
  (known-PIN/test), la ruta PIN desconocido necesita captura pasiva + AuthKey
  (sin simulación). 1.0.139 (`d29042b`) añade en el branch `aic_wps_registrar`
  el setup de asociación completo: RSN IE real de beacon/probe (6 s, fallback
  genérico), vif STA + `MM_SET_CHANNEL`, raw Auth/Assoc hasta 3 intentos con
  `raw_assoc assoc_ok`, `SM_CONNECT_FW`, y `WpsLink` con `sta`/`rsn_ie`/
  `assoc_ie`. Validación live 1.0.139 (22/12, sagemcomDEF0 2412 MHz):
  asocia por raw assoc (intento 2, `status=Some(0)`) con RSN genérico
  (el RSN real del beacon en el AssocReq impedía la asociación); el modo
  registrador no recibe M1–M7 del AP (es registrador, no enrollee) y reporta
  `assoc=Some(0)` sin PSK. `M2D`/sin PSK sigue en el camino enrollee.
  **D-04 cont.310 (25/12, working):** la sonda manual `aic_wps_probe`
  reintenta M2D 2 veces/1 s con sesión WPS nueva (nonce/UUID nuevo), con log
  `AIC_WPS_M2D_RETRY`, token `m2d_retries` y message que lo cuenta; el bucle
  PIN/Auto sigue cortando en M2D. aic_fw 81 tests, app release 0 warnings y
  app lib clippy 0; hardware pendiente AP de control (BSSID/canal/método).
  Live 26/12 bloqueado: sagemcom no produjo PSK (UAC y, con UAC aceptado, AIC
  en `VBoxUSB/oem367.inf` y script rechaza rebind; cont.311-312). El AIC
  3-2/RT73 3-3 está `Shared (forced)` en usbipd y WSL USB/IP los adjunta sin
  desconectar (wlan0 AIC/wlan1 RT73); el binding host VBoxUSB no bloquea el
  motor Linux. `wps_binding_hint` ruta a Motor Linux/RT73 sin forzar rebind
  (cont.313).
  Ruteo WPS 1.0.148+: `aic_wps_probe` detecta que el AIC no es
  vendor/WinUSB y, con PIN 7/8, corre `linux_reaver` (RT73 2,4 / AIC 5 GHz,
  90 s, sin Pixie) y mapea PSK real; PBC devuelve mensaje (reaver Linux no
  hace PBC). `linux_reaver_antenna`/`freq_to_channel`/`aic_windows_native`;
  tests freq/service; app build/clippy 0, harness preexistente. Live: RT73
  reaver falla `Failed to retrieve a MAC address` y wash no ve APs (RX USBIP/
  kernel limitado en este env); sin PSK. cont.314.
  Live RT73 2.4: fijar MAC del iface antes de monitor hace que reaver funcione
  (asocia sagemcomDEF0, M1/M3/M4, WSC NACK 0x0012 para 12345670, sin PSK);
  `reaver_blocking` usa `SET_MONITOR_MAC`. cont.315.
  Auto WPS 1.0.148: `wps_aic_binding_state` (native/usbip/unknown); si usbip,
  app.js salta PBC/PIN loop y Pixie registrar Windows y va a
  `linux_reaver_auto` (RT73 2,4/AIC 5 GHz); sonda manual sigue enrutando con
  PIN. Lint 99/98/124, vite OK, app clippy/build 0; harness preexistente.
  Live RT73 NACK 0x0012 sin PSK; PIN real/otro AP pendiente; PBC sin ruta
  Linux. cont.316.
  Post-reboot cont.317: AIC/RT73 Shared (forced) OK, WSL stopped; USB/IP
  reattach works. `SET_MONITOR_MAC` tenía managed/up antes de monitor (EBUSY/
  stay managed); corregido a down/address/monitor/up. Reaver asocia sagemcom,
  M1/M3/M4, NACK 0x0012 y luego rate-limit 60 s; sin PSK. Build/clippy 0;
  harness preexistente.
  D-04 cerrado como AP-side cont.319: scan 2,4/5 GHz y La Fory Pixie/default
  PIN no dan PSK; sagemcom test PIN NACK 0x0012/rate-limit. PBC Linux/mode
  switch Windows no implementados; reabrir con PIN real/AP/PBC.
  **Flujo automático (23/12, local):** en `aic_fw.rs` el M2D válido se contesta
  con WSC_ACK y termina el intento (`inconclusive = "M2D …"`), sin el bucle de
  reset de 10 s; nuevo gate de respuesta EAP (`wps.responseTimeoutMs` 6000,
  env `AIC_WPS_RESPONSE_TIMEOUT_MS`, clampeado al stepTimeout) corta con
  `sin_respuesta_eap` si el AP no muestra Identity/WSC_Start/M2/M2D; el
  reintento del mismo PIN (`wps_should_retry_inconclusive`) solo procede con
  M2/M4/M6/M8. `usb_raw.rs` pasa la ventana al worker en `aic_wps_probe` y
  `aic_wps_pin_loop` y traduce M2D/sin respuesta; en Auto, si el WPS no
  responde se cae al handshake en ~6 s. `simpleAttack` solo lanza WPS en Auto
  si `wps_known && !wps_locked` y ConfigMethods anuncian PIN/PBC (o no se
  midieron); con solo PBC sonda `pin:'pbc'`. Retirado el botón y comando
  manual «Pixie offline» de la UI (`aicWpsPixie`/`aic_wps_pixie`); el core
  `pixie_recover_pin` y el worker `pixie` siguen. Decisión 23/12: Pixie corre
  automático dentro de cada intento con material (M4/M6 enrollee; M1/M3/M5/M7
  registrador) y el botón «Pixie live (registrador)» sigue como disparador
  manual; el registrador NO se automatiza en Auto (medido sin M1–M7 contra
  APs registradores, sumaría 60–90 s sin PSK).
  **Revisión posterior 23/12 (Pixie a full, pedido del usuario):** se añade la
  búsqueda de semilla del PRNG del AP en `wps_proto` (`PixiePrng` sha256/mt,
  `pixie_recover_from_seeds`, `RegistrarSession::set_pin`/
  `pixie_recover_pin_from_seeds`) y Auto lanza la fase Pixie (registrador)
  tras el WPS enrollee; `aic_wps_registrar_probe` acepta PIN vacío. Límite:
  sin un AP vulnerable/enrollee no se puede validar al aire (los medidos son
  registradores). Ver memory cont.256.
  **Revisión de integración 23/12 (cont.257):** la fase Pixie corre también en
  modo solo WPS y se salta si se canceló o ya hay PIN; `wps.pixieAuto`
  (default true) la controla; Detener funciona durante la fase (mismo fichero
  de cancelación, búsqueda por trozos con `pixie_progress`); retirado el
  `aic-wps-own` inexistente. **PBC primero (cont.258):** si el AP anuncia PBC
  (o no se midieron métodos), Auto y solo-WPS sondan PBC antes del bucle PIN
  (`wps.pbcFirst`, default true); si PBC da PIN/PSK no se lanza el bucle.
- **Config.** `config/lab.json` / `lab_config.rs` fueron sustituidos por
  `config/uifipill.json` / `src-tauri/src/app_config.rs`.
- **Árbol de trabajo:** HEAD commiteado `2624dc8` = `origin/master` (27/12). Hay cambios locales 1.0.153 sin commitear (WPS/station_count desde scan, dbm%, auto-rescan 30 s, fix `scheduleAutoMeasure`, UI segmentos, limpieza dumps TEMPORAL). Sin instalar. NSIS 1.0.147 generado en `src-tauri/target/release/bundle/nsis/`, predatea D-04 y 1.0.150+.
- **Verificación 2026-12-26 (D-04 cont.310-319):** `npm run lint` OK (99 invokes /
  98 onclicks / 124 handlers, 4/4), `npx vite build` OK,
  `cargo build --release` OK 0 warnings, app lib clippy 0; aic_fw 81 tests.
  `cargo test --lib` compila pero harness `0xc0000139` preexistente. Live:
  RT73 reaver MAC fix asocia sagemcom/M1-M3-M4/NACK 0x0012, luego rate-limit;
  scan 2,4/5 GHz y La Fory Pixie/default PIN sin PSK. D-04 cerrado AP-side.
- **Verificación 2026-12-28 (1.0.153 WIP, revisión 1-5; cont.327):** `npm run lint` OK
  (87 invokes / 100 onclicks / 79 handlers, 4/4 policy), `npx vite build` OK,
  `cargo build --release` OK 0 warnings, `cargo test --lib --no-run` compila
  (harness runtime `0xc0000139` preexistente).
- **Verificación 2026-12-28 (1.0.153 WIP, revisión 6-9/12-14; cont.328):** `npm run lint`
  OK (88 invokes / 100 onclicks / 79 handlers, 4/4 policy), `npx vite build` OK
  (`dist/assets/index-BqUZbWtT.js`), `cargo build --release` OK 0 warnings,
  `cargo test --lib --no-run` compila; el test `iw_scan_parses_wps_and_station_count`
  se actualizó a `Option<i32>` (`None`/`Some(4)`) pero el harness runtime sigue
  muriendo con `0xc0000139` (preexistente, también en este entorno). Sin E2E al
  aire: probar con hardware Detener en captura/airplay, cliente dirigido,
  rondas de captura y WPS con PIN/Pixie; medir `station_count` con BSS Load real.
  Pendiente solo E2E con hardware; instalador pendiente (commiteado `a1e3442`).
- **Verificación 2026-12-28 (1.0.153 WIP, punto 11; cont.329):** `npm run lint`
  OK (79 invokes / 35 onclicks / 79 handlers, 4/4 policy; audit-wiring comprueba
  ausencia de `#attack-advanced`/`usbraw-legacy`/`aic-deauth-panel`/`windows-legacy`
  y presencia de `attack-compat`/`ultra-hash`/`flow-result`), `npx vite build` OK
  (`dist/assets/index-EBXS2h0D.js`), `cargo build --release` OK 0 warnings,
  `cargo test --lib --no-run` compila. Sin E2E (sin hardware); instalador pendiente (commiteado `a1e3442`).
- **Nota cont.329b (causa del `0xc0000139`):** el ejemplo temporal
  `src-tauri/examples/scan_now.rs` compila (fix `station_count` `Option<i32>`
  con `{:?}`) pero muere al cargar igual que el harness; `hello.rs` (sin
  `uifipill_lib`) corre. dumpbin: import estatico `TaskDialogIndirect`
  (tao/wry) desde `comctl32.dll`; la v5 no lo exporta y solo `uifipill.exe`
  lleva el manifest Common-Controls v6. Falla de entorno (manifest ausente en
  harness/ejemplos), no del codigo; E2E del scan pendiente de hardware/GUI.
- **Verificación 2026-12-27 (1.0.150, UI simple):** `npm run lint` OK;
  `npx vite build` OK; `cargo build --release`/clippy 0 warnings. La app se
  abre en Escanear por defecto; `renderScan` reparado; `#attack-advanced`
  forzado a `display:none`; botones/paneles extra ocultos. La tabla queda
  vacía solo si la antena AIC falla con `-110` (degradada); la prueba manual
  WSL antes de la degradación dio 66 redes. Replug/power-cycle y auto-scan.
- **Verificación 2026-12-27 (1.0.149, Linux-only):** `npm run lint` OK;
  `npx vite build` OK; `cargo build --release`/clippy 0 warnings; el test
  `hw_linux_scan_networks` (ignored) cubre el scan en monitor; el harness
  preexistente `0xc0000139` no lo ejecuta en este entorno. Prueba manual WSL:
  `iw dev <AIC> scan` en monitor lista 66 redes (2,4/5 GHz) con señal/frecuencia.
  La causa de la tabla vacía era `SET_MANAGED` + `iw scan`; ahora usa
  `SET_MONITOR`. UI: ocultos botones/barras extra; quedan tabla + Escanear +
  Modo Auto/WPS/Handshake + Atacar/Detener + log. Instalador 1.0.149.
- **Verificación 2026-12-27 (1.0.148, Linux-only):** `npm run lint` OK
  (87 invokes / 91 onclicks / 79 handlers; blocklist/panels/registros),
  `npx vite build` OK, `cargo build --release` OK 0 warnings,
  `cargo clippy --release --lib` OK 0, `cargo test --lib --no-run` OK
  (harness `0xc0000139` preexistente en runtime). No E2E al aire en este
  entorno; pendiente scan/WPS/clientes/capture/PMF/airplay con hardware.
  `linux_backend.rs` eliminado; 29 registros Windows RF removidos; panel
  Windows oculto y bloqueado. D-04 sigue cerrado AP-side.
- **Verificación 2026-12-25 (1.0.147):** `npm run lint` OK (97 invokes /
  98 onclicks / 122 handlers, 4/4 policy), `npx vite build` OK,
  `cargo build --release` OK 0 warnings, `npx tauri build --bundles nsis` OK
  (`UIFIPILL_1.0.147_x64-setup.exe`, 72.778.080 B, SHA256 `36D33BBF...`,
  no instalado). `cargo test --lib` compila pero el
  harness sale `0xc0000139` (subsystem GUI preexistente; no es fallo de
  compilación). 1.0.147 alinea el default de antena Linux a AIC
  (`a69c:8d83`) en backend + JS; RT73 sigue seleccionable. El histórico
  23/12 (1.0.140 + flujo automático) queda abajo.
- **Verificación 2026-12-23 (árbol 1.0.140 + flujo automático):** `npm run lint`
  OK (92 invokes / 90 onclicks / 131 handlers, 4/4 policy; se retiró el invoke
  `aic_wps_pixie` y el onclick `aicWpsPixie`); `npx vite build` OK; `cargo test`
  completo 126 lib + 2 integración; `cargo test --lib` **126 passed / 8
  ignored**; `cargo test --bin aic_fw` **77 passed**; `cargo clippy --release
  --lib -- -D warnings` 0 warnings; `cargo build --release` (src-tauri y `--bin
  aic_fw`) 0 warnings. Ojo: `cargo clippy --release --bin aic_fw -- -D warnings`
  sigue fallando en lints previos del worker/`wps_proto` (sin nuevos); el build
  sí es limpio. Medido al aire 23/12 con la build nueva (La Fory 3H
  D8:A7:56:31:BF:13 2412, UAC): assoc try=1 status=Some(0), M2D -> WSC_ACK
  (txdone) y `AIC_WPS_LOOP_STOP loop=aborted attempts=1 reason=M2D del AP
  (cfg_error=0) … (se detiene sin reintentar)` 2 ms después, sin los 3
  reintentos previos; vendor restaurado y `result=0` en sonda y bucle.
  Logs `C:\Users\Public\aic_wpsprobe_auto_fory_pbc.log` y
  `aic_wpsloop_auto_fory.log`.

- **Motor Linux (WSL2) integrado (cont.263-307):** `linux_engine.rs` +
  tarjeta UI «Motor Linux»: redes (`iw`), WPS (`wash`), clientes
  (`airodump-ng`) y ataque `reaver` (PIN opcional, Pixie `-K 1`, 20-300 s),
  con los resultados fusionados en la tabla y la columna WPS. Requiere la
  distro `uifipill-wps` (BusyBox) y el kernel WSL propio con USB. Desde
  1.0.143 el AIC8800D80 es la antena dual-band del motor (módulos
  `aic_load_fw`/`aic8800_fdrv` compilados contra el kernel WSL): reutiliza
  la interfaz por uevent/driver sin ciclo detach/attach destructivo;
  scan/WPS/clientes 5 GHz OK tras rebind (cont.296). Default de antena AIC
  `a69c:8d83` desde 1.0.147; RT73 2,4 seleccionable. Sin fallback automático
  AIC→RT73 desde cont.295 (commit `c227f19`): manda el selector `linux-antenna`
  y el error es el real. Reaver/AIC: la causa era `CONFIG_RWNX_MON_XMIT=n` +
  `netif_carrier_off` incondicional en `rwnx_open`; el parche persistido en
  `driver_re/aic8800_linux/` (carrier ON en monitor + guard
  `RX_STAT_FORWARD`) y `iw dev "$iface" set channel` antes de reaver hacen
  que reaver asocie a La Fory 3H 2,4 (cont.301), pero el AP responde
  `WSC NACK` y no hay PIN/PSK. Soft-reset: `aic_soft_reset.ps1`/backend/UI
  (cont.303/306) probado en sesión sana, no cura un `-110` previo;
  diagnóstico `dmesg` (cont.304) y script build/install (cont.305). Consola
  Linux en vivo (`linux-output`), fila de MACs por red y export de log a
  `Documents\uifipill_logs\` (cont.288/294).

### Histórico conservado (act. 2026-10-06, cont. 5)

- **E0-11 (sniff sostenido) — infraestructura implementada (2026-10-06)**:
  `usb_raw_sniff_bg` (300 s, cancelable, watchdog secs+30), PROGRESS cada 10 s,
  `usbRawSniffLong`/`usbRawRestore` en la UI, `usb_raw_restore` (rebind UAC +
  polling `detect_adapters`), 3 tests `sniff_frames` en usb_raw.rs, RT73 añadida
  a `CHIPS`. Verificado: usb_tx 0 warnings + 3 tests ✅; hw_monitor_cycle +
  hw_channel_rf PASAN con RT73 (CH1 99% / CH6 92%, sin parche de driver).
  **Bloqueo medido**: RT3070 RX sordo en AMBAS antenas (0 frames con aire
  confirmado por RT73: 7 redes, ch3 100%); sospecha stack WinUSB/host acumulado
  → REBOOT PENDIENTE por decisión del usuario. Detalle: memory §1 sesiones
  2026-10-06 (cont. 1-5), spec/02 E0-11 y spec/03 D-03.
- **UI ATAQUE: FLUJO ÚNICO VISUAL POR RED (2026-10-05)**: héroe `#flow-hero`
  con luces Objetivo/Antena/Perfil + botones primarios por veredicto
  (`renderHero()`), defaults por `profile_target` (open→conectar; wpa2_psk→
  keygen→handshake→crack; wpa3_sae→wash primero; enterprise→fuera de alcance Windows),
  checklist `window._usbAlive`, panel único `#flow-result`, «USB crudo»
  renombrado **«Acceso directo a la antena — recomendado»** (detalle WinUSB
  solo en plegable). Verificado: lint/vite/cargo 0 warnings/26 tests/0
  huérfanos. Detalle: memory §1 sesión 2026-10-05.
- **INSTALADOR FIXEADO «se abre y se cierra» (2026-10-01, cont. 5)**: causa raíz
  = **2 bins en el crate** (`src/bin/send_assoc.rs`) + sin `default-run` ni
  `[[bin]]` → tauri-cli 2.11.2 empaquetaba **send_assoc.exe** (224 KB, la sonda
  TX) como main (`MAINBINARYNAME "send_assoc"`). `mainBinaryName` en
  tauri.conf **solo renombra el binario elegido** (intento insuficiente,
  medido: pisaba uifipill.exe con la sonda). Fix: `Cargo.toml` con
  `default-run = "uifipill"` + `[[bin]]` explícitos → installer con
  `uifipill.exe` 15,7 MB; reinstalado en silencio (`/S`, currentUser) y app
  verificada **viva** (título UIFIPILL). `send_assoc.exe` se instala al lado
  (inofensivo). Regla: **si se añade un bin, mantener `default-run`**. Detalle:
  memory §1 sesión 2026-10-01 (cont. 5).
- **UI WPS/WASH VISUAL + AUDITORÍA (2026-10-01, cont. 4)**: tabla de resultados
  wash con **clic → objetivo** (`selectWashTarget` fusiona el AP en `lastNets` y
  sincroniza todas las tarjetas), objetivo visible en la tarjeta WPS PIN,
  panel de resultado WPS que parsea SOLO stdout real (reaver `WPS PIN:`/`WPA
  PSK:`; bully `Pin is`/`Key is`), `claimAttack()` cierra el bug del lock de UI
  pegado (`currentAttackId` fijado antes del busy-check), `#autoAttackBtn` que
  faltaba, placeholders `\Device\NPF_WIFI_{GUID}`, progreso con segundos en el
  survey. **Hallazgo medido: wash solo ve frames en MODO MONITOR** (managed =
  0 filas con canal fijado; monitor = 27 filas ch11) → `washModeHint()` pinta
  hint accionable si `monitor_status`=managed. Auditoría: 0 ids/handlers/invokes
  huérfanos. Verificado: lint/vite/cargo 0 warnings/26 tests + wash E2E real +
  instalador NSIS recompilado; radio restaurada a managed al cierre. Detalle:
  memory §1 sesión 2026-10-01 (cont. 4).
- **WPS/WASH E2E + RESTORE DRIVER (2026-10-01, tarde)**: driver restaurado a
  **netr28ux parcheado** (`restore_run3.ps1`, 1 UAC; `Start-Transcript`+pnputil
  deadlock → `Start-Process` con redirect) → device OK, netsh 18 SSIDs, loaded
  hash `D2C7CF43`; managed restaurado al cierre. **wash FUNCIONA E2E** (7 filas,
  ch11, args `-i \Device\NPF_WIFI_{GUID} -c N -F`): MIWIFI/Livebox LOCKED,
  **sagemcomDEF0_Plus desbloqueado**. 4 causas raíz fixeadas: `libpcap.dll`
  backend-null → **swap wpcap.dll de Npcap + Packet.dll** (añadido a resources
  NSIS; backup `libpcap.dll.nullbak`), nombre **`NPF_WIFI_`** (dlt127, NO
  `NPF_`=dlt1), flag **`-F`** (FCS) en wash+reaver, survey acotado
  (`run_bin_bg_opts` watchdog 30/60 s, cancelable). `parse_wash` reescrito
  (Lck=Yes/No, vendor truncado→prefijo, dedupe) + `normalize_wps_iface` en los
  8 cmds WPS; 3 tests nuevos (**26 passed**). **REAVER: veredicto honesto** —
  binario/cableado/args OK pero `pcap_sendpacket rc=-1` (Npcap #85 sigue
  cerrado) → **no puede TX en Windows nativo**; E2E WPS real sin ruta Windows nativa.
  Lección: set OID modo monitor = data 8 bytes (modo en offset 4); `WlanHelper
  mode` (WLAN API) NO refleja el modo raw. Detalle: memory §1 sesión 2026-10-01
  (cont. 3).
- **HITO RX-WinUSB (2026-10-01)**: `rt3070_bbpmcu` (runs 8/9 vía `run_bbpmcu*.ps1`
  elevado) → **611 URBs / 524 frames / 3 APs reales (ch11) en 15 s** por EP 0x81,
  parser FC@20, sin kick `FIRMWARE(8)`. ΔCCA>0 y ΔCRC>0 en 1..14 (antes 0).
  Causa raíz: path de canal rf53xx→rf3xxx (N→RFCSR2), RFCSR1=0xf1, calib BW20
  en RFCSR24/31, VCOCAL por RFCSR30 bit7. Ver memory §1 sesión 2026-10-01 (cont.).
  **Continuado el mismo día**: scan sostenido OK — `rt3070_scan` (runs scan1/2 vía
  `run_scan*.ps1`, 30 s, sin kick) → **247 frames/10 redes y 225 frames/12 redes**
  en 5 canales; `init_radio` ya nunca kickea (gate MCU vivo → si muerto: error
  accionable) + sonda `bbp_probe_transport` (default MCU-BBP daba timeout →
  directa `BBP_CSR_CFG`); RFCSR23=**0x09** (valor vendor) aplicado y comparado
  (scan2 sin degradación). memory §4/§5 al día.
- **INTEGRACIÓN UI USB-CRUDO E2E (2026-10-01, mismo día)**: botón «📡 Escanear
  (USB crudo)» en la pestaña Escanear + **fallback automático** cuando netsh
  falla o ve 0 redes (y en auto-attack); `usbRawSniff` con init previo y canal
  heredado (regla 8); selección de red rellena el panel USB (bssid/ssid/canal);
  **handshake auto-convierte** pcap→`.22000` y prellena el crackeador; sniff
  éxito honesto (0 frames → exit 2 + `success=false`, regla 2) y ruta pcap real
  (`%TEMP%` literal no expandía — medido); input `wpa3-bssid` que faltaba
  (orphan que rompía `wpa3Audit`); auditoría cableado: 0 onclick/invoke/ids
  huérfanos. `usb_raw_init` ya no pasa firmware (init_radio no lo usa).
  E2E no-admin medido: scan 11 redes con seguridad del beacon (parser RSN SAE→
  WPA3), sniff **359 frames/10s** (sniff ya NO pisa `USB_DMA_CFG` — antes 3;
  con 0 frames sale exit 2), pcap real en `%TEMP%` (antes ruta literal).
- **DEVICE SANEDADO (2026-09-30)**: causa raíz del ProblemCode 56 = `C:\Windows\INF\netr28ux.inf`
  BORRADO → `NetworkInterfaceInstallResult 0x80070002 (ERROR_FILE_NOT_FOUND)` → la class config
  de Net nunca completaba. Fix (`fix56_inf_restore.ps1`): restaurar INF+PNF desde DriverStore +
  limpiar `ConfigFlags 0x80000` + remove+rescan → **device Status OK**, `netsh` ve la antena
  (Wi-Fi 802.11n, MAC 00:c0:ca:59:f8:b5) y **scan real: 10 redes**. HVCI OFF confirmado.
  Detalle: memory §1, sesión 2026-09-30.
- ~~PENDIENTE: UN REBOOT~~ → **REBOOT HECHO (2026-09-30 21:00) y verificado
  2026-10-01**: `testsigning Yes` tras arrancar, device OK, `hw_monitor_cycle`
  pasa (CH6→CH1→restore con beacons). Preflight del 09-30 OK: Secure Boot off,
  cert `el certificado de pruebas` confiado (Root+TrustedPublisher), HVCI off; hot-swap del
  driver **PARCHEADO** (`d2c7cf43…` en `System32\drivers`) via
  `hotswap_driver.ps1`. Rollback posible: copia inbox `94734AEF` desde
  DriverStore. (Nota histórica: bug del wrapper `if ($tsLine -notmatch
  'Yes|S[ií]')` casaba con el "si" de "testsigning" — regex anclada; det.
  memory §1 sesión 2026-09-30.)
- App instalada el 2026-12-13: el instalador **1.0.126** de las 21:05 (cont. 111)
  sustituyó a la 1.0.123. Ese binario no incluye E0-46. El estado del repo a
  2026-12-16 está en la cabecera de esta sección, no en esta frase histórica.
  Deudas abiertas en `spec/03-PENDIENTES.md`.
- Motor dual WSL2/VirtualHere: código completo; RF bloqueada (usbipd RX muerta
en 3 mediciones, VirtualHere = licencia de pago). **23/12: se invalida lo de
usbipd RX muerta** con un kernel WSL propio (USB/IP + rt73/rt2800 + mac80211 +
firmware integrados): la RT73 escanea, entra en monitor e inyecta en Linux, y
`linux_engine.rs` lo integra en la app (redes/WPS/clientes). Detalle en
memory cont.261-263. Ruta Windows nativa: TX crudo WinUSB (decisión cerrada 2026-09-25).

## Límites hardware medidos (resumen; detalle memory §2/§5)
- **RT3070 + Windows/Npcap**: captura pasiva SÍ (392 pkts reales), crack/keygen/
  scan SÍ; inyección NO (err 31, Npcap #85). Canal en monitor: SÍ con el driver
  parcheado; el stock y las 3 vías OID fallaban.
- **RT3070 + WinUSB crudo (usb_tx)**: hitos de 2026-09-25 (TX al aire, beacons
  «TXTEST») y 2026-10-01 (RX 524 frames/3 APs/15 s y scan 247 frames/30 s; el
  «BBP mudo» era el path de canal rf53xx más RFCSR1 con PLL_PD). **Eso no es
  el estado de diciembre de 2026.** Cont. 115–123: con RFCSR1 leído a 0 el
  RMW dejaba el RF apagado; escribir `0xF1` devolvió el RX. El TX de esta
  unidad se atasca a los 2 URB o devuelve TXDONE sin que el beacon aparezca
  en `netsh`. No se kickea `FIRMWARE(8)` salvo el experimento explícito de
  cont. 119, que tampoco hizo irradiar el beacon.
- **usbipd → WSL2**: driver perfecto pero RX muerta por el transporte.
**VirtualHere**: USE rechazado con trial (licencia). **RX completa**: sin ruta nativa en Windows.

## Hitos clave (detalle en memory §1)
- 2026-09-14: captura Npcap nativa + conversor `.22000`; monitor↔managed OK.
- 2026-09-21: driver netr28ux parcheado → **la radio cambia de canal en monitor**.
- 2026-09-22: **TX por USB crudo** (WinUSB) pipeline end-to-end; RE TX del driver
  medida y cerrada (Npcap #85).
- 2026-09-23: TXWI/TXINFO reales + feedback TX_STA_FIFO + scan hopping crudo.
- 2026-09-25: **TX AL AIRE confirmado**; RX-WinUSB cerrada entonces (coldrx)
  — *superado el 2026-10-01, ver fila siguiente*; 2ª antena
  comparada (BBP mudo igual → es del boot, no del chip).
- 2026-09-28/29: reset PC → HVCI bloqueó netr28ux → HVCI off; device en
  saneamiento (31/56).
- 2026-10-01: **RX AL AIRE por USB crudo WinUSB** (524 frames, 3 APs, sin
  kick FIRMWARE(8)) — la raíz del "BBP mudo" era N→RFCSR8 (path rf53xx) +
  RFCSR1 PLL_PD; path correcto 3xxx N→RFCSR2.

## Stack
- Rust + Tauri v2 (backend; `uifipill.exe` ~22 MB release, instalador NSIS ~71 MB)
- Vanilla JS frontend (`src/app.js`), no React
- Index: `index.html` — built via Vite → `dist/`
- Binarios de ataque Windows nativos: airodump-ng, aireplay-ng, mdk3, airbase-ng,
  aircrack-ng (todos .exe sin WSL; https://github.com/aircrack-ng/aircrack-ng/releases)
- Módulo USB crudo: `driver_re/usb_tx/` (Rust + rusb 0.9, binarios rt3070_probe/
  init/tx/scan/deauth/…, INF WinUSB firmado con cert de test)

## Build
```bash
npm run lint        # validate JS
npx vite build       # produces dist/
cd src-tauri && cargo build --release   # Rust backend
npx tauri build --bundles nsis          # NSIS installer → target/release/bundle/nsis/
```

## Key commands (Rust, `src-tauri/src/`)
| file | purpose |
|---|---|
| `lib.rs` | registers all invoke handlers (**132 handlers** en el audit del 2026-12-22; **93 invokes** y **91 onclicks** en la UI). La cifra 134/95 es de cuando existía el Modo IA (retirado en 1.0.96). |
| `commands.rs` | scan_wifi, scan_airodump (airodump-ng), pmkid_capture/convert/crack, capture_handshake/crack_handshake, wps_pin_bruteforce, wps_pbc_attack (reaver-wps -S), wps_pixiedust (reaver-wps -K 1), deauth/disassoc/fakeauth/arp_replay/chopchop/cafe-latte/interactive/fragment_inject (aireplay-ng), beacon_flood (mdk3), rogue_ap (airbase-ng), injection_test (aireplay-ng), list/kill/cancel_attack, pmkid_capture_bg/capture_handshake_bg/scan_airodump_bg/wps_pin_bruteforce_bg |
| `monitor_mode.rs` | activate_monitor, restore_managed, set_monitor_channel, monitor_status (NPcap FFI) |
| `wifi_adapter.rs` | detect_adapters, set_monitor_mode, set_managed_mode |
| `tools_detect.rs` | detect_tools, find_tool_cmd, check_tool (hcxdumptool, hashcat, bully…) |
| `capture.rs` | native_capture (captura pasiva vía wpcap.dll + libloading, `\Device\NPF_WIFI_{GUID}`) |
| `pcap_convert.rs` | pcap_to_22000 (parser nativo PMKID/EAPOL, sin hcxpcapngtool) |
| `wsl.rs` | motor dual WSL2: wsl_exec/attach/detach/from_win/to_win, recetas RF (pmkid, airodump, wash, deauth, reaver, kill, *_stream) y VirtualHere (vh_* ×8) |
| `usb_raw.rs` | puente a los binarios usb_tx (init/scan/tx/deauth, usb_raw_scan JSON, `aic_mon_capture`, `aic_wps_scan` WPS-IE, `aic_scan_clients`, `aic_handshake`, `aic_deauth`, `aic_wps_probe`, `aic_wps_pin_loop`, `aic_wps_cancel`) |
| `crack.rs` / `keygen.rs` / `connect.rs` | estrategia hashcat, keygen Comtrend+Thomson, wifi_connect netsh |
| `profiler.rs` / `wpa3.rs` / `eviltwin.rs` | perfilado de objetivo, auditoría WPA3, kit Evil Twin |

## Frontend
- `src/app.js`: tab logic, scan, ~25 attack invocations + auto-attack 9 pasos /
  quick-attack, tools detection, console logging, `genKit()`,
  `applyHardwareGates()` (solo informativo, sin gating)
- `index.html`: inline `doMonitor()` (modal `detect_adapters` → `activate_monitor`),
  `doCapture()` (`pmkid_capture` 30s, exige BSSID) + wizard `.wiz-step` (pasos
  A-D y secciones 1-8) y resto de tabs (attack/console)

## Motor dual WSL2 (resumen; fases y bitácora en memory §2)
- `src-tauri/src/wsl.rs` (20+ comandos): `wsl_exec` (sin shell intermedia,
  5–600 s), `wsl_attach`/`wsl_detach` (usbipd, busid `^[\d-]+$`),
  `wsl_from_win`/`wsl_to_win` (`D:\` ↔ `/mnt/d`, distro validada anti-inyección);
  recetas `wsl_pmkid_capture`, `wsl_airodump`, `wsl_wash`, `wsl_deauth` (fija
  canal con `iw`), `wsl_reaver`, `wsl_kill` — con `sudo -n` (whitelist
  `la regla sudoers de la VM`) + `timeout -s INT` DENTRO de la VM y staging a
  `%TEMP%`; `wsl_stream_run` (streaming en vivo) y `wsl_health` (veredicto por
  paso: distro→wlan0→monitor→canal→probe RX).
- VirtualHere: `vh_server_check/provision/daemon/hub_add/list/use/stop/rf_check`.
- Bloqueadores MEDIDOS: usbipd RX muerta (0 pkts donde Windows ve 370/15 s),
  VM WSL2 reciclada cada 5–60 min, VirtualHere `USE` → `API Timeout` (licencia).
- UI: tarjetas «WSL2 — puente RF» y «VirtualHere — USB a WSL2» + wizard
  paso A («Kit Linux para este objetivo»).

## External tools required (máquina de prueba)
- Npcap (NPcap.dll driver, Dot11Support)
- hashcat (+ `tools/rockyou.txt`); reaver/wash (port Win propio)
- hcxdumptool + hcxpcapngtool, bully, mdk3 (sin port Win)
- USBPcap 1.5.4.0 (sniffer del vendor para la investigación RX)
- **`tools/libpcap.dll` = copia del wpcap.dll de Npcap** (el msys64 original
  tiene backend `pcap-null` → wash/reaver no abren captura; backup en
  `libpcap.dll.nullbak`; `tools/Packet.dll` es obligatorio al lado y va en
  resources del NSIS). wash/reaver en Windows: iface `\Device\NPF_WIFI_{GUID}`
  (dlt127) + flag `-F`.
- Nota: el sistema de build de reaver (`tools/build/`) se eliminó del repo —
  recompilar con upstream + parche portable fuera de este repo.

## Documentación
- **`memory.md`** — §1 bitácora completa · §2 roadmap WSL2 · §3 RE de
  netr28ux.sys (parche canal, TX cerrada) · §4 investigación RX WinUSB (plan y
  veredictos) · §5 explicación canónica Windows-vs-Linux + mapa funcional.
- `README.md` — overview, requisitos y mapa «qué corre dónde» para el usuario.
- `spec/` — especificación SDD creada 2026-10-06: `00-PRINCIPIOS` (constitución
  + Definición de Listo), `01-ARQUITECTURA`, `02-REQUISITOS` (épica E0
  «Windows nativo», E0-01…E0-46 + E0-32x/y + E-26/E-27 + M-*; `memory` histórico cita E0-01…E0-15 inicial), `03-PENDIENTES` (deudas declaradas),
  `04-EJERCITO` (flujo de agentes). Toda historia nueva pasa por `spec/02`
  antes de implementarse.

