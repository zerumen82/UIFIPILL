// Prueba offline (sin Ollama ni hardware) del orquestador IA: validación estricta
// y runToolLoop. Carga src/js/ia.js con stubs mínimos de Tauri/DOM.
// Uso: node scripts/test-ia.js
import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const invoked = [];
global.window = {
  IA_CONFIG: undefined,
  _iaCancel: false,
  __invoke: async (cmd, args) => {
    invoked.push([cmd, args]);
    if (cmd === 'ollama_check') return { available: false, models: [] };
    if (cmd === 'get_lab_config') return { ia: { maxSteps: 12, ollamaTimeoutMs: 125000, deauthCount: 8, deauthReason: 7, deauthDelayMs: 100, restoreOnExit: true } };
    return { ok: true, cmd, args };
  },
  log: () => {},
  setIaStatus: () => {},
};
global.document = { getElementById: () => null };

const src = fs.readFileSync(path.join(__dirname, '..', 'src', 'js', 'ia.js'), 'utf8');
// eslint-disable-next-line no-eval
eval(src);

const W = global.window;
let pass = 0;
let fail = 0;
function ok(cond, name) {
  if (cond) { pass++; console.log('PASS', name); }
  else { fail++; console.error('FAIL', name); }
}

async function main() {
  ok(W.iaValidateTool('evil_rm', {}).ok === false, 'tool inventada rechazada');
  ok(W.iaValidateTool(123, {}).ok === false, 'nombre no-string rechazado');
  ok(W.iaValidateTool('scan_networks', { __proto__: { x: 1 }, constructor: {} }).ok === false,
    'prototype pollution rechazada');
  const deauthBad = W.iaValidateTool('deauth_burst', {
    bssid: 'd8:a7:56:31:bf:13', channel: 1, reason: 999,
  });
  ok(deauthBad.ok === false && /reason/.test(deauthBad.error), 'reason fuera de rango rechazado');
  const deauthOk = W.iaValidateTool('deauth_burst', {
    bssid: 'd8:a7:56:31:bf:13', channel: 1,
  });
  ok(deauthOk.ok === true && deauthOk.cmd === 'usb_raw_deauth', 'deauth válido -> usb_raw_deauth');
  ok(W.iaValidateTool('pmkid_probe', { ssid: 'x', bssid: 'd8:a7:56:31:bf:13' }).experimental === true,
    'pmkid_probe experimental');
  ok(W.iaValidateTool('scan_networks', {}).cmd === 'scan_wifi', 'scan_networks -> scan_wifi');

  invoked.length = 0;
  const r1 = await W.runToolLoop([
    { name: 'scan_networks', arguments: {} },
    { name: 'evil_rm', arguments: {} },
  ]);
  ok(r1.executed === 1 && r1.rejected === 1, 'runToolLoop ejecuta 1 / rechaza 1');
  ok(invoked.some(([c]) => c === 'scan_wifi'), 'runToolLoop invoca scan_wifi');

  invoked.length = 0;
  const guid = '0975864a-d068-4efe-8cea-a544e035551e';
  await W.runToolLoop([{ name: 'activate_monitor', arguments: { iface_guid: guid, channel: 1 } }]);
  ok(invoked.some(([c]) => c === 'restore_managed'), 'runToolLoop restaura monitor automáticamente');

  W.iaCancel();
  invoked.length = 0;
  const r3 = await W.runToolLoop([{ name: 'scan_networks', arguments: {} }]);
  ok(r3.cancelled === true && invoked.length === 0, 'iaCancel cancela antes del primer paso');

  // ── 2026-12-03: AIC8800D80 + argumentos camelCase + trigger retirado ───────
  ok(W.iaValidateTool('trigger_handshake', { ssid: 'x', bssid: 'd8:a7:56:31:bf:13' }).ok === false,
    'trigger_handshake retirado de la lista blanca');
  const aic = W.iaValidateTool('aic_handshake', { bssid: 'd8:a7:56:31:bf:13', freq: 2412, ssid: 'Red' });
  ok(aic.ok === true && aic.cmd === 'aic_handshake' && aic.invokeArgs.bssid === 'd8:a7:56:31:bf:13' &&
     aic.invokeArgs.freq === 2412 && aic.invokeArgs.ssid === 'Red', 'aic_handshake válido');
  ok(aic.invokeArgs.scanSecs === 10 && aic.invokeArgs.observeSecs === 15 && aic.invokeArgs.count === 8,
    'aic_handshake defaults camelCase (scanSecs/observeSecs/count)');
  ok(W.iaValidateTool('aic_handshake', { bssid: 'd8:a7:56:31:bf:13', freq: 2412, ssid: '' }).ok === false,
    'aic_handshake sin SSID rechazado');
  ok(W.iaValidateTool('aic_handshake', { bssid: 'd8:a7:56:31:bf:13', freq: 99999, ssid: 'x' }).ok === false,
    'aic_handshake frecuencia inválida rechazada');
  const aicDa = W.iaValidateTool('aic_deauth', { bssid: 'd8:a7:56:31:bf:13', freq: 5180, client: '00:11:22:33:44:55' });
  ok(aicDa.ok === true && aicDa.cmd === 'aic_deauth' && aicDa.invokeArgs.client === '00:11:22:33:44:55', 'aic_deauth válido');
  ok(W.iaValidateTool('aic_deauth', { bssid: 'd8:a7:56:31:bf:13', freq: 5180, client: 'ff:ff:ff:ff:ff:ff' }).ok === false,
    'aic_deauth rechaza broadcast ciego');
  ok(W.iaValidateTool('aic_deauth', { bssid: 'd8:a7:56:31:bf:13', freq: 5180, client: '00:11:22:33:44' }).ok === false,
    'aic_deauth cliente MAC inválida rechazado');
  const aicScan = W.iaValidateTool('aic_scan_clients', { bssid: 'd8:a7:56:31:bf:13', freq: 2412 });
  ok(aicScan.ok === true && aicScan.cmd === 'aic_scan_clients' && aicScan.invokeArgs.scanSecs === 8, 'aic_scan_clients válido');
  const rx = W.iaValidateTool('usb_raw_rx', { duration_secs: 15 });
  ok(rx.ok === true && rx.invokeArgs.durationSecs === 15 && rx.invokeArgs.duration_secs === undefined, 'usb_raw_rx -> durationSecs (camelCase)');
  ok(W.iaValidateTool('usb_raw_rx', { duration_secs: 3 }).ok === false, 'usb_raw_rx duración fuera de rango rechazada');
  const ep = W.iaValidateTool('convert_ethernet_eapol', { pcap_path: '/tmp/a.pcap', ssid: 'x', bssid: 'd8:a7:56:31:bf:13' });
  ok(ep.ok === true && ep.invokeArgs.pcapPath === '/tmp/a.pcap' && ep.invokeArgs.pcap_path === undefined, 'convert_ethernet_eapol -> pcapPath');
  // experimental bloqueado en modo automático
  invoked.length = 0;
  const r4 = await W.runToolLoop([{ name: 'pmkid_probe', arguments: { ssid: 'x', bssid: 'd8:a7:56:31:bf:13', channel: 1 } }]);
  ok(r4.executed === 0 && r4.skipped === 1 && !invoked.some(([c]) => c === 'usb_raw_assoc'), 'experimental no se ejecuta en modo automático');

  // ── 2026-12-06: «Limpiar» borraba #cv/#live-cv y el log dejaba de salir ─────
  // iaConsoleClear debe borrar SOLO las líneas .ia-line de #console-lines.
  const removedLines = [];
  let wipedAll = false;
  const fakeConsoleEl = {
    querySelectorAll: (sel) => (sel === '.ia-line'
      ? [{ remove: () => removedLines.push('ia1') }, { remove: () => removedLines.push('ia2') }]
      : []),
    set textContent(_v) { wipedAll = true; },
  };
  const prevDoc = global.document;
  global.document = { getElementById: (id) => (id === 'console-lines' ? fakeConsoleEl : null) };
  W.iaConsoleClear();
  global.document = prevDoc;
  ok(removedLines.length === 2 && !wipedAll,
    'iaConsoleClear solo borra .ia-line (no #cv/#live-cv)');

  console.log(`\nIA offline: ${pass} PASS, ${fail} FAIL`);
  process.exitCode = fail ? 1 : 0;
}
main().catch((e) => { console.error(e); process.exitCode = 1; });
