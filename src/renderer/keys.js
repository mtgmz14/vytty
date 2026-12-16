'use strict';
// Keyboard shortcuts and the mouse / clipboard presets. Every shortcut is an
// action with default keys; settings.keys holds the user's own keys per action
// ({ "copy": ["Ctrl+Alt+F1"] }, [] turns an action off). No DOM here: the unit
// tests load this file too.
(() => {
  // [id, label, default keys]
  const ACTIONS = [
    ['newSession', 'New session', ['Ctrl+Shift+N']],
    ['quickConnect', 'Quick connect', ['Ctrl+Shift+K']],
    ['searchSessions', 'Search sessions', ['Ctrl+Shift+E']],
    ['duplicateTab', 'Duplicate tab', ['Ctrl+Shift+T']],
    ['closeTab', 'Close tab', ['Ctrl+Shift+W']],
    ['nextTab', 'Next tab', ['Ctrl+Tab', 'Ctrl+PageDown']],
    ['prevTab', 'Previous tab', ['Ctrl+Shift+Tab', 'Ctrl+PageUp']],
    ['copy', 'Copy', ['Ctrl+Shift+C', 'Ctrl+Insert']],
    ['paste', 'Paste', ['Ctrl+Shift+V', 'Shift+Insert']],
    ['find', 'Find', ['Ctrl+Shift+F']],
    ['multiExec', 'Multi-exec', ['Ctrl+Shift+M']],
    ['reconnect', 'Reconnect', ['Ctrl+Shift+R']],
    ['clear', 'Clear scrollback', ['Ctrl+Shift+L']],
    ['sidebar', 'Show / hide the side panel', ['Ctrl+Shift+B']],
    ['zoomIn', 'Zoom in', ['Ctrl+=', 'Ctrl+Shift+=']],
    ['zoomOut', 'Zoom out', ['Ctrl+-']],
    ['zoomReset', 'Reset zoom', ['Ctrl+0']],
    ['settings', 'Settings', ['Ctrl+,']],
    ['fullscreen', 'Full screen', ['F11']],
  ];
  const LABELS = Object.fromEntries(ACTIONS.map(([id, label]) => [id, label]));
  // "Ctrl+C copies the selection, Ctrl+V pastes" (Mouse & clipboard).
  const SMART = [['Ctrl+C', 'copy'], ['Ctrl+V', 'paste']];

  // A key event as "Ctrl+Shift+Alt+Key". Letters and digits by their position
  // (Ctrl+Shift+C stays C on any layout), other keys by name.
  function combo(e) {
    let key = e.key;
    const code = e.code || '';
    if (/^Key[A-Z]$/.test(code)) key = code.slice(3);
    else if (/^Digit\d$/.test(code)) key = code.slice(5);
    else if (code === 'Equal' || code === 'NumpadAdd') key = '=';
    else if (code === 'Minus' || code === 'NumpadSubtract') key = '-';
    else if (code === 'Comma') key = ',';
    else if (key === ' ') key = 'Space';
    else if (key && key.length === 1) key = key.toUpperCase();
    return `${e.ctrlKey || e.metaKey ? 'Ctrl+' : ''}${e.shiftKey ? 'Shift+' : ''}${e.altKey ? 'Alt+' : ''}${key}`;
  }

  const split = (c) => {
    const m = /^((?:Ctrl\+)?(?:Shift\+)?(?:Alt\+)?)(.+)$/.exec(c) || ['', '', c];
    return { ctrl: m[1].includes('Ctrl'), shift: m[1].includes('Shift'), alt: m[1].includes('Alt'), key: m[2] };
  };

  // Ctrl+letter: a control character in the terminal (^C, ^V...).
  const isControlChar = (c) => /^Ctrl\+[A-Z]$/.test(c);

  // Why a key cannot be a shortcut ('' when it can).
  function problem(c) {
    const { ctrl, shift, alt, key } = split(c);
    if (!key || ['Control', 'Shift', 'Alt', 'Meta', 'AltGraph', 'Dead', 'Unidentified'].includes(key)) return 'Press a key together with Ctrl, Alt or Shift';
    if (/^F\d{1,2}$/.test(key)) return '';
    if (alt && !ctrl && !shift && /^\d$/.test(key)) return 'Alt+1…9 switch tabs';
    if (key.length === 1 || key === 'Space') {
      if (ctrl && alt) return 'Ctrl+Alt is AltGr on many keyboards (ą, ę, @…)';
      if (!ctrl && !alt) return 'That key types text: add Ctrl or Alt';
      return '';
    }
    if (!ctrl && !alt && !shift) return 'Add Ctrl, Alt or Shift';
    return '';
  }

  const own = (settings, id) => {
    const keys = settings && settings.keys && typeof settings.keys === 'object' ? settings.keys[id] : undefined;
    return Array.isArray(keys) ? keys.filter((k) => typeof k === 'string' && k) : null;
  };

  // Key -> action. The user's keys win over the defaults of other actions.
  function keymap(settings, { smart = true } = {}) {
    const map = new Map();
    const custom = [];
    for (const [id, , def] of ACTIONS) {
      const keys = own(settings, id);
      if (keys) custom.push([id, keys]);
      else for (const k of def) map.set(k, id);
    }
    for (const [id, keys] of custom) for (const k of keys) map.set(k, id);
    if (smart && settings && settings.smartCopyPaste) for (const [k, id] of SMART) map.set(k, id);
    return map;
  }

  const keysOf = (map, id) => [...map].filter(([, a]) => a === id).map(([k]) => k);

  // The user's keys after adding `key` to action `id`: taken from the action
  // that had it. Returns { keys, from } (from: the action it was taken from).
  function assign(settings, id, key) {
    const map = keymap(settings, { smart: false });
    const next = { ...(settings.keys && typeof settings.keys === 'object' ? settings.keys : {}) };
    const from = map.get(key);
    if (from === id) return { keys: next, from: null };
    if (from) next[from] = keysOf(map, from).filter((k) => k !== key);
    next[id] = [...keysOf(map, id), key];
    return { keys: next, from: from || null };
  }

  function unassign(settings, id, key) {
    const map = keymap(settings, { smart: false });
    return { ...(settings.keys || {}), [id]: keysOf(map, id).filter((k) => k !== key) };
  }

  // Mouse & clipboard presets: what each sets.
  const PRESETS = [
    ['putty', 'PuTTY / MobaXterm', { copyOnSelect: true, rightClick: 'paste', middleClick: 'paste', smartCopyPaste: false }],
    ['windows', 'Windows Terminal', { copyOnSelect: false, rightClick: 'smart', smartCopyPaste: true }],
    ['linux', 'Linux (GNOME, Konsole)', { copyOnSelect: true, rightClick: 'menu', middleClick: 'paste', smartCopyPaste: false }],
  ];
  const presetOf = (settings) => (PRESETS.find(([, , v]) => Object.entries(v).every(([k, x]) => settings[k] === x)) || [''])[0];

  window.VyttyKeys = { ACTIONS, LABELS, SMART, PRESETS, combo, problem, isControlChar, keymap, keysOf, assign, unassign, presetOf };
})();
