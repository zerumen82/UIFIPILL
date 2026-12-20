// Política de lo que ocurre DESPUÉS de un ataque manual (simpleAttack).
//
// Motivo (cont.235, 2026-12-20): en modo "Solo WPS (PIN)" el bucle WPS puede
// terminar sin PSK (asociación 802.11 no completa, AP con M2D, tope, etc.). Si
// después se lanza el cazador automático, la app sigue deauth/buscando EAPOL
// contra el mismo objetivo y el usuario cree que el ataque WPS nunca paró.
// En WPS-only el intento WPS ES el ataque: no se cae a handshake ni se lanza o
// reanuda el cazador. Auto/handshake conservan el comportamiento actual
// (cazador si el toggle Auto-caza EAPOL está activo).

export function afterAttackPlan({ cracked, stopped, noEffectCap, attackMode }) {
  if (attackMode === 'wps') return 'wps-only';
  if (!cracked && !stopped && !noEffectCap) return 'start-auto-hunt';
  if (noEffectCap) return 'no-effect-cap';
  return 'resume-paused';
}