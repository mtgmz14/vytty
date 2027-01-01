'use strict';
// Core application state, theming, title bar, status bar and welcome screen.
(() => {
  const { el, $, icon, contextMenu, toast } = UI;
  const listeners = {};
  const custom = { from: undefined, theme: null }; // the imported theme, checked

  // Interface styles (shape and density); colours come from the theme.
  const UI_STYLES = Object.assign(Object.create(null), {
    minimal: { name: 'Minimal', desc: 'Flat, square, hairline borders' },
    compact: { name: 'Compact', desc: 'Minimal and denser, for long session lists' },
    rounded: { name: 'Rounded', desc: 'The original soft look' },
  });
  window.VYTTY_UI_STYLES = UI_STYLES;
  // Plain prompt glyph used as the brand mark (no gradient, follows the theme).
  const BRAND_SVG = '<svg viewBox="0 0 16 16" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="square"><path d="M3 4l4 4-4 4M8.5 12.5H13"/></svg>';

  // Writes one file. What could not be written stays in memory, the user is
  // told, and it is tried again until it works.
  function saver(what, write) {
    let failed = null;
    let timer = null;
    // One at a time, or an older state could be written last. What changes
    // meanwhile goes out once, after it.
    let running = null;
    let next = null;
    const start = () => { running = write().finally(() => { running = null; }); return running; };
    const inTurn = () => {
      if (!running) return start();
      if (!next) next = running.catch(() => {}).then(() => { next = null; return start(); });
      return next;
    };
    const self = {
      get failed() { return failed; },
      // Throws; for a dialog that shows the error itself.
      async now() {
        clearTimeout(timer);
        await inTurn();
        if (failed) toast(`${what} saved`, 'ok', 3000, { key: what });
        failed = null;
      },
      async save() {
        try { await self.now(); return true; } catch (e) {
          if (!failed) toast(`${what} could not be saved: ${e.message}\nVytty keeps trying.`, 'error', 0, { key: what });
          failed = e;
          clearTimeout(timer);
          timer = setTimeout(() => self.save(), 10000);
          return false;
        }
      },
    };
    return self;
  }
  const files = {
    settings: saver('Settings', () => vytty.settings.save(App.settings)),
    tree: saver('Sessions', () => vytty.sessions.save(App.tree)),
  };
  let used = null; // "last used" is waiting to be saved

  const App = {
    openLogs: () => vytty.logs.open().catch((e) => toast(`Log folder: ${e.message}`, 'error', 6000)),
    settings: null,
    info: null,
    tree: { folders: [], sessions: [] },
    tabs: [],
    active: null,
    multiExec: false,
    vault: { exists: false, unlocked: false, mode: null },

    on(name, fn) { (listeners[name] = listeners[name] || []).push(fn); },
    emit(name, ...args) { for (const fn of listeners[name] || []) { try { fn(...args); } catch (e) { console.error(e); } } },

    // Built-in themes plus one imported from another program (Tabby).
    get themes() {
      const c = App.settings.customTheme;
      if (c !== custom.from) { custom.from = c; custom.theme = c ? VyttySettings.theme(c) : null; }
      return custom.theme ? { ...VYTTY_THEMES, custom: custom.theme } : VYTTY_THEMES;
    },
    get theme() {
      const all = App.themes;
      return Object.hasOwn(all, App.settings.theme) ? all[App.settings.theme] : VYTTY_THEMES.graphite;
    },

    // Both: true when written. If not, the change still counts in this window.
    async saveSettings() {
      const ok = await files.settings.save(); // the same object: dialogs hold references into it
      App.emit('settings');
      return ok;
    },

    async saveTree() {
      const ok = await files.tree.save();
      App.emit('tree');
      return ok;
    },

    // For a dialog that stays open when it fails: throws.
    async trySaveTree() {
      await files.tree.now();
      App.emit('tree');
    },

    // A session was opened. That alone redraws nothing, and many at once are
    // written once.
    touch(session) {
      session.lastUsed = Date.now();
      clearTimeout(used);
      used = setTimeout(() => { used = null; files.tree.save(); }, 2000);
    },

    // Before quitting: what is waiting, and once more what failed. Returns what
    // still cannot be saved: [[what, error]].
    async flush() {
      if (used) { clearTimeout(used); used = null; await files.tree.save(); }
      const left = [];
      for (const [what, f] of [['Sessions', files.tree], ['Settings', files.settings]]) {
        if (f.failed && !(await f.save())) left.push([what, f.failed.message]);
      }
      return left;
    },

    session(id) { return App.tree.sessions.find((s) => s.id === id); },
    folder(id) { return App.tree.folders.find((f) => f.id === id); },
    folderPath(id) { return App.folderPaths().get(id) || ''; },
    // The path of every folder: id -> "Site / Role".
    folderPaths() {
      const byId = new Map(App.tree.folders.map((f) => [f.id, f]));
      const paths = new Map();
      const path = (f, depth) => {
        if (!paths.has(f.id)) {
          const up = depth < 100 && byId.get(f.parentId);
          paths.set(f.id, up ? `${path(up, depth + 1)} / ${f.name}` : f.name);
        }
        return paths.get(f.id);
      };
      for (const f of App.tree.folders) path(f, 0);
      return paths;
    },

    // Attach jump host session object so the main process has everything.
    credential(id) { return (App.tree.credentials || []).find((c) => c.id === id); },

    // Which credential profile a session uses: the one picked in the session,
    // none when set to 'none', otherwise the first "auto" profile whose
    // username matches the session's username (like MobaXterm credentials).
    credentialFor(s) {
      if (!s || s.credentialId === 'none' || s.protocol === 'local') return null;
      if (s.credentialId) return App.credential(s.credentialId) || null;
      const user = (s.username || '').trim().toLowerCase();
      if (!user) return null;
      return (App.tree.credentials || []).find((c) => c.auto !== false && (c.username || '').toLowerCase() === user) || null;
    },

    // Copy of a session with its jump host and credential profile attached,
    // so the main process has everything it needs to connect.
    resolveSession(s) {
      const withCred = (src) => {
        const copy = JSON.parse(JSON.stringify(src));
        const cred = App.credentialFor(src);
        copy.credentialId = cred ? cred.id : null;
        if (cred && (src.credentialId === cred.id || !copy.username)) copy.username = cred.username;
        return copy;
      };
      const copy = withCred(s);
      // The jump hosts of the way there, each with its own; the backend refuses
      // one that no longer exists (session: null) and a circle.
      const seen = new Set([s.id]);
      let at = s;
      let out = copy;
      while (at.jumpId) {
        const circle = seen.has(at.jumpId);
        const j = circle ? null : App.session(at.jumpId);
        out.jump = { session: j ? withCred(j) : null, circle };
        if (!j) break;
        seen.add(j.id);
        at = j;
        out = out.jump.session;
      }
      return copy;
    },

    applyTheme() {
      const th = App.theme;
      const root = document.documentElement;
      const map = { bg: '--bg', panel: '--panel', surface: '--surface', border: '--border', text: '--text', muted: '--muted', accent: '--accent', accentText: '--accent-text', danger: '--danger', dangerText: '--danger-text', ok: '--ok', warn: '--warn' };
      const ui = VyttyContrast.readable(th.ui);
      for (const [k, v] of Object.entries(map)) root.style.setProperty(v, ui[k]);
      root.style.setProperty('--term-bg', th.term.background);
      root.classList.toggle('light', !th.dark);
      root.dataset.ui = UI_STYLES[App.settings.uiStyle] ? App.settings.uiStyle : 'minimal';
      App.emit('theme');
    },

    async setStyle(id) {
      App.settings.uiStyle = id;
      App.applyTheme();
      App.emit('layout');
      await App.saveSettings();
    },

    async setTheme(id) {
      App.settings.theme = id;
      App.applyTheme();
      await App.saveSettings();
    },

    themeMenuItems() {
      return [
        { header: 'Interface' },
        ...Object.entries(UI_STYLES).map(([id, st]) => ({ label: st.name, checked: (App.settings.uiStyle || 'minimal') === id, action: () => App.setStyle(id) })),
        '-',
        { header: 'Colors' },
        ...Object.entries(App.themes).map(([id, th]) => ({ label: th.name, checked: App.settings.theme === id, action: () => App.setTheme(id) })),
      ];
    },

    toggleMultiExec(force) {
      App.multiExec = typeof force === 'boolean' ? force : !App.multiExec;
      document.body.classList.toggle('multiexec', App.multiExec);
      App.emit('multiexec');
      toast(App.multiExec ? 'Multi-exec ON: input goes to every tab marked with the broadcast icon' : 'Multi-exec OFF', App.multiExec ? 'info' : 'ok');
    },

    toggleSidebar(force) {
      App.settings.sidebarVisible = typeof force === 'boolean' ? force : !App.settings.sidebarVisible;
      $('#sidebar').classList.toggle('collapsed', !App.settings.sidebarVisible);
      App.saveSettings();
      App.emit('layout');
    },
  };
  window.App = App;

  // -------------------------------------------------------- title bar
  function buildTitlebar() {
    $('.qc-icon').append(icon('zap', 14));
    $('#titlebar .brand-mark').innerHTML = BRAND_SVG;
    // Show / hide the side panel (Sessions, SFTP, Snippets, Sync).
    const sideBtn = el('button.icon-btn#btn-sidebar', { on: { click: () => App.toggleSidebar() } }, icon('sidebar'));
    // Titles name the current keys (Settings -> Keyboard).
    const paintSide = () => {
      sideBtn.title = App.keyHint(`${App.settings.sidebarVisible ? 'Hide' : 'Show'} the side panel`, 'sidebar');
      $('#btn-multiexec').title = App.keyHint('Multi-exec: type into many tabs at once', 'multiExec');
      $('#btn-settings').title = App.keyHint('Settings', 'settings');
      $('#qc-input').placeholder = `${App.keyHint('Quick connect', 'quickConnect')}: user@host`;
    };
    $('#titlebar .brand').after(sideBtn);
    const tb = $('#toolbar');
    const btn = (name, title, onClick, id) => el('button.icon-btn', { title, id, on: { click: onClick } }, icon(name));
    tb.append(
      btn('terminal', 'Local shell', (e) => {
        const r = e.currentTarget.getBoundingClientRect();
        contextMenu(r.left, r.bottom + 4, localShellMenu());
      }),
      btn('broadcast', '', () => App.toggleMultiExec(), 'btn-multiexec'),
      btn('logs', 'Open log folder', () => App.openLogs()),
      btn('palette', 'Theme', (e) => {
        const r = e.currentTarget.getBoundingClientRect();
        contextMenu(r.left - 120, r.bottom + 4, App.themeMenuItems());
      }),
      btn('settings', '', () => App.emit('open-settings'), 'btn-settings'),
    );
    App.on('layout', paintSide);
    App.on('settings', paintSide);
    paintSide();
    App.on('multiexec', () => $('#btn-multiexec').classList.toggle('warn-on', App.multiExec));

    const wc = $('#win-controls');
    const maxBtn = el('button', { title: 'Maximize', on: { click: () => vytty.win.maximize() } }, icon('max', 14));
    wc.append(
      el('button', { title: 'Minimize', on: { click: () => vytty.win.minimize() } }, icon('min', 14)),
      maxBtn,
      el('button.close', { title: 'Close', on: { click: () => vytty.win.close() } }, icon('x', 14)),
    );
    vytty.win.onState(({ maximized }) => { maxBtn.replaceChildren(icon(maximized ? 'restore' : 'max', 14)); });
    $('#titlebar').addEventListener('dblclick', (e) => { if (e.target.id === 'titlebar' || e.target.closest('.brand')) vytty.win.maximize(); });
  }

  function localShellMenu() {
    const win = App.info.platform === 'win32';
    const shells = win
      ? [['PowerShell', 'powershell.exe'], ['PowerShell 7', 'pwsh.exe'], ['Command Prompt', 'cmd.exe'], ['WSL', 'wsl.exe'], ['Git Bash', 'C:\\Program Files\\Git\\bin\\bash.exe']]
      : [['Default shell', ''], ['bash', '/bin/bash'], ['zsh', '/bin/zsh']];
    return shells.map(([label, shell]) => ({
      label,
      icon: 'terminal',
      action: () => App.emit('open-session', { id: null, name: label, protocol: 'local', shell, shellArgs: shell === 'wsl.exe' ? '~' : '' }),
    }));
  }
  App.localShellMenu = localShellMenu;

  // -------------------------------------------------------- status bar
  let transfer = null;
  function renderStatus() {
    const sb = $('#statusbar');
    const t = App.active;
    const item = (content, opts = {}) => el(`${opts.click ? 'button' : 'div'}.sb-item${opts.click ? '.click' : ''}${opts.grow ? '.sb-grow' : ''}`, { title: opts.title || '', type: opts.click ? 'button' : undefined, on: opts.click ? { click: opts.click } : undefined }, content);
    const parts = [];
    if (t) {
      parts.push(item([el(`span.status-dot.${t.state}`), el('span.sb-text', { text: t.statusText || t.state })], { grow: true, title: t.statusText }));
    } else {
      parts.push(item(`Vytty ${App.info.version} · ${App.count(App.tree.sessions.length, 'saved session')}`, { grow: true }));
    }
    if (transfer) {
      const pct = transfer.total ? Math.round((transfer.transferred / transfer.total) * 100) : 0;
      const { id, name, op, files } = transfer;
      const bar = item([icon(op === 'download' ? 'download' : 'upload', 12), el('span.sb-name', { text: `${name} ${pct}%${files ? ` · ${files} done` : ''}` }), el('div.progress', el('div', { style: { width: `${pct}%` } })),
        el('button.icon-btn.sb-cancel', { title: `Cancel the ${op}`, on: { click: () => vytty.sftp.cancel(id).catch(() => {}) } }, icon('x', 11))]);
      bar.classList.add('sb-transfer');
      parts.push(bar);
    }
    if (App.multiExec) parts.push(item(el('span.badge.warn', { text: 'MULTI-EXEC' }), { click: () => App.toggleMultiExec(), title: 'Click to turn off' }));
    if (t) {
      const prof = (VyttyHighlight.PROFILES[t.hlProfile] || 'None') + (t.hlProfile === 'auto' && t.hl && t.hl.mode === 'network' ? ' · network device' : '');
      parts.push(item([icon('code', 12), App.settings.highlight.enabled ? prof : 'Highlight off'], {
        click: (e) => {
          const r = e.currentTarget.getBoundingClientRect();
          contextMenu(r.left, r.top, [
            { header: 'Highlighting for this tab' },
            ...Object.entries(VyttyHighlight.PROFILES).map(([k, name]) => ({ label: name, checked: t.hlProfile === k, action: () => t.setHighlight(k) })),
          ], { anchor: e.currentTarget });
        },
        title: 'Syntax highlighting profile',
      }));
      const logOn = App.settings.logging.enabled && t.logEnabled;
      const bad = logOn && App.logProblem;
      parts.push(item([el(`span.badge.${bad ? 'err' : logOn ? 'ok' : 'off'}`, { text: bad ? 'LOG!' : logOn ? 'LOG' : 'NO LOG' })], {
        click: () => App.openLogs(),
        title: bad ? `The log cannot be written: ${bad}` : logOn ? `Logging to ${App.info.logDir} (one file per host and day: hostname#YYYY-MM-DD.log)\nClick to open the log folder` : 'Logging disabled',
      }));
      if (t.term) parts.push(item(`${t.term.cols}×${t.term.rows}`));
    }
    parts.push(item([icon(App.vault.unlocked ? 'unlock' : 'lock', 12), App.vault.unlocked ? (App.vault.mode === 'none' ? 'Vault (no master)' : 'Vault unlocked') : 'Vault locked'], {
      click: () => App.emit('vault-click'),
      title: 'Credential vault',
    }));
    sb.replaceChildren(...parts);
  }
  App.count = (n, word, many) => `${n} ${n === 1 ? word : many || `${word}s`}`;
  App.renderStatus = renderStatus;
  const statusSoon = UI.debounce(renderStatus, 50);
  for (const ev of ['tab-changed', 'tab-state', 'multiexec', 'settings', 'vault', 'tree', 'resize']) App.on(ev, statusSoon);
  let transferEnd = null;
  App.setTransfer = (p) => {
    clearTimeout(transferEnd);
    if (p) transfer = p;
    // Between two files of one transfer it stays: the next one follows at once.
    else transferEnd = setTimeout(() => { transfer = null; statusSoon(); }, 150);
    statusSoon();
  };

  // --------------------------------------------------------- welcome
  // A plain start page: actions, recent sessions and keys as text lists.
  function renderWelcome() {
    const w = $('#welcome');
    const item = (label, sub, fn, extra) => el('button.welcome-item', { type: 'button', on: { click: fn } }, extra || null, el('span.name', { text: label }), sub ? (sub instanceof Node ? sub : el('span.sub', { text: sub })) : null);
    const kbd = (k) => (k ? el('kbd', { text: k }) : null);
    const recent = [...App.tree.sessions].filter((s) => s.lastUsed).sort((a, b) => b.lastUsed - a.lastUsed).slice(0, 8);
    const K = (id, label) => {
      const k = id.includes('+') ? id : App.keyFor(id);
      return k ? el('div', el('span', { text: label }), kbd(k)) : null;
    };
    const shellMenu = (e) => {
      const r = e.currentTarget.getBoundingClientRect();
      contextMenu(r.left, r.bottom + 2, localShellMenu());
    };
    w.replaceChildren(el('div.welcome-inner',
      el('div.welcome-title', el('h1', { text: 'Vytty' }), el('span.ver', { text: App.info.version })),
      el('p.welcome-sub', { text: 'SSH, Telnet, Serial and local terminal.' }),
      el('div.welcome-section',
        el('h3', { text: 'Start' }),
        el('div.welcome-list',
          item('New session…', kbd(App.keyFor('newSession')), () => App.emit('new-session')),
          item('Quick connect', kbd(App.keyFor('quickConnect')), () => $('#qc-input').focus()),
          item('Local shell', App.info.platform === 'win32' ? 'PowerShell, CMD, WSL…' : 'bash, zsh…', shellMenu),
          item('Import sessions…', 'MobaXterm, PuTTY, SecureCRT, mRemoteNG, Tabby, SSH config, CSV', () => App.emit('open-settings', 'Import / export')),
          item('Session logs', 'Open the log folder', () => App.openLogs()))),
      recent.length ? el('div.welcome-section',
        el('h3', { text: 'Recent' }),
        el('div.welcome-list', recent.map((s) => item(s.name, `${s.protocol.toUpperCase()} · ${s.host || s.serialPath || s.shell || ''}`, () => App.emit('open-session', s),
          el('span.color-dot', { style: { background: s.color || 'var(--border)' } }))))) : null,
      el('div.welcome-section',
        el('h3', { text: 'Keyboard' }),
        el('div.kbd-grid',
          K('duplicateTab', 'Duplicate tab'), K('closeTab', 'Close tab'), K('nextTab', 'Next tab'),
          K('Alt+1…9', 'Go to tab'), K('find', 'Find in terminal'), K('multiExec', 'Multi-exec'),
          K('reconnect', 'Reconnect'), K('copy', 'Copy'), K('paste', 'Paste'),
          K('sidebar', 'Show / hide the side panel'), K('clear', 'Clear scrollback'), K('fullscreen', 'Full screen')))));
  }
  App.renderWelcome = renderWelcome;
  App.on('tree', () => { if (!App.tabs.length) renderWelcome(); });
  App.on('tab-changed', (t) => { if (!t) renderWelcome(); }); // the recent sessions
  App.on('settings', () => { if (!App.tabs.length) renderWelcome(); }); // the keys
  App.on('tab-changed', () => { $('#welcome').classList.toggle('hidden', App.tabs.length > 0); });

  // ------------------------------------------------------ sidebar resize
  function initResizer() {
    const r = $('#resizer');
    const root = document.documentElement;
    root.style.setProperty('--sidebar-w', `${App.settings.sidebarWidth}px`);
    $('#sidebar').classList.toggle('collapsed', !App.settings.sidebarVisible);
    App.emit('layout');
    r.addEventListener('mousedown', (e) => {
      e.preventDefault();
      r.classList.add('drag');
      const move = (ev) => {
        const w = Math.round(Math.max(180, Math.min(560, window.innerWidth / 2, ev.clientX)));
        root.style.setProperty('--sidebar-w', `${w}px`);
        App.settings.sidebarWidth = w;
        App.emit('layout');
      };
      const up = () => {
        r.classList.remove('drag');
        window.removeEventListener('mousemove', move);
        window.removeEventListener('mouseup', up);
        App.saveSettings();
      };
      window.addEventListener('mousemove', move);
      window.addEventListener('mouseup', up);
    });
  }

  App.initCore = () => {
    buildTitlebar();
    initResizer();
    renderWelcome();
    renderStatus();
  };
})();
