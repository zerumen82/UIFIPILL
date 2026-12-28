const fs = require('fs');
const path = require('path');

const ROOT = process.cwd();
const html = fs.readFileSync(path.join(ROOT, 'index.html'), 'utf8');
const jsFiles = [];
function walk(dir) {
  for (const f of fs.readdirSync(dir)) {
    const p = path.join(dir, f);
    const st = fs.statSync(p);
    if (st.isDirectory()) walk(p);
    else if (/\.(js|cjs|mjs)$/.test(f)) jsFiles.push(p);
  }
}
walk(path.join(ROOT, 'src'));
jsFiles.push(path.join(ROOT, 'index.html'));
const js = jsFiles.map(f => fs.readFileSync(f, 'utf8')).join('\n');
const lib = fs.readFileSync(path.join(ROOT, 'src-tauri/src/lib.rs'), 'utf8');

const invokes = new Set();
for (const m of js.matchAll(/__invoke\(\s*['"]([a-zA-Z0-9_]+)['"]/g)) invokes.add(m[1]);

// Handlers = SOLO el bloque generate_handler! de lib.rs (no cualquier
// `mod::fn` interno): un nombre que exista como función pero no esté
// registrado NO es un comando invocable (revisión profunda 2026-12-10).
const handlers = new Set();
{
  const ghStart = lib.indexOf('generate_handler![');
  const ghEnd = ghStart >= 0 ? lib.indexOf('])', ghStart) : -1;
  if (ghStart < 0 || ghEnd < 0) {
    console.error('ORPHAN check: no se encontró el bloque generate_handler! en lib.rs');
    process.exit(1);
  }
  const block = lib.slice(ghStart, ghEnd);
  for (const m of block.matchAll(/::([a-zA-Z0-9_]+)\s*,/g)) handlers.add(m[1]);
}


let bad = 0;
const onclicks = new Set();
for (const m of html.matchAll(/onclick="([a-zA-Z0-9_]+)\(/g)) onclicks.add(m[1]);
// onchange también resuelve a handlers window.X / globales (mismo chequeo).
for (const m of html.matchAll(/onchange="([a-zA-Z0-9_]+)\(/g)) onclicks.add(m[1]);
for (const fn of onclicks) {
  const defined = new RegExp('window\\.' + fn + '\\s*=').test(js) || new RegExp('function\\s+' + fn + '\\s*\\(').test(js) || new RegExp('async\\s+function\\s+' + fn + '\\s*\\(').test(js);
  if (!defined) { console.error('ORPHAN onclick (no definition):', fn); bad++; }
}
// ── Regresiones del botón Atacar / Auto ────────────────────────────────────
const appSrc = fs.readFileSync(path.join(ROOT, 'src/app.js'), 'utf8');

const blStart = appSrc.indexOf('const WINDOWS_RF_COMMANDS');
const blEnd = appSrc.indexOf('async function guardedInvoke');
const blText = blStart >= 0 && blEnd > blStart ? appSrc.slice(blStart, blEnd) : '';
const blockedCommands = new Set((blText.match(/'([a-zA-Z0-9_]+)'/g) || []).map(m => m[1]));
const retiredPrefixes = ['usb_raw_', 'aic_'];
const retiredNames = new Set([
  'activate_monitor', 'restore_managed', 'set_monitor_channel', 'verify_channel_rf',
  'monitor_status', 'set_monitor_mode', 'set_managed_mode', 'detect_adapters',
  'check_injection_capability', 'wifi_reset_admin', 'wash_scan', 'wps_pbc_attack_bg',
  'pmkid_capture', 'capture_handshake', 'scan_airodump_bg', 'deauth_inject',
  'disassoc_inject', 'arp_replay_inject', 'beacon_flood', 'chopchop_inject',
  'rogue_ap', 'injection_test', 'fakeauth_inject', 'cafe_latte_attack',
  'fragment_inject', 'interactive_inject',
]);
const isRetired = (c) => blockedCommands.has(c) || retiredPrefixes.some(p => c.startsWith(p)) || retiredNames.has(c);
for (const c of invokes) {
  if (handlers.has(c)) continue;
  if (isRetired(c)) continue;
  console.error('ORPHAN invoke (no handler):', c); bad++;
}

// simpleAttack: un 2º claimAttack veía _attackBusy=true (puesto por
// setAttackRunning) y hacía return ANTES del try/finally → lock pegado y el
// botón Atacar parecía no hacer nada. Debe haber exactamente UNO.
const simpleClaims = (appSrc.match(/claimAttack\(\s*'simple_attack'\s*\)/g) || []).length;
if (simpleClaims !== 1) {
  console.error(`REGRESSION: claimAttack('simple_attack') x${simpleClaims} (esperado 1) — el botón Atacar se queda colgado.`);
  bad++;
}

// `activeNet` se leía en la 1ª línea de simpleAttack sin estar declarado en
// ningún sitio → ReferenceError antes del try → el clic no hacía NADA.
const appCode = appSrc.replace(/\/\*[\s\S]*?\*\//g, '').replace(/\/\/.*$/gm, '');
if (/\bactiveNet\b/.test(appCode)) {
  console.error("REGRESSION: identificador `activeNet` sin declarar en app.js — el botón Atacar muere con ReferenceError.");
  bad++;
}

// bssid/ssid/ch se declaraban con `let` DENTRO del try y el finally los leía
// para addAttackResult → ReferenceError al terminar cada ataque. Deben estar
// declarados antes del `try {` de simpleAttack.
const saStart = appSrc.indexOf('window.simpleAttack = async function () {');
// 1.0.107: hay un `try` menor antes del principal (pausa del cazador
// envuelta); el marcador inequívoco del try del pipeline es su 1er comentario.
const saTryMarker = (() => {
  const lf = appSrc.indexOf('\n  try {\n    // Material provisto', saStart);
  if (lf >= 0) return lf;
  return appSrc.indexOf('\r\n  try {\r\n    // Material provisto', saStart);
})();
const saTry = saTryMarker >= 0 ? saTryMarker : appSrc.indexOf('\n  try {', saStart);
if (saStart >= 0 && saTry > saStart) {
  const preTry = appSrc.slice(saStart, saTry);
  for (const name of ['bssid', 'ssid', 'ch']) {
    if (!new RegExp('let\\s+' + name + '\\b').test(preTry)) {
      console.error(`REGRESSION: \`${name}\` no declarado antes del try de simpleAttack — el finally lanza ReferenceError.`);
      bad++;
    }
  }
}

// startAutoAttack pone el lock de UI para toda la secuencia; invokeAttack
// rechaza por busy salvo que el paso pase ownsLock:true. Si un paso lo omite,
// el botón Auto no ejecuta nada.
const autoStart = appSrc.indexOf('window.startAutoAttack = async function () {');
const autoEnd = appSrc.indexOf('// Helper: espera a que termine un ataque bg', autoStart);
if (autoStart >= 0 && autoEnd > autoStart) {
  const autoBody = appSrc.slice(autoStart, autoEnd);
  for (const m of autoBody.matchAll(/invokeAttack\([^)]*\)/g)) {
    if (!/ownsLock:\s*true/.test(m[0])) {
      console.error('REGRESSION: invokeAttack() en startAutoAttack sin ownsLock:true — los pasos se rechazan por el lock.', m[0]);
      bad++;
    }
  }
}

// El gatillo EAPOL (dos antenas) se eliminó en 1.0.12 de UI, JS y backend.
// No debe volver a aparecer como código muerto.
const htmlCode = html.replace(/<!--[\s\S]*?-->/g, '');
const strippedApp = appSrc.replace(/\/\*[\s\S]*?\*\//g, '').replace(/\/\/.*$/gm, '');
if (/wpa2_trigger|triggerEapol|triggerCancel|simple-trigger-card/.test(strippedApp + htmlCode)) {
  console.error('REGRESSION: el gatillo EAPOL vuelve a estar cableado (UI/JS) — se eliminó en 1.0.12.');
  bad++;
}
if (/\bmod\s+wpa2_trigger\b|wpa2_trigger::/.test(lib)) {
  console.error('REGRESSION: el backend wpa2_trigger vuelve a estar registrado en lib.rs — se eliminó en 1.0.12.');
  bad++;
}

// Tauri inyecta hashes sha256 en el CSP declarado en tauri.conf.json. En cuanto
// hay hashes, el navegador IGNORA 'unsafe-inline' y bloquea TODOS los
// onclick="..." del HTML (Atacar, Detener, pestañas...): medido 2026-11-22 en
// el WebView con CDP. La app no carga contenido remoto, así que
// el CSP se desactiva explícitamente (csp: null). No volver a poner un string.
const tauriConf = JSON.parse(fs.readFileSync(path.join(ROOT, 'src-tauri', 'tauri.conf.json'), 'utf8'));
if (tauriConf?.app?.security?.csp !== null) {
  console.error('REGRESSION: app.security.csp no es null en tauri.conf.json — Tauri inyecta hashes y bloquea los onclick inline (botones muertos).');
  bad++;
}
if (/http-equiv=["']Content-Security-Policy["']/i.test(html)) {
  console.error('REGRESSION: vuelve a haber una meta CSP en index.html — bloquea los onclick inline y el IPC (ipc.localhost) de Tauri.');
  bad++;
}
if (/alert\(\s*['"]click['"]\s*\)/.test(html)) {
  console.error('REGRESSION: queda un alert de diagnóstico en un onclick de index.html — bloquea el clic en la app.');
  bad++;
}

// ── Modo IA ELIMINADO (2026-12-10, cont. 72) ────────────────────────────────
// Decisión del usuario: sin toggle, sin iaAttack, sin ia.js, sin comandos
// ollama_*/ia_memory_*/generate_dictionary_ai. El flujo de ataque es solo el
// determinista. Esto es una anti-regresión: nada de IA debe volver.
if (/id="ia-mode-toggle"/.test(html) || /window\.iaAttack\s*=/.test(appSrc) ||
    /commands::ollama_|ia_memory_add|generate_dictionary_ai/.test(lib) ||
    fs.existsSync(path.join(ROOT, 'src', 'js', 'ia.js'))) {
  console.error('REGRESSION: el Modo IA vuelve a estar cableado (eliminado el 2026-12-10, cont. 72).'); bad++;
}
if (!/Sin hash crackeable/.test(appSrc)) {
  console.error('REGRESSION: veredicto deshonesto — el flujo debe decir «Sin hash crackeable» cuando no hay material.'); bad++;
}
// Auto-caza EAPOL (decisión usuario 2026-11-27): checkbox en UI + auto-inicio
// en simpleAttack, sin parar por falta de clientes.
const htmlSrc = fs.readFileSync(path.join(ROOT, 'index.html'), 'utf8');
if (!/id="auto-hunt-toggle"/.test(htmlSrc) || !/window\.maybeStartAutoHunt/.test(appSrc) ||
    !/maybeStartAutoHunt\(bssid, ssid, ch\)/.test(appSrc)) {
  console.error('REGRESSION: falta la Auto-caza EAPOL (toggle UI o auto-inicio en ataque).'); bad++;
}

// ── E0-20 fase 1: gate PMF + read-back de canal TX ──────────────────────────
if (!/id="pmf-gate-note"/.test(html) || !/window\._pmfBlocked/.test(appSrc)) {
  console.error('REGRESSION: falta el gate PMF visible/bloqueante en la UI (E0-20).'); bad++;
}
if (!/checkPmfGate/.test(appSrc) || !/__invoke\('parse_pmf'/.test(appSrc)) {
  console.error('REGRESSION: no se consulta el RSN IE antes de atacar (E0-20).'); bad++;
}
if (!/checkPmfGate/.test(appSrc) || !/__invoke\('parse_pmf'/.test(appSrc) ||
    !/linux_capture_pcap/.test(appSrc) || !/linux_airplay/.test(appSrc)) {
  console.error('REGRESSION: falta el gate PMF/captura-airplay Linux (E0-20).'); bad++;
}
if (!/capture_until_eapol/.test(lib) || !/eapol-detected/.test(appSrc) || !/window\.deauthBurst/.test(appSrc)) {
  console.error('REGRESSION: falta el watcher EAPOL o la ráfaga deauth (E0-20 fase 2).'); bad++;
}
if (!/window\.deauthBurst/.test(appSrc)) {
  console.error('REGRESSION: falta la ráfaga deauth determinista (deauthBurst).'); bad++;
}
if (!/crack_backend_check/.test(lib) || !/crack_backend_check/.test(appSrc)) {
  console.error('REGRESSION: falta el preflight OpenCL al arrancar (D-07).'); bad++;
}
// E0-22: generador de diccionarios con fichero real (helper interno;
// el comando Tauri se retiró por estar sin UI/referencias).
const dictionarySrc = fs.readFileSync(path.join(ROOT, 'src-tauri/src/dictionary.rs'), 'utf8');
if (!/pub fn generate_dictionary/.test(dictionarySrc)) {
  console.error('REGRESSION: falta la herramienta generadora de diccionarios (E0-22).'); bad++;
}
// E0-24 RETIRADO 2026-12-03: el auto-gatillo (wifi_probe_trigger) fabricaba un
// cliente con clave inventada → su M2 no es crackeable. No debe volver a
if (/connect::wifi_probe_trigger/.test(lib) || /window\.iaTriggerHandshake\s*=/.test(appSrc)) {
  console.error('REGRESSION: el auto-gatillo retirado (wifi_probe_trigger) vuelve a estar cableado.'); bad++;
}
if (!/startHunter/.test(appSrc) || !/maybeAutoHunter/.test(appSrc) || /hunter-btn/.test(html)) {
  console.error('REGRESSION: el cazador automático debe estar integrado sin botón y con logs en consola.'); bad++;
}
// E0-29: caza masiva DINAMICA (sin listas hardcoded de SSIDs).
if (!/huntAllNetworks/.test(appSrc) || !/autoCrackHandshake/.test(appSrc) || /_huntAllStop/.test(appSrc) === false) {
  console.error('REGRESSION: falta el cazador masivo dinamico (E0-29) o su comando de consola.'); bad++;
}
// M-09: el usuario no quiere que vuelva a atacar solo tras reiniciar Windows.
if (!/localStorage\.removeItem\(HUNTER_KEY\)/.test(appSrc) || !/beforeunload/.test(appSrc)) {
  console.error('REGRESSION: el cazador debe borrar el objetivo guardado al arrancar y al cerrar (M-09).'); bad++;
}
if (!/_hunterStopRequested/.test(appSrc) || !/sustained/.test(appSrc)) {
  console.error('REGRESSION: el cazador debe abortar su rafaga al detener y mantener el envio sostenido.'); bad++;
}
if (!/pauseHunterForAttack/.test(appSrc) || !/resumeHunterIfPaused/.test(appSrc)) {
  console.error('REGRESSION: el cazador debe pausarse y reanudarse automaticamente tras un ataque.'); bad++;
}


if (!/_hunterGen/.test(appSrc)) {
  console.error('REGRESSION: falta el token de generación del cazador (un ciclo viejo puede transmitir al objetivo anterior).'); bad++;
}

// Migración Linux: el flujo principal y el cazador deben usar solo el motor Linux.
if (!/linux_capture_pcap/.test(appSrc) || !/linux_reaver_auto/.test(appSrc) || !/linux_scan_networks/.test(appSrc)) {
  console.error('REGRESSION: el flujo principal no usa el motor Linux (linux_capture_pcap/reaver/scan).'); bad++;
}
const handlerSection = lib.slice(lib.indexOf('generate_handler!'), lib.indexOf('.setup'));
const forbiddenRegistrations = [
  /commands::scan_wifi/, /commands::deauth_inject/, /commands::pmkid_capture_bg/,
  /monitor_mode::/, /capture::native_capture/, /connect::wifi_reset_admin/,
  /usb_raw::/, /usb_raw_rx::usb_raw_rx/,
];
for (const re of forbiddenRegistrations) {
  if (re.test(handlerSection)) {
    console.error(`REGRESSION: comando Windows RF sigue registrado en generate_handler!: ${re}`); bad++;
  }
}
if (fs.existsSync(path.join(ROOT, 'src-tauri', 'src', 'linux_backend.rs')) || /linux_backend\.rs/.test(lib)) {
  console.error('REGRESSION: queda el backend Linux huérfano/duplicado (linux_backend.rs).'); bad++;
}
for (const cmd of ['linux_capture_pcap', 'linux_airplay', 'linux_reaver_auto',
                  'linux_scan_networks', 'linux_wps_scan', 'linux_clients_scan',
                  'linux_engine_status']) {
  if (!appSrc.includes(cmd)) {
    console.error(`REGRESSION: falta el uso de ${cmd} en la UI Linux-only.`); bad++;
  }
}
if (!/window\.linuxCaptureTarget/.test(appSrc) || !/window\.linuxAirplay/.test(appSrc) ||
    !/window\._linuxHunterCycle/.test(appSrc) || !/window\.doCapture = window\.linuxCaptureTarget/.test(appSrc)) {
  console.error('REGRESSION: faltan overrides Linux (captura/airplay/cazador/doCapture).'); bad++;
}
if (!/window\.huntAllNetworks = async function/.test(appSrc) ||
    !/window\.maybeStartAutoHunt = async function/.test(appSrc) ||
    !/window\.applyHardwareGates = async function/.test(appSrc) ||
    !/window\._ensureAdapterForAttack = async function/.test(appSrc)) {
  console.error('REGRESSION: faltan overrides de cazador/hardware en app.js.'); bad++;
}
if (!/name\.startsWith\('usb_raw_'\)/.test(appSrc) || !/name\.startsWith\('aic_'\)/.test(appSrc) ||
    !/const WINDOWS_RF_COMMANDS/.test(appSrc) || !/scan_wifi/.test(appSrc) ||
    !/wps_pbc_attack_bg/.test(appSrc) || !/native_capture/.test(appSrc)) {
  console.error('REGRESSION: la blocklist de rutas Windows no está completa en app.js.'); bad++;
}
if (!/window\.runAicHandshake = async function/.test(appSrc) || !/Ruta AIC Windows retirada/.test(appSrc)) {
  console.error('REGRESSION: falta el rechazo explícito de la ruta AIC Windows.'); bad++;
}
if (/id="attack-advanced"/.test(html) || /id="usbraw-legacy"/.test(html) ||
    /id="aic-deauth-panel"/.test(html) || /class="[^"]*windows-legacy/.test(html) ||
    !/id="attack-compat"/.test(html) || !/id="ultra-hash"/.test(html) ||
    !/id="flow-result"/.test(html)) {
  console.error('REGRESSION: vuelve el panel legacy oculto o falta el bloque de compatibilidad minima (attack-compat).'); bad++;
}


// E0-35/E0-36: clientes por red en la tabla de escaneo. Ruta Linux-only
// (airodump-ng en WSL2) desde 2026-12-24; la cancelación es por canal.
if (!/linux_clients_scan/.test(lib) || !/linux_clients_scan/.test(appSrc)) {
  console.error('REGRESSION: falta el comando linux_clients_scan (E0-35).'); bad++;
}
if (!/clients_scan_cancel/.test(lib) || !/clients_scan_cancel/.test(appSrc) || !/stopClientsScan/.test(appSrc)) {
  console.error('REGRESSION: falta la cancelación del recuento de clientes (E0-36).'); bad++;
}
if (!/id="clients-detail"/.test(html) || !/clientCountCell/.test(appSrc) || !/showClientsDetail/.test(appSrc)) {
  console.error('REGRESSION: falta la columna/detalle de clientes por red (E0-35).'); bad++;
}
if (!/id="autoClientsChk"/.test(html) || !/_autoClientsEnabled/.test(appSrc)) {
  console.error('REGRESSION: falta el checkbox «medir clientes» (E0-36).'); bad++;
}
if (!/listen\('clients-progress'/.test(appSrc)) {
  console.error('REGRESSION: falta el progreso por canal del recuento (E0-36).'); bad++;
}
// La cabecera de la tabla debe tener 8 columnas (la 5ª «Clientes», la 6ª
// «WPS» de detección). La columna WPS se retiró en cont. 73 (el ataque no
// tiene ruta nativa) y volvió en cont. 111 SOLO como detección pasiva: el
// backend la sigue midiendo en la misma captura y el usuario no tenía forma
// de verla por red (solo el agregado en el log). Nada de ataques WPS nuevos.
const thead = html.slice(html.indexOf('<thead>'), html.indexOf('</thead>'));
const thCount = (thead.match(/<th[\s>]/g) || []).length;
if (thCount !== 8) {
  console.error(`REGRESSION: la cabecera de #net-tbody tiene ${thCount} columnas, se esperaban 8 (E0-35 Clientes + WPS detección cont. 111).`); bad++;
}
if (!/th-wps/.test(thead) || !/function wpsCell/.test(appSrc) || !/wpsCell\(n\.bssid(,\s*n)?\)/.test(appSrc)) {
  console.error('REGRESSION: falta la columna WPS de detección (th-wps/wpsCell en la fila).'); bad++;
}
if (/<td colspan="6">[\s\S]{0,200}empty-state/.test(html) || /<td colspan="6">[\s\S]{0,200}empty-row/.test(appSrc)) {
  console.error('REGRESSION: la tabla de escaneo volvió a 6 columnas sin la de clientes (E0-35).'); bad++;
}

if (bad) { console.error('audit: ' + bad + ' issue(s)'); process.exit(1); }
console.log('audit-wiring: OK (' + invokes.size + ' invokes, ' + onclicks.size + ' onclicks, ' + handlers.size + ' handlers)');
