'use strict';
const test = require('node:test');
const assert = require('node:assert');
const fs = require('fs');
const path = require('path');
const vm = require('vm');

const ctx = { window: {} };
vm.runInNewContext(fs.readFileSync(path.join(__dirname, '..', '..', 'src', 'renderer', 'themes.js'), 'utf8'), ctx);
const { VYTTY_THEMES: themes, VyttyContrast: C } = ctx.window;

test('the contrast ratio is the one of WCAG', () => {
  assert.strictEqual(C.ratio('#000', '#ffffff').toFixed(1), '21.0');
  assert.strictEqual(C.ratio('#767676', '#fff').toFixed(2), '4.54');
  assert.strictEqual(C.ratio('rgb(0, 0, 0)', '#ffffffff').toFixed(1), '21.0');
});

test('every theme: texts and buttons can be read', () => {
  assert.ok(Object.keys(themes).length >= 18);
  for (const [id, th] of Object.entries(themes)) {
    const ui = C.readable(th.ui);
    for (const [text, back] of [['text', 'bg'], ['text', 'panel'], ['text', 'surface'], ['muted', 'bg'], ['muted', 'panel'], ['muted', 'surface'], ['accentText', 'accent'], ['dangerText', 'danger']]) {
      const r = C.ratio(ui[text], ui[back]);
      assert.ok(r >= 4.5, `${id}: ${text} on ${back} ${r.toFixed(2)}`);
    }
    assert.notStrictEqual(ui.muted, ui.text, `${id}: muted text still differs`);
  }
});
