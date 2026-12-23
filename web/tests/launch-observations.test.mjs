import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { mergeLaunchObservations } from '../src/launch-observations.ts';

const first = {id:'ait-pulse-control', observationId:1, pid:241, status:'running', exitCode:null};
const newer = {...first, observationId:3, pid:562};
const other = {...first, id:'ait-pulse-board', observationId:2, pid:404};

test('a larger observation ID replaces the PID for the same role', () => {
  assert.deepEqual(mergeLaunchObservations([first, other], [newer]), [newer, other]);
  assert.deepEqual(mergeLaunchObservations([newer], [first, other]), [newer, other]);
});

test('an out-of-order poll cannot restore a finished launch to running', () => {
  const terminal = {...newer, status:'exited', exitCode:0};
  assert.deepEqual(mergeLaunchObservations([newer], [terminal]), [terminal]);
  assert.deepEqual(mergeLaunchObservations([terminal], [newer, first]), [terminal]);
  assert.deepEqual(mergeLaunchObservations([terminal], [{...newer, observationId:4}])[0].status, 'running');
});

test('frontend productIds match canonical catalog-apps.json', () => {
  const catalog = JSON.parse(readFileSync(new URL('../../catalog-apps.json', import.meta.url), 'utf8'));
  const platformSrc = readFileSync(new URL('../src/platform.ts', import.meta.url), 'utf8');
  for (const app of catalog.applications) {
    assert.ok(platformSrc.includes(`'${app.id}'`), `Missing ${app.id} in platform.ts`);
  }
});
