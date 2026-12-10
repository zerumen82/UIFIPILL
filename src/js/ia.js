// ── IA (Ollama) — módulo extraído de app.js ──────────────────────────────
const $ = (id) => document.getElementById(id);
const log = (...a) => (window.log ? window.log(...a) : console.log(...a));

// Panel IA (orquestación): estado + plan visibles en la vista central del tab Ataque.
window.setIaStatus = function (m) {
  if (window.log) window.log('[IA] ' + m, 'info');
};
window.setIaPlan = function (m) {
  if (m && window.log) window.log('[IA-PLAN] ' + m, 'info');
};
window.resetIaPanel = function () {
  window.setIaStatus('Lista para atacar.');
  window.setIaPlan('');
};

// Puerta de confirmación de la IA — DECISIÓN DEL USUARIO 2026-11-27:
// SIN confirmaciones. La IA ejecuta los pasos directamente (se siguen logueando
// con [IA-CONFIRM] para que el paso quede registrado). La lista blanca y la
// validación de argumentos SIGUEN ACTIVAS: el modelo no puede inventar comandos
// ni pasar parámetros peligrosos al hardware.
window._iaMode = false;
window._iaCancel = false;
window.IA_CONFIG = window.IA_CONFIG || { maxSteps: 12, ollamaTimeoutMs: 125000, ollamaChatTimeoutMs: 60000, deauthCount: 8, deauthReason: 7, deauthDelayMs: 100, targetedDeauthCount: 5, durationSeconds: 60, captureSeconds: 15, usbRxSeconds: 15, usbRxMaxSeconds: 120, detectClientsSeconds: 12, pmkidChannel: 11, triggerSeconds: 15, generateLimit: 400, reasonDefault: 7, confirm: false, restoreOnExit: true, autoPrepareTx: true, prepareTimeoutSecs: 30 };
window._iaConsoleTools = false;
window.iaConfirm = function (msg) {
  window._attackAwaitingConfirm = false; // nunca hay modal esperando
  if (window.log) window.log('[IA-CONFIRM] ' + msg + ' → AUTO (sin confirmación).', 'warn');
  return Promise.resolve(true);
};
// confirmación simplificada: sin modal; ver iaConfirm


// ── IA real: sondeo de Ollama al cargar ──────────────────────────────────────
(async () => {
  // Config única (spec/01): el backend expone config/lab.json.
  try {
    const cfg = await window.__invoke('get_lab_config');
    if (cfg && cfg.ia && typeof cfg.ia === 'object') {
      window.IA_CONFIG = Object.assign({}, window.IA_CONFIG || {}, cfg.ia);
    }
  } catch (e) { /* fallback: valores por defecto de IA_CONFIG */ }
  try {
    const st = await window.__invoke('ollama_check');
    const sel = document.getElementById('ia-model');
    if (st && st.available) {
      const m = (st.models && st.models.length) ? st.models[0] : 'sin modelos';
      window.setIaStatus('IA: Ollama disponible (' + m + '). Lista para atacar.');
      window.setIaPlan('Modelos: ' + ((st.models || []).join(', ') || '—'));
      if (sel && st.models && st.models.length) {
        sel.innerHTML = st.models.map(x => '<option value="' + x + '">' + x + '</option>').join('');
      }
    } else {
      window.setIaStatus('IA: Ollama no disponible — orquestador determinista.');
      window.setIaPlan('Instala Ollama (localhost:11434) para IA real.');
    }
  } catch (e) {
    window.setIaStatus('IA: error al verificar Ollama.');
  }
})();
window.iaConsult = async function () {
  const resp = document.getElementById('ia-response');
  if (resp) { resp.style.display = 'block'; resp.textContent = 'Consultando IA…'; }
  window.setIaStatus('IA: consultando modelo…');
  const bssid = (window.getSelectedBssid && window.getSelectedBssid()) || '';
  const ssid = (document.getElementById('simple-target-label')?.textContent || '').replace('Objetivo: ', '');
  const prompt = 'Eres un asistente de seguridad WiFi (redes propias o autorizadas). Objetivo: SSID=' + (ssid || '?') + ', BSSID=' + (bssid || '?') + '. Propón la secuencia de pasos (handshake/PMKID/crack/keygen/WPS) más adecuada y qué herramienta usar en cada paso. Responde en español, conciso.';
  try {
    const r = await window.__invoke('ollama_chat', { prompt, model: null });
    if (r && r.success) {
      if (resp) resp.textContent = r.response;
      window.setIaStatus('IA: respuesta recibida.');
      window.setIaPlan('Plan propuesto por el modelo.');
    } else {
      if (resp) resp.textContent = 'Error: ' + (r?.error || 'sin respuesta');
      window.setIaStatus('IA: error al consultar.');
    }
  } catch (e) {
    if (resp) resp.textContent = 'Error: ' + e;
    window.setIaStatus('IA: error al consultar.');
  }
};
// ── IA real: dispatcher de herramientas (tool-calling, E0-18) ───────────────
// Lista blanca centralizada. El backend ofrece exactamente estas herramientas;
// cualquier cosa que invente el modelo se rechaza ANTES de tocar el hardware.
const IA_TOOL_SPECS = {
  scan_networks:   { cmd: 'scan_wifi',        args: () => ({}) },
  profile_target:  { cmd: 'profile_target',   args: a => ({ bssid: a.bssid }) },
  keygen_detect:   { cmd: 'keygen_detect',    args: a => ({ ssid: a.ssid }) },
  detect_adapters: { cmd: 'detect_adapters',  args: () => ({}) },
  activate_monitor:{ cmd: 'activate_monitor', args: a => ({ ifaceGuid: a.iface_guid, channel: a.channel || null }) },
  capture_packets: { cmd: 'native_capture',   args: a => ({ ifaceGuid: a.iface_guid, durationSecs: a.duration_seconds || ((window.IA_CONFIG && window.IA_CONFIG.durationSeconds) || 60) }) },
  convert_pcap:    { cmd: 'pcap_to_22000',    args: a => ({ pcapPath: a.pcap_path }) },
  inspect_hash:    { cmd: 'inspect_hash',     args: a => ({ hashPath: a.hash_path }) },
  crack_hash:      { cmd: 'crack_plan_run_bg',args: a => ({ hashFile: a.hash_file, ssid: a.ssid || '', bssid: a.bssid || '', externalGenerator: null }) },
  restore_managed: { cmd: 'restore_managed',  args: a => ({ ifaceGuid: a.iface_guid }) },
  deauth_burst:    { cmd: 'usb_raw_deauth',   args: a => ({ bssid: a.bssid, channel: a.channel, target_mac: a.target_mac || null, count: (a.count != null ? a.count : (a.target_mac ? ((window.IA_CONFIG && window.IA_CONFIG.targetedDeauthCount) || 5) : ((window.IA_CONFIG && window.IA_CONFIG.deauthCount) || 8))), reason: (a.reason != null ? a.reason : ((window.IA_CONFIG && (window.IA_CONFIG.deauthReason != null ? window.IA_CONFIG.deauthReason : window.IA_CONFIG.reasonDefault)) || 7)), delay_ms: (a.delay_ms != null ? a.delay_ms : ((window.IA_CONFIG && window.IA_CONFIG.deauthDelayMs) || 100)) }) },
  detect_clients:  { cmd: 'detect_clients',   args: a => ({ ifaceGuid: a.iface_guid, bssid: a.bssid, durationSecs: a.duration_seconds || ((window.IA_CONFIG && window.IA_CONFIG.detectClientsSeconds) || 12) }) },
  generate_dictionary: { cmd: 'generate_dictionary', args: a => ({ ssid: a.ssid || '', bssid: a.bssid || '', hints: a.hints || '' }) },
  generate_dictionary_ai: { cmd: 'generate_dictionary_ai', args: a => ({ ssid: a.ssid || '', bssid: a.bssid || '', hints: a.hints || '', limit: a.limit || ((window.IA_CONFIG && window.IA_CONFIG.generateLimit) || 400) }) },
  // RETIRADO 2026-12-03: `trigger_handshake` (wifi_probe_trigger) fabricaba un
  // cliente con clave inventada → su M2 no es crackeable. Nunca estuvo en el
  // catálogo del backend, así que el modelo no podía proponerlo. Se elimina de
  // la lista blanca para que tampoco pueda ejecutarse por nombre.
  pmkid_probe:        { cmd: 'usb_raw_assoc', experimental: true, note: 'provocar PMKID; verifica material real', args: a => ({ ssid: a.ssid, bssid: a.bssid, channel: a.channel || ((window.IA_CONFIG && window.IA_CONFIG.pmkidChannel) || 11) }) },
  // AIC8800D80: única vía RF MEDIDA con esta antena (deauth + EAPOL + .22000 +
  // hashcat por WinUSB, 2026-12-03). NO tiene monitor (0 tramas, medido
  // 2026-11-27). Los argumentos al invoke van en camelCase (regla del proyecto):
  // Tauri v2 los convierte a los snake_case de Rust.
  aic_handshake:      { cmd: 'aic_handshake', args: a => ({ bssid: a.bssid, freq: (a.freq || (window.channelToFreqMhz ? window.channelToFreqMhz(a.channel) : null)), ssid: a.ssid, client: a.client || null, count: (a.count != null ? a.count : 8), scanSecs: (a.scan_secs != null ? a.scan_secs : (a.scanSecs != null ? a.scanSecs : 10)), observeSecs: (a.observe_secs != null ? a.observe_secs : (a.observeSecs != null ? a.observeSecs : 15)) }) },
  aic_deauth:         { cmd: 'aic_deauth', args: a => ({ bssid: a.bssid, freq: (a.freq || (window.channelToFreqMhz ? window.channelToFreqMhz(a.channel) : null)), client: a.client, floodSecs: (a.flood_secs != null ? a.flood_secs : (a.floodSecs != null ? a.floodSecs : 10)), reason: (a.reason != null ? a.reason : 1), tailSecs: (a.tail_secs != null ? a.tail_secs : (a.tailSecs != null ? a.tailSecs : 10)) }) },
  aic_scan_clients:   { cmd: 'aic_scan_clients', args: a => ({ bssid: a.bssid, freq: (a.freq || (window.channelToFreqMhz ? window.channelToFreqMhz(a.channel) : null)), scanSecs: (a.scan_secs != null ? a.scan_secs : (a.scanSecs != null ? a.scanSecs : 8)), observeSecs: (a.observe_secs != null ? a.observe_secs : (a.observeSecs != null ? a.observeSecs : 2)) }) },
  // P0 (2026-11-26): diagnóstico reactivo — herramientas de SOLO LECTURA (salvo rx).
  verify_channel_rf:  { cmd: 'verify_channel_rf', args: a => ({ guid: a.guid, secs: a.secs || 3, bssid: a.bssid }) },
  usb_raw_status:     { cmd: 'usb_raw_status', args: () => ({}) },
  usb_raw_rx:         { cmd: 'usb_raw_rx', args: a => ({ durationSecs: (a.duration_secs != null ? a.duration_secs : (a.durationSecs != null ? a.durationSecs : ((window.IA_CONFIG && window.IA_CONFIG.usbRxSeconds) || 15))) }) },
  convert_ethernet_eapol: { cmd: 'convert_ethernet_eapol', args: a => ({ pcapPath: (a.pcap_path || a.pcapPath), ssid: a.ssid, bssid: a.bssid }) },
};

window.iaValidateTool = function (name, args) {
  // --- Anti-inyección / prototype pollution ---------------------------------
  if (typeof name !== 'string') return { ok: false, error: 'Nombre de herramienta inválido' };
  name = name.trim();
  // Lista blanca con comprobación de propiedad PROPIA (no __proto__/constructor).
  if (!Object.prototype.hasOwnProperty.call(IA_TOOL_SPECS, name)) {
    return { ok: false, error: 'Herramienta no permitida: ' + name };
  }
  const spec = IA_TOOL_SPECS[name];
  if (args !== null && (typeof args !== 'object' || Array.isArray(args))) {
    return { ok: false, error: 'Argumentos inválidos (se espera objeto JSON)' };
  }
  const raw = args || {};
  // Rechaza claves peligrosas y de prototipo; sanitiza recursivamente.
  const BADKEYS = { __proto__: 1, constructor: 1, prototype: 1 };
  const clean = (v, depth) => {
    if (depth > 6) throw new Error('profundidad');
    if (v == null) return v;
    if (typeof v === 'number') { if (!isFinite(v)) throw new Error('número no finito'); return v; }
    if (typeof v === 'boolean') return v;
    if (typeof v === 'string') {
      if (v.length > 4096) throw new Error('string demasiado largo');
      if (/[\x00-\x08\x0b\x0c\x0e-\x1f]/.test(v)) throw new Error('caracteres de control');
      return v;
    }
    if (Array.isArray(v)) return v.slice(0, 256).map(x => clean(x, depth + 1));
    if (typeof v === 'object') {
      const o = {};
      for (const k of Object.keys(v)) {
        if (BADKEYS[k]) throw new Error('clave prohibida: ' + k);
        o[k] = clean(v[k], depth + 1);
      }
      return o;
    }
    throw new Error('tipo no permitido');
  };
  let a;
  try { a = clean(raw, 0); } catch (e) { return { ok: false, error: 'Argumento inseguro: ' + e.message }; }
  const str = (v) => (v == null ? '' : String(v)).trim();
  const reBssid = /^([0-9a-fA-F]{2}:){5}[0-9a-fA-F]{2}$/;
  const reGuid = /^\{?[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\}?$/;
  const pathOk = (v) => typeof v === 'string' && v.length > 0 && v.length < 600 &&
    /\.(pcap|pcapng|22000)$/i.test(v) && !/[\x00-\x1f;|`]/.test(v) && !/\.\.[\\/]/.test(v) &&
    // El modelo rellena rutas de ejemplo: NO son archivos reales.
    !/(^|[/\\])path(to)?([/\\]|$)|placeholder|\/path\/to|SAMPLE/i.test(v);
  if (name === 'generate_dictionary' || name === 'generate_dictionary_ai') {
    if (!String(a.ssid || '').trim() && !String(a.bssid || '').trim()) return { ok: false, error: 'SSID o BSSID requerido' };
    if (String(a.ssid || '').length > 64 || String(a.bssid || '').length > 32 || String(a.hints || '').length > 300) return { ok: false, error: 'Parámetro demasiado largo' };
    if (name === 'generate_dictionary_ai' && a.limit != null && (!Number.isInteger(a.limit) || a.limit < 10 || a.limit > 2000)) return { ok: false, error: 'Límite de candidatas fuera de rango (10..2000)' };
  }
  if (name === 'pmkid_probe') {
    if (!String(a.ssid || '').trim()) return { ok: false, error: 'SSID requerido para provocar PMKID' };
    if (!reBssid.test(a.bssid || '')) return { ok: false, error: 'BSSID inválido' };
    if (a.channel != null && (!Number.isInteger(a.channel) || a.channel < 1 || a.channel > 14)) return { ok: false, error: 'Canal inválido' };
  }
  // AIC8800D80 (WinUSB): trabaja con FRECUENCIA real (MHz), no con canal.
  if (name === 'aic_handshake' || name === 'aic_deauth' || name === 'aic_scan_clients') {
    if (!reBssid.test(a.bssid || '')) return { ok: false, error: 'BSSID inválido' };
    const freq = Number(a.freq);
    if (!Number.isInteger(freq) || freq < 2412 || freq > 5865) return { ok: false, error: 'Frecuencia inválida (2412..5865 MHz)' };
    if (name === 'aic_handshake' && (typeof a.ssid !== 'string' || !a.ssid.trim() || a.ssid.length > 64)) return { ok: false, error: 'SSID requerido (≤64)' };
    if ((name === 'aic_handshake' || name === 'aic_deauth') && a.client && !reBssid.test(a.client)) return { ok: false, error: 'MAC de cliente inválida' };
    if (name === 'aic_deauth') {
      if (!reBssid.test(a.client || '')) return { ok: false, error: 'Cliente requerido para aic_deauth' };
      if (/^ff:ff:ff:ff:ff:ff$/i.test(a.client || '')) return { ok: false, error: 'aic_deauth no permite broadcast ciego (cliente real requerido)' };
      if (a.flood_secs != null && (!Number.isInteger(a.flood_secs) || a.flood_secs < 1 || a.flood_secs > 60)) return { ok: false, error: 'flood_secs fuera de rango (1..60)' };
      if (a.reason != null && (!Number.isInteger(a.reason) || a.reason < 1 || a.reason > 255)) return { ok: false, error: 'reason fuera de rango (1..255)' };
      if (a.tail_secs != null && (!Number.isInteger(a.tail_secs) || a.tail_secs < 0 || a.tail_secs > 60)) return { ok: false, error: 'tail_secs fuera de rango (0..60)' };
    }
    if (name === 'aic_handshake' && a.count != null && (!Number.isInteger(a.count) || a.count < 1 || a.count > 30)) return { ok: false, error: 'count fuera de rango (1..30)' };
    if ((name === 'aic_handshake' || name === 'aic_scan_clients') && a.scan_secs != null && (!Number.isInteger(a.scan_secs) || a.scan_secs < 1 || a.scan_secs > 60)) return { ok: false, error: 'scan_secs fuera de rango (1..60)' };
    if ((name === 'aic_handshake' || name === 'aic_scan_clients') && a.observe_secs != null && (!Number.isInteger(a.observe_secs) || a.observe_secs < 0 || a.observe_secs > 60)) return { ok: false, error: 'observe_secs fuera de rango (0..60)' };
  }
  if ((name === 'profile_target' || name === 'deauth_burst') && !reBssid.test(a.bssid || '')) return { ok: false, error: 'BSSID inválido' };
  if (name === 'deauth_burst') {
    if (!Number.isInteger(a.channel) || a.channel < 1 || a.channel > 14) return { ok: false, error: 'Canal inválido (1..14)' };
    if (a.target_mac && !reBssid.test(a.target_mac)) return { ok: false, error: 'MAC de cliente inválida' };
    // MEJORA: validar count/reason/delay en cliente (el backend también lo hace).
    if (a.count != null && (!Number.isInteger(a.count) || a.count < 1 || a.count > 500)) return { ok: false, error: 'count fuera de rango (1..500)' };
    if (a.reason != null && (!Number.isInteger(a.reason) || a.reason < 1 || a.reason > 255)) return { ok: false, error: 'reason fuera de rango (1..255)' };
    if (a.delay_ms != null && (!Number.isInteger(a.delay_ms) || a.delay_ms < 20 || a.delay_ms > 1000)) return { ok: false, error: 'delay_ms fuera de rango (20..1000)' };
  }
  if ((name === 'keygen_detect') && (typeof a.ssid !== 'string' || a.ssid.length > 32 || /[\x00-\x1f]/.test(a.ssid))) return { ok: false, error: 'SSID inválido' };
  if (name === 'detect_clients') {
    if (!reGuid.test(a.iface_guid || '')) return { ok: false, error: 'GUID de interfaz inválido' };
    if (!reBssid.test(a.bssid || '')) return { ok: false, error: 'BSSID inválido' };
    if (a.duration_seconds != null && (!Number.isInteger(a.duration_seconds) || a.duration_seconds < 5 || a.duration_seconds > 60)) return { ok: false, error: 'Duración fuera de rango (5..60)' };
  }
  if (name === 'activate_monitor' || name === 'capture_packets' || name === 'restore_managed') {
    if (!reGuid.test(a.iface_guid || '')) return { ok: false, error: 'GUID de interfaz inválido' };
  }
  if (name === 'activate_monitor' && a.channel != null && (!Number.isInteger(a.channel) || a.channel < 1 || a.channel > 165)) return { ok: false, error: 'Canal fuera de rango' };
  if (name === 'capture_packets' && a.duration_seconds != null && (!Number.isInteger(a.duration_seconds) || a.duration_seconds < 1 || a.duration_seconds > 300)) return { ok: false, error: 'Duración fuera de rango (1..300)' };
  if (name === 'verify_channel_rf') {
    if (!reGuid.test(a.guid || '')) return { ok: false, error: 'GUID de interfaz inválido' };
    if (!reBssid.test(a.bssid || '')) return { ok: false, error: 'BSSID inválido' };
    if (a.secs != null && (!Number.isInteger(a.secs) || a.secs < 2 || a.secs > 10)) return { ok: false, error: 'Segundos fuera de rango (2..10)' };
  }
  if (name === 'usb_raw_rx') {
    const d = (a.duration_secs != null ? a.duration_secs : a.durationSecs);
    if (d != null && (!Number.isInteger(d) || d < 5 || d > 120)) return { ok: false, error: 'Duración RX fuera de rango (5..120)' };
  }
  if (name === 'convert_ethernet_eapol') {
    if (!pathOk(a.pcap_path || a.pcapPath)) return { ok: false, error: 'Ruta pcap inválida' };
    if (typeof a.ssid !== 'string' || !a.ssid.length || a.ssid.length > 64) return { ok: false, error: 'SSID inválido' };
    if (!reBssid.test(a.bssid || '')) return { ok: false, error: 'BSSID inválido' };
  }
  if (name === 'convert_pcap' && !pathOk(a.pcap_path)) return { ok: false, error: 'Ruta pcap inválida' };
  if (name === 'inspect_hash' && !pathOk(a.hash_path)) return { ok: false, error: 'Ruta .22000 inválida' };
  if (name === 'crack_hash') {
    if (!pathOk(a.hash_file)) return { ok: false, error: 'Ruta .22000 inválida' };
    if (a.ssid != null && (typeof a.ssid !== 'string' || a.ssid.length > 32)) return { ok: false, error: 'SSID inválido' };
    if (a.bssid != null && !reBssid.test(a.bssid)) return { ok: false, error: 'BSSID inválido' };
  }
  return { ok: true, cmd: spec.cmd, invokeArgs: spec.args(a), experimental: !!spec.experimental, note: spec.note || null };
};

window.iaExecuteTool = async function (name, args) {
  const v = window.iaValidateTool(name, args);
  if (!v.ok) throw new Error(v.error);
  // D-19 (defensa en profundidad): Modo IA NO puede evitar el registro de
  // objetivo. No se confía en el texto del modelo ni en su objetivo inventado.
  const raw = args || {};
  const TX_WITH_TARGET = { aic_handshake: true, aic_deauth: true, deauth_burst: true };
  if (TX_WITH_TARGET[name]) {
    const bssid = String(raw.bssid || '').trim().toUpperCase();
    let ssid = String(raw.ssid || raw.target_ssid || '').trim();
    if (!ssid && typeof lastNets !== 'undefined' && Array.isArray(lastNets)) {
      const n = lastNets.find(x => String(x.bssid || '').toUpperCase() === bssid);
      ssid = (n && n.ssid) || '';
    }
    if (!ssid) ssid = String(raw.ssid || '').trim();
    if (!ssid && document && document.getElementById) {
      const el = document.getElementById('aic-ssid') || document.getElementById('ultra-ssid');
      ssid = ((el && el.value) || '').trim();
    }
    if (!ssid && window._profile && String(window._profile.bssid || '').toUpperCase() === bssid) ssid = window._profile.ssid || '';
    const channel = parseInt(raw.channel || raw.ch || raw.chNumber, 10) || 0;
    const freq = parseInt(raw.freq || raw.freqMhz || raw.frequency, 10) || (window.channelToFreqMhz && channel ? window.channelToFreqMhz(channel) : 0);
    if (typeof window.ensureAttackTargetAuthorized !== 'function') throw new Error('registro de objetivo no disponible');
    const authorized = await window.ensureAttackTargetAuthorized({ bssid, ssid, channel, freq, source: 'ia.' + name });
    if (!authorized) throw new Error('bloqueado: objetivo sin BSSID válido');
  }
  return await window.__invoke(v.cmd, v.invokeArgs);
};

// Reemplaza iaConsult para usar tool-calling
window.iaConsult = async function () {
  const resp = document.getElementById('ia-response');
  if (resp) { resp.style.display = 'block'; resp.textContent = 'Consultando IA (tool-calling)…'; }
  window.setIaStatus('IA: consultando modelo…');
  const bssid = (window.getSelectedBssid && window.getSelectedBssid()) || '';
  const ssid = (document.getElementById('simple-target-label')?.textContent || '').replace('Objetivo: ', '');
  const prompt = 'Eres un asistente de seguridad WiFi (redes propias o autorizadas). Objetivo: SSID=' + (ssid || '?') + ', BSSID=' + (bssid || '?') + '. Propón y ejecuta la secuencia de pasos más adecuada usando las herramientas disponibles. Responde en español.';
  try {
    const modelSel = document.getElementById('ia-model');
    const model = (modelSel && modelSel.value) ? modelSel.value : null;
    const r = await window.iaOllamaTools(prompt, model, ((window.IA_CONFIG && window.IA_CONFIG.ollamaTimeoutMs) || 125000));
    if (r && r.success) {
      let txt = r.response || '';
      if (r.tool_calls && r.tool_calls.length) {
        txt += '\n\nHerramientas propuestas:\n' + r.tool_calls.map(t => '- ' + t.name + ' ' + JSON.stringify(t.arguments)).join('\n');
        if (resp) resp.textContent = txt;
        window.setIaStatus('IA: ' + r.tool_calls.length + ' herramienta(s) propuesta(s).');
        window.setIaPlan('Ejecutando automáticamente (sin confirmación).');
        await window.runToolLoop(r.tool_calls, { source: 'iaConsult' });
        window.setIaStatus('IA: ciclo completado.');
      } else {
        if (resp) resp.textContent = txt || '(sin respuesta)';
        window.setIaStatus('IA: respuesta recibida.');
      }
    } else {
      if (resp) resp.textContent = 'Error: ' + (r?.error || 'sin respuesta');
      window.setIaStatus('IA: error al consultar.');
    }
  } catch (e) {
    if (resp) resp.textContent = 'Error: ' + e;
    window.setIaStatus('IA: error al consultar.');
  }
};
// -- Consola real: terminal interactiva donde la IA habla --
window.__iaConsoleLines = [];
window.iaConsoleLog = function (text, who) {
  who = who || "ia";
  window.__iaConsoleLines.push({ text: String(text), who: who });
  var el = document.getElementById("console-lines");
  if (!el) return;
  var div = document.createElement("div");
  div.className = "ia-line " + who;
  div.textContent = String(text);
  el.appendChild(div);
  var term = document.getElementById("console-lines");
  if (term) term.scrollTop = term.scrollHeight;
};
window.iaConsoleClear = function () {
  window.__iaConsoleLines = [];
  var el = document.getElementById("console-lines");
  if (!el) return;
  // Borra SOLO las líneas de IA. Antes hacía `el.textContent = ""`, que
  // eliminaba también #live-cv y #cv: tras «Limpiar» el log dejaba de pintarse
  // para siempre (bug medido).
  var lines = el.querySelectorAll(".ia-line");
  for (var i = 0; i < lines.length; i++) lines[i].remove();
};
window.clearIaConsole = function () { window.iaConsoleClear(); };

// E0-19: la Consola ejecuta las herramientas que propone el modelo; antes
// descartaba `tool_calls` y caía en ollama_chat (de ahí las respuestas de
// «no puedo usar herramientas de ataque»). Mismo contexto y prompt
// estricto que el botón en Modo IA.
// E0-23: inyectar las lecciones recordadas en el prompt (si hay memoria).
window.iaMemoryContext = async function () {
  try {
    const notes = await window.__invoke('ia_memory_list');
    if (!Array.isArray(notes) || !notes.length) return '';
    return '\nLecciones recordadas (memoria local):\n' + notes.slice(0, 8)
      .map(n => '- ' + n.key + ': ' + n.value).join('\n');
  } catch (e) { return ''; }
};

window.iaConsoleAsk = async function (q) {
  var text = String(q || '').trim();
  var strict = [
    'Eres el orquestador de herramientas de seguridad WiFi (redes propias o autorizadas).',
    'RESPONDE SOLO con bloques <tool_call>{"name":"nombre","arguments":{...}}</tool_call>, uno por herramienta, sin texto ni numeración.',
    'Herramientas: scan_networks, detect_adapters, profile_target, activate_monitor, capture_packets, convert_pcap, inspect_hash, crack_hash, restore_managed, verify_channel_rf, detect_clients, deauth_burst, aic_handshake, aic_scan_clients, aic_deauth.',
    'Plan sugerido: scan_networks y detect_adapters; si el usuario pide atacar, añade profile_target, verify_channel_rf, detect_clients, deauth_burst (solo con clientes reales), capture_packets (60s), convert_pcap, inspect_hash, crack_hash y restore_managed.',
    'Con un AIC8800D80 (sin monitor) usa aic_handshake: deauth + captura EAPOL + .22000 en un solo paso por WinUSB; el crack lo hace luego el plan dirigido. NO uses trigger_handshake (retirado).',
    'Petición del usuario: ' + text
  ].join('\n') + await window.iaMemoryContext();
  var reply = '';
  try {
    var st = await window.__invoke('ollama_check');
    if (st && st.available) {
      var t = await window.__invoke('ollama_tools', { prompt: strict, model: null });
      var calls = (t && t.tool_calls) || [];
      // Si el modelo se queda mudo ante una petición de acción, el orquestador
      // local actúa igualmente (scan + adaptadores) y lo dice en el log.
      if (!calls.length && /\b(escan|scan|atac|attack|captur|analiz|perfil|detect|busca)\b/i.test(text)) {
        calls = [{ name: 'scan_networks', arguments: {} }, { name: 'detect_adapters', arguments: {} }];
        if (window.log) window.log('[Consola] El modelo no propuso herramientas; orquestador mínimo local (scan + adaptadores).', 'warn');
      }
      if (calls.length) {
        window._iaConsoleTools = true;
        var lines = [];
        var lastPcap = null, lastHash = null;
        try {
          for (var i = 0; i < Math.min(calls.length, (window.IA_MAX_STEPS || 12)); i++) {
            var tc = calls[i] || {};
            var name = String(tc.name || '');
            var args = (tc.arguments && typeof tc.arguments === 'object') ? tc.arguments : {};
            if (name === 'convert_pcap' && lastPcap) args.pcap_path = lastPcap;
            if (name === 'inspect_hash' && lastHash) args.hash_path = lastHash;
            if (name === 'crack_hash' && lastHash) args.hash_file = lastHash;
            var v = window.iaValidateTool(name, args);
            if (!v.ok) { lines.push('✗ ' + name + ': ' + v.error); continue; }
            var ok = await window.iaConfirm('Consola → ' + name + '\nArgumentos: ' + JSON.stringify(args));
            if (!ok) { lines.push('Cancelado por el usuario en ' + name); break; }
            try {
              var res = await window.iaExecuteTool(name, args);
              // Sin fakes: un resuelto con success:false es ✗, no ✓ (misma
              // corrección que runToolLoop, revisión profunda 2026-12-10).
              lines.push(((res && res.success === false) ? '✗ ' : '✓ ') + name + ' → ' + JSON.stringify(res).slice(0, 300));
              var out = res && res.output_file;
              if (typeof out === 'string' && out) {
                if (/\.22000$/i.test(out)) lastHash = out;
                else if (/\.pcap(ng)?$/i.test(out)) lastPcap = out;
              }
            } catch (e) { lines.push('✗ ' + name + ': ' + e); }
          }
        } finally { window._iaConsoleTools = false; }
        return lines.join('\n') || 'Sin resultados.';
      }
      if (t && t.response) reply = String(t.response).trim();
      else if (t && t.error) reply = 'Error de la IA: ' + t.error;
    }
  } catch (e) {}
  if (!reply) {
    try {
      var r = await window.__invoke('ollama_chat', {
        prompt: 'Contexto: seguridad WiFi, redes propias o autorizadas. Responde en español, conciso.\n\n' + text,
        model: null
      });
      if (r && r.success) reply = (r.response || '').trim();
      else if (r && r.error) reply = 'Error de la IA: ' + r.error;
    } catch (e) {}
  }
  if (!reply) reply = 'IA no disponible (Ollama en localhost:11434).';
  return reply;
};

window.iaConsoleAskCommand = async function (q) {
  var cmd = String(q || '').trim().toLowerCase();
  if (cmd === 'ayuda' || cmd === 'help') return 'Comandos: escanear | atacar | handshake aic | estado | diccionario | ayuda. O pide algo con herramientas (p. ej. «usa las tools para atacar»).';
  if (/^(recuerda|aprende|guarda)/.test(cmd)) {
    var val = String(q || '').replace(/^(recuerda|aprende|guarda)\s*/i, '').trim();
    if (!val) return 'Dime qué quieres que recuerde: «recuerda usar PMKID primero».';
    try {
      var r = await window.__invoke('ia_memory_add', { key: 'leccion', value: val });
      return (r && r.message) || 'Memoria actualizada.';
    } catch (e) { return 'No se pudo guardar en memoria: ' + e; }
  }
  if (/^(qué sabes|que sabes|memoria|notas)/.test(cmd)) {
    try {
      var ns = await window.__invoke('ia_memory_list');
      if (!ns || !ns.length) return 'Todavía no he aprendido nada. Usa «recuerda …».';
      return ns.map(function (n) { return '• ' + n.key + ': ' + n.value; }).join('\n');
    } catch (e) { return 'No se pudo leer la memoria: ' + e; }
  }
  if (/^(aic|handshake aic|aic.?handshake|handshake r[aá]pido)/.test(cmd)) {
    var bA = (window.getSelectedBssid && window.getSelectedBssid()) || (document.getElementById('attack-bssid') || {}).value || '';
    var sA = (document.getElementById('simple-target-label')?.textContent || '').replace('Objetivo: ', '');
    var chA = (window.selectedChannel && window.selectedChannel()) || 0;
    if (!bA || !sA || !chA) return 'Selecciona la red en Escanear (BSSID, SSID y canal) para el handshake AIC de 1 paso.';
    if (typeof window.runAicHandshake !== 'function') return 'Handshake AIC no disponible en esta versión.';
    try { var rA = await window.runAicHandshake({ bssid: bA, ssid: sA, channel: chA }); return (rA && rA.message) || JSON.stringify(rA); }
    catch (e) { return 'Handshake AIC falló: ' + e; }
  }
  if (/^(pmkid|provocar pmkid)/.test(cmd)) {
    var b = (window.getSelectedBssid && window.getSelectedBssid()) || (document.getElementById('attack-bssid') || {}).value || '';
    var s = (document.getElementById('simple-target-label')?.textContent || '').replace('Objetivo: ', '');
    if (!b || !s) return 'Selecciona primero una red objetivo.';
    try { var r = await window.iaPmkidProbe({ ssid: s, bssid: b, channel: null }); return (r && r.message) || JSON.stringify(r); }
    catch (e) { return 'pmkid_probe falló: ' + e; }
  }
  if (/^(gatillo|trigger|auto.?gatillo)/.test(cmd)) {
    return 'El «gatillo» de cliente falso está RETIRADO: fabricaba un M2 con clave inventada (no crackeable). ' +
      'Usa «handshake aic» (AIC8800D80: deauth + EAPOL + .22000 en 1 paso y crack con el plan) o «atacar» con un cliente real detectado.';
  }
  if (/^(diccionario.?ia|wordlist.?ia|diccionario con ia|genera diccionario.?ia)/.test(cmd)) {
    var bssid = (window.getSelectedBssid && window.getSelectedBssid()) || (document.getElementById('attack-bssid') || {}).value || '';
    var label = (document.getElementById('simple-target-label')?.textContent || '').replace('Objetivo: ', '');
    try {
      var d = await window.iaExecuteTool('generate_dictionary_ai', { ssid: label, bssid: bssid, hints: q, limit: 400 });
      return (d && d.message) || ('Diccionario IA: ' + JSON.stringify(d));
    } catch (e) { return 'No se pudo crear el diccionario con IA: ' + e; }
  }
  if (/^(cazar todas|cazar todas las redes|caza todas|hunt all|buscar todas)/.test(cmd)) {
    try {
      if (typeof window.huntAllNetworks !== 'function') return 'Cazador masivo no disponible en esta versión.';
      const r = await window.huntAllNetworks();
      return '[cazador-masivo] ' + (r && r.total || 0) + ' redes · ' + (r && r.captured || 0) +
        ' con material · ' + (r && r.failed || 0) + ' sin material.';
    } catch (e) { return 'Cazador masivo falló: ' + e; }
  }
  if (/^(diccionario|wordlist|genera diccionario)/.test(cmd)) {
    var bssid = (window.getSelectedBssid && window.getSelectedBssid()) || (document.getElementById('attack-bssid') || {}).value || '';
    var label = (document.getElementById('simple-target-label')?.textContent || '').replace('Objetivo: ', '');
    try {
      var d = await window.iaExecuteTool('generate_dictionary', { ssid: label, bssid: bssid, hints: q });
      return (d && d.message) || ('Diccionario: ' + JSON.stringify(d));
    } catch (e) { return 'No se pudo crear el diccionario: ' + e; }
  }
  if (cmd === 'estado') {
    var busy = (typeof window.attackIsBusy === 'function') && window.attackIsBusy();
    return busy ? 'Hay un ataque en curso (lock activo).' : 'No hay ataque en curso (lock libre).';
  }
  if (cmd === 'escanear' || cmd === 'scan') {
    try { await window.doScan(); } catch (e) { return 'Fallo del escaneo: ' + e; }
    return 'Escaneo lanzado.';
  }
  // Intención de ataque en lenguaje natural: usar el pipeline IA validado
  // (E0-18), NO el chat y NO el ataque determinista.
  var attackIntent = /\b(atacar|ataca|atac|ataque|attack|crack|romper|hackear|hack|intrus)\b/i.test(cmd) ||
    /\b(usa|usar|utiliza|emplea)\b.{0,40}\b(tools|herramientas)\b/i.test(cmd);
  if (attackIntent) {
    try {
      if (window.setIaMode) window.setIaMode(true);
      if (window.iaAttack) await window.iaAttack();
      else await window.simpleAttack();
      return 'Modo IA lanzado desde la consola. Los pasos se ejecutan automáticamente (sin confirmación); revisa los logs.';
    } catch (e) { return 'Fallo al lanzar el ataque: ' + e; }
  }
  return window.iaConsoleAsk(q);
};

// entrada por Enter
(function () {
  var cin = document.getElementById("console-input");
  if (!cin) return;
  cin.addEventListener("keydown", async function (e) {
    if (e.key !== "Enter") return;
    e.preventDefault();
    var q = (cin.value || "").trim();
    cin.value = "";
    if (!q) return;
    window.iaConsoleLog("> " + q, "user");
    window.setIaStatus("IA: procesando consulta...");
    var ans;
    try { ans = await window.iaConsoleAskCommand(q); }
    catch (e2) { ans = "Error: " + e2; }
    window.iaConsoleLog("IA: " + ans, "ia");
    window.setIaStatus("IA: lista para atacar.");
  });
})();

// ===========================================================================
// MEJORA MODO IA (1.0.37): bucle de herramientas robusto, presupuesto, seguridad
// ---------------------------------------------------------------------------
// No añade comandos de backend; reutiliza ollama_* + la lista blanca IA_TOOL_SPECS.
// Mantiene la decisión del usuario 2026-11-27 (sin confirmación) PERO con
// validación estricta + log [IA] + presupuesto + honestidad de errores.
// ===========================================================================
window.IA_MAX_STEPS = (function () {
  if (typeof window.IA_MAX_STEPS === 'number' && window.IA_MAX_STEPS > 0) return window.IA_MAX_STEPS;
  try { if (typeof IA_MAX_STEPS === 'number' && IA_MAX_STEPS > 0) return IA_MAX_STEPS; } catch (e) {}
  return (window.IA_CONFIG && window.IA_CONFIG.maxSteps) || 12;
})();

window.withTimeout = function (promise, ms, label) {
  return new Promise((resolve, reject) => {
    const t = setTimeout(() => reject(new Error('timeout ' + (label || '') + ' (' + ms + 'ms)')), ms);
    Promise.resolve(promise).then(
      v => { clearTimeout(t); resolve(v); },
      e => { clearTimeout(t); reject(e); }
    );
  });
};

function _iaSafeJson(v) { try { return JSON.stringify(v); } catch (e) { return String(v); } }

function _iaSanitizeArgsShallow(args) {
  const o = {};
  if (!args || typeof args !== 'object' || Array.isArray(args)) return o;
  for (const k of Object.keys(args)) {
    if (k === '__proto__' || k === 'constructor' || k === 'prototype') continue;
    const v = args[k];
    if (v == null) { o[k] = v; continue; }
    if (typeof v === 'string') {
      o[k] = v.slice(0, 2048).replace(/[\x00-\x08\x0b\x0c\x0e-\x1f]/g, '');
    } else if (typeof v === 'number') { if (isFinite(v)) o[k] = v; }
    else if (typeof v === 'boolean') { o[k] = v; }
    else if (Array.isArray(v)) { o[k] = v.slice(0, 128); }
    else if (typeof v === 'object') { o[k] = v; }
  }
  return o;
}

// Ejecuta una lista de tool_calls del modelo con validación + presupuesto +
// sustitución de salidas reales (lastPcap/lastHash) + honestidad. NO inventa.
window.runToolLoop = async function (toolCalls, opts) {
  opts = opts || {};
  // `_iaCancelRequested` permite cancelar ANTES de que arranque el bucle
  // (bug medido por scripts/test-ia.js: al resetear `_iaCancel` aquí se
  // perdía la cancelación previa de window.iaCancel()).
  window._iaCancel = !!window._iaCancelRequested;
  window._iaCancelRequested = false;
  const maxSteps = opts.maxSteps || window.IA_MAX_STEPS || 12;
  const list = Array.isArray(toolCalls) ? toolCalls : [];
  const calls = list.slice(0, maxSteps);
  const lines = [];
  let lastPcap = null, lastHash = null;
  let ranMonitor = false, ranDeauth = false, executed = 0, rejected = 0, skipped = 0, failed = 0;

  if (list.length > calls.length) lines.push('… ' + (list.length - calls.length) + ' paso(s) descartado(s): presupuesto IA_MAX_STEPS=' + maxSteps);

  let ranMonitorLocal = false; let monitorGuid = null;
  for (let stepIdx = 0; stepIdx < calls.length; stepIdx++) {
    const tc = calls[stepIdx];
    if (window._iaCancel) { lines.push('✗ cancelado por el usuario'); break; }
    const name = (tc && typeof tc.name === 'string') ? tc.name.trim() : '';
    let args = (tc && tc.arguments && typeof tc.arguments === 'object' && !Array.isArray(tc.arguments)) ? tc.arguments : {};
    // P0-b: hook de enriquecimiento/omisión (iaAttack inyecta GUID/ctx y decide
    // qué pasos no tiene sentido ejecutar). null/false = omitir sin contar fallo.
    if (typeof opts.mapArgs === 'function') {
      const mapped = await opts.mapArgs(name, args, stepIdx, calls.length);
      if (mapped === null || mapped === false) { skipped++; continue; }
      if (mapped && typeof mapped === 'object') args = mapped;
    }
    args = _iaSanitizeArgsShallow(args);
    if (name === 'convert_pcap' && lastPcap && !args.pcap_path) args.pcap_path = lastPcap;
    if (name === 'inspect_hash' && lastHash && !args.hash_path) args.hash_path = lastHash;
    if (name === 'crack_hash' && lastHash && !args.hash_file) args.hash_file = lastHash;
    if (name === 'convert_pcap' && lastPcap) args.pcap_path = lastPcap;
    if (name === 'inspect_hash' && lastHash) args.hash_path = lastHash;
    if (name === 'crack_hash' && lastHash) args.hash_file = lastHash;

    const v = window.iaValidateTool(name, args);
    // 2026-12-03: las herramientas `experimental` (fabrican material no
    // crackeable o dependen de HW retirado) NO se ejecutan en un flujo
    // automático. Se omiten con nota honesta; el usuario puede lanzarlas a mano.
    if (v.ok && v.experimental && !opts.allowExperimental) {
      skipped++;
      lines.push('… ' + name + ' OMITIDO (experimental en modo automático: ' + (v.note || 'manual') + ')');
      if (window.log) window.log('[IA] ' + name + ' omitido: experimental en modo automático.', 'warn');
      continue;
    }
    if (!v.ok) { rejected++; lines.push('✗ ' + name + ': ' + v.error); if (window.log) window.log('[IA] ' + name + ': ' + v.error, 'warn'); continue; }
    const msg = (typeof opts.confirmMessage === 'function')
      ? await opts.confirmMessage(name, args, stepIdx, calls.length)
      : 'Ejecutar ' + name + ' ' + _iaSafeJson(v.invokeArgs);
    const ok = await window.iaConfirm(msg);
    if (!ok) { lines.push('Cancelado ' + name); if (window.log) window.log('[IA] ' + name + ' cancelado.', 'warn'); continue; }
    try {
      if (typeof opts.onProgress === 'function') opts.onProgress(stepIdx, calls.length, name);
      if (window.setIaStatus) window.setIaStatus('IA: ejecutando ' + name + '…');
      if (typeof opts.beforeExecute === 'function') await opts.beforeExecute(name, args, stepIdx, calls.length);
      const res = (typeof opts.execute === 'function')
        ? await opts.execute(name, args, stepIdx, calls.length)
        : await window.iaExecuteTool(name, args);
      // 2026-12-04: no contar como "✓ correcto" un tool que devolvio
      // success:false (p.ej. aic_handshake con "pcap vacío"). El ✓/nivel ok y
      // el contador `executed` reflejan el resultado REAL (regla 2, sin fakes).
      const okRes = !(res && res.success === false);
      if (okRes) executed++; else failed++;
      lines.push((okRes ? '✓ ' : '✗ ') + name + ' → ' + _iaSafeJson(res).slice(0, 300));
      if (window.log) window.log('[IA] ' + name + ' → ' + _iaSafeJson(res).slice(0, 300), okRes ? 'ok' : 'warn');
      const out = (res && (res.output_file || res.outputFile)) || (res && res.output && (res.output.output_file || res.output.outputFile)) || null;
      if (typeof out === 'string' && out) {
        if (/\.22000$/i.test(out)) lastHash = out;
        else if (/\.pcap(ng)?$/i.test(out)) lastPcap = out;
      }
      if (name === 'activate_monitor') { ranMonitor = true; ranMonitorLocal = true; monitorGuid = args.iface_guid || args.ifaceGuid || null; }
      if (name === 'deauth_burst') ranDeauth = true;
      if (typeof opts.onSuccess === 'function') await opts.onSuccess(name, res, args, stepIdx, calls.length);
    } catch (e) {
      rejected++;
      lines.push('✗ ' + name + ': ' + e);
      if (window.log) window.log('[IA] ' + name + ' error: ' + e, 'error');
      if (typeof opts.onError === 'function') { try { await opts.onError(name, e, args, stepIdx, calls.length); } catch (_) {} }
    }
  }
  if ((ranMonitor || ranMonitorLocal) && !calls.some(c => c && c.name === 'restore_managed')) {
    try { const guid = monitorGuid || ''; if (guid && (window.IA_CONFIG ? window.IA_CONFIG.restoreOnExit : true)) { const rr = await window.__invoke('restore_managed', { ifaceGuid: guid }); lines.push(((rr && rr.success === false) ? '✗ ' : '✓ ') + 'restore_managed (limpieza automática)' + ((rr && rr.success === false && rr.message) ? ': ' + rr.message : '')); } } catch (e) { lines.push('✗ restore_managed: ' + e); }
  }
  return { text: lines.join('\n') || 'Sin resultados.', lines: lines.join('\n'), lastPcap, lastHash, ranMonitor: ranMonitor || ranMonitorLocal, ranDeauth, executed, rejected, failed, skipped, cancelled: !!window._iaCancel };
};
window.iaCancel = function () { window._iaCancel = true; window._iaCancelRequested = true; window._simpleStop = true; window._autoStop = true; return true; };

// Reintento ligero con timeout para Ollama (sin tocar el backend).
window.iaOllamaTools = async function (prompt, model, ms) {
  const attempt = () => window.withTimeout(window.__invoke('ollama_tools', { prompt, model: model || null }), ms || ((window.IA_CONFIG && window.IA_CONFIG.ollamaTimeoutMs) || 125000), 'ollama_tools');
  try { return await attempt(); }
  catch (e1) {
    if (window.log) window.log('[IA] ollama_tools reintento tras: ' + e1, 'warn');
    return await attempt();
  }
};

