'use strict';
// Startup: load state, vault unlock, main-process prompts, keyboard shortcuts.
(() => {
  const { el, help, $, $$, icon, modal, confirmBox, inputBox, contextMenu, toast } = UI;

  // ----------------------------------------------------------- vault
  async function refreshVault() {
    App.vault = await vytty.vault.status();
    App.emit('vault');
  }

  // "Remember on this computer": the OS (DPAPI on Windows, the keyring on
  // Linux) keeps the vault key for this user, so later starts do not ask.
  const rememberBox = (st) => {
    if (!st.canRemember) return { node: null, checked: () => false };
    const cb = el('input', { type: 'checkbox', checked: true });
    const node = el('label.check', cb, el('span', { text: 'Remember on this computer' }), help(navigator.userAgent.includes('Windows')
      ? 'Unlocks by itself for your Windows account on this PC. A copy of the data folder on another PC still asks.'
      : 'Unlocks by itself with your desktop keyring. Another computer still asks.'));
    return { node, checked: () => cb.checked };
  };
  async function rememberIfAsked(box) {
    if (!box.checked()) return;
    try { await vytty.vault.remember(); } catch (e) { toast(`Could not remember the master password: ${e.message}`, 'error', 6000); }
  }

  async function vaultSetup() {
    const remember = rememberBox(await vytty.vault.status());
    const pw1 = el('input.input', { type: 'password', autofocus: true, autocomplete: 'new-password' });
    const pw2 = el('input.input', { type: 'password', autocomplete: 'new-password' });
    const err = el('div.notice.danger.hidden');
    const res = await modal({
      title: 'Set up the credential vault',
      width: 480,
      body: [
        el('p', { text: 'Vytty stores session passwords in an encrypted vault in its data folder. Choose a master password to protect it. Tick "Remember on this computer" to enter it only once.' }),
        err,
        el('label.field', el('span', { text: 'Master password' }), pw1),
        el('label.field', el('span', { text: 'Repeat master password' }), pw2),
        remember.node,
        el('p.muted', { style: { fontSize: '12px' }, text: 'There is no way to recover a forgotten master password. The stored passwords would have to be entered again.' }),
      ],
      buttons: [
        { label: 'Use without master password', value: 'none', left: true },
        { label: 'Create vault', value: 'master', primary: true, validate: () => {
          const msg = !pw1.value ? 'Enter a master password' : pw1.value !== pw2.value ? 'Passwords do not match' : pw1.value.length < 6 ? 'Use at least 6 characters' : '';
          err.textContent = msg;
          err.classList.toggle('hidden', !msg);
          return !msg;
        } },
      ],
    });
    if (res === 'master') { await vytty.vault.create(pw1.value); await rememberIfAsked(remember); }
    else if (res === 'none') {
      const ok = await confirmBox('No master password', 'Passwords will be encrypted with a built-in key only. Anyone who copies the Vytty data folder can read them.\n\nYou can set a master password later in Settings → Vault & security.', { okLabel: 'Continue' });
      if (!ok) return vaultSetup();
      await vytty.vault.create(null);
    } else return refreshVault();
    await refreshVault();
    toast('Vault ready', 'ok');
  }

  async function vaultUnlock() {
    const st = await vytty.vault.status();
    if (!st.exists) return vaultSetup();
    if (st.mode === 'none') { await vytty.vault.unlock(''); return refreshVault(); }
    if (st.remembered) {
      try { await vytty.vault.unlockRemembered(); return refreshVault(); } catch (e) {
        toast(`Saved master password not usable here (${e.message}) - enter it once more`, 'info', 6000);
      }
    }
    const remember = rememberBox(st);
    const pw = el('input.input', { type: 'password', autofocus: true });
    const err = el('div.notice.danger.hidden');
    const res = await modal({
      title: 'Unlock vault',
      width: 420,
      body: [el('p.muted', { text: `${st.count} stored credential${st.count === 1 ? '' : 's'}. Enter the master password.` }), err, el('label.field', el('span', { text: 'Master password' }), pw), remember.node],
      buttons: [
        { label: 'Forgot…', value: 'reset', left: true },
        { label: 'Skip', value: null },
        { label: 'Unlock', value: 'ok', primary: true, validate: async () => {
          try { await vytty.vault.unlock(pw.value); await rememberIfAsked(remember); return true; } catch (e) {
            err.textContent = e.message;
            err.classList.remove('hidden');
            pw.select();
            return false;
          }
        } },
      ],
    });
    if (res === 'reset') {
      const ok = await confirmBox('Reset vault', 'This deletes all stored passwords. Sessions themselves are kept. Continue?', { okLabel: 'Delete passwords', danger: true });
      if (ok) { await vytty.vault.reset(); await refreshVault(); return vaultSetup(); }
      return vaultUnlock();
    }
    await refreshVault();
  }

  async function vaultLock() {
    await vytty.vault.lock();
    await refreshVault();
    toast('Vault locked', 'info');
  }

  async function vaultRemember() {
    try { await vytty.vault.remember(); toast('The vault unlocks automatically on this computer now', 'ok'); } catch (e) { toast(e.message, 'error'); }
    await refreshVault();
  }

  async function vaultForget() {
    await vytty.vault.forget();
    await refreshVault();
    toast('Forgotten - the master password is asked at the next start', 'info');
  }

  async function vaultChangeMaster() {
    let old = '';
    if (App.vault.mode === 'master') {
      const r = await inputBox('Change master password', 'Current master password', { password: true });
      if (!r) return;
      old = r.value;
    }
    const pw1 = el('input.input', { type: 'password', autofocus: true, autocomplete: 'new-password' });
    const pw2 = el('input.input', { type: 'password', autocomplete: 'new-password' });
    const err = el('div.notice.danger.hidden');
    const res = await modal({
      title: 'New master password',
      body: [err, el('label.field', el('span', { text: 'New master password' }), pw1), el('label.field', el('span', { text: 'Repeat' }), pw2)],
      buttons: [{ label: 'Cancel', value: null }, { label: 'Save', value: 'ok', primary: true, validate: () => {
        const msg = !pw1.value ? 'Enter a password' : pw1.value !== pw2.value ? 'Passwords do not match' : '';
        err.textContent = msg;
        err.classList.toggle('hidden', !msg);
        return !msg;
      } }],
    });
    if (res !== 'ok') return;
    try {
      await vytty.vault.change(old, pw1.value);
      toast('Master password changed', 'ok');
    } catch (e) { toast(e.message, 'error'); }
    await refreshVault();
  }

  Object.assign(App, { vaultSetup, vaultUnlock, vaultLock, vaultChangeMaster, vaultRemember, vaultForget, refreshVault });
  App.on('vault-click', (e) => {
    if (!App.vault.exists) return vaultSetup();
    if (!App.vault.unlocked) return vaultUnlock();
    const r = $('#statusbar').getBoundingClientRect();
    contextMenu(r.right - 230, r.top - 140, [
      App.vault.mode === 'master' ? { label: 'Lock vault', icon: 'lock', action: vaultLock } : null,
      App.vault.mode === 'master' && App.vault.canRemember ? (App.vault.remembered
        ? { label: 'Forget on this computer', icon: 'key', action: vaultForget }
        : { label: 'Remember on this computer', icon: 'key', action: vaultRemember }) : null,
      { label: App.vault.mode === 'master' ? 'Change master password…' : 'Set master password…', icon: 'key', action: vaultChangeMaster },
      { label: 'Vault settings…', icon: 'settings', action: () => App.emit('open-settings', 'Vault & security') },
    ]);
  });

  // -------------------------------------------- prompts from main process
  vytty.onPrompt(async (reqId, kind, p) => {
    let answer = null;
    if (kind === 'hostkey') {
      const changed = !!p.previous;
      answer = await modal({
        title: changed ? 'WARNING: host key changed' : 'Unknown host key',
        width: 540,
        body: [
          changed
            ? el('div.notice.danger', { text: `The host key for ${p.host}:${p.port} is different from the one saved earlier. This can mean the host was reinstalled or re-keyed, or that someone is intercepting the connection.` })
            : el('p', { text: `First connection to ${p.host}:${p.port}. Check the fingerprint before trusting it.` }),
          el('div.kv',
            changed ? [el('span.k', { text: 'Saved fingerprint' }), el('span.v.mono', { text: p.previous })] : null,
            el('span.k', { text: changed ? 'New fingerprint' : 'Fingerprint' }), el('span.v.mono', { text: p.fingerprint })),
        ],
        buttons: [{ label: 'Cancel', value: false }, { label: changed ? 'Accept new key' : 'Trust & connect', value: true, primary: !changed, danger: changed }],
      }) === true;
    } else if (kind === 'secret') {
      const canSave = p.allowSave && App.vault.unlocked;
      const r = await inputBox(p.title || 'Authentication', p.label || 'Password', {
        password: !p.plain,
        okLabel: 'Continue',
        checkbox: canSave ? { label: 'Save in vault', checked: true } : null,
      });
      answer = r ? { value: r.value, save: canSave && r.checked } : null;
      if (r && r.checked && canSave) setTimeout(refreshVault, 500);
    }
    vytty.replyPrompt(reqId, answer);
  });

  // ------------------------------------------------------- shortcuts
  // The keys are in keys.js and Settings -> Keyboard; these are the actions.
  const combo = VyttyKeys.combo;

  function cycleTab(dir) {
    if (!App.tabs.length) return;
    const i = App.tabs.indexOf(App.active);
    App.tabs[(i + dir + App.tabs.length) % App.tabs.length].activate();
  }

  // A handler returning false leaves the key to the terminal.
  const ACTIONS = {
    newSession: () => App.emit('new-session'),
    quickConnect: () => { $('#qc-input').focus(); $('#qc-input').select(); },
    searchSessions: () => App.emit('focus-session-search'),
    duplicateTab: (t) => t && App.openSession(t.source),
    closeTab: (t) => t && t.close(),
    nextTab: () => cycleTab(1),
    prevTab: () => cycleTab(-1),
    // Ctrl+C (or another Ctrl+letter): copy the selection and clear it, so the
    // next press interrupts; with nothing selected the terminal gets ^C.
    copy: (t, key) => {
      const ctrlLetter = VyttyKeys.isControlChar(key);
      if (!t || (ctrlLetter && !t.term.hasSelection())) return false;
      t.copy();
      if (ctrlLetter) t.term.clearSelection();
      return undefined;
    },
    paste: (t) => (t ? t.paste() : false),
    find: () => App.emit('find'),
    multiExec: () => App.toggleMultiExec(),
    reconnect: (t) => t && t.connect(),
    clear: (t) => t && t.term.clear(),
    sidebar: () => App.toggleSidebar(),
    zoomIn: () => App.zoom(1),
    zoomOut: () => App.zoom(-1),
    zoomReset: () => App.zoom(0),
    settings: () => App.emit('open-settings'),
    fullscreen: () => vytty.win.fullscreen(),
  };
  const goTab = (i) => { const t = i === 9 ? App.tabs[App.tabs.length - 1] : App.tabs[i - 1]; if (t) t.activate(); };

  // Rebuilt when the keys change (Settings sets a new keys object).
  let keys = null;
  const keymap = () => {
    const s = App.settings;
    if (!keys || keys.own !== s.keys || keys.smart !== s.smartCopyPaste) keys = { own: s.keys, smart: s.smartCopyPaste, map: VyttyKeys.keymap(s) };
    return keys.map;
  };
  // The first key of an action, for menus ('' when it has none).
  App.keyFor = (id) => VyttyKeys.keysOf(keymap(), id)[0] || '';
  App.keyHint = (text, id) => { const k = App.keyFor(id); return k ? `${text} (${k})` : text; };

  App.handleShortcut = (e, tab) => {
    if (UI.hasModal()) return false;
    const key = combo(e);
    const alt = /^Alt\+([1-9])$/.exec(key);
    const fn = alt ? () => goTab(Number(alt[1])) : ACTIONS[keymap().get(key)];
    if (!fn) return false;
    if (fn(tab || App.active, key) === false) return false;
    e.preventDefault();
    return true;
  };

  document.addEventListener('keydown', (e) => {
    if (e.target.classList && e.target.classList.contains('xterm-helper-textarea')) return; // handled by the terminal
    const inField = /^(INPUT|TEXTAREA|SELECT)$/.test(e.target.tagName);
    const c = combo(e);
    if (inField && !/^Ctrl\+Shift\+|^Ctrl\+Tab|^F11$|^Alt\+\d$/.test(c)) return;
    App.handleShortcut(e);
  });

  // ------------------------------------------------------ side panels
  function initSidePanels() {
    const nav = $('#side-tabs');
    const panels = [['sessions', 'Sessions', 'server'], ['sftp', 'SFTP', 'folder'], ['snippets', 'Snippets', 'code'], ['sync', 'Sync', 'refresh']];
    const show = (name) => {
      for (const b of nav.children) b.classList.toggle('active', b.dataset.p === name);
      for (const p of $$('.side-panel')) p.classList.toggle('active', p.dataset.panel === name);
      if (!App.settings.sidebarVisible) App.toggleSidebar(true);
      try { localStorage.setItem('vytty.panel', name); } catch { /* ignore */ }
      App.emit('panel-shown', name);
    };
    nav.append(...panels.map(([id, label, ic]) => el('button.side-tab', { dataset: { p: id }, on: { click: () => show(id) } }, icon(ic, 14), label)));
    App.on('show-panel', show);
    let last = 'sessions';
    try { last = localStorage.getItem('vytty.panel') || 'sessions'; } catch { /* ignore */ }
    show(last);
  }

  // --------------------------------------------------------- boot
  async function boot() {
    [App.info, App.settings, App.tree] = await Promise.all([vytty.appInfo(), vytty.settings.get(), vytty.sessions.get()]);
    App.applyTheme();
    App.initCore();
    App.Sessions.init();
    App.Tabs.init();
    App.Sftp.init();
    App.Snippets.init();
    App.Sync.init();
    initSidePanels();
    App.emit('tab-changed', null);
    // The UI is usable: the main process may deliver ssh:// links now (and CI's
    // smoke test of a packaged build ends here).
    vytty.ready();

    vytty.win.onCloseRequest(async () => {
      const live = App.tabs.filter((t) => t.state === 'connected');
      if (live.length && App.settings.confirmCloseConnected) {
        const r = await confirmBox('Quit Vytty', `${live.length} session${live.length > 1 ? 's are' : ' is'} still connected. Quit anyway?`, { okLabel: 'Quit', checkbox: { label: 'Do not ask again' } });
        if (!r.ok) return;
        if (r.checked) { App.settings.confirmCloseConnected = false; await App.saveSettings(); }
      }
      vytty.win.forceClose();
    });

    await refreshVault();
    await vaultUnlock();
    App.emit('booted');
  }

  window.addEventListener('DOMContentLoaded', () => {
    boot().catch((e) => {
      console.error(e);
      document.body.append(el('pre', { text: `Startup failed: ${e.stack || e.message}`, style: { color: 'red', padding: '20px' } }));
    });
  });
})();
