'use strict';
// The same allowlist in both directions. Never copy a whole settings object
// from disk, even for an export made by Vytty: local paths, tools, sync jobs,
// NetBox (used with a saved token) and future settings stay on this computer.
(() => {
  const record = (v) => v !== null && typeof v === 'object' && !Array.isArray(v);
  const string = (v) => typeof v === 'string';
  const bool = (v) => typeof v === 'boolean';
  const between = (min, max) => (v) => Number.isFinite(v) && v >= min && v <= max;
  const oneOf = (...values) => (v) => values.includes(v);
  const nonempty = (o) => Object.keys(o).length > 0;

  function pick(source, fields) {
    const out = {};
    if (record(source)) {
      for (const [k, valid] of Object.entries(fields)) {
        if (valid(source[k])) out[k] = source[k];
      }
    }
    return out;
  }

  // Only complete palettes, and only colours in them: they become styles.
  function customTheme(c) {
    if (!record(c) || !string(c.name) || !c.name || !bool(c.dark)) return null;
    const theme = { name: c.name, dark: c.dark, ui: {}, term: {} };
    for (const part of ['ui', 'term']) {
      if (!record(c[part])) return null;
      for (const key of Object.keys(VYTTY_THEMES.graphite[part])) {
        const color = c[part][key];
        if (!string(color) || !/^(?:#(?:[\da-f]{3,4}|[\da-f]{6}|[\da-f]{8})|rgba?\([\d.,% ]+\))$/i.test(color)) return null;
        theme[part][key] = color;
      }
    }
    return theme;
  }

  function groups(s) {
    if (!record(s)) return [];
    const look = pick(s, {
      theme: oneOf(...Object.keys(VYTTY_THEMES)), uiStyle: oneOf(...Object.keys(VYTTY_UI_STYLES)),
      fontFamily: string, fontSize: between(6, 48), lineHeight: between(1, 2),
      cursorStyle: oneOf('block', 'bar', 'underline'), cursorBlink: bool,
      scrollback: between(100, 500000), bell: oneOf('none', 'visual', 'sound', 'both'),
    });
    const custom = customTheme(s.customTheme);
    if (custom) {
      look.customTheme = custom;
      if (s.theme === 'custom') look.theme = 'custom';
    }

    const input = pick(s, {
      copyOnSelect: bool, smartCopyPaste: bool, trimSelection: bool, remoteCopy: bool,
      rightClick: oneOf('paste', 'smart', 'smart-menu', 'menu', 'none'), middleClick: oneOf('paste', 'none'),
      confirmMultilinePaste: bool, confirmPasteEnter: bool, wordSeparator: string,
      reconnectKey: bool, confirmCloseConnected: bool,
    });
    if (record(s.keys)) {
      const keys = {};
      for (const [id] of VyttyKeys.ACTIONS) {
        const list = s.keys[id];
        if (Array.isArray(list) && list.every((k) => string(k) && !VyttyKeys.problem(k))) keys[id] = list;
      }
      if (nonempty(keys) || !nonempty(s.keys)) input.keys = keys;
    }

    const highlight = pick(s.highlight, { enabled: bool, defaultProfile: oneOf(...Object.keys(VyttyHighlight.PROFILES)) });
    const rules = s.highlight?.customRules;
    if (Array.isArray(rules) && rules.every((r) => record(r) && string(r.pattern))) {
      highlight.customRules = rules.map((r) => pick(r, { id: string, name: string, pattern: string, flags: string, style: string, enabled: bool }));
    }
    let snippets;
    if (Array.isArray(s.snippets) && s.snippets.every((sn) => record(sn) && string(sn.name) && string(sn.text))) {
      snippets = s.snippets.map((sn) => pick(sn, { id: string, name: string, text: string }));
    }

    const connections = pick(s, { sftpFollow: bool });
    const ssh = pick(s.ssh, { keepaliveInterval: between(0, 3600), readyTimeout: between(3000, 120000), legacyAlgorithms: bool });
    const telnet = pick(s.telnet, { autoLogin: bool });
    const logging = pick(s.logging, { enabled: bool, timestamps: bool, sessionTag: bool });
    if (nonempty(ssh)) connections.ssh = ssh;
    if (nonempty(telnet)) connections.telnet = telnet;
    if (nonempty(logging)) connections.logging = logging;

    return [
      ['Appearance & terminal', look],
      ['Mouse, clipboard & keyboard', input],
      [highlight.customRules ? `Highlighting (custom rules: ${rules.length})` : 'Highlighting', nonempty(highlight) ? { highlight } : {}],
      [`Snippets (${snippets?.length || 0})`, snippets ? { snippets } : {}],
      ['Connections & logging' + (ssh.legacyAlgorithms ? ' (legacy SSH algorithms enabled)' : ''), connections],
    ].filter(([, patch]) => nonempty(patch));
  }

  // Preserve fields missing from the file (especially logging.dir). Lists,
  // key bindings and the custom palette replace the corresponding values.
  function merge(current, patch) {
    const next = { ...current, ...patch };
    for (const key of ['highlight', 'ssh', 'telnet', 'logging']) {
      if (patch[key]) next[key] = { ...current[key], ...patch[key] };
    }
    return next;
  }

  window.VyttySettings = { groups, merge, theme: customTheme };
})();
