'use strict';
// Settings dialog. Changes apply live and are saved immediately.
(() => {
  const { el, pressable, help, icon, modal, confirmBox, inputBox, toast, uid, debounce } = UI;

  const SAMPLE = [
    'admin@web-01:~$ systemctl status nginx',
    '     Loaded: loaded (/lib/systemd/system/nginx.service; enabled)',
    '     Active: active (running) since 2026-12-09 08:12:44 UTC; 2h ago',
    'admin@web-01:~$ journalctl -u shop-api -n 3',
    'Dec 09 10:02:11 web-01 shop-api[2231]: request from 10.0.2.15 served in 12 ms',
    'Dec 09 10:02:14 web-01 shop-api[2231]: warning: slow query (1.8 s)',
    'Dec 09 10:02:15 web-01 shop-api[2231]: error: connection refused (db-01:5432)',
    '[  OK  ] Started shop-api.service   [FAILED] Failed to start backup.service',
    'admin@web-01:~$ df -h /',
    '/dev/sda1        50G   46G  4.0G  92% /',
    'admin@web-01:~$ kubectl get pods',
    'api-7d9f8c6b5d-2xk4p     1/1   Running            0    3d',
    'worker-5c7b9d8f4-lm2nt   0/1   CrashLoopBackOff   14   2h',
    'admin@web-01:~$ ip -br addr show eth0',
    'eth0   UP   10.0.1.21/24 fe80::5054:ff:fe12:3456/64',
    'admin@web-01:~$ ssh core-sw01',
    'core-sw01#show ip interface brief',
    'GigabitEthernet1/0/1   10.10.0.1       YES manual up                    up',
    'GigabitEthernet1/0/2   unassigned      YES unset  administratively down down',
    '*Dec  9 10:14:02.113: %LINK-3-UPDOWN: Interface GigabitEthernet1/0/7, changed state to down',
  ].join('\n');

  // ANSI SGR text as nodes, in the colours of the current theme.
  function ansiNodes(text) {
    const th = App.theme.term;
    const pal = [th.black, th.red, th.green, th.yellow, th.blue, th.magenta, th.cyan, th.white, th.brightBlack, th.brightRed, th.brightGreen, th.brightYellow, th.brightBlue, th.brightMagenta, th.brightCyan, th.brightWhite];
    const out = [];
    let style = null;
    text.split(/\x1b\[([\d;]*)m/).forEach((part, i) => {
      if (i % 2 === 0) {
        if (part) out.push(style ? el('span', { style, text: part }) : part);
        return;
      }
      style = null;
      const codes = part.split(';').map(Number);
      if (codes.length === 1 && codes[0] === 0) return;
      style = {};
      for (const c of codes) {
        if (c === 1) style.fontWeight = '700';
        else if (c === 2) style.opacity = '.6';
        else if (c === 3) style.fontStyle = 'italic';
        else if (c === 4) style.textDecoration = 'underline';
        else if (c === 7) Object.assign(style, { background: th.foreground, color: th.background });
        else if (c >= 30 && c <= 37) style.color = pal[c - 30];
        else if (c >= 90 && c <= 97) style.color = pal[c - 82];
      }
    });
    return out;
  }

  const INSTALL_LABEL = {
    portable: 'Portable .exe - updates itself',
    folder: 'Vytty.exe in a folder - updates itself',
    msi: 'Installed (MSI, Program Files) - updates itself',
    appimage: 'AppImage - updates itself',
    winget: 'Installed with winget - update with: winget upgrade mtgmz14.Vytty',
    store: 'Microsoft Store - updated by the Store',
  };

  // Settings -> Integrations: NetBox, ssh:// links, external tools.
  function integrationsPane(s, set, field, check, select, text, rerender) {
    const nb = s.integrations.netbox;
    const out = [el('h3', { text: 'Integrations' })];

    // ------------------------------------------------------------ NetBox
    const token = el('input.input', { type: 'password', autocomplete: 'new-password', spellcheck: false, placeholder: App.vault.unlocked ? 'API token (read-only is enough)' : 'Unlock the vault to store the token' });
    if (App.vault.unlocked) {
      vytty.vault.get('integration:netbox').then((v) => { if (v && v.token) token.placeholder = 'Saved in the vault - leave empty to keep it'; }).catch(() => {});
    }
    const status = el('div.notice.hidden');
    const show = (msg, kind) => { status.className = `notice ${kind || 'info'}`; status.textContent = msg; };
    const saveToken = async () => {
      const t = token.value.trim();
      if (!t) return true;
      if (!App.vault.unlocked) { show('Unlock the vault (status bar) to store the token.', 'danger'); return false; }
      try { await vytty.vault.set('integration:netbox', { token: t }); } catch (e) { show(`Token not saved: ${e.message}`, 'danger'); return false; }
      token.value = '';
      token.placeholder = 'Saved in the vault - leave empty to keep it';
      return true;
    };
    token.addEventListener('change', saveToken); // Enter, or leaving the field
    const busy = (btn, on) => { btn.disabled = on; };
    const testBtn = el('button.btn', { type: 'button' }, 'Test connection');
    const syncBtn = el('button.btn.primary', { type: 'button' }, 'Sync now');
    testBtn.addEventListener('click', async () => {
      busy(testBtn, true);
      try {
        const r = await vytty.netbox.test(App.Integrations.netboxOpts(nb, token.value.trim() || undefined));
        show(`Connected to NetBox ${r.version}.`, 'ok');
      } catch (e) { show(e.message, 'danger'); }
      busy(testBtn, false);
    });
    syncBtn.addEventListener('click', async () => {
      busy(syncBtn, true);
      try {
        if (await saveToken()) {
          await App.saveSettings();
          const r = await App.Integrations.netboxSync();
          if (r) show(`Synced: ${r.added} added, ${r.updated} updated.`, 'ok');
        }
      } catch (e) { show(e.message, 'danger'); }
      busy(syncBtn, false);
    });
    out.push(
      el('h4', { text: 'NetBox' }),
      field('NetBox URL', text('integrations.netbox.url', { placeholder: 'https://netbox.example.com' })),
      field('API token', token, 'Stored encrypted in the vault, never in settings.json.'),
      el('div.field-row',
        field('Device filter', text('integrations.netbox.deviceFilter', { placeholder: 'status=active&site=dc1' }), 'NetBox API query parameters'),
        field('Group into folders by', select('integrations.netbox.groupBy', [['site/role', 'Site / role'], ['site', 'Site'], ['tenant/site', 'Tenant / site'], ['role', 'Role'], ['none', 'No subfolders']]))),
      el('div.field-row',
        field('Connect to', select('integrations.netbox.hostFrom', [['ip', 'Primary IP'], ['dns', 'DNS name of the primary IP'], ['name', 'Device name']])),
        field('Domain for device names', text('integrations.netbox.domain', { placeholder: 'optional, e.g. corp.example' })),
        field('Protocol', select('integrations.netbox.protocol', [['ssh', 'SSH'], ['telnet', 'Telnet']])),
        field('Username', text('integrations.netbox.username', { placeholder: 'optional' }))),
      check('integrations.netbox.includeVMs', 'Include virtual machines'),
      field('Virtual machine filter', text('integrations.netbox.vmFilter', { placeholder: 'status=active' }), 'NetBox API query parameters'),
      el('div.btn-row', testBtn, syncBtn),
      status,
      nb.lastSync ? el('p.muted', { text: `Last sync: ${new Date(nb.lastSync).toLocaleString()}` }) : null);

    // ------------------------------------------------------------- links
    const linkInfo = el('p.muted', { text: 'Checking…' });
    const linkBtn = el('button.btn', { type: 'button', disabled: true }, '…');
    const refreshLinks = async () => {
      let st;
      try { st = await vytty.urlHandler.status(); } catch { st = { available: false }; }
      if (!st.available) {
        linkInfo.textContent = App.info.platform === 'win32' ? 'Available in the release builds.' : 'Available on Windows.';
        linkBtn.classList.add('hidden');
        return;
      }
      linkInfo.textContent = st.registered ? `ssh:// and telnet:// links open in Vytty (${st.exe}).` : 'ssh:// and telnet:// links open in another program (or nowhere).';
      linkBtn.disabled = false;
      linkBtn.textContent = st.registered ? 'Stop handling links' : 'Open ssh:// and telnet:// links with Vytty';
      linkBtn.onclick = async () => {
        try {
          await vytty.urlHandler.set(!st.registered);
          set('integrations.urlHandler', !st.registered);
        } catch (e) { toast(e.message, 'error'); }
        refreshLinks();
      };
    };
    refreshLinks();
    out.push(
      el('h4', { text: 'ssh:// and telnet:// links' }),
      linkInfo, el('div.btn-row', linkBtn));

    // ---------------------------------------------------- external tools
    const tools = s.externalTools;
    const list = el('div');
    const saveTools = () => set('externalTools', tools);
    const renderTools = () => {
      list.replaceChildren(...(tools.length ? tools.map((t) => {
        const name = el('input.input', { type: 'text', value: t.name || '', placeholder: 'Name' });
        const prog = el('input.input', { type: 'text', value: t.type === 'url' ? '(web browser)' : (t.path || ''), placeholder: 'Program path', disabled: t.type === 'url', spellcheck: false });
        const args = el('input.input.mono', { type: 'text', value: t.args || '', placeholder: '{host} {port} {user}', spellcheck: false });
        const upd = () => { t.name = name.value; if (t.type !== 'url') t.path = prog.value.trim(); t.args = args.value; saveTools(); };
        [name, prog, args].forEach((n) => n.addEventListener('input', upd));
        const on = el('input', { type: 'checkbox', checked: t.enabled !== false, title: 'In the menus', on: { change: () => { t.enabled = on.checked; saveTools(); } } });
        // The rest: which sessions it is for, and arguments only with a user name.
        const more = el('button.icon-btn', { type: 'button', title: 'More', on: { click: () => {
          const r = more.getBoundingClientRect();
          const of = t.protocols || ['ssh', 'telnet'];
          UI.contextMenu(r.left - 160, r.bottom + 2, [
            { header: 'For sessions' },
            ...[['ssh', 'SSH'], ['telnet', 'Telnet']].map(([p, l]) => ({ label: l, checked: of.includes(p), action: () => { t.protocols = of.includes(p) ? of.filter((x) => x !== p) : [...of, p]; saveTools(); } })),
            t.type === 'url' ? null : '-',
            t.type === 'url' ? null : { label: 'Arguments with a user name…', action: async () => {
              const a = await inputBox('Arguments with a user name', 'Added when the session has a user name', { value: t.userArgs || '', placeholder: '-l {user}' });
              if (a) { t.userArgs = a.value.trim(); saveTools(); }
            } },
          ]);
        } } }, icon('more', 14));
        const browse = el('button.icon-btn', { type: 'button', title: 'Browse…', disabled: t.type === 'url', on: { click: async () => { const p = await vytty.dialog.openFile({ title: 'Program' }); if (p) { prog.value = p; upd(); } } } }, icon('folder', 14));
        const del = el('button.icon-btn', { type: 'button', title: 'Remove', on: { click: () => { tools.splice(tools.indexOf(t), 1); saveTools(); renderTools(); } } }, icon('trash', 14));
        return el('div.tool-row', on, name, prog, args, browse, more, del);
      }) : [el('p.muted', { text: 'No tools yet.' })]));
    };
    renderTools();
    const addPreset = async (e) => {
      const r = e.currentTarget.getBoundingClientRect();
      let presets = [];
      try { presets = await vytty.tools.presets(); } catch { /* ignore */ }
      UI.contextMenu(r.left, r.bottom + 2, [
        ...presets.map((p) => ({ label: `${p.name}${p.installed ? '' : ' (not found)'}`, action: () => { tools.push({ id: uid(), enabled: true, ...p, installed: undefined }); saveTools(); renderTools(); } })),
        '-',
        { label: 'Custom program…', action: () => { tools.push({ id: uid(), enabled: true, name: 'New tool', type: 'program', path: '', args: '{host}', protocols: ['ssh', 'telnet'] }); saveTools(); renderTools(); } },
        { label: 'Custom web address…', action: () => { tools.push({ id: uid(), enabled: true, name: 'Web UI', type: 'url', args: 'https://{host}/', protocols: ['ssh', 'telnet'] }); saveTools(); renderTools(); } },
      ]);
    };
    out.push(
      el('h4', { text: 'External tools' }),
      el('p.muted', { text: 'Placeholders: {host} {port} {user} {userAt} {name} {protocol} {keyPath}. Programs are started directly (no shell), only when you pick them.' }),
      list,
      el('div.btn-row', el('button.btn.small', { type: 'button', on: { click: addPreset } }, icon('plus', 12), 'Add tool')));
    return out;
  }

  async function openSettings(section = 'Appearance') {
    const s = App.settings;
    const save = debounce(() => App.saveSettings(), 250);
    const set = (path, value) => {
      const keys = path.split('.');
      let o = s;
      for (const k of keys.slice(0, -1)) o = o[k];
      o[keys[keys.length - 1]] = value;
      if (path === 'fontSize') s.zoom = 0;
      save();
    };
    const get = (path) => path.split('.').reduce((o, k) => (o ? o[k] : undefined), s);

    // Hints sit behind a "?" next to the label: no descriptions next to the controls.
    const field = (label, control, hint) => el('label.field', el('span', label, hint ? help(hint) : null), control);
    const check = (path, label, hint) => {
      const cb = el('input', { type: 'checkbox', checked: !!get(path) });
      cb.addEventListener('change', () => set(path, cb.checked));
      return el('label.check', cb, el('span', { text: label }), hint ? help(hint) : null);
    };
    const select = (path, options, cast = String) => {
      const sel = el('select.input', options.map(([v, l]) => el('option', { value: String(v), text: l })));
      sel.value = String(get(path));
      sel.addEventListener('change', () => set(path, cast(sel.value)));
      return sel;
    };
    const text = (path, props = {}, cast = String) => {
      const inp = el('input.input', { type: 'text', value: get(path) ?? '', spellcheck: false, ...props });
      inp.addEventListener('input', () => set(path, cast(inp.value)));
      return inp;
    };
    // Counts when it is complete (Enter, or leaving the field): half a number
    // is another number. Then the field shows what is really used.
    const num = (path, min, max, props = {}) => {
      const inp = el('input.input', { type: 'number', value: get(path) ?? '', min, max, ...props });
      const commit = () => {
        const v = inp.value.trim() === '' || !Number.isFinite(Number(inp.value)) ? get(path) : Math.max(min, Math.min(max, Number(inp.value)));
        inp.value = v;
        if (v !== get(path)) set(path, v);
      };
      inp.addEventListener('change', commit);
      return inp;
    };

    const sections = {};

    // ----------------------------------------------------- appearance
    sections.Appearance = () => {
      const grid = el('div.theme-grid');
      const ink = (th, c, text) => el('span', { style: { color: th.term[c] }, text });
      const paint = () => grid.replaceChildren(...Object.entries(App.themes).map(([id, th]) => pressable(el(`div.theme-card${s.theme === id ? '.sel' : ''}`, {
        on: { click: async () => { await App.setTheme(id); paint(); [...grid.children].find((c) => c.classList.contains('sel'))?.focus(); } },
      }, el('div.preview', { style: { background: th.term.background, color: th.term.foreground } },
        ink(th, 'green', 'user@host'), ':', ink(th, 'blue', '~'), '$ ls', el('br'), ink(th, 'blue', 'docs'), '  ', ink(th, 'green', 'run.sh'), '  ', ink(th, 'red', 'db.tgz')),
      el('div.tname', { text: th.name, style: { background: th.ui.panel, color: th.ui.text } })))));
      paint();
      const styles = el('div.segmented', Object.entries(VYTTY_UI_STYLES).map(([id, st]) => el(`button${(s.uiStyle || 'minimal') === id ? '.active' : ''}`, {
        type: 'button', title: st.desc, on: { click: async () => { await App.setStyle(id); rerender(); } },
      }, st.name)));
      return [
        el('h3', { text: 'Appearance' }),
        el('h4', { text: 'Interface' }), styles,
        el('h4', { text: 'Colors' }), grid,
        el('h4', { text: 'Terminal font' }),
        el('div.field-row',
          field('Font family', text('fontFamily'), 'Any installed monospace font, comma separated fallbacks'),
          field('Size', num('fontSize', 8, 32)),
          field('Line height', num('lineHeight', 1, 2, { step: 0.05 }))),
        el('div.field-row',
          field('Cursor', select('cursorStyle', [['block', 'Block'], ['bar', 'Bar'], ['underline', 'Underline']])),
          field('Scrollback lines', num('scrollback', 1000, 500000))),
        check('cursorBlink', 'Blinking cursor'),
      ];
    };

    // ----------------------------------------------- terminal & mouse
    sections['Mouse & clipboard'] = () => {
      // A preset sets several options at once; each stays changeable below,
      // and the preset that matches them is marked.
      const presets = el('div.segmented', VyttyKeys.PRESETS.map(([id, name, values]) => el('button', {
        type: 'button', dataset: { preset: id }, on: { click: () => { Object.assign(s, values); save(); rerender(); } },
      }, name)));
      const mark = () => { const like = VyttyKeys.presetOf(s); for (const b of presets.children) b.classList.toggle('active', b.dataset.preset === like); };
      mark();
      return el('div', { on: { change: () => setTimeout(mark) } },
        el('h3', { text: 'Mouse & clipboard' }),
        el('div.field', el('span', 'Preset', help('Sets copy on select, right and middle click and Ctrl+C / Ctrl+V the way these programs do.')), presets),
        check('copyOnSelect', 'Copy selected text to the clipboard automatically'),
        check('smartCopyPaste', 'Ctrl+C copies the selection, Ctrl+V pastes', 'Without a selection Ctrl+C interrupts as usual (^C). Ctrl+Shift+C / Ctrl+Shift+V keep working; all keys: Settings → Keyboard.'),
        check('trimSelection', 'Trim trailing spaces from copied lines'),
        check('remoteCopy', 'Let programs on the server copy to the clipboard', 'tmux, vim and others (OSC 52). With tmux "set -g mouse on", select with the mouse and it is copied; or hold Shift to select in Vytty instead of tmux.'),
        field('Right click', select('rightClick', [
          ['paste', 'Paste clipboard'],
          ['smart', 'Copy the selection, otherwise paste'],
          ['smart-menu', 'Copy the selection, otherwise show the menu'],
          ['menu', 'Show context menu'],
          ['none', 'Do nothing'],
        ]), 'Shift + right click always opens the context menu'),
        field('Middle click', select('middleClick', [['paste', 'Paste clipboard'], ['none', 'Do nothing']])),
        check('confirmMultilinePaste', 'Ask before pasting multiple lines'),
        check('confirmPasteEnter', 'Ask before pasting text that ends with Enter', 'A line break at the end runs the command at once, even a single line.'),
        field('Word separators (double-click selection)', text('wordSeparator')),
        el('h4', { text: 'Behaviour' }),
        field('Bell', select('bell', [['none', 'Off'], ['visual', 'Flash'], ['sound', 'Sound'], ['both', 'Sound and flash']]), 'What happens when a program rings the bell - for example Backspace on an empty line.'),
        check('reconnectKey', 'Press R in a disconnected tab to reconnect'),
        check('confirmCloseConnected', 'Ask before closing a connected session', 'Closing a tab or quitting Vytty while sessions are connected. "Do not ask again" in that question turns this off.'));
    };

    // ------------------------------------------------------- keyboard
    sections.Keyboard = () => {
      const rows = el('div.key-rows');
      let recording = null;
      const paint = () => {
        const map = VyttyKeys.keymap(s, { smart: false });
        const smart = s.smartCopyPaste ? Object.fromEntries(VyttyKeys.SMART.map(([k, id]) => [id, k])) : {};
        rows.replaceChildren(...VyttyKeys.ACTIONS.map(([id, label]) => {
          const chip = (k, removable) => el('span.key-chip', el('kbd', { text: k }), removable
            ? el('button.icon-btn', { type: 'button', title: 'Remove', on: { click: () => { set('keys', VyttyKeys.unassign(s, id, k)); paint(); } } }, icon('x', 10))
            : null);
          const add = el('button.icon-btn.key-add', { type: 'button', title: 'Add a key', on: { click: () => record(add, id) } }, icon('plus', 12));
          const own = s.keys && Array.isArray(s.keys[id]);
          const reset = own ? el('button.btn.small', { type: 'button', on: { click: () => { const k = { ...s.keys }; delete k[id]; set('keys', k); paint(); } } }, 'Default') : null;
          return el('div.key-row', el('span.key-name', { text: label }),
            el('span.key-list', ...VyttyKeys.keysOf(map, id).map((k) => chip(k, true)), smart[id] ? chip(smart[id], false) : null, add), reset);
        }), el('div.key-row', el('span.key-name', { text: 'Go to tab 1…9' }), el('span.key-list', el('span.key-chip', el('kbd', { text: 'Alt+1…9' })))));
      };
      // The next key pressed on the button becomes a key of the action;
      // Escape or clicking elsewhere cancels.
      const record = (btn, id) => {
        if (recording) return;
        recording = btn;
        btn.replaceChildren(el('span', { text: 'Press keys…' }));
        btn.classList.add('recording');
        btn.focus();
        const stop = () => {
          btn.removeEventListener('keydown', onKey, true);
          btn.removeEventListener('blur', stop);
          recording = null;
          paint();
        };
        const onKey = (e) => {
          const plain = !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey;
          if (e.key === 'Tab' && plain) return; // moves the focus: cancels
          e.preventDefault();
          e.stopPropagation();
          if (['Control', 'Shift', 'Alt', 'Meta', 'AltGraph'].includes(e.key)) return;
          if (e.key === 'Escape' && plain) { stop(); return; }
          const key = VyttyKeys.combo(e);
          const why = VyttyKeys.problem(key) || (s.smartCopyPaste && VyttyKeys.SMART.some(([k]) => k === key) ? `${key} is set in Mouse & clipboard` : '');
          if (why) { toast(`${key}: ${why}`, 'error', 2500); return; }
          const r = VyttyKeys.assign(s, id, key);
          set('keys', r.keys);
          if (r.from) toast(`${key} removed from "${VyttyKeys.LABELS[r.from]}"`, 'info', 2500);
          else if (id !== 'copy' && VyttyKeys.isControlChar(key)) toast(`${key} no longer reaches programs in the terminal`, 'info', 3000);
          stop();
        };
        btn.addEventListener('keydown', onKey, true);
        btn.addEventListener('blur', stop);
      };
      paint();
      return [
        el('h3', { text: 'Keyboard' }),
        rows,
        el('div.btn-row', el('button.btn.small', { type: 'button', on: { click: () => { set('keys', {}); paint(); } } }, 'Restore all defaults')),
      ];
    };

    // ----------------------------------------------------- highlighting
    sections.Highlighting = () => {
      const preview = el('div.hl-preview', { style: { background: App.theme.term.background, color: App.theme.term.foreground } });
      const profileSel = el('select.input', Object.entries(VyttyHighlight.PROFILES).map(([k, n]) => el('option', { value: k, text: n })));
      profileSel.value = s.highlight.defaultProfile;
      // A rule is tried out before it is used (highlight.js).
      const refresh = debounce(async () => {
        await VyttyHighlight.check(s.highlight.customRules);
        rulesBox.querySelectorAll('.rule-row').forEach((n) => n._mark());
        draw();
      }, 200);
      const draw = () => { preview.replaceChildren(...ansiNodes(VyttyHighlight.preview(SAMPLE, profileSel.value, s.highlight.customRules))); };
      profileSel.addEventListener('change', () => { set('highlight.defaultProfile', profileSel.value); refresh(); });

      const rulesBox = el('div');
      const styleOptions = ['red', 'green', 'yellow', 'blue', 'magenta', 'cyan', 'gray', 'brightRed', 'brightGreen', 'brightYellow', 'brightBlue', 'brightMagenta', 'brightCyan', 'bold red', 'bold green', 'bold yellow', 'bold', 'inverse', 'underline', 'italic gray'];
      const renderRules = () => {
        rulesBox.replaceChildren(...s.highlight.customRules.map((r) => {
          const en = el('input', { type: 'checkbox', checked: r.enabled !== false, title: 'Enabled' });
          const name = el('input.input', { type: 'text', value: r.name || '', placeholder: 'Name' });
          const pat = el('input.input.mono', { type: 'text', value: r.pattern || '', placeholder: 'Regex, e.g. \\bORDER-\\d+\\b', spellcheck: false });
          const style = el('select.input', styleOptions.map((o) => el('option', { value: o, text: o })));
          style.value = r.style || 'yellow';
          const same = el(`button.icon-btn${/i/.test(r.flags || 'i') ? '' : '.on'}`, { type: 'button', title: 'Match case', on: { click: () => { r.flags = /i/.test(r.flags || 'i') ? (r.flags || '').replace('i', '') || 'm' : `${r.flags.replace('m', '')}i`; same.classList.toggle('on'); save(); refresh(); } } }, el('span.lbl', { text: 'Aa' }));
          const mark = () => {
            let why = '';
            try { new RegExp(pat.value); } catch (e) { why = e.message; }
            if (!why && VyttyHighlight.tooSlow(r)) why = 'Not used: this pattern takes too long on some lines';
            pat.style.borderColor = why ? 'var(--danger)' : '';
            pat.title = why;
          };
          const upd = () => {
            Object.assign(r, { enabled: en.checked, name: name.value, pattern: pat.value, style: style.value });
            mark();
            save();
            refresh();
          };
          [en, name, pat, style].forEach((n) => n.addEventListener('input', upd));
          return Object.assign(el('div.rule-row', en, name, pat, same, style, el('button.icon-btn', { type: 'button', title: 'Remove', on: { click: () => { s.highlight.customRules.splice(s.highlight.customRules.indexOf(r), 1); save(); renderRules(); refresh(); } } }, icon('trash', 14))), { _mark: mark });
        }));
      };
      renderRules();
      draw();
      refresh();
      const enabled = check('highlight.enabled', 'Enable syntax highlighting');
      return [
        el('h3', { text: 'Syntax highlighting' }),
        enabled,
        field('Default profile for new sessions', profileSel, 'Auto: general highlighting (logs, services, addresses, errors); network device rules are added while a router or switch prompt (e.g. R1#) is on screen. Each session can override it; the status bar switches it per tab.'),
        el('h4', { text: 'Preview' }), preview,
        el('h4', { text: 'Custom rules (applied before the built-in ones)' }),
        rulesBox,
        el('button.btn.small', { type: 'button', on: { click: () => { s.highlight.customRules.push({ id: uid(), name: '', pattern: '', style: 'yellow', enabled: true }); renderRules(); } } }, icon('plus', 12), 'Add rule'),
      ];
    };

    // ---------------------------------------------------------- logging
    sections.Logging = () => {
      const dir = text('logging.dir', { placeholder: App.info.logDir });
      return [
        el('h3', { text: 'Session logging' }),
        check('logging.enabled', 'Log session output', 'One file per host and day: hostname#YYYY-MM-DD.log. The hostname is read from the prompt (e.g. user@host:~$, R1#), so all sessions to the same host that day append to the same file, with open/close markers. Without a recognised prompt the session\'s address is used. Escape codes are stripped.'),
        field('Log folder', el('div.with-btn', dir, el('button.btn', { type: 'button', on: { click: async () => { const p = await vytty.dialog.openDir(); if (p) { dir.value = p; set('logging.dir', p); } } } }, 'Browse'),
          el('button.btn', { type: 'button', on: { click: () => App.openLogs() } }, 'Open')), 'Leave empty for the data folder'),
        check('logging.timestamps', 'Prefix every line with a timestamp [HH:MM:SS]'),
        check('logging.sessionTag', 'Prefix every line with the session name', '(keeps parallel sessions readable)'),
      ];
    };

    // ------------------------------------------------------ connections
    sections.Connections = () => [
      el('h3', { text: 'Connections' }),
      el('h4', { text: 'SSH' }),
      el('div.field-row',
        field('Keepalive interval (seconds, 0 = off)', num('ssh.keepaliveInterval', 0, 3600)),
        field('Connect timeout (ms)', num('ssh.readyTimeout', 3000, 120000))),
      check('ssh.legacyAlgorithms', 'Allow legacy algorithms by default', 'For sessions that do not say otherwise'),
      el('h4', { text: 'Telnet and serial' }),
      check('telnet.autoLogin', 'Auto-login: answer Username/Password prompts', 'For sessions that do not say otherwise'),
    ];

    // ----------------------------------------------------------- vault
    sections['Vault & security'] = () => {
      const st = App.vault;
      const box = el('div');
      const info = el('div.kv',
        el('span.k', { text: 'Status' }), el('span.v', { text: !st.exists ? 'Not set up' : st.unlocked ? 'Unlocked' : 'Locked' }),
        el('span.k', { text: 'Protection' }), el('span.v', { text: st.mode === 'master' ? 'Master password (AES-256-GCM, scrypt)' : st.mode === 'none' ? 'No master password (obfuscated only)' : '-' }),
        el('span.k', { text: 'Stored credentials' }), el('span.v', { text: String(st.count ?? '-') }),
        st.mode === 'master' ? el('span.k', { text: 'On this computer' }) : null,
        st.mode === 'master' ? el('span.v', { text: st.remembered ? 'Remembered - unlocks at start' : 'Asks at every start' }) : null);
      box.append(info, el('div', { style: { display: 'flex', gap: '8px', marginTop: '14px', flexWrap: 'wrap' } },
        st.unlocked && st.mode === 'master' ? el('button.btn', { type: 'button', on: { click: async () => { await App.vaultLock(); rerender(); } } }, icon('lock', 14), 'Lock now') : null,
        !st.unlocked && st.exists ? el('button.btn', { type: 'button', on: { click: async () => { await App.vaultUnlock(); rerender(); } } }, icon('unlock', 14), 'Unlock') : null,
        st.unlocked ? el('button.btn', { type: 'button', on: { click: async () => { await App.vaultChangeMaster(); rerender(); } } }, icon('key', 14), st.mode === 'master' ? 'Change master password' : 'Set a master password') : null,
        st.mode === 'master' && st.canRemember && st.remembered ? el('button.btn', { type: 'button', on: { click: async () => { await App.vaultForget(); rerender(); } } }, icon('key', 14), 'Forget on this computer') : null,
        st.mode === 'master' && st.canRemember && !st.remembered && st.unlocked ? el('button.btn', { type: 'button', on: { click: async () => { await App.vaultRemember(); rerender(); } } }, icon('key', 14), 'Remember on this computer') : null,
        !st.exists ? el('button.btn.primary', { type: 'button', on: { click: async () => { await App.vaultSetup(); rerender(); } } }, 'Set up vault') : null));
      return [el('h3', { text: 'Vault & security' }),
        st.mode === 'none' ? el('div.notice', { text: 'Passwords are encrypted with a built-in key. Anyone with the data folder can decrypt them. Set a master password for real protection.' }) : null,
        box];
    };

    // ----------------------------------------------------- credentials
    sections.Credentials = () => App.Credentials.pane(rerender);

    // -------------------------------------------------------- sessions
    sections['Import / export'] = () => {
      const IMPORTS = [
        ['mobaxterm', 'MobaXterm…'], ['putty', 'PuTTY / KiTTY (.reg)…'], ['securecrt', 'SecureCRT (XML)…'], ['securecrt-dir', 'SecureCRT session folder…'],
        ['mremoteng', 'mRemoteNG…'], ['tabby', 'Tabby…'], ['sshconfig', 'OpenSSH config…'], ['csv', 'CSV…'],
      ];
      const importBtn = ([fmt, label]) => el('button.btn', {
        type: 'button', title: App.Integrations.HELP[fmt] || '',
        on: { click: () => App.Integrations.importFrom(fmt) },
      }, label);
      return [
        el('h3', { text: 'Import / export' }),
        el('h4', { text: 'Vytty' }),
        el('div.btn-row',
          el('button.btn', { type: 'button', on: { click: exportSessions } }, icon('download', 14), 'Export sessions & settings…'),
          el('button.btn', { type: 'button', on: { click: importSessions } }, icon('upload', 14), 'Import sessions & settings…')),
        el('p.muted', { text: 'Settings and passwords are optional. Log folders, sync jobs, tools, integrations and sidebar layout stay on this computer.' }),
        el('h4', { text: 'Import from other tools' }),
        el('div.btn-row', IMPORTS.map(importBtn)),
        el('div.btn-row', el('button.btn', { type: 'button', on: { click: bulkPasswords } }, icon('key', 14), 'Add passwords in bulk…')),
        el('h4', { text: 'Export for other tools' }),
        el('div.btn-row',
          el('button.btn', { type: 'button', on: { click: () => App.Integrations.exportAs('sshconfig') } }, 'OpenSSH config…'),
          el('button.btn', { type: 'button', on: { click: () => App.Integrations.exportAs('csv') } }, 'CSV (Excel)…'),
          el('button.btn', { type: 'button', on: { click: () => App.Integrations.exportAs('ansible') } }, 'Ansible inventory…')),
      ];
    };

    sections.Integrations = () => integrationsPane(s, set, field, check, select, text, rerender);

    sections.About = () => [
      el('h3', { text: 'About Vytty' }),
      el('div.kv',
        el('span.k', { text: 'Version' }), el('span.v', { text: App.info.version }),
        el('span.k', { text: 'Data folder' }), el('span.v', el('a', { href: '#', text: App.info.dataDir, on: { click: (e) => { e.preventDefault(); vytty.openPath(App.info.dataDir).catch((x) => toast(x.message, 'error')); } } }), App.DataFolder.button()),
        el('span.k', { text: 'Log folder' }), el('span.v', { text: App.info.logDir }),
        el('span.k', { text: 'Serial support' }), el('span.v', { text: App.info.capabilities.serial ? 'yes' : 'no' }),
        el('span.k', { text: 'Local shells' }), el('span.v', { text: App.info.capabilities.local ? 'yes' : 'no' }),
        el('span.k', { text: 'License' }), el('span.v', { text: 'MIT' })),
      el('h4', { text: 'Updates' }),
      check('updates.autoCheck', 'Check for new versions automatically', '(at startup and every 6 hours)'),
      field('When a new version is available', select('updates.install', [['ask', 'Ask, then download, verify and install it'], ['notify', 'Only tell me - I download it myself']]),
        'Downloads are installed only when their SHA-256 matches the release\'s signed checksum list (Ed25519). "Only tell me" never downloads anything, which suits managed work PCs.'),
      el('div.kv', { style: { margin: '6px 0 12px' } },
        el('span.k', { text: 'Installation' }), el('span.v', { text: INSTALL_LABEL[App.info.install && App.info.install.mode] || 'Development copy' })),
      el('button.btn.small', { type: 'button', on: { click: () => App.checkUpdates(true) } }, icon('download', 12), 'Check for updates now'),
      el('div', { style: { marginTop: '16px' } }, el('button.btn.small', { type: 'button', on: { click: () => vytty.win.devtools() } }, 'Developer tools')),
    ];

    const icons = { Appearance: 'palette', 'Mouse & clipboard': 'copy', Keyboard: 'keyboard', Highlighting: 'code', Logging: 'logs', Connections: 'server', 'Vault & security': 'lock', Credentials: 'key', 'Import / export': 'download', Integrations: 'link', About: 'info' };
    const nav = el('div.settings-nav');
    const content = el('div.settings-content');
    let current = sections[section] ? section : 'Appearance';
    const rerender = () => {
      nav.replaceChildren(...Object.keys(sections).map((k) => el(`button${k === current ? '.active' : ''}`, { type: 'button', on: { click: () => { current = k; rerender(); } } }, icon(icons[k], 14), k)));
      content.replaceChildren(...[].concat(sections[current]()).filter(Boolean));
      const scroller = content.closest('.modal-body');
      if (scroller) scroller.scrollTop = 0;
    };
    rerender();
    await modal({ title: 'Settings', width: 820, className: 'tall', focus: 'primary', body: el('div.settings', nav, content), buttons: [{ label: 'Done', primary: true }] });
    await App.saveSettings();
  }

  function settingsChoices(groups, label) {
    const all = el('input', { type: 'checkbox' });
    const items = groups.map(([name, patch]) => ({ name, patch, cb: el('input', { type: 'checkbox' }) }));
    const selected = () => items.filter((item) => item.cb.checked);
    all.addEventListener('change', () => { for (const { cb } of items) cb.checked = all.checked; });
    const update = () => {
      const n = selected().length;
      all.checked = n === items.length;
      all.indeterminate = n > 0 && !all.checked;
    };
    return {
      body: el('div', el('label.check', all, el('strong', { text: label })),
        el('div', { style: { marginLeft: '22px' }, on: { change: update } },
          items.map(({ name, cb }) => el('label.check', cb, el('span', { text: name }))))),
      patch: () => Object.assign({}, ...selected().map((item) => item.patch)),
    };
  }

  async function exportSessions() {
    const choices = settingsChoices(VyttySettings.groups(App.settings), 'Include application settings');
    const password = el('input.input', { type: 'password', autocomplete: 'new-password', placeholder: 'Leave empty to omit passwords' });
    const ok = await modal({
      title: 'Export Vytty sessions', width: 490,
      body: [
        el('p', { text: 'The file includes all sessions, folders and credential profiles.' }),
        choices.body,
        el('label.field', el('span', { text: 'Export password (optional)' }), password),
        el('p.muted', { text: 'Only saved passwords and other vault secrets are encrypted. Sessions, settings and snippet text are readable in the JSON file.' }),
      ],
      buttons: [{ label: 'Cancel', value: false }, { label: 'Export…', value: true, primary: true }],
    });
    if (!ok) return;
    if (password.value && !App.vault.unlocked) { toast('Unlock the vault to export passwords', 'error'); return; }
    try {
      const file = await vytty.sessions.export(App.tree, password.value || null, choices.patch());
      if (file) toast(`Exported to ${file}`, 'ok');
    } catch (e) { toast(e.message, 'error'); }
  }

  async function importSessions() {
    try {
      const file = await vytty.sessions.importRead();
      if (!file) return;
      const data = { ...file, ...VyttyClean.tree(file, uid) };
      const groups = VyttySettings.groups(data.settings);
      const sessions = data.sessions?.length || 0;
      const folders = data.folders?.length || 0;
      const credentials = data.credentials?.length || 0;
      const tree = el('input', { type: 'checkbox', checked: !!(sessions || folders || credentials) });
      const choices = groups.length ? settingsChoices(groups, 'Replace selected application settings') : null;
      if (!tree.checked && !choices) { toast('Nothing to import in this file', 'error'); return; }
      const ok = await modal({
        title: 'Import from Vytty', width: 490,
        body: [
          tree.checked ? el('label.check', tree, el('span', { text: `Add sessions (${sessions}), folders (${folders}) and credential profiles (${credentials})` })) : null,
          data.secrets ? el('p.muted', { text: App.vault.unlocked ? 'You can enter the export password when adding sessions.' : 'Vault locked. Saved passwords will be skipped.' }) : null,
          choices ? choices.body : null,
          choices ? el('p.muted', { text: 'Checked settings replace the corresponding values and lists on this computer. Only use settings from a file you trust.' }) : null,
        ],
        buttons: [{ label: 'Cancel', value: false }, { label: 'Import', value: true, primary: true, validate: () => {
          if (tree.checked || (choices && Object.keys(choices.patch()).length)) return true;
          toast('Select something to import', 'error');
          return false;
        } }],
      });
      if (!ok) return;
      const patch = choices?.patch() || {};
      if (tree.checked) {
        // The password first: a wrong one must not leave half an import behind.
        const password = data.secrets && App.vault.unlocked ? await exportPassword(data.secrets) : '';
        if (password === null) return;
        await addSessions(data, password);
      }
      if (Object.keys(patch).length) {
        const next = VyttySettings.merge(App.settings, patch);
        await vytty.settings.save(next);
        Object.assign(App.settings, next);
        App.applyTheme();
        App.emit('settings');
        App.emit('layout');
        toast(tree.checked ? `Imported ${App.count(sessions, 'session')} and settings` : 'Imported settings', 'ok');
      } else {
        toast(`Imported ${App.count(sessions, 'session')}`, 'ok');
      }
    } catch (e) { toast(e.message, 'error'); }
  }

  // The password the file was exported with, checked; '' for an import without
  // the passwords, null to cancel.
  async function exportPassword(secrets) {
    const pw = el('input.input', { type: 'password', autofocus: true, spellcheck: false });
    const err = el('div.notice.danger.hidden', { role: 'alert' });
    return modal({
      title: 'Import passwords',
      body: [err, el('label.field', el('span', { text: 'Export password used for this file' }), pw)],
      buttons: [
        { label: 'Import without passwords', value: '', left: true },
        { label: 'Cancel', value: null },
        { label: 'Import', primary: true, result: () => pw.value, validate: async () => {
          try { await vytty.sessions.checkSecrets(secrets, pw.value); return true; } catch (e) {
            err.textContent = e.message;
            err.classList.remove('hidden');
            pw.select();
            return false;
          }
        } },
      ],
    });
  }

  async function addSessions(data, password) {
    const folderMap = {};
    const idMap = {};
    for (const f of data.folders || []) folderMap[f.id] = uid();
    for (const f of data.folders || []) App.tree.folders.push({ ...f, id: folderMap[f.id], parentId: f.parentId ? folderMap[f.parentId] : null });
    for (const s of data.sessions || []) idMap[s.id] = uid();
    // Jump hosts point at sessions of the same file (sessions already in the
    // tree are left alone, even if their ids happen to match).
    for (const s of data.sessions || []) {
      App.tree.sessions.push({ ...s, id: idMap[s.id], folderId: s.folderId ? folderMap[s.folderId] || null : null, jumpId: s.jumpId ? idMap[s.jumpId] || null : null });
    }
    const credMap = {};
    if (!App.tree.credentials) App.tree.credentials = [];
    for (const c of data.credentials || []) {
      credMap[c.id] = uid();
      idMap[`cred:${c.id}`] = `cred:${credMap[c.id]}`;
      App.tree.credentials.push({ ...c, id: credMap[c.id] });
    }
    for (const s of data.sessions || []) {
      const ns = App.session(idMap[s.id]);
      if (ns && s.credentialId && s.credentialId !== 'none') ns.credentialId = credMap[s.credentialId] || null;
    }
    await App.saveTree();
    if (data.secrets && !App.vault.unlocked) toast('Vault locked - passwords were not imported', 'error');
    if (password) {
      try { await vytty.sessions.importSecrets(data.secrets, password, idMap); } catch (e) { toast(`Passwords not imported: ${e.message}`, 'error', 0); }
    }
  }

  // Attach passwords in bulk. The user pastes one session per line:
  //   host  user  password    or    host  password    or    name  password
  // (separated by tab, comma, or 2+ spaces). Matches by host+user, then host, then name.
  async function bulkPasswords() {
    if (!App.vault.unlocked) {
      toast('Unlock the vault first (status bar) to store passwords', 'error');
      return;
    }
    const ta = el('textarea.input', { rows: 10, spellcheck: false, placeholder: 'web-01\tadmin\tS3cret!\n10.0.0.2, admin, hunter2\ndb-01   r00tpass', style: { fontFamily: 'var(--mono)' } });
    const res = await modal({
      title: 'Add passwords in bulk',
      width: 560,
      body: [
        el('p.muted', { text: 'One session per line. Columns separated by Tab, comma, or two or more spaces:' }),
        el('div.kv',
          el('span.k', { text: 'host  user  password' }), el('span.v', { text: 'matched by host + username' }),
          el('span.k', { text: 'host  password' }), el('span.v', { text: 'matched by host' }),
          el('span.k', { text: 'name  password' }), el('span.v', { text: 'matched by session name' })),
        ta,
      ],
      buttons: [{ label: 'Cancel', value: null }, { label: 'Apply', value: 'apply', primary: true }],
    });
    if (res !== 'apply' || !ta.value.trim()) return;

    const sessions = App.tree.sessions;
    const byHostUser = new Map();
    const byHost = new Map();
    const byName = new Map();
    for (const s of sessions) {
      if (s.host) {
        byHost.set(s.host.toLowerCase(), s);
        if (s.username) byHostUser.set(`${s.host.toLowerCase()}|${s.username.toLowerCase()}`, s);
      }
      byName.set(s.name.toLowerCase(), s);
    }

    let matched = 0;
    let unmatched = 0;
    const fails = [];
    for (const rawLine of ta.value.split(/\r?\n/)) {
      const line = rawLine.trim();
      if (!line) continue;
      const cols = line.split(/\t|\s{2,}|\s*,\s*/).map((c) => c.trim()).filter((c, i, a) => c !== '' || i < a.length - 1);
      if (cols.length < 2) { unmatched++; fails.push(line); continue; }
      const password = cols[cols.length - 1];
      let session = null;
      if (cols.length >= 3) session = byHostUser.get(`${cols[0].toLowerCase()}|${cols[1].toLowerCase()}`) || byHost.get(cols[0].toLowerCase());
      if (!session) session = byHost.get(cols[0].toLowerCase()) || byName.get(cols[0].toLowerCase());
      if (!session) { unmatched++; fails.push(cols[0]); continue; }
      try {
        const cur = await vytty.vault.get(session.id);
        await vytty.vault.set(session.id, { ...cur, password });
        matched++;
      } catch (e) { fails.push(`${cols[0]}: ${e.message}`); }
    }
    await App.refreshVault();
    toast(`Set ${matched} password${matched === 1 ? '' : 's'}${unmatched ? `, ${unmatched} not matched` : ''}`, matched ? 'ok' : 'error', 4000);
    if (fails.length) {
      modal({
        title: 'Some lines were not matched',
        width: 480,
        body: [el('p.muted', { text: 'These lines did not match any imported session (check the host or name):' }), el('pre.hl-preview', { text: fails.slice(0, 40).join('\n') + (fails.length > 40 ? `\n… (${fails.length - 40} more)` : '') })],
        buttons: [{ label: 'OK', primary: true }],
      });
    }
  }

  App.on('open-settings', (sec) => openSettings(sec));
  App.Settings = { open: openSettings };
})();
