// Runs inside the Vytty page (test builds evaluate it once the UI is ready,
// see src-tauri/src/e2e.rs); window.__E2E holds the ports from run.js.
(async () => {
  const E = window.__E2E || {};
  const report = (kind, value) => vytty.e2e(kind, value);
  const log = (m) => report('log', m);
  const shot = (name) => report('shot', name);
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  let step = 'start';
  const until = async (fn, what, ms = 10000) => {
    const end = Date.now() + ms;
    for (;;) {
      try { if (await fn()) return; } catch { /* not yet */ }
      if (Date.now() > end) throw new Error(`timed out waiting for ${what}`);
      await wait(100);
    }
  };
  const eq = (a, b, msg) => {
    const ja = JSON.stringify(a);
    const jb = JSON.stringify(b);
    if (ja !== jb) throw new Error(`${msg || 'not equal'}: ${ja} !== ${jb}`);
  };
  const ok = (v, msg) => { if (!v) throw new Error(msg || 'assertion failed'); };
  const termHas = (text) => {
    const b = App.active && App.active.term && App.active.term.buffer.active;
    if (!b) return false;
    for (let i = 0; i < b.length; i++) if ((b.getLine(i) || { translateToString: () => '' }).translateToString().includes(text)) return true;
    return false;
  };

  // Every visible icon must be vertically centred on the text (or input) next
  // to it: icon centre vs. the centre of the text's line box, in CSS pixels.
  const describe = (n) => {
    const parts = [];
    for (let e = n; e && e !== document.body && parts.length < 4; e = e.parentElement) {
      parts.unshift(e.id ? `#${e.id}` : `${e.tagName.toLowerCase()}${e.classList.length ? `.${[...e.classList].join('.')}` : ''}`);
    }
    return parts.join(' > ');
  };
  const textBox = (node) => {
    const walker = document.createTreeWalker(node, NodeFilter.SHOW_TEXT);
    for (let t = walker.nextNode(); t; t = walker.nextNode()) {
      if (!t.textContent.trim()) continue;
      const r = document.createRange();
      r.selectNodeContents(t);
      const rects = [...r.getClientRects()].filter((x) => x.height > 0);
      if (rects.length) return rects[0];
    }
    return null;
  };
  const neighbourBox = (icon) => {
    let branch = icon;
    for (let p = icon.parentElement; p && p !== document.body; branch = p, p = p.parentElement) {
      for (const n of p.childNodes) {
        if (n === branch) continue;
        if (n.nodeType === 3 && n.textContent.trim()) {
          const r = document.createRange();
          r.selectNodeContents(n);
          const b = [...r.getClientRects()].find((x) => x.height > 0);
          if (b) return { box: b, what: 'text' };
        } else if (n.nodeType === 1) {
          const cs = getComputedStyle(n);
          if (cs.display === 'none' || cs.visibility === 'hidden' || n.classList.contains('icon')) continue;
          if (n.matches('input[type=text], input:not([type]), input[type=search], input[type=password]')) return { box: n.getBoundingClientRect(), what: 'input' };
          const b = textBox(n);
          if (b) return { box: b, what: 'text' };
        }
      }
      // Stop at the row the icon sits in (a flex item one level up at most).
      if (branch !== icon && getComputedStyle(p).display.includes('flex')) break;
    }
    return null;
  };
  const misaligned = () => {
    const bad = [];
    for (const ic of document.querySelectorAll('.icon, .qc-icon')) {
      const svg = ic.querySelector('svg');
      if (!svg) continue;
      const r = svg.getBoundingClientRect();
      if (r.width < 4 || r.height < 4 || r.bottom < 0 || r.top > innerHeight) continue;
      const n = neighbourBox(ic);
      if (!n) continue;
      // Only neighbours on the same row.
      if (n.box.bottom < r.top || n.box.top > r.bottom) continue;
      const d = (r.top + r.height / 2) - (n.box.top + n.box.height / 2);
      if (Math.abs(d) > 1) bad.push(`${describe(ic)} (${n.what}): ${d > 0 ? '+' : ''}${d.toFixed(1)}px`);
    }
    return [...new Set(bad)];
  };
  const alignment = [];
  const checkAlignment = (where) => {
    const bad = misaligned();
    if (bad.length) alignment.push(`${where} [${document.documentElement.dataset.ui}]:\n    ${bad.join('\n    ')}`);
  };

  let code = 0;
  try {
    step = 'vault setup';
    await until(() => document.querySelector('.modal input[type=password]'), 'the vault dialog');
    const [pa, pb] = document.querySelectorAll('.modal input[type=password]');
    pa.value = 'master-pw-1';
    pb.value = 'master-pw-1';
    checkAlignment('vault setup');
    await shot('00-vault-setup');
    document.querySelector('.modal .btn.primary').click();
    await until(() => App.vault.unlocked && App.vault.mode === 'master', 'an unlocked vault');
    if (E.platform === 'win32') {
      // "Remember on this computer" (ticked by default): DPAPI keeps the key.
      await until(() => App.vault.remembered, 'the remembered master password');
      await vytty.vault.lock();
      await vytty.vault.unlockRemembered();
      await App.refreshVault();
      ok(App.vault.unlocked && App.vault.remembered, 'unlocked with the remembered key');
    }

    step = 'sessions';
    App.tree.folders.push({ id: 'f1', name: 'Lab', parentId: null });
    App.tree.sessions.push({ id: 's-ssh', name: 'e2e-switch', protocol: 'ssh', host: '127.0.0.1', port: E.sshPort, username: 'admin', folderId: 'f1', highlight: 'auto', logging: true });
    App.tree.sessions.push({ id: 's-tel', name: 'old-router', protocol: 'telnet', host: '10.0.0.9', port: 23, folderId: 'f1', highlight: 'cisco-ios', logging: true });
    await App.saveTree();
    await until(() => document.querySelectorAll('#panel-sessions .tree-row[data-session]').length === 2, 'the sessions in the tree');
    eq(App.Sessions.parseQuick('ssh -p 2222 admin@10.0.0.1'), { protocol: 'ssh', name: 'admin@10.0.0.1', username: 'admin', host: '10.0.0.1', port: 2222 }, 'quick connect parsing');
    eq((await vytty.sessions.get()).sessions.length, 2, 'sessions saved by the Rust backend');
    await wait(200);
    checkAlignment('welcome + session tree');
    await shot('01-welcome');

    step = 'local shell';
    if (E.platform === 'win32') {
      App.emit('open-session', { id: null, name: 'ps', protocol: 'local', shell: 'powershell.exe', shellArgs: '-NoLogo -NoProfile' });
      await until(() => App.active && App.active.state === 'connected', 'the local shell', 20000);
      App.active.send('Write-Output ("vytty-e2e-" + (40+2))\r');
      await until(() => termHas('vytty-e2e-42'), 'shell output', 20000);
    } else {
      App.emit('open-session', { id: null, name: 'sh', protocol: 'local', shell: '/bin/sh', shellArgs: '' });
      await until(() => App.active && App.active.state === 'connected', 'the local shell');
      App.active.send('echo vytty-e2e-$((40+2))\r');
      await until(() => termHas('vytty-e2e-42'), 'shell output');
    }

    step = 'ssh login';
    App.emit('open-session', App.session('s-ssh'));
    await until(() => document.querySelector('.modal') && /host key/i.test(document.querySelector('.modal h2').textContent), 'the host key dialog');
    checkAlignment('host key dialog');
    await shot('02-hostkey');
    document.querySelector('.modal .btn.primary').click();
    await until(() => document.querySelector('.modal input[type=password]'), 'the password dialog');
    document.querySelector('.modal input[type=password]').value = 'e2e-pass';
    document.querySelector('.modal .btn.primary').click();
    await until(() => App.active && App.active.state === 'connected', 'the SSH connection');
    await until(() => termHas('E2E-SW1#'), 'the device prompt');
    eq((await vytty.vault.get('s-ssh')).password, 'e2e-pass', 'password saved in the vault');
    App.active.send('show ver\r');
    await until(() => termHas('show ver'), 'the echo');
    step = 'copy from tmux (OSC 52) and the shell folder (OSC 7)';
    // A long selection arrives split over two packets, through the highlighter.
    const copied = `tmux-copy ${'10.0.0.1 up '.repeat(60)}ąę`;
    const seq = `\x1b]52;c;${btoa(String.fromCharCode(...new TextEncoder().encode(copied)))}\x07`;
    App.active.receive(seq.slice(0, 300));
    App.active.receive(seq.slice(300));
    await until(async () => (await vytty.clipboard.read()) === copied, 'the text on the clipboard', 5000);
    App.active.receive('\x1b]52;c;?\x07'); // a read request is ignored
    App.active.receive('\x1b]7;file://e2e-sw1/var/log/my%20dir\x07');
    await until(() => App.active.cwdHint === '/var/log/my dir', 'the folder reported by the shell');
    await wait(300);
    checkAlignment('ssh tab + status bar');
    await shot('03-ssh');

    step = 'folder sync';
    App.emit('show-panel', 'sync');
    await wait(150);
    checkAlignment('sync panel (empty)');
    App.Sync.add({ sessionId: 's-ssh', remote: '~/claude-out' });
    await until(() => document.querySelector('.modal select') && document.querySelectorAll('.modal input[type=text]').length === 3, 'the sync dialog');
    const [, localDir] = document.querySelectorAll('.modal input[type=text]');
    localDir.value = E.platform === 'win32' ? 'C:\\vytty-e2e-sync' : '/tmp/vytty-e2e-sync';
    await wait(400);
    checkAlignment('sync dialog');
    await shot('07-sync-dialog');
    document.querySelector('.modal .btn.primary').click();
    await until(() => document.querySelector('#panel-sync .sync-row'), 'the sync row');
    // The test server has no SFTP: the background connection logs in with the
    // saved password and then reports the error (and retries).
    await until(() => /retrying/.test(document.querySelector('#panel-sync .sync-row .state').textContent), 'the sync state', 15000);
    eq(App.settings.folderSync.length, 1, 'sync job saved');
    await wait(100);
    checkAlignment('sync panel');
    await shot('08-sync-panel');
    await vytty.sync.remove(App.settings.folderSync[0].id);
    App.settings.folderSync = [];
    await App.saveSettings();
    App.emit('show-panel', 'sessions');

    step = 'find bar and menus';
    App.emit('find');
    await wait(200);
    if (!document.querySelector('#findbar:not(.hidden)')) document.dispatchEvent(new KeyboardEvent('keydown', { key: 'f', ctrlKey: true, shiftKey: true, bubbles: true }));
    await wait(200);
    checkAlignment('find bar');
    const row = document.querySelector('#panel-sessions .tree-row[data-session]');
    row.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 120, clientY: 140 }));
    await until(() => document.querySelector('.menu'), 'the context menu', 3000).catch(() => {});
    checkAlignment('context menu');
    await shot('04-menu');
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    document.body.click();

    step = 'import merge';
    const folders = [{ id: 'a', name: 'Imported', parentId: null }, { id: 'b', name: 'Core', parentId: 'a' }];
    const imp = [{ id: 'j1', name: 'jump', protocol: 'ssh', host: '10.1.0.1', port: 22, folderId: 'a' }, { id: 'x1', name: 'imp-sw1', protocol: 'ssh', host: '10.1.0.2', port: 22, folderId: 'b', jumpId: 'j1' }];
    const first = App.Integrations.mergeIntoTree(folders, imp);
    const second = App.Integrations.mergeIntoTree(folders, imp);
    const sw = App.tree.sessions.find((x) => x.name === 'imp-sw1');
    const jump = App.tree.sessions.find((x) => x.name === 'jump');
    eq({ a1: first.added, a2: second.added, s2: second.skipped, jumpOk: sw.jumpId === jump.id, path: App.folderPath(sw.folderId) }, { a1: 2, a2: 0, s2: 2, jumpOk: true, path: 'Imported / Core' }, 'import merge');
    ok(App.Tools.menuItems(App.session('s-ssh'))[0].submenu.some((x) => x && x.label === 'Ping'), 'tools menu');
    const formats = await vytty.sessions.importFormats();
    ok(formats.length === 8 && formats.some((f) => f.id === 'mremoteng') && formats.some((f) => f.id === 'tabby'), 'import formats from Rust');

    step = 'side panel toggle';
    const sideBtn = document.querySelector('#btn-sidebar');
    ok(sideBtn && /Hide/.test(sideBtn.title), 'side panel button');
    sideBtn.click();
    await wait(200);
    ok(document.querySelector('#sidebar').classList.contains('collapsed') && App.settings.sidebarVisible === false && /Show/.test(sideBtn.title), 'side panel hidden');
    checkAlignment('side panel hidden');
    await shot('09-side-panel-hidden');
    sideBtn.click();
    await wait(200);
    ok(!document.querySelector('#sidebar').classList.contains('collapsed') && App.settings.sidebarVisible === true, 'side panel shown again');

    step = 'settings from Tabby';
    const prevLook = { theme: App.settings.theme, fontSize: App.settings.fontSize, cursorStyle: App.settings.cursorStyle };
    const term = { background: '#171717', foreground: '#cacaca', cursor: '#bbbbbb', cursorAccent: '#171717', selectionBackground: '#44444455',
      black: '#000000', red: '#ff615a', green: '#b1e969', yellow: '#ebd99c', blue: '#5da9f6', magenta: '#e86aff', cyan: '#82fff7', white: '#dedacf',
      brightBlack: '#313131', brightRed: '#f58c80', brightGreen: '#ddf88f', brightYellow: '#eee5b2', brightBlue: '#a5c7ff', brightMagenta: '#ddaaff', brightCyan: '#b7fff9', brightWhite: '#ffffff' };
    const ui = { bg: '#171717', panel: '#1f1f1f', surface: '#262626', border: '#343434', text: '#cacaca', muted: '#717171', accent: '#a5c7ff', accentText: '#171717', danger: '#ff615a', ok: '#b1e969', warn: '#ebd99c' };
    await App.Integrations.importSettings({ fontSize: 13, cursorStyle: 'bar', theme: 'custom', customTheme: { name: 'Night', dark: true, ui, term } }, 'Tabby');
    eq([App.theme.name, App.settings.fontSize, getComputedStyle(document.documentElement).getPropertyValue('--bg').trim(), App.active ? App.active.term.options.cursorStyle : 'bar'],
      ['Night', 13, '#171717', 'bar'], 'Tabby settings applied');
    ok(App.themeMenuItems().some((x) => x && x.label === 'Night'), 'imported theme in the theme menu');
    Object.assign(App.settings, prevLook);
    App.applyTheme();
    await App.saveSettings();

    step = 'netbox';
    await vytty.vault.set('integration:netbox', { token: 'e2e-token' });
    Object.assign(App.settings.integrations.netbox, { url: `http://127.0.0.1:${E.netboxPort}`, username: 'admin' });
    await App.saveSettings();
    const nb1 = await App.Integrations.netboxSync();
    eq(nb1, { added: 2, updated: 0, missing: 0 }, 'first NetBox sync');
    eq(App.tree.sessions.filter((x) => x.source && x.source.type === 'netbox').map((x) => [x.name, x.host, App.folderPath(x.folderId), x.highlight, x.username]),
      [['nb-sw1', '10.9.0.1', 'NetBox / WAW1 / Access', 'cisco-ios', 'admin'], ['nb-sw2', '10.9.0.2', 'NetBox / KRK1 / Access', 'cisco-ios', 'admin']], 'NetBox sessions');
    // Second sync: sw1 moved to another site, sw2 deleted in NetBox -> asked, keep it.
    const p2 = App.Integrations.netboxSync();
    await until(() => document.querySelector('.modal'), 'the "missing in NetBox" question');
    document.querySelector('.modal .btn:not(.danger):not(.primary)').click();
    eq(await p2, { added: 0, updated: 1, missing: 1 }, 'second NetBox sync');
    eq(App.folderPath(App.tree.sessions.find((x) => x.name === 'nb-sw1').folderId), 'NetBox / WAW2 / Access', 'moved device');

    step = 'links';
    const before = App.tabs.length;
    App.Integrations.openUrls([{ protocol: 'ssh', host: '127.0.0.1', port: E.sshPort, username: 'admin', name: 'x' }]);
    await until(() => App.tabs.length === before + 1 && App.active.source.id === 's-ssh', 'the link to open the saved session');
    App.active.close(true);

    step = 'external tools';
    const plan = await vytty.tools.plan({ type: 'url', args: 'https://{host}/' }, App.session('s-ssh'));
    eq(plan, { type: 'url', url: 'https://127.0.0.1/' }, 'tool plan');

    step = 'styles';
    for (const [style, theme] of [['compact', 'paper'], ['rounded', 'vytty-dark'], ['minimal', 'graphite']]) {
      App.settings.theme = theme;
      await App.setStyle(style);
      eq(document.documentElement.dataset.ui, style, 'interface style');
      await wait(250);
      checkAlignment(`style ${style}`);
      await shot(`05-${style}-${theme}`);
    }

    step = 'settings';
    for (const section of ['Appearance', 'Integrations', 'Import / export', 'About']) {
      const m = document.querySelector('.modal');
      if (m) m._close(null);
      App.emit('open-settings', section);
      await until(() => document.querySelector('.settings-content h3'), `settings ${section}`);
      await wait(300);
      checkAlignment(`settings ${section}`);
      await shot(`06-settings-${section.replace(/\W+/g, '-').toLowerCase()}`);
    }
    // The data folder is fixed by VYTTY_DATA_DIR here: the button says so, and
    // the backend refuses a move.
    const change = [...document.querySelectorAll('.settings-content button')].find((b) => b.textContent === 'Change…');
    ok(change && change.disabled && change.title === 'Set by VYTTY_DATA_DIR', 'data folder button');
    App.DataFolder.change();
    await until(() => [...document.querySelectorAll('.modal h2')].some((h) => h.textContent === 'Data folder'), 'the data folder dialog');
    const dlg = [...document.querySelectorAll('.modal')].pop();
    const [locInput, nameInput] = dlg.querySelectorAll('input');
    eq([locInput.value, nameInput.value], [App.info.data.location, App.info.data.name], 'current data folder');
    [...dlg.querySelectorAll('.modal-footer button')].find((b) => b.textContent === 'Use default').click();
    eq([locInput.value, nameInput.value], [App.info.data.defaultLocation, 'Vytty'], 'default data folder');
    [...dlg.querySelectorAll('.modal-footer button')].find((b) => b.textContent === 'OK').click();
    await until(() => !dlg.querySelector('.notice.danger').classList.contains('hidden'), 'the refusal');
    eq(dlg.querySelector('.notice.danger').textContent, 'Set by VYTTY_DATA_DIR', 'refusal');
    checkAlignment('data folder dialog');
    await shot('06-data-folder');
    dlg._close(null);
    document.querySelector('.modal')._close(null);

    step = 'icon alignment';
    if (alignment.length) throw new Error(`icons not centred on their text:\n  ${alignment.join('\n  ')}`);

    step = 'close';
    for (const t of [...App.tabs]) t.close(true);
    await until(() => App.tabs.length === 0, 'the tabs to close');
    log(`OK (${E.platform})`);
  } catch (err) {
    code = 1;
    await log(`FAILED at "${step}": ${err.message}`);
    try { await shot('failure'); } catch { /* ignore */ }
  }
  report('done', code);
})();
