# WPS E2E y ataque realista (AIC8800D80) — 2026-12-20

Documentación del trabajo E0-46 (F1-F4), la validación al aire del bucle PIN/PSK,
el IE completo, los reintentos y la viabilidad de Reaver con el hardware actual.

**Estado:** no hay PSK real obtenida; el sagemcomDEF0 2.4 asocia y envía M1, pero
el AP responde M2D antes de M4/M6/M8. No se simula éxito. Cambios locales, sin
commit ni instalador nuevo.

## 1. Qué está implementado

- Bucle WPS PIN por mitades (P1 0000-9999 / P2 000-999) en `aic_fw`, con límites
  en `config/uifipill.json`: `pinDelayMs` 200, `stepTimeoutMs` 15000,
  `maxAttempts` 100, `inconclusiveRetries` 3.
- **PIN confirmado (M4+M6) aunque falte M8:** nuevo
  `PinAttemptOutcome::PinConfirmed` / `PinLoopStop::PinConfirmed`. AIC imprime
  `AIC_WPS_PIN=<pin>` y `pin_ok=<pin>`; Tauri lo expone en
  `AicWpsLoopResult.pin`/mensaje; UI lo muestra (y la PSK si llega). El PIN
  parcial **no** cuenta como éxito: sólo M8/PSK es éxito real.
- **Reintento M8 con el PIN confirmado** (hasta 2) antes de declarar parcial; si
  un reintento obtiene credencial, se promociona a `Credential`.
- **IE AssocReq completo por defecto** (`build_wps_assoc_req_ie_full`):
  0x1041/1044/1047/1054/1011/103C/1008, sin 0x104A/0x103A/0x1049/HT, UUID-E
  determinista por STA. El mínimo 0x104A/1044 no asociaba con sagemcom.
- **Reintentos del mismo PIN ante Inconclusive** (M2D/timeout, no PIN incorrecto),
  con nota “tras N reintentos”; renombrado `m2dRetries`→`inconclusiveRetries`.
  El env del retry es `AIC_WPS_INCONCLUSIVE_RETRIES` (antes
  `AIC_WPS_M2D_RETRIES`); config `wps.inconclusiveRetries` y el test no cambian.
  Runner E2E con procesos frescos de asociación (el reintento en la misma sesión
  WinUSB fallaba al crear la vif).
- **WPS-only no lanza ni reanuda el cazador automático** (`afterAttackPlan`).
- RT3070 paralelo con `PinConfirmed`/outcome y IE mínimo (el default completo es
  AIC); el app usa AIC.

## 2. Resultados E2E

| Objetivo | BSSID / freq | Resultado |
|---|---|---|
| sagemcomDEF0 2.4 | 44:D4:54:BC:DE:F6 / 2412 | 5 intentos frescos (IE completo, PIN 12345670, max 1): **5/5 assoc_ok=true** (Some(0)), M1 TX 397 B CFM, AP WSC_Start/M2D (msg 0x06, cfg_error 0) x3, loop abortado “sin M1 … (tras 3 reintentos)”; **nunca M4/M6/M8/PSK**. |
| sagemcomDEF0_Plus 2.4 | CC:D8:43:9F:BC:61 / 2430 y 2457 | `auth_resp=0`, `assoc_ok=false` (no asocia). |
| sagemcomDEF0_Plus_5G | CC:D8:43:9F:BC:62 / 5200 | `auth_resp=0`, unassociated. |
| La Fory 3H .13 | D8:A7:56:31:BF:13 / 2412 (SSID “La Fory 3H”) | `auth_resp=6`, `assoc_ok=false`. |
| PIN usado | 12345670 (P1 1234/P2 567) | PIN de prueba de sagemcom (cont.232), no de La Fory/_Plus. |
| Terceros | vodafone/movistar/Livebox/MIWIFI/1 Cerveza/ROYANES… | Fuera de alcance por reglas del repo; no se atacan. |

Detalle: los 5 intentos frescos fueron procesos/script nuevos (no reintento en la
misma sesión WinUSB); cada uno asocia y envía M1, pero el AP responde M2D y el
bucle reintenta 3x y aborta. El registrador no concede PIN; **M2D va antes de
M4**, así que no es rechazo de PIN y brute-force de PINs no lo resuelve. El AIC
queda en WinUSB/oem412 tras el restore (el reinicio del dispositivo no lo vio
conectado); el siguiente run reutiliza/rebind.

## 3. Reaver: por qué no corre aquí

- Reaver necesita monitor+TX (assoc/deauth). Con AIC/WinUSB no hay Npcap y Npcap
  TX está cerrado (#85/err 31). RT3070/WSL2 tiene capture/monitor, pero la
  inyección/TX no está confirmada, usbipd RX está muerta y las antenas están
  desconectadas. Reaver no es ejecutable en el path actual.
- El bucle nativo AIC es el único WPS TX que funciona (assoc/M1). Para Rehar
  haría falta habilitar Npcap TX (#85) o corregir WSL2/usbipd RX/TX RT3070
  (trabajo separado de hardware/root-cause).

## 4. Ataque realista y límites

- Un PIN WPS de 8 dígitos son ~10M combinaciones; `maxAttempts` 100 no es un
  barrido completo. Brute-force acotado es posible pero lento/lockout y el AP
  debe asocian/conceder M4-M8.
- M2D va antes de M4: si el registrador no concede, probar PINs no ayuda; hay
  que activar/enrolamiento PIN en el AP o usar el PIN real.
- Pixie Deauth es la opción offline realista si se capturan M1/M2 (nonces), pero
  no está implementado; sagemcom da M2D y _Plus/La Fory no asocian, así que no
  hay M1/M2 para Pixie ahora.
- Mejor posible con el path que funciona: bucle nativo + AP-side (activar/
  enrolamiento PIN) o PIN real. Si el registrador es intermitente, más intentos
  frescos/brute-force acotado con el PIN real/known; 5/5 dieron M2D.
- No hay PSK real; no se simula.

## 5. Tests/build

- `aic_fw` 64, `rt3070_wps` 24, Tauri lib 124/8, lint 4/4 + audit
  91 invokes/89 onclicks/130 handlers, `npx vite build`, release builds 0 warnings.
- Tests: `pin_confirmed_stops_loop_and_reports_pin`, report precedence
  (rejection beats PIN confirmation), `retry_inconclusive` (M2D/generic/max/no
  retry), full IE tags/no 104A, parser `pin_ok`.
- El M8/PSK real y el reintento M8 no tienen test unitario (dependen de
  `wps_pin_attempt`/hardware); compilan y los tests existentes pasan.

## 6. Cómo reproducir

- Runners elevados (temp, UAC/elevación; el script rebind WinUSB y restaura
  vendor): `wps_fresh_e2e.ps1/.cmd` (sagemcomDEF0 2.4, 5 intentos, PIN
  12345670, max 1), `wps_plus_e2e` (2.4/5G), `wps_fory_e2e` (La Fory .13).
- Logs: `C:\Users\Public\wps_fresh_e2e.log/.run.log` (5/5 M2D),
  `wps_plus_e2e.log`, `wps_fory_e2e.log`, `wps_pin_e2e.log`; evidencia en
  `memory.md` cont.232-242.
- Config: `wps.inconclusiveRetries=3`; IE completo por defecto en
  `aic_fw::build_wps_assoc_req_ie_full`; `maxAttempts` 100.

## 7. Próximos pasos / decisiones

1. AP-side: activar/enrolamiento PIN en sagemcomDEF0 (o el AP real) y reintentar
   con el PIN real; si el registrador concede M4/M6/M8, el bucle reporta PIN y
   PSK.
2. La Fory .14 5GHz (D8:A7:56:31:BF:14/5180) con IE completo/retries y su PIN
   real; si asocia, brute-force acotado (p. ej. 1000-5000) o PIN real.
3. Reaver: corregir Npcap TX o WSL2/usbipd RX/TX RT3070 (trabajo separado);
   no en este path.
4. Pixie: implementar/capturar M1/M2; requiere AP que envíe M2/M3 (sagemcom da
   M2D).
5. Brute-force acotado sólo con AP que concede y PIN en rango; no full sweep por
   tiempo/lockout.

**No commit/installer; cambios locales. No PSK real/no simulado.**