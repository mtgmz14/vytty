'use strict';
// Terminal tabs: xterm.js instances wired to backend connections.
(() => {
  const { el, $, icon, modal, confirmBox, inputBox, contextMenu, toast, uid, debounce } = UI;
  const byConn = new Map();

  // The size chosen in the settings, plus Ctrl + / Ctrl - on top of it.
  const fontSize = () => Math.max(6, Math.min(48, App.settings.fontSize + (App.settings.zoom || 0)));
  // ConPTY (a local shell on Windows) draws its screen anew when its size
  // changes (conpty.js), so it hears of a new size only when that is final.
  const isConPty = (session) => session.protocol === 'local' && App.info.platform === 'win32';
  // What a program may have left behind in the terminal when its connection
  // broke: the other screen, mouse reports, bracketed paste, a hidden cursor...
  const NO_MODES = `${['1', '9', '66', '1000', '1002', '1003', '1004', '1005', '1006', '1015', '1016', '2004', '2026'].map((m) => `\x1b[?${m}l`).join('')}\x1b>\x1b[4l\x1b[!p\x1b[?7h\x1b[?25h\x1b[0m`;

  function termOptions() {
    const s = App.settings;
    return {
      fontFamily: s.fontFamily,
      fontSize: fontSize(),
      lineHeight: Math.max(1, Math.min(2, s.lineHeight || 1)),
      cursorStyle: s.cursorStyle,
      cursorBlink: s.cursorBlink,
      scrollback: s.scrollback,
      wordSeparator: s.wordSeparator,
      theme: App.theme.term,
    };
  }

  let beepCtx = null;
  function beep() {
    try {
      beepCtx = beepCtx || new AudioContext();
      const o = beepCtx.createOscillator();
      const g = beepCtx.createGain();
      o.frequency.value = 880;
      g.gain.value = 0.05;
      o.connect(g).connect(beepCtx.destination);
      o.start();
      o.stop(beepCtx.currentTime + 0.08);
    } catch { /* ignore */ }
  }

  // Says so once it is on the clipboard.
  const copied = (text) => vytty.clipboard.write(text).then(() => toast('Copied', 'ok', 900), (e) => toast(`Not copied: ${e.message}`, 'error'));

  class Tab {
    constructor(session) {
      this.id = uid();
      this.source = session;
      this.state = 'idle';
      this.statusText = '';
      this.connId = null;
      this.everConnected = false;
      this.ownTitle = false; // renamed, or painted another way, in this tab only
      this.ownHighlight = false;
      this.adopt(session);
      this.broadcast = true;
      this.sftpCwd = null;
      this.build();
    }

    // What the tab takes from its session: when it opens and at every
    // reconnect, so changes made in the editor count from then on.
    adopt(session) {
      this.source = session;
      this.logEnabled = session.logging !== false;
      if (!this.ownTitle) this.title = session.name || session.host || 'session';
      if (!this.ownHighlight) this.hlProfile = session.highlight || App.settings.highlight.defaultProfile || 'auto';
      if (!this.term) return;
      this.titleEl.textContent = this.title;
      this.tabEl.title = this.title;
      this.colorEl.style.background = session.color || 'transparent';
      this.hl.setProfile(this.hlProfile, App.settings.highlight.customRules);
    }

    // The session as it is saved now (edited meanwhile, perhaps).
    current() { return (this.source.id && App.session(this.source.id)) || this.source; }
    duplicate() { return App.openSession(this.current()); }

    // --------------------------------------------------------- DOM
    build() {
      this.wrap = el('div.term-wrap');
      $('#terminals').append(this.wrap);

      this.term = new Terminal({
        ...termOptions(),
        allowProposedApi: true,
        drawBoldTextInBrightColors: true,
        rightClickSelectsWord: false,
        macOptionIsMeta: true,
        smoothScrollDuration: 0,
        fastScrollModifier: 'shift',
        // A link a program made (OSC 8): like any other, with Ctrl.
        linkHandler: { activate: (e, uri) => { if (e.ctrlKey || e.metaKey) vytty.openExternal(uri); } },
        ...(isConPty(this.source) && App.info.windowsBuild ? { windowsPty: { backend: 'conpty', buildNumber: App.info.windowsBuild }, reflowCursorLine: true } : {}),
      });
      this.fit = new FitAddon.FitAddon();
      this.search = new SearchAddon.SearchAddon();
      this.term.loadAddon(this.fit);
      this.term.loadAddon(this.search);
      this.term.loadAddon(new WebLinksAddon.WebLinksAddon((e, uri) => { if (e.ctrlKey || e.metaKey) vytty.openExternal(uri); }));
      try {
        this.term.loadAddon(new Unicode11Addon.Unicode11Addon());
        this.term.unicode.activeVersion = '11';
      } catch { /* ignore */ }
      this.term.open(this.wrap);
      // OSC 52: programs on the server (tmux, vim, nvim) put text on the
      // clipboard - with tmux "mouse on" this is how a mouse selection is
      // copied. Reading the clipboard ("?") is never answered.
      this.term.parser.registerOscHandler(52, (data) => {
        const i = data.indexOf(';');
        const payload = i < 0 ? '' : data.slice(i + 1);
        if (!payload || payload === '?' || App.settings.remoteCopy === false || payload.length > 8 * 1024 * 1024) return true;
        try {
          const bin = atob(payload.replace(/\s+/g, ''));
          const text = new TextDecoder().decode(Uint8Array.from(bin, (c) => c.charCodeAt(0)));
          if (text) copied(text);
        } catch { /* not base64 */ }
        return true;
      });
      // OSC 7 (file://host/path): the shell reports its folder; SFTP follows it.
      this.term.parser.registerOscHandler(7, (data) => {
        const m = /^file:\/\/[^/]*(\/.*)$/.exec(data);
        if (m) {
          try { this.cwdHint = decodeURIComponent(m[1]); } catch { this.cwdHint = m[1]; }
          App.emit('terminal-cwd', this, this.cwdHint);
        }
        return true;
      });
      // The first thing ConPTY does is to ask where the cursor is.
      if (isConPty(this.source)) {
        this.term.parser.registerCsiHandler({ final: 'n' }, (params) => {
          if (params[0] === 6 && this.console !== this.connId) {
            this.console = this.connId;
            VyttyConPty.start(this.term);
          }
          return false;
        });
      }
      this.hl = new VyttyHighlight.Highlighter(this.hlProfile, App.settings.highlight.customRules);
      this.hl.onMode = () => App.emit('tab-state', this); // Auto found a network device, or left it

      // Typed or pasted by the user, unlike the terminal's own answers (cursor
      // position, colours, focus) - only that goes to the other multi-exec tabs.
      let typed = false;
      const core = this.term._core && this.term._core.coreService;
      if (core && core.onUserInput) core.onUserInput(() => { typed = true; });
      this.term.onData((d) => {
        const own = core ? !typed || /^\x1b\[(?:<|M)/.test(d) : /^\x1b\[(?:[<MIO]|[?>\d;]*[Rcn])/.test(d);
        typed = false;
        this.input(d, own);
      });
      this.term.onBinary((d) => this.input(d, true)); // mouse reports only
      this.term.onResize(({ cols, rows }) => {
        if (this.connId) vytty.conn.resize(this.connId, cols, rows);
        if (App.active === this) App.emit('resize');
      });
      this.term.onBell(() => {
        const b = App.settings.bell;
        if (b === 'sound' || b === 'both') beep();
        if (b === 'visual' || b === 'both') {
          this.wrap.classList.remove('bell');
          void this.wrap.offsetWidth;
          this.wrap.classList.add('bell');
          if (!this.wrap.classList.contains('active')) this.tabEl.classList.add('activity');
        }
      });
      const copySel = debounce(() => {
        if (!App.settings.copyOnSelect || !this.term.hasSelection()) return;
        let text = this.term.getSelection();
        if (App.settings.trimSelection) text = text.split('\n').map((l) => l.replace(/\s+$/, '')).join('\n');
        if (text) vytty.clipboard.write(text);
      }, 120);
      this.term.onSelectionChange(copySel);
      this.term.attachCustomKeyEventHandler((e) => {
        if (e.type !== 'keydown') return true;
        if (this.state === 'closed' && (e.key === 'r' || e.key === 'R') && !e.ctrlKey && !e.altKey && !e.metaKey && App.settings.reconnectKey) {
          e.preventDefault();
          this.connect();
          return false;
        }
        return !App.handleShortcut(e, this);
      });

      this.wrap.addEventListener('contextmenu', (e) => {
        e.preventDefault();
        // smart: copy the selection (and clear it), otherwise paste;
        // smart-menu: copy the selection, otherwise show the menu.
        const mode = App.settings.rightClick;
        const smart = mode === 'smart' || mode === 'smart-menu';
        const sel = this.term.hasSelection();
        if (e.shiftKey || mode === 'menu' || (mode === 'smart-menu' && !sel)) this.menu(e.clientX, e.clientY);
        else if (smart && sel) { this.copy(); this.term.clearSelection(); }
        else if (mode === 'paste' || mode === 'smart') this.paste();
      });
      this.wrap.addEventListener('mousedown', (e) => {
        if (e.button === 1 && App.settings.middleClick === 'paste') { e.preventDefault(); this.paste(); }
      });
      // Split view: a click (or the keyboard focus) in a pane focuses it.
      const focusPane = () => { if (App.active !== this && !this.disposed && this.wrap.classList.contains('active')) this.activate(); };
      this.wrap.addEventListener('pointerdown', focusPane, true);
      this.wrap.addEventListener('focusin', focusPane);
      this.wrap.addEventListener('wheel', (e) => {
        if (!e.ctrlKey) return;
        e.preventDefault();
        App.zoom(e.deltaY < 0 ? 1 : -1);
      }, { passive: false, capture: true });

      // Drag files from the OS onto an SSH terminal -> SFTP upload.
      this.wrap.addEventListener('dragover', (e) => {
        if (this.source.protocol !== 'ssh' || !e.dataTransfer.types.includes('Files')) return;
        e.preventDefault();
        this.wrap.classList.add('drop-hover');
      });
      this.wrap.addEventListener('dragleave', () => this.wrap.classList.remove('drop-hover'));
      this.wrap.addEventListener('drop', async (e) => {
        this.wrap.classList.remove('drop-hover');
        if (this.source.protocol !== 'ssh' || !e.dataTransfer.files.length) return;
        e.preventDefault();
        const files = await vytty.pathsForFiles([...e.dataTransfer.files]);
        if (files.length) App.emit('sftp-upload', this, files);
      });
      this.wrap.addEventListener('vytty-file-drop', (e) => {
        if (this.source.protocol === 'ssh' && e.detail.paths.length) App.emit('sftp-upload', this, e.detail.paths);
      });

      // tab header
      this.titleEl = el('span.title', { text: this.title });
      this.dotEl = el('span.status-dot');
      // Dragging (reorder, split) is done with pointer events in split.js.
      this.tabEl = el('div.tab', {
        title: this.title,
        on: {
          mousedown: (e) => { if (e.button === 0) this.activate(); },
          auxclick: (e) => { if (e.button === 1) { e.preventDefault(); this.close(); } },
          dblclick: () => this.rename(),
          contextmenu: (e) => { e.preventDefault(); this.menu(e.clientX, e.clientY, true); },
        },
      },
      (this.colorEl = el('span.tab-color', { style: { background: this.source.color || 'transparent' } })),
      this.dotEl,
      this.titleEl,
      el('span.bcast', { title: 'Receives multi-exec input' }, icon('broadcast', 12)),
      el('button.close', { title: App.keyHint('Close', 'closeTab'), on: { click: (e) => { e.stopPropagation(); this.close(); }, mousedown: (e) => e.stopPropagation() } }, icon('x', 12)));
      this.tabEl.classList.toggle('bcast-on', this.broadcast);
      $('#tabs').append(this.tabEl);
    }

    setState(state, text) {
      this.state = state;
      if (text !== undefined) this.statusText = text;
      this.dotEl.className = `status-dot ${state}`;
      App.emit('tab-state', this);
    }

    // ----------------------------------------------------- connection
    async connect() {
      if (this.connId) { byConn.delete(this.connId); vytty.conn.close(this.connId).catch(() => {}); }
      const session = this.current();
      this.adopt(session);
      if (session.id) App.touch(session);
      const id = this.connId = uid();
      this.acked = 0;
      this.setState('connecting', 'Connecting…');
      if (this.everConnected) await this.leaveModes();
      if (this.connId !== id || this.disposed) return; // connected again, or closed
      this.hl.reset();
      byConn.set(id, this);
      this.fitNow(true);
      try {
        await vytty.conn.open(id, {
          session: App.resolveSession(this.source),
          cols: this.term.cols,
          rows: this.term.rows,
          logEnabled: this.logEnabled,
          logName: this.title,
        });
      } catch (e) {
        if (this.connId === id) this.closed(`Error: ${e.message}`);
      }
    }

    // After the output of the old connection: its program is gone, the screen
    // and the modes it used go too. The history stays.
    async leaveModes() {
      const drawn = () => new Promise((resolve) => this.term.write('', resolve));
      await drawn();
      if (this.disposed) return;
      if (this.term.buffer.active.type === 'alternate') this.term.write('\x1b[?1049l');
      this.term.write(`${NO_MODES}\r\n\x1b[2m──── reconnecting ────\x1b[0m\r\n`);
      await drawn();
    }

    // `total`: bytes of output so far. The backend reads on when the terminal
    // has drawn them, so it hears about it (not for every small piece).
    receive(data, total) {
      if (App.settings.highlight.enabled && this.hlProfile !== 'none') this.hl.process(data, (t) => this.term.write(t));
      else this.term.write(data);
      if (total && total - this.acked >= 32768) {
        this.acked = total;
        const id = this.connId;
        this.term.write('', () => vytty.conn.ack(id, total));
      }
      if (!this.wrap.classList.contains('active') && !this.tabEl.classList.contains('activity')) this.tabEl.classList.add('activity');
    }

    status(state, message) {
      if (state === 'connected') this.everConnected = true;
      this.setState(state, message);
    }

    closed(reason) {
      if (this.connId) byConn.delete(this.connId);
      this.connId = null;
      this.setState('closed', reason);
      if (this.disposed) return;
      const key = App.keyFor('reconnect');
      const hint = App.settings.reconnectKey ? 'Press R to reconnect' : key ? `Use ${key} to reconnect` : '';
      this.term.write(`\r\n\x1b[0m\x1b[1;31m■ ${reason}\x1b[0m  \x1b[2m${hint}\x1b[0m\r\n`);
    }

    send(data) {
      if (this.connId && this.state === 'connected') vytty.conn.write(this.connId, data);
    }

    // `own`: only for this tab (what the terminal itself sends, a paste).
    input(data, own) {
      if (this.state !== 'connected') return;
      if (data.includes('\r')) App.emit('terminal-enter', this);
      for (const t of own || this.pasting ? [this] : this.targets()) t.send(data);
    }

    // The tabs that get what is typed here.
    targets() {
      return App.multiExec && this.broadcast ? App.tabs.filter((t) => t.broadcast || t === this) : [this];
    }

    // ------------------------------------------------------ clipboard
    copy() {
      if (!this.term.hasSelection()) return;
      let text = this.term.getSelection();
      if (App.settings.trimSelection) text = text.split('\n').map((l) => l.replace(/\s+$/, '')).join('\n');
      copied(text);
    }

    async paste(textArg) {
      const raw = textArg ?? await vytty.clipboard.read();
      if (!raw || this.disposed) return;
      // Control characters in copied text are commands for the shell (Escape
      // ends the paste, Ctrl+letters act at once); only tabs and line ends stay.
      let text = raw.replace(/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f]/g, '');
      if (text !== raw) toast(`${raw.length - text.length} control character${raw.length - text.length === 1 ? '' : 's'} removed from the pasted text`, 'info', 3000);
      if (!text) return;
      const lines = text.replace(/\r?\n$|\r$/, '').split(/\r?\n|\r/);
      // A line break at the end is Enter: the (last) command runs at once.
      const enter = /[\r\n]$/.test(text);
      const many = App.settings.confirmMultilinePaste && lines.length > 1;
      if (many || (App.settings.confirmPasteEnter && enter)) {
        const preview = lines.slice(0, 12).join('\n') + (lines.length > 12 ? `\n… (${lines.length - 12} more lines)` : '');
        const where = `"${this.title}"${App.multiExec && this.broadcast ? ' and every other multi-exec tab' : ''}`;
        const ok = await modal({
          title: lines.length > 1 ? `Paste ${lines.length} lines?` : 'Paste and run?',
          width: 560,
          body: [el('p.muted', { text: lines.length > 1 ? `This will send ${lines.length} lines to ${where}.` : `This will send the line to ${where} and press Enter.` }), el('pre.hl-preview', { text: preview })],
          buttons: [
            { label: 'Cancel', value: false },
            enter ? { label: 'Paste without Enter', value: 'trim' } : null,
            { label: 'Paste', value: true, primary: true },
          ].filter(Boolean),
        });
        if (!ok) { this.focus(); return; }
        if (ok === 'trim') text = text.replace(/[\r\n]+$/, '');
      }
      // Each tab pastes by itself: bracketed paste is on in some and off in others.
      for (const t of this.targets()) {
        if (t.disposed) continue;
        t.pasting = true;
        try { t.term.paste(text); } finally { t.pasting = false; }
      }
      this.focus();
    }

    // ------------------------------------------------------------ UI
    // Show the tab (split view: focus its pane, or show it in the focused one).
    activate() {
      if (App.active === this) return;
      App.Split.show(this);
      App.active = this;
      App.Split.layout();
      this.tabEl.scrollIntoView({ block: 'nearest', inline: 'nearest' });
      // Only for the tab that is still the active one: focusing a pane
      // activates it, and two of them would take turns for ever.
      requestAnimationFrame(() => {
        if (this.disposed) return;
        this.fitNow();
        if (App.active === this) this.focus();
      });
      App.emit('tab-changed', this);
    }

    focus() { if (!UI.hasModal()) this.term.focus(); }

    // `now`: also where the size waits until it is final (ConPTY).
    fitNow(now) {
      clearTimeout(this.fitTimer);
      if (!this.wrap.classList.contains('active') || this.disposed) return;
      if (this.connId && this.console === this.connId) {
        if (!now) this.fitTimer = setTimeout(() => this.fitNow(true), 150);
        else this.term.write('', () => this.fitConsole()); // what waits to be drawn is made for the old size
        return;
      }
      try { this.fit.fit(); } catch { /* not visible */ }
    }

    fitConsole() {
      if (!this.wrap.classList.contains('active') || this.disposed) return;
      const size = this.fit.proposeDimensions();
      if (!size || !size.cols || !size.rows || (size.cols === this.term.cols && size.rows === this.term.rows)) return;
      VyttyConPty.resize(this.term, size.cols, () => this.fit.fit());
    }

    setTitle(t) {
      this.title = t;
      this.titleEl.textContent = t;
      this.tabEl.title = t;
      App.emit('tab-state', this);
    }

    rename() {
      const input = el('input.title-input', { type: 'text', value: this.title });
      this.titleEl.replaceWith(input);
      input.focus();
      input.select();
      let finished = false;
      const done = (save) => {
        if (finished) return;
        finished = true;
        input.replaceWith(this.titleEl);
        if (save && input.value.trim() && input.value.trim() !== this.title) { this.ownTitle = true; this.setTitle(input.value.trim()); }
        this.focus();
      };
      input.addEventListener('keydown', (e) => { e.stopPropagation(); if (e.key === 'Enter') done(true); if (e.key === 'Escape') done(false); });
      input.addEventListener('blur', () => done(true), { once: true });
      input.addEventListener('mousedown', (e) => e.stopPropagation());
    }

    setHighlight(profile) {
      this.hlProfile = profile;
      this.ownHighlight = true;
      this.hl.setProfile(profile, App.settings.highlight.customRules);
      App.emit('tab-state', this);
      toast(`Highlighting: ${VyttyHighlight.PROFILES[profile]} (applies to new output)`, 'info', 1800);
    }

    toggleBroadcast() {
      this.broadcast = !this.broadcast;
      this.tabEl.classList.toggle('bcast-on', this.broadcast);
    }

    menu(x, y, fromTab) {
      const saved = this.source.id && App.session(this.source.id);
      const sel = this.term.hasSelection();
      contextMenu(x, y, [
        !fromTab ? { label: 'Copy', icon: 'copy', shortcut: App.keyFor('copy'), disabled: !sel, action: () => this.copy() } : null,
        !fromTab ? { label: 'Paste', shortcut: App.keyFor('paste'), action: () => this.paste() } : null,
        !fromTab ? { label: 'Select all', action: () => this.term.selectAll() } : null,
        !fromTab ? { label: 'Find…', icon: 'search', shortcut: App.keyFor('find'), action: () => App.emit('find') } : null,
        !fromTab ? '-' : null,
        { label: this.state === 'closed' ? 'Reconnect' : 'Reconnect (restart)', icon: 'refresh', shortcut: App.keyFor('reconnect'), action: () => this.connect() },
        { label: 'Duplicate tab', icon: 'copy', shortcut: App.keyFor('duplicateTab'), action: () => this.duplicate() },
        ...(fromTab ? App.Split.menuItems(this) : []),
        { label: 'Rename tab', icon: 'edit', action: () => this.rename() },
        saved ? { label: 'Edit session…', icon: 'settings', action: () => App.emit('edit-session', saved) } : { label: 'Save as session…', icon: 'plus', action: () => App.Sessions.saveAsSession(this.source, this) },
        ...App.Tools.menuItems(this.source),
        '-',
        { label: 'Highlighting', icon: 'code', submenu: Object.entries(VyttyHighlight.PROFILES).map(([k, n]) => ({ label: n, checked: this.hlProfile === k, action: () => this.setHighlight(k) })) },
        { label: 'Receive multi-exec input', icon: 'broadcast', checked: this.broadcast, action: () => this.toggleBroadcast() },
        { label: 'Clear scrollback', shortcut: App.keyFor('clear'), action: () => this.term.clear() },
        { label: 'Reset terminal', action: () => { this.term.reset(); this.hl.reset(); } },
        '-',
        { label: 'Close', icon: 'x', shortcut: App.keyFor('closeTab'), action: () => this.close() },
        fromTab ? { label: 'Close others', action: () => closeMany(App.tabs.filter((t) => t !== this)) } : null,
        fromTab ? { label: 'Close tabs to the right', action: () => closeMany(App.tabs.slice(App.tabs.indexOf(this) + 1)) } : null,
      ]);
    }

    async close(skipConfirm) {
      if (this.disposed || this.closing) return;
      if (this.state === 'connected' && App.settings.confirmCloseConnected && !skipConfirm) {
        this.closing = true;
        const r = await confirmBox('Close tab', `"${this.title}" is still connected. Disconnect and close?`, { okLabel: 'Close', checkbox: { label: 'Do not ask again' } });
        this.closing = false;
        if (!r.ok || this.disposed) return;
        if (r.checked) { App.settings.confirmCloseConnected = false; App.saveSettings(); }
      }
      this.disposed = true;
      clearTimeout(this.fitTimer);
      if (this.connId) { byConn.delete(this.connId); vytty.conn.close(this.connId).catch(() => {}); }
      const idx = App.tabs.indexOf(this);
      if (idx === -1) return;
      App.tabs.splice(idx, 1);
      this.tabEl.remove();
      this.wrap.remove();
      this.term.dispose();
      // Split view: another hidden tab takes the pane, or the split ends.
      const next = App.Split.removed(this, idx);
      if (App.active === this) {
        App.active = null;
        if (next) next.activate();
        else { App.Split.layout(); App.renderWelcome(); App.emit('tab-changed', null); }
      } else {
        App.Split.layout();
        App.emit('tab-changed', App.active);
      }
    }

    applySettings() {
      const o = termOptions();
      for (const [k, v] of Object.entries(o)) {
        if (this.term.options[k] === v) continue;
        try { this.term.options[k] = v; } catch (e) { console.error(e); } // one bad value: the others still count
      }
      this.hl.setProfile(this.hlProfile, App.settings.highlight.customRules);
      this.fitNow();
    }
  }

  // Several tabs at once: one question for all that are connected.
  async function closeMany(tabs) {
    const live = tabs.filter((t) => t.state === 'connected');
    if (live.length && App.settings.confirmCloseConnected) {
      const r = await confirmBox('Close tabs', `${App.count(live.length, 'session is', 'sessions are')} still connected. Disconnect and close ${live.length === 1 ? 'it' : 'them'}?`, { okLabel: 'Close', checkbox: { label: 'Do not ask again' } });
      if (!r.ok) return;
      if (r.checked) { App.settings.confirmCloseConnected = false; App.saveSettings(); }
    }
    for (const t of tabs) t.close(true);
  }

  // ------------------------------------------------------------ app API
  App.openSession = (session) => {
    if (!session) return null;
    const tab = new Tab(session);
    App.tabs.push(tab);
    tab.activate();
    tab.connect();
    return tab;
  };
  App.on('open-session', App.openSession);

  App.zoom = (() => {
    const save = debounce(() => App.saveSettings(), 600);
    return (dir) => {
      const s = App.settings;
      s.zoom = dir === 0 ? 0 : Math.max(8, Math.min(32, fontSize() + dir)) - s.fontSize;
      for (const t of App.tabs) { t.term.options.fontSize = fontSize(); t.fitNow(); }
      App.emit('resize');
      save();
    };
  })();

  // New rules are tried out first (highlight.js); then the tabs get them.
  const tryRules = () => VyttyHighlight.check(App.settings.highlight.customRules).then((news) => { if (news) App.emit('rules'); });
  App.on('rules', () => App.tabs.forEach((t) => t.hl.setProfile(t.hlProfile, App.settings.highlight.customRules)));
  App.on('settings', () => { App.tabs.forEach((t) => t.applySettings()); tryRules(); });
  App.on('theme', () => App.tabs.forEach((t) => { t.term.options.theme = App.theme.term; }));
  App.on('layout', () => requestAnimationFrame(() => App.Split.fit()));
  App.on('focus-terminal', () => App.active && App.active.focus());
  // Give the keyboard back to the terminal when the last dialog closes.
  window.addEventListener('vytty:modal-closed', () => {
    const f = document.activeElement;
    if (App.active && (!f || f === document.body || f.closest('.modal'))) App.active.focus();
  });

  vytty.conn.onData((id, data, total) => { const t = byConn.get(id); if (t) t.receive(data, total); });
  vytty.conn.onStatus((id, state, msg) => { const t = byConn.get(id); if (t) t.status(state, msg); });
  vytty.conn.onClosed((id, reason) => { const t = byConn.get(id); if (t) t.closed(reason); });

  // ------------------------------------------------------------ find bar
  function initFind() {
    const bar = $('#findbar');
    const input = el('input', { type: 'text', placeholder: 'Find', spellcheck: false });
    const count = el('span.count');
    let caseSensitive = false;
    let regex = false;
    const caseBtn = el('button.icon-btn', { title: 'Match case', on: { click: () => { caseSensitive = !caseSensitive; caseBtn.classList.toggle('on', caseSensitive); run(true); } } }, el('span.lbl', { text: 'Aa' }));
    const reBtn = el('button.icon-btn', { title: 'Regular expression', on: { click: () => { regex = !regex; reBtn.classList.toggle('on', regex); run(true); } } }, el('span.lbl', { text: '.*' }));
    const opts = () => {
      const th = App.theme;
      return {
        caseSensitive, regex,
        decorations: {
          matchBackground: `${th.ui.warn}55`, activeMatchBackground: th.ui.warn, activeMatchBorder: th.ui.warn,
          matchOverviewRuler: th.ui.warn, activeMatchColorOverviewRuler: th.ui.accent,
        },
      };
    };
    let hooked = new WeakSet();
    const hook = (t) => {
      if (hooked.has(t)) return;
      hooked.add(t);
      t.search.onDidChangeResults(({ resultIndex, resultCount }) => {
        count.textContent = resultCount ? `${resultIndex + 1} / ${resultCount}` : 'No results';
      });
    };
    const run = (fresh, back) => {
      const t = App.active;
      if (!t) return;
      hook(t);
      if (!input.value) { t.search.clearDecorations(); count.textContent = ''; return; }
      try {
        if (back) t.search.findPrevious(input.value, opts());
        else t.search.findNext(input.value, { ...opts(), incremental: fresh });
      } catch { count.textContent = 'Bad regex'; }
    };
    const close = () => {
      bar.classList.add('hidden');
      if (App.active) { App.active.search.clearDecorations(); App.active.focus(); }
    };
    input.addEventListener('input', () => run(true));
    input.addEventListener('keydown', (e) => {
      if (e.key === 'Enter') { e.preventDefault(); run(false, e.shiftKey); }
      if (e.key === 'Escape') close();
    });
    bar.append(icon('search', 14), input, count, caseBtn, reBtn,
      el('button.icon-btn', { title: 'Previous (Shift+Enter)', on: { click: () => run(false, true) } }, icon('up', 14)),
      el('button.icon-btn', { title: 'Next (Enter)', on: { click: () => run(false) } }, icon('chevronDown', 14)),
      el('button.icon-btn', { title: 'Close (Esc)', on: { click: close } }, icon('x', 14)));
    App.on('find', () => {
      if (!App.active) return;
      bar.classList.remove('hidden');
      const sel = App.active.term.getSelection();
      if (sel && !sel.includes('\n')) input.value = sel;
      input.focus();
      input.select();
      run(true);
    });
    let searched = null;
    App.on('tab-changed', (t) => {
      // Split view: the pane that lost the focus keeps no search marks.
      if (searched && searched !== t && !searched.disposed && searched.wrap.classList.contains('active')) searched.search.clearDecorations();
      searched = t;
      if (!bar.classList.contains('hidden')) count.textContent = '';
    });
  }

  function initTabbar() {
    const btn = $('#tab-new');
    btn.append(icon('plus', 15));
    btn.addEventListener('click', (e) => {
      const r = btn.getBoundingClientRect();
      contextMenu(r.left, r.bottom + 4, [
        { label: 'New session…', icon: 'plus', shortcut: App.keyFor('newSession'), action: () => App.emit('new-session') },
        { label: 'Quick connect', icon: 'zap', shortcut: App.keyFor('quickConnect'), action: () => $('#qc-input').focus() },
        '-',
        { header: 'Local shell' },
        ...App.localShellMenu(),
      ]);
      e.stopPropagation();
    });
    // double-click empty tab bar area opens a local shell (like browser new tab)
    $('#tabbar').addEventListener('dblclick', (e) => {
      if (e.target.id === 'tabs' || e.target.id === 'tabbar') App.localShellMenu()[0].action();
    });
    $('#tabs').addEventListener('wheel', (e) => { $('#tabs').scrollLeft += e.deltaY; }, { passive: true });

    const ro = new ResizeObserver(debounce(() => App.Split.fit(), 30));
    ro.observe($('#terminals'));
  }

  App.Tabs = {
    init() { initTabbar(); initFind(); App.Split.init(); tryRules(); },
    Tab,
  };
})();
