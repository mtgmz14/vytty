'use strict';
const test = require('node:test');
const assert = require('node:assert');
const fs = require('fs');
const path = require('path');
const vm = require('vm');

const ctx = { window: {} };
vm.runInNewContext(fs.readFileSync(path.join(__dirname, '..', '..', 'src', 'renderer', 'clean.js'), 'utf8'), ctx);
const C = ctx.window.VyttyClean;
const plain = (v) => JSON.parse(JSON.stringify(v));
const uids = () => { let n = 0; return () => `new${++n}`; };

test('a good tree stays as it is', () => {
  const tree = {
    folders: [{ id: 'a', name: 'A', parentId: null }, { id: 'b', name: 'B', parentId: 'a' }],
    sessions: [{ id: 's', name: 'web', protocol: 'ssh', host: 'h', port: 22, folderId: 'b', lastUsed: 5, forwards: [{ type: 'L' }], own: { x: 1 } }],
    credentials: [{ id: 'c', name: 'ops', username: 'ops', auto: true }],
  };
  assert.deepStrictEqual(plain(C.tree(plain(tree), uids())), tree);
});

test('bad entries are repaired or left out', () => {
  const t = plain(C.tree({
    folders: [null, { id: 'a', name: 'A', parentId: 'b' }, { id: 'b', name: 'B', parentId: 'a' }, { id: 'c', parentId: 'gone' }, { id: 'd', name: 7, parentId: 'd' }],
    sessions: [null, 5, [], { host: 'x' }, { host: 'y' }, { id: 's', name: 'one' }, { id: 's', name: 'two' }, { id: 'z', lastUsed: 'yesterday', serialPath: 'COM3', folderId: 'gone', notes: 12, forwards: {} }],
    credentials: [null, { username: 'root' }],
  }, uids()));
  assert.deepStrictEqual(t.folders.map((f) => f.name), ['A', 'B', 'Folder', '7']);
  // No circle is left: every way up ends.
  for (const f of t.folders) {
    let n = 0;
    for (let at = f; at; at = t.folders.find((x) => x.id === at.parentId)) assert.ok(++n < 10);
  }
  assert.strictEqual(t.folders.filter((f) => f.parentId).length, 1, 'A is in B or B in A');
  assert.deepStrictEqual(t.sessions.map((s) => [s.name, s.protocol]), [['x', 'ssh'], ['y', 'ssh'], ['one', 'ssh'], ['two', 'ssh'], ['COM3', 'serial']]);
  assert.strictEqual(new Set(t.sessions.map((s) => s.id)).size, 5, 'every session has an id of its own');
  assert.strictEqual(t.sessions[2].id, 's', 'the first one keeps it');
  assert.deepStrictEqual([t.sessions[4].notes, t.sessions[4].folderId, t.sessions[4].forwards, 'lastUsed' in t.sessions[4]], ['12', null, [], false]);
  assert.deepStrictEqual(t.credentials[0].name, 'root');
  assert.deepStrictEqual(plain(C.tree(null, uids())), { folders: [], sessions: [], credentials: [] });
});

test('settings: broken lists and numbers out of range', () => {
  const s = plain(C.settings({
    snippets: [null, { text: 'df -h\\n' }, { name: 'x' }], folderSync: [null, { id: 'j' }], externalTools: [null, { name: 1, protocols: 'ssh' }],
    highlight: { customRules: [null, { pattern: 5 }] }, keys: { copy: 'Ctrl+C', paste: ['Ctrl+V'] }, qcHistory: [1, 'a'],
    sidebarWidth: 5000, lineHeight: 0.5, fontSize: 0, scrollback: 5,
  }, uids()));
  assert.deepStrictEqual(s.snippets, [{ text: 'df -h\\n', id: 'new1', name: 'df -h\\n' }]);
  assert.strictEqual(s.folderSync.length, 1);
  assert.deepStrictEqual([s.externalTools.length, s.externalTools[0].name, s.externalTools[0].protocols], [1, '1', undefined]);
  assert.deepStrictEqual(s.highlight.customRules, [{ pattern: '5' }]);
  assert.deepStrictEqual([s.keys, s.qcHistory], [{ paste: ['Ctrl+V'] }, ['a']]);
  assert.deepStrictEqual([s.sidebarWidth, s.lineHeight, s.fontSize, s.scrollback], [560, 1, 14, 100]);
});
