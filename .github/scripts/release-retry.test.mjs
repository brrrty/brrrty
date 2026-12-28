import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import { decide } from './release-retry.mjs';

const job = (conclusion, steps, label = 'ubuntu-24.04') => ({ conclusion, steps, labels: [label] });
const mac = (conclusion, steps) => job(conclusion, steps, 'macos-15');
// A release as GitHub reports it: the builds pass, what needs the macOS job is skipped.
const release = (macJob) => [job('success', 14), macJob, job('skipped', 0, 'ubuntu-24.04-arm')];
const verdict = (jobs, attempt = 1, conclusion = 'failure') => decide({ conclusion, attempt, jobs });

test('a macOS job cancelled with no steps is run again', () => {
  assert.equal(verdict(release(mac('cancelled', 0))), 'rerun');
  assert.equal(verdict(release(mac('cancelled', 0)), 5), 'rerun');
});

test('the sixth attempt is the last', () => {
  assert.equal(verdict(release(mac('cancelled', 0)), 6), 'give-up');
  assert.equal(verdict(release(mac('cancelled', 0)), 7), 'give-up');
});

test('a macOS job cancelled part way is left alone', () => {
  assert.equal(verdict(release(mac('cancelled', 3))), 'leave');
});

test('a failed job is left alone', () => {
  assert.equal(verdict(release(mac('failure', 12))), 'leave');
  assert.equal(verdict(release(mac('failure', 0))), 'leave');
  assert.equal(verdict([...release(mac('cancelled', 0)), job('failure', 9)]), 'leave');
  assert.equal(verdict([...release(mac('cancelled', 0)), job('timed_out', 2)]), 'leave');
});

test('only a macOS job is worth another try', () => {
  assert.equal(verdict([job('cancelled', 0), job('skipped', 0)]), 'leave');
  assert.equal(verdict([...release(mac('cancelled', 0)), job('cancelled', 0)]), 'leave');
});

test('a run that did not fail is left alone', () => {
  assert.equal(verdict(release(mac('cancelled', 0)), 1, 'cancelled'), 'leave');
  assert.equal(verdict([job('success', 14), mac('success', 22)], 1, 'success'), 'leave');
  assert.equal(verdict([], 1, 'failure'), 'leave');
});

test('as a command it reads one job per line and prints the verdict', () => {
  const script = fileURLToPath(new URL('./release-retry.mjs', import.meta.url));
  const input = release(mac('cancelled', 0)).map((j) => JSON.stringify(j)).join('\n') + '\n';
  const r = spawnSync(process.execPath, [script], {
    input,
    encoding: 'utf8',
    env: { ...process.env, CONCLUSION: 'failure', ATTEMPT: '2' },
  });
  assert.equal(r.status, 0, r.stderr);
  assert.equal(r.stdout, 'rerun\n');
});
