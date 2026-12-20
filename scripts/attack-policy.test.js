import test from 'node:test';
import assert from 'node:assert/strict';
import { afterAttackPlan } from '../src/attack-policy.js';

const base = { cracked: false, stopped: false, noEffectCap: false };

test('WPS-only no lanza ni reanuda el cazador automático', () => {
  assert.equal(afterAttackPlan({ ...base, attackMode: 'wps' }), 'wps-only');
  assert.equal(afterAttackPlan({ ...base, cracked: true, attackMode: 'wps' }), 'wps-only');
  assert.equal(afterAttackPlan({ ...base, stopped: true, attackMode: 'wps' }), 'wps-only');
  assert.equal(afterAttackPlan({ ...base, noEffectCap: true, attackMode: 'wps' }), 'wps-only');
});

test('auto conserva lanzar el cazador cuando el ataque no cerró', () => {
  assert.equal(afterAttackPlan({ ...base, attackMode: 'auto' }), 'start-auto-hunt');
  assert.equal(afterAttackPlan({ ...base, attackMode: 'handshake' }), 'start-auto-hunt');
});

test('auto reanuda el cazador pausado si la clave llegó o el usuario detuvo', () => {
  assert.equal(afterAttackPlan({ ...base, cracked: true, attackMode: 'auto' }), 'resume-paused');
  assert.equal(afterAttackPlan({ ...base, stopped: true, attackMode: 'auto' }), 'resume-paused');
});

test('auto no lanza el bucle tras 3 intentos sin efecto', () => {
  assert.equal(afterAttackPlan({ ...base, noEffectCap: true, attackMode: 'auto' }), 'no-effect-cap');
});