'use strict';
// Every setting does something: a key of the defaults that only the settings
// window knows is a switch without a wire.
const test = require('node:test');
const assert = require('node:assert');
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..', '..');
const read = (...p) => fs.readFileSync(path.join(root, ...p), 'utf8');

test('every default setting is read somewhere', () => {
  const store = read('crates', 'vytty-core', 'src', 'store.rs');
  const from = store.indexOf('json!({', store.indexOf('DEFAULT_SETTINGS')) + 6;
  const defaults = JSON.parse(store.slice(from, store.indexOf('\n    })', from) + 6));
  const keys = [];
  const walk = (o, at) => {
    for (const [k, v] of Object.entries(o)) {
      if (v && typeof v === 'object' && !Array.isArray(v) && Object.keys(v).length) walk(v, [...at, k]);
      else keys.push([...at, k]);
    }
  };
  walk(defaults, []);
  assert.ok(keys.length > 40);

  // Not the ones that only show, keep or carry them.
  const files = [
    ...fs.readdirSync(path.join(root, 'src', 'renderer')).filter((f) => f.endsWith('.js') && !['settings.js', 'portable-settings.js', 'clean.js'].includes(f)).map((f) => ['src', 'renderer', f]),
    ...['commands.rs', 'lib.rs'].map((f) => ['src-tauri', 'src', f]),
    ...['logger.rs', 'netbox.rs', 'conn/mod.rs', 'conn/ssh.rs', 'conn/sync.rs', 'conn/telnet.rs'].map((f) => ['crates', 'vytty-core', 'src', f]),
  ];
  const code = files.map((f) => read(...f)).join('\n');
  const unread = keys.filter((k) => !new RegExp(`\\.${k.at(-1)}\\b|"${k.at(-1)}"|\\/${k.join('\\/')}`).test(code)).map((k) => k.join('.'));
  assert.deepStrictEqual(unread, []);
});
