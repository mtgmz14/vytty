'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const ctx = { VYTTY_UI_STYLES: { minimal: {}, compact: {}, rounded: {} } };
ctx.window = ctx;
for (const file of ['themes', 'keys', 'highlight', 'portable-settings']) {
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, '../../src/renderer', file + '.js'), 'utf8'), ctx);
}
const { groups, merge } = ctx.VyttySettings;
const plain = (obj) => JSON.parse(JSON.stringify(obj));
const all = (settings) => plain(Object.assign({}, ...groups(settings).map(([, patch]) => patch)));

test('all five groups survive a JSON round trip, including disabled options and empty shortcuts', () => {
  const settings = {
    theme: 'custom', customTheme: plain(ctx.VYTTY_THEMES.graphite), uiStyle: 'compact',
    cursorStyle: 'bar', cursorBlink: false, fontFamily: 'Consolas', fontSize: 13, lineHeight: 1.15, scrollback: 10000, bell: 'sound',
    smartCopyPaste: true, confirmPasteEnter: true, rightClick: 'smart-menu', middleClick: 'none', keys: { find: [], copy: ['Ctrl+Shift+F'] },
    highlight: { enabled: false, defaultProfile: 'linux', customRules: [{ id: 'a', name: 'Errors', pattern: 'FAIL', enabled: false, style: 'bold red' }] },
    snippets: [{ id: 'b', name: 'Time', text: 'date\\n' }],
    logging: { timestamps: false, sessionTag: true, enabled: true },
    ssh: { readyTimeout: 5000, keepaliveInterval: 0, legacyAlgorithms: false }, telnet: { autoLogin: false }, sftpFollow: false,
  };
  assert.equal(groups(settings).length, 5);
  assert.deepEqual(all(all(settings)), settings);
});

test('machine-specific values, secrets and unknown properties never cross the boundary', () => {
  const input = {
    updates: { autoCheck: false }, integrations: { netbox: { url: 'https://other', token: 'secret' }, urlHandler: true },
    sidebarVisible: false, sidebarWidth: 140, folderSync: [{ local: '/private' }], externalTools: [{ path: 'program' }],
    logging: { dir: '/private', enabled: true }, ssh: { keyPath: '/private' }, unknown: true,
    keys: { copy: ['Ctrl+Insert'], other: ['F1'] },
    snippets: [{ name: 'List', text: 'ls', token: 'secret' }],
    highlight: { customRules: [{ pattern: 'warn', extra: true }] },
  };
  assert.deepEqual(all(input), {
    logging: { enabled: true }, keys: { copy: ['Ctrl+Insert'] },
    snippets: [{ name: 'List', text: 'ls' }], highlight: { customRules: [{ pattern: 'warn' }] },
  });
  assert.deepEqual(all(JSON.parse('{"__proto__":{"bad":1},"constructor":{},"logging":{"prototype":1}}')), {});
});

test('a partial import preserves local fields and replaces only selected lists', () => {
  const before = {
    theme: 'paper', logging: { dir: '/old', timestamps: true }, ssh: { legacyAlgorithms: false, readyTimeout: 5000 },
    snippets: [{ name: 'Keep', text: 'date' }], highlight: { defaultProfile: 'auto', customRules: [{ pattern: 'old' }] },
  };
  const available = groups({ snippets: [], logging: { timestamps: false, dir: '/new' }, ssh: { readyTimeout: 4000 }, highlight: { customRules: [] } });
  const patch = Object.assign({}, ...available.filter(([, p]) => !p.snippets).map(([, p]) => p));
  assert.deepEqual(plain(merge(before, patch)), {
    ...before, logging: { dir: '/old', timestamps: false }, ssh: { legacyAlgorithms: false, readyTimeout: 4000 },
    highlight: { defaultProfile: 'auto', customRules: [] },
  });
  assert.equal(before.highlight.customRules.length, 1);
});

test('legacy files and malformed or unsafe settings offer no destructive replacements', () => {
  for (const item of [undefined, null, false, 'bad', [], {}]) assert.deepEqual(all(item), {});
  const customTheme = plain(ctx.VYTTY_THEMES.graphite);
  customTheme.term.green = '#abc"><img src=x>';
  assert.deepEqual(all({
    theme: 'custom', customTheme, uiStyle: 'constructor', fontSize: 'big', lineHeight: 0, scrollback: 1e15, copyOnSelect: 1,
    keys: { copy: ['a'], paste: [null] }, highlight: { defaultProfile: '__proto__', customRules: [null] },
    snippets: [{ name: 'broken' }], logging: { enabled: 'yes' }, ssh: { readyTimeout: -1 },
  }), {});
});
