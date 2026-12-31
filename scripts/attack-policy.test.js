import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { afterAttackPlan } from '../src/attack-policy.js';

const base = { cracked: false, stopped: false, noEffectCap: false };
const appSrc = readFileSync(new URL('../src/app.js', import.meta.url), 'utf8');
const config = JSON.parse(readFileSync(new URL('../config/uifipill.json', import.meta.url), 'utf8'));

function wpsBuilderSource() {
  const start = appSrc.indexOf('function buildLinuxWpsAttempts');
  assert.notEqual(start, -1, 'buildLinuxWpsAttempts no encontrada');
  const end = appSrc.indexOf('\n}', start);
  assert.notEqual(end, -1, 'fin de buildLinuxWpsAttempts no encontrado');
  return appSrc.slice(start, end + 2);
}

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

test('WPS auto no usa PINs hardcodeados ni -p: Pixie sin PIN + reaver brute force + bully online', () => {
  const src = wpsBuilderSource();
  assert.equal(src.includes('commonPinList'), false);
  assert.equal(src.includes('manualPin'), false);
  assert.equal(/['"]\d{8}['"]/.test(src), false);
  assert.match(src, /pin: null/);
  assert.match(src, /Reaver brute force \(sin -p\)/);
  assert.match(src, /Bully online/);
  assert.match(src, /tool: 'bully', pin: null/);
});

test('app.js no define manualPin (el PIN de mx-pin se ignora en Auto)', () => {
  assert.equal(appSrc.includes('manualPin'), false);
});

test('config no tiene lista común y define el techo de brute force', () => {
  assert.equal(JSON.stringify(config).includes('commonPinList'), false);
  assert.equal(config.linux.wpsBruteforceSeconds, 3600);
});
