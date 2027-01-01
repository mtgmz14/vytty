'use strict';
const test = require('node:test');
const assert = require('node:assert');
const fs = require('fs');
const path = require('path');
const vm = require('vm');

const ctx = { window: {} };
vm.runInNewContext(fs.readFileSync(path.join(__dirname, '..', '..', 'src', 'renderer', 'bulk.js'), 'utf8'), ctx);
const { columns, match } = ctx.window.VyttyBulk;
const cols = (line) => [...columns(line)];

test('one separator per line, the rest is the password', () => {
  assert.deepStrictEqual(cols('10.0.0.6\tadmin\tpa,ss'), ['10.0.0.6', 'admin', 'pa,ss']);
  assert.deepStrictEqual(cols('10.0.0.6\tadmin\tmy  pass\tword\r'), ['10.0.0.6', 'admin', 'my  pass\tword']);
  assert.deepStrictEqual(cols('10.0.0.2, admin, hunter2'), ['10.0.0.2', 'admin', 'hunter2']);
  assert.deepStrictEqual(cols('10.0.0.2 , admin , a, b'), ['10.0.0.2', 'admin', 'a, b']);
  assert.deepStrictEqual(cols('db-01   r00t,pass'), ['db-01', 'r00t,pass']);
  assert.deepStrictEqual(cols('db 01\tone two'), ['db 01', 'one two']);
  assert.deepStrictEqual(cols('alone'), ['alone']);
});

const S = (id, host, username, name = id) => ({ id, host, username, name });
const run = (text, sessions) => {
  const r = match(text, sessions);
  return [[...r.sets].map((x) => `${x.session.id}=${x.password}`), [...r.problems].map((x) => `${x.line} ${x.what}: ${x.why}`)];
};

test('which sessions a line means', () => {
  const sessions = [S('a', '10.0.0.1', 'admin'), S('b', '10.0.0.1', 'root'), S('c', 'web', 'admin'), S('c2', 'WEB', 'Admin'), S('d', '10.0.0.4', ''), S('e', '10.0.0.5', 'x', 'edge')];
  assert.deepStrictEqual(run('10.0.0.1\tROOT\tp1', sessions), [['b=p1'], []]);
  // Two users on one host: not a guess, and nobody is left out without a word.
  assert.deepStrictEqual(run('10.0.0.1\tp1', sessions), [[], ['1 10.0.0.1: 2 sessions with different hosts or usernames - add the username']]);
  assert.deepStrictEqual(run('web\tp2', sessions), [['c=p2', 'c2=p2'], []], 'the same login twice');
  assert.deepStrictEqual(run('Edge  p3', sessions), [['e=p3'], []], 'by name');
  assert.deepStrictEqual(run('10.0.0.4, admin, p4', sessions), [['d=p4'], []]);
  assert.deepStrictEqual(run('10.0.0.5, pa,ss', sessions), [[], ['1 10.0.0.5: no session with this username']]);
  assert.deepStrictEqual(run('\n\nnowhere  p\nsecretonly\nedge  p1\nedge  p2', sessions), [['e=p2'], ['3 nowhere: no such host or session', '4 : only one column']], 'a password alone is not repeated');
});
