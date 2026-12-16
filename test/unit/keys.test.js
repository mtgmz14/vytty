'use strict';
const test = require('node:test');
const assert = require('node:assert');
const fs = require('fs');
const path = require('path');
const vm = require('vm');

const renderer = path.join(__dirname, '..', '..', 'src', 'renderer');
const ctx = { window: {} };
vm.runInNewContext(fs.readFileSync(path.join(renderer, 'keys.js'), 'utf8'), ctx);
const K = ctx.window.VyttyKeys;
// Objects from the other context: compare as plain JSON.
const plain = (v) => JSON.parse(JSON.stringify(v));

test('key events become "Ctrl+Shift+Alt+Key"', () => {
  assert.strictEqual(K.combo({ key: 'C', code: 'KeyC', ctrlKey: true, shiftKey: true }), 'Ctrl+Shift+C');
  assert.strictEqual(K.combo({ key: 'ą', code: 'KeyA', ctrlKey: true, altKey: true }), 'Ctrl+Alt+A');
  assert.strictEqual(K.combo({ key: '!', code: 'Digit1', shiftKey: true, ctrlKey: true }), 'Ctrl+Shift+1');
  assert.strictEqual(K.combo({ key: '+', code: 'Equal', ctrlKey: true, shiftKey: true }), 'Ctrl+Shift+=');
  assert.strictEqual(K.combo({ key: 'Insert', code: 'Insert', shiftKey: true }), 'Shift+Insert');
  assert.strictEqual(K.combo({ key: ' ', code: 'Space', ctrlKey: true }), 'Ctrl+Space');
  assert.strictEqual(K.combo({ key: 'F11', code: 'F11' }), 'F11');
});

test('default keys, the user\'s own keys and Ctrl+C / Ctrl+V', () => {
  const def = K.keymap({ keys: {} });
  assert.strictEqual(def.get('Ctrl+Shift+C'), 'copy');
  assert.strictEqual(def.get('Shift+Insert'), 'paste');
  assert.strictEqual(def.get('Ctrl+C'), undefined, 'Ctrl+C goes to the terminal by default');
  assert.deepStrictEqual(plain(K.keysOf(def, 'copy')), ['Ctrl+Shift+C', 'Ctrl+Insert']);

  const own = K.keymap({ keys: { copy: ['Ctrl+Alt+F1'], find: ['Ctrl+Shift+C'], clear: [] } });
  assert.strictEqual(own.get('Ctrl+Alt+F1'), 'copy');
  assert.strictEqual(own.get('Ctrl+Shift+C'), 'find', 'the user\'s key wins');
  assert.strictEqual(own.get('Ctrl+Insert'), undefined, 'copy has only its own key now');
  assert.deepStrictEqual(plain(K.keysOf(own, 'clear')), [], 'turned off');

  const smart = K.keymap({ keys: { find: ['Ctrl+C'] }, smartCopyPaste: true });
  assert.strictEqual(smart.get('Ctrl+C'), 'copy');
  assert.strictEqual(smart.get('Ctrl+V'), 'paste');
  assert.strictEqual(smart.get('Ctrl+Shift+C'), 'copy', 'the usual keys stay');
  assert.strictEqual(K.keymap({ smartCopyPaste: true }, { smart: false }).get('Ctrl+C'), undefined);
  assert.ok(K.isControlChar('Ctrl+C') && !K.isControlChar('Ctrl+Shift+C') && !K.isControlChar('Ctrl+Insert'));

  // A damaged settings file: wrong types fall back to the defaults.
  const junk = K.keymap({ keys: { copy: 'Ctrl+Q', paste: [1, null, '', 'Ctrl+Shift+Q'] } });
  assert.strictEqual(junk.get('Ctrl+Shift+C'), 'copy');
  assert.deepStrictEqual(plain(K.keysOf(junk, 'paste')), ['Ctrl+Shift+Q']);
  assert.strictEqual(K.keymap({ keys: 'x' }).get('Ctrl+Shift+V'), 'paste');
  assert.strictEqual(K.keymap(null).get('F11'), 'fullscreen');
});

test('a key given to another action is taken from the old one', () => {
  const s = { keys: {} };
  let r = K.assign(s, 'reconnect', 'Ctrl+Shift+F');
  assert.strictEqual(r.from, 'find');
  assert.deepStrictEqual(plain(r.keys), { find: [], reconnect: ['Ctrl+Shift+R', 'Ctrl+Shift+F'] });
  s.keys = r.keys;
  r = K.assign(s, 'reconnect', 'Ctrl+Shift+F');
  assert.strictEqual(r.from, null, 'already there');
  s.keys = K.unassign(s, 'copy', 'Ctrl+Insert');
  assert.deepStrictEqual(plain(s.keys.copy), ['Ctrl+Shift+C']);
  assert.deepStrictEqual(plain(K.keysOf(K.keymap(s), 'reconnect')), ['Ctrl+Shift+R', 'Ctrl+Shift+F']);
});

test('keys that cannot be shortcuts', () => {
  for (const ok of ['Ctrl+Shift+Q', 'Ctrl+Q', 'Alt+Q', 'F5', 'Shift+F5', 'Shift+Insert', 'Ctrl+Tab', 'Ctrl+Alt+F1', 'Ctrl+Space']) assert.strictEqual(K.problem(ok), '', ok);
  for (const bad of ['Q', 'Shift+Q', 'Tab', 'Escape', 'Ctrl+Alt+A', 'Ctrl+Shift+Alt+E', 'Alt+3', 'Ctrl+Control', 'Space']) assert.notStrictEqual(K.problem(bad), '', bad);
});

test('presets', () => {
  const s = { copyOnSelect: true, rightClick: 'paste', middleClick: 'paste', smartCopyPaste: false };
  assert.strictEqual(K.presetOf(s), 'putty', 'the defaults are PuTTY / MobaXterm');
  for (const [id, , values] of K.PRESETS) assert.strictEqual(K.presetOf({ ...s, ...values }), id);
  assert.strictEqual(K.presetOf({ ...s, rightClick: 'none' }), '');
});

test('every action has a handler and the defaults match the settings', () => {
  const boot = fs.readFileSync(path.join(renderer, 'boot.js'), 'utf8');
  for (const [id] of K.ACTIONS) assert.match(boot, new RegExp(`\\n\\s+${id}: `), `boot.js handles ${id}`);
  const store = fs.readFileSync(path.join(__dirname, '..', '..', 'crates', 'vytty-core', 'src', 'store.rs'), 'utf8');
  for (const [k, v] of Object.entries(K.PRESETS[0][2])) assert.match(store, new RegExp(`"${k}": ${JSON.stringify(v)},`), `default ${k}`);
  assert.match(store, /"keys": \{\},/);
  const html = fs.readFileSync(path.join(renderer, 'index.html'), 'utf8');
  assert.ok(html.indexOf('keys.js') > 0 && html.indexOf('keys.js') < html.indexOf('boot.js'), 'index.html loads keys.js');
});
