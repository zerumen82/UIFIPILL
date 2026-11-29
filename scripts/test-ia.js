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

  console.log(`\nIA offline: ${pass} PASS, ${fail} FAIL`);
  process.exitCode = fail ? 1 : 0;
}
main().catch((e) => { console.error(e); process.exitCode = 1; });
