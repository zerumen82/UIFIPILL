# spec/03 — PENDIENTES (deudas declaradas y riesgos)

> Regla global: las deudas NO se ocultan — van aquí y se revisan en cada
> historia. Última revisión: 2026-12-06.

## Deudas abiertas (bloqueantes o con riesgo)

| # | Deuda | Riesgo | Siguiente paso |
|---|---|---|---|
| ~~D-01~~ | ~~23 ficheros modificados + ~35 untracked SIN COMMITEAR~~ | ~~pérdida de ~1 semana~~ | **CERRADA 2026-10-06** con aprobación del usuario: commits `64bb5d0` (docs+spec), `d193a30` (ui), `33b2b6b` (usb_tx+backend); `git status` limpio; **push hecho** `a5fea89..a1b5ba3`. |
| ~~D-02~~ | ~~Basura `1` (479 KB) y `yye` (697 KB) en la raíz~~ | ~~suciedad + datos de captura~~ | **CERRADA 2026-10-06**: borrados; logs de run y backups → `.gitignore` |
| D-03 | E0-11/E0-12 (sniff sostenido + PMKID/handshake por RX cruda RT3070) | El pipeline Windows nativo no cierra captura=crack sin Npcap | **Registro histórico CERRADO 2026-11-19 + actualización 2026-12-06.** No se afirma E0-11/E0-12 PASS por este agente sin hardware. Estado `D-03` no contradice sí mismo: **cerrada la entrada administrativa / decisión; abierto el bloqueo hardware `REBOOT PENDIENTE`** (separado). No hay dato nuevo excluyendo el reboot; chip no verificado ahora. `power-cycle 15s -> restore_netr28ux -> switch WinUSB -> probe -> init -> scan -> ciclo dual RT73`. **NO reinicia `FIRMWARE(8)` sin confirmación explícita**; en RT3070/AIC `FIRMWARE(8)` prohibido; `rt73_init` kick RT73 es excepción medida. No repetir sin datos nuevos. E0-11 infra + E0-12 parcial `.22000`→`.cracked`; deuda de RX cruda RT3070 no se declara cerrada.
| D-04 | E0-13 WPS: reaver/bully no asocian en Windows (Npcap #85, err 203 medido) | WPS PIN real: sin ruta Windows nativa | **CERRADA 2026-11-19**: decisión de usuario: WPS PIN real documentada en la app sin ruta Windows nativa. TX cruda propia opcional. No se reinvierte en TX Windows para WPS. Decision tomada y acordada.
| D-05 | Fase 7 roadmap dual sin cerrar (veredicto funcional WSL2/Windows) | Roadmap con fase pendiente desde 2026-09-14 | **CERRADA 2026-11-19**: Veredicto Fase 7 aplicado: Windows crudo (WinUSB) = scan+monitor+TX real, RX con bloqueos; Npcap = captura pasiva fiable; radio completa: sin ruta Windows nativa. Tabla en memory.md sección 2 Fase 7.
| D-07 | E0-16/E0-17 sin verificación E2E (PCFG/candidatas/import) | Pipeline extendido (PCFG -a 4/hints v8+, auto-detección de wordlists/candidatas, externo tipado, import .22000/.pcap, kit Pwnagotchi) pero sin prueba con .22000 real/hardware ni hashcat v8+ en esta sesión | **2026-11-19 (verificado)**: crack_plan_preview genera etapas correctas (keygen -> máscaras -> rockyou -> skip PCFG por hashcat v7.1.2 < v8). supports_pcfg=false entonces v7.1.2; **actual v8.1.0 supports_pcfg=true; pcfg_default deshabilitada en plan automático**. crack_plan_run_bg: cancelación OK, .cracked escrito por hashcat como unico exito. **OpenCL RESUELTO 2026-11-22**: el error `./OpenCL/: No such file or directory` era por lanzar hashcat con CWD equivocado y por no empaquetar `OpenCL/`, `modules/` ni `hashcat.exe` en el NSIS. Corregido (`current_dir(tools/)` + resources). Medido: NVIDIA RTX 3060 Ti por OpenCL y crack real E2E con `.22000` sintético → `.cracked` con contraseña correcta. **PCFG E2E VERIFICADO 2026-12-03**: hashcat **v8.1.0** (descargado a `Temp\kilo\hc810`) crackea un `.22000` PMKID sintético válido con `-a 4` (ruleset `keyboard-walks-english`, 6330 candidatos, `Recovered 1/1`, PSK `1q2w3e4r5t6y7u8i9o`). **Actual 2026-12-06:** empaquetado **v8.1.0** + `hashcat-8.1.dll`, `OpenCL/`, `modules/`, `pcfg/`, `feeds/`, `bridges/`, `tunings/`, `tables/`, `tokensets/`, `masks/`, `charsets/`, `rockyou`, `best64`, `D-16` cerrada; `pcfg_default` visible deshabilitada (keyspace real) y lanzable manual `-a 4`; no se llama `pcfg_hints`. **Verificación E2E CERRADA** + nota histórica v7.1.2 anterior.
| ~~D-06~~ | ~~verificación completa post-docs pendiente~~ | ~~DoD spec/00 incompleto~~ | **CERRADA 2026-11-19**: lint OK, vite build OK, cargo build --release 0 warnings, cargo test --lib **35 passed / 0 failed / 8 ignored** (vs 30/8 de 2026-11-18). |
| ~~D-08~~ | ~~E0-18 Modo IA (tool-calling total) sin implementar/verificar~~ | ~~Modelo 8B alucina herramientas; sin confirmación real podría lanzar RF a ciegas~~ | **CERRADA 2026-11-22**: lista blanca de 10 herramientas, validación de argumentos, confirmación modal real por paso, límite de 12 pasos, sin fallback (decisión del usuario), prompt estricto (medido: sin él 0 tool_calls), sustitución de rutas inventadas. Verificación CDP con `hermes3:8b`: 4 tool calls, 2886 paquetes/60 s, managed restaurada. |

| D-13 | **(PRIORIDAD 1)** AIC8800D80 WinUSB: captura EAPOL/PMKID y pipeline E2E | RX monitor ya está verificada en 2.4/5 GHz; falta confirmar handshake/PMKID y conversión real | **RX multicanal confirmada 2026-12-01**: Linux deja `CONFIG_RWNX_MON_RXFILTER=n` por defecto; se quitó la escritura raw no equivalente `MM_SET_FILTER=0x7fffffc`. `monmulti` reconfigura con `ME_CONFIG_MONITOR_REQ` en una única sesión, sin `MM_RESET` entre canales. Escucha pasiva de 12 s por canal: 2412 MHz **1342** frames (849 mgmt, 289 data, 204 ctrl), 2437 MHz **565** (467 mgmt, 98 data), 5180 MHz **306** (263 mgmt, 39 data, 4 ctrl); CFM `0x1412` en los tres, EAPOL=0. Prueba reversiblemente restauró 8D83 `aicusbwifi/oem410.inf`, Status OK y managed scan presente; `oem412.inf` solo staged. Test harness exige CFM/RX en cada canal y no guarda SSID/BSSID. No TX ni `FIRMWARE(8)`. EAPOL/PMKID pendiente: inspección posterior encontró `Wi-Fi 6` (AIC) y `Wi-Fi 7` (RT73) desconectados; no había cliente local listo para generar el handshake de La Fory, así que no se intentó conectar ninguno. **D-13 CERRADA 2026-12-03**: E2E real con AIC8800D80 (una sola antena) en 5 GHz — nuevo modo `capture` en `aic_deauth.ps1` + escritor pcap DLT105 en `aic_fw.rs` (`aic_deauth_client` arg 11). Desautenticó al móvil propio `20:fe:00:77:a7:57` (reassoc=1, data_after=21), capturó 4 EAPOL a `.pcap`, `pcap_to_22000` generó 1 PMKID + 1 handshake (ESSID `La Fory 3H`) y hashcat v8.1.0 crackeó **2/2** con rockyou. Vendor `aicusbwifi/oem410.inf` restaurado. **One-step `aic_handshake` (2026-12-03)**: comando nativo `aic_handshake` (captura→`.22000`→crack) registrado en `lib.rs`; encadena `aic_deauth -Mode capture` + `pcap_convert` + hashcat; build 0 warnings, 58 tests. |
| D-14 | AIC8800D80: TX/deauth en 5 GHz por WinUSB (`aic_fw`) | Sin TX 5 GHz el chip solo servia para RX; el deauth no se confirmaba (`need_cfm` solo para 0xd0/EAPOL) | **TX 5 GHz MEDIDO 2026-12-02**: `aic_probe` en 5180 MHz recibe probe responses dirigidas a nuestra MAC (`to_us=6/7/7`); `aic_deauth ... cfm` devuelve `TXDONE=true`. Fix: `ac=3 (VO)`, `status_desc_addr=1<<30|rate` con OFDM (4=6M, 8=24M; 0=CCK invalido en 5 GHz) y `1<<31` para pedir CFM. E2E deauth a cliente 2026-12-02: `TXDONE=5/5` pero el cliente sigue con datos (**NO efectivo**); PMF descartado (MFPC=0 MFPR=0, AKM PSK); bit ACK no fiable. **Spoofing de SA CONFIRMADO** (`aic_authspoof` -> 45 respuestas del AP a SA falsa) y **deauth al aire CONFIRMADO en 2,4 GHz** con victima propia RT73 (re-asociacion observada + ping 3/45 perdidos). **Deauth 5 GHz PASS (medido)**: tras 10 deauths, el cliente `42:81:41:55:4f:69` envio una Reassociation Request al BSSID 5 GHz `d8:a7:56:31:bf:14` 22 ms despues (`reassoc=1`). **Deauth 5 GHz con victima PROPIA (movil) PASS**: `aic_kick_flood ... 10 1 10` -> `auth (st=11)` x3, `assoc/reassoc (st=0)` x4, `data=0`, `max_gap_ms=14272`, `FLOOD CONFIRMADO`. El deauth puntual no basta con moviles. **Integracion en la app VERIFICADA (E0-32)**: `aic_deauth` registrado (`lib.rs:188`) + panel UI `aic-deauth-panel` + `aicDeauth()` -> `aic_deauth.ps1`/`aic_kick_flood`; lint/vite/cargo 0 warnings, 58+15 tests. **D-14 CERRADA**. Doc: `driver_re/usb_tx/AIC_TX.md`. |
| D-09 | Gatillo M1/M2 de la interna (cliente con clave falsa) para APs sin clientes ni PMKID | Es el `wpa2_trigger` que el usuario mandó QUITAR en 1.0.12; hay guardia anti-regresión en `audit-wiring.cjs`. Sin él, el escenario «AP vacío sin PMKID» sigue sin fallback | **Sin decidir** (usuario: «no se» el 2026-11-22). Fuera del alcance de E0-20; requiere aprobación explícita para reintroducirlo y retirar la guardia. |
| D-10 | E0-30: RX monitor AIC8800D80 por el driver vendor/Npcap | Sin RX monitor por la ruta vendor/Npcap no se puede capturar EAPOL/PMKID con esa ruta | **Matizado 2026-12-01**: el veredicto previo de 0 tramas sigue siendo válido para el driver vendor/Npcap (2 drivers WHQL, ch1/6/11/36/100, ambos nombres, `pktmon`/NDIS a 0). Separadamente, D-13 confirma RX raw WinUSB sostenida en canal 1: 2976 tramas/60 s sin el filtro raw incorrecto. EAPOL/PMKID y RX 5 GHz siguen sin verificarse. En managed el chip captura el handshake de su propia red y el `.22000` crackea 1/1. **D-10 CERRADA como limitacion conocida**: RX monitor por driver vendor/Npcap no es viable (0 tramas medido); la via de captura es RX crudo WinUSB (ver D-13). |
| D-12 | `pcap_convert.rs` escribía MIC=0 en el campo 3 y ESSID vacío en el `.22000` | Handshakes generados por la app imposibles de crackear (medido 0/1 con PSK correcta y 0/2 con ESSID vacío) | **CERRADO 2026-12-01 + sincronizado 1.0.84**: guardar MIC real antes del wipe, extraer ESSID de beacon/probe response/(re)assoc request y test específico; verificado lint/vite/build 0 warnings; `cargo test --lib` **72** (no se cita 58). E2E real managed: 1 PMKID + 1 handshake -> `2/2 Cracked`, clave `987654321@@`. **No se publica la clave en docs**; histórico. Commiteado en `483376d`/1.0.83 y docs 1.0.84; no depende de `cargo test` completo. |
| D-11 | `wsl` roto (`Wsl/Service/CreateInstance/MountDisk/HCS/ERROR_PATH_NOT_FOUND`) | No hay motor WSL2 hasta reparar el VHDX; bloquea la vía RF 5 GHz dentro de Windows | **CERRADA 2026-12-03 (nativo-solo)**: el motor WSL2 se retira de la UI y de la ruta RF; todo el pipeline (scan/monitor/RX/TX/deauth/captura/crack) corre nativo en Windows (WinUSB crudo + Npcap). No se repara WSL. |
| D-18 | E0-35/E0-36: recuento de clientes por red es una COTA INFERIOR y no está medido E2E al aire | Solo cuenta STAs que transmiten en la ventana (`secondsPerFreq=4`); un cliente dormido o en otra banda no aparece. El `0` no es «sin clientes» absoluto. **E0-36 (2026-12-07)**: un canal que la radio NO sintonizó ya no se marca «medido» (se valida el canal del radiotap por trama; `off_channel`), las redes sin medir van a `skipped[]` con motivo real, y el recuento automático ya no se dispara en el auto-scan de arranque (checkbox `#autoClientsChk` persistido). La captura AIC sigue rebindeando el dongle (unos segundos sin WiFi) cuando se mide. | Verificación E2E pendiente de aceptar el UAC: comparar el contador de una red con `detect_clients`/`aic_scan_clients` individual y anotar evidencia (pcap + segundos) en `memory.md`. El rebind automático se puede desactivar con el checkbox «medir clientes» o bajar `maxFreqs`. |

## Riesgos operativos (no deudas, pero vigentes)

- **Hardware**: kick `FIRMWARE(8)` bajo WinUSB mata el chip (5/5) → solo
  power-cycle físico 15 s; antena …D8:A7 se degrada más rápido.
- **Driver**: testsigning ON + netr28ux parcheado (hash `d2c7cf43`); rollback =
  copia inbox `94734AEF` desde DriverStore. HVCI debe permanecer OFF.
- **WinUSB**: mientras esté activo, la antena NO es WiFi para netsh →
  `restore_netr28ux.ps1` antes de flujos netsh/wash con Npcap.
- **Entorno**: shell NO admin (UAC) — scripts con log a ruta absoluta;
  `Start-Transcript`+pnputil = deadlock en PS 5.1.
- **Repo**: «no commit sin petición explícita» — D-01 cerrada 2026-10-06
  (3 commits aprobados + push `a5fea89..a1b5ba3`).

## Cerradas (histórico reciente)

- ~~spec/ ausente~~ → creado 2026-10-06 (M-01).
- ~~Device ProblemCode 56~~ → INF restaurado 2026-09-30.
- ~~Instalador «se abre y se cierra»~~ → `default-run` fixeado 2026-10-01.
- ~~RX WinUSB imposible~~ → falsada 2026-10-01 (path rf3xxx).
- ~~README con mapa de 2026-09-17~~ → actualizado 2026-10-06.
- ~~Trabajo 10-01/10-05 sin commitear (D-01)~~ → 3 commits 2026-10-06.
- ~~Basura `1`/`yye` (D-02)~~ → borrada 2026-10-06.



## Corrección 2026-11-29 (usuario): el hardware NO está pendiente
Lo dije mal al marcar «E2E con hardware» como pendiente. La capa RF/TX ya está
**resuelta y medida** en esta sesión; no requiere nueva verificación:

- **TX raw RT3070+WinUSB al aire**: TXDONE success=true raw=0x4000002b mcs=0,
  dMPDU += frames, beacon UIFIPILL-VTX y deauth FC=0xC0 vistos por sniffer
  RT73 ch1. Receta: vendor netr28ux carga fw → rebind WinUSB → rt3070_init →
  config_channel+PA+RFCSR1=0xf1 → resetdma (USB_DMA_CFG=0x00e01418,
  MAC_SYS_CTRL=0x0c) → cmds MCU \x111c/\x3e04 → descriptor Linux.
- **EAPOL→crack nativo**: RT73 monitor ch1 → EAPOL=28 (M1+M2 reales) sobre
  La Fory 3H d8:a7:56:31:bf:13 ch1; cliente propio Wi-Fi5 con clave dummy;
  deauth broadcast inyectado; .22000 WPA*02*; **hashcat -m 22000 → Recovered,
  clave dummy12345** (potfile 441e9db…87*4c6120466f7279203348:dummy12345).
- **Antenas**: mínimo 2 (RT3070 inyecta + RT73 monitor); 3 self-contained
  (+RTL8188FTV cliente); no hacen falta las 4.

Lo único no ejecutado en vivo es **la interacción de UI** (clics en Modo IA con
iaAttack→
unToolLoop ya refactorizado). Eso **no es hardware**: el backend
Ollama está verificado (lab_ollama_tools_real ... ok, tool_calls reales) y el
exe arranca (MainWindowTitle='UIFIPILL'). No se inventa ese resultado.

## 2026-12-01 - E0-31 inicio AIC TX propia

D-13 no cerrada. `aic_fw aic_deauth` implementa raw 802.11 + `txdesc_api` AIC sobre data EP1, no RT3070 TXWI; tests offline 11/11 + build 0 warnings. Falta validacion HW reversible en red propia con restauracion vendor `aicusbwifi/oem410.inf`, `TXDONE`/monitor independiente y EAPOL; no FIRMWARE(8); no deauth terceros. Ver E0-31.
| D-15 | E0-33: verificacion E2E en la app INSTALADA (NSIS) | El encadenado `aic_handshake` -> `autoCrackHandshake` y el registro `crack_ledger.json` solo se verificaron con `cargo test --lib` (67 passed) y builds; falta medirlo con el instalador recompilado y una captura AIC real. | **ABIERTA 2026-12-05 / actualizada 2026-12-06**: codigo implementado y **commiteado `483376d`** (1.0.82); NSIS `UIFIPILL_1.0.82_x64-setup.exe` ya compilado e instalado. Sigue ABIERTA la validacion E2E con una captura AIC real (app auto-elevada pide UAC; no clicable desde el shell). |

| D-16 | E0-34: paquete hashcat v8 + rockyou en el instalador | **CERRADA 2026-12-05**: NSIS `UIFIPILL_1.0.81_x64-setup.exe` (67,7 MB) instalado en silencio `/S` currentUser en `%LOCALAPPDATA%\UIFIPILL`, v1.0.81. En la app INSTALADA `_up_\tools` (ruta con espacios) estan `rockyou.txt` (14.344.391), `hashcat-8.1.dll`, `liblzma/libzstd/zlib1`, `hashcat.bin`, `hcstat2`, 29 reglas (`best64` OK), `pcfg/`, `feeds/`, `bridges/`, `tunings/`, `tables/`, `tokensets/`, `masks/`, `charsets/`, 1715 `modules`, 2003 `OpenCL`, `wordlists/`; y **hashcat v8.1.0 arranca desde esa carpeta**: `-a 0 rockyou` `Parsed 1/1`, `-a 4` PCFG OK. `list_crack_assets` no puede listar lo que no existe (sin rutas de compilacion). | **RESIDUO**: no se ha visto el panel dentro de la app porque el arranque pide **UAC** (app auto-elevada); aceptarlo y pulsar «Assets». **Commiteado `483376d` (2026-12-06).** |
| D-17 | E0-31/E0-32: validar al aire la captura M1+M2 con la lógica nueva | Ciclos de deauth, flood decidido por `m2_client`, banda alternativa si no hay M2, aviso SAE/PMF y checkpoints de hashcat: todo verificado offline (17 tests aic_fw, 71 app), pero **no** con radio. | **ABIERTA 2026-12-05 / actualizada 2026-12-06**: commiteado `483376d`; sigue ABIERTA — hace falta una red propia con un cliente real asociado (o un PMKID incluido en M1) para confirmar que se captura M1+M2. |
