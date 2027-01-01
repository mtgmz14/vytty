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
  // The main button of the dialog on top. A dialog that came by itself ignores
  // clicks for a moment, so this waits like a person does.
  const press = async () => {
    const box = [...document.querySelectorAll('.modal')].pop();
    await wait(Math.max(0, (box._until || 0) - performance.now()) + 20);
    box.querySelector('.modal-footer .btn.primary').click();
  };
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
      // It opens the vault at the next start (tested in vault.rs), not one the
      // user locked: that needs the password.
      await vytty.vault.lock();
      const refused = await vytty.vault.unlockRemembered().then(() => '', (e) => e.message);
      ok(/was locked/.test(refused), `a locked vault stays locked (${refused})`);
      await vytty.vault.unlock('master-pw-1');
      await App.refreshVault();
      ok(App.vault.unlocked && App.vault.remembered, 'unlocked with the password, still remembered');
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

    // TEMPORARY: what ConPTY really sends.
    if (E.platform === 'win32' || E.trace) {
      const short = (t) => t.replace(/([x ])\1{4,}/g, (m, c) => `<${c === ' ' ? 'sp' : c}*${m.length}>`);
      const shells = E.platform === 'win32' ? [['cmd.exe', '', '\r', 'for /L %i in (1,1,12) do @echo row-%i ' + 'x'.repeat(90) + '.\r'], ['powershell.exe', '-NoLogo -NoProfile', '\r', '1..12 | ForEach-Object { "row-$_ " + ("x" * 90) + "." }\r']]
        : [['/bin/sh', '', '\r', 'echo row\r']];
      for (const [shell, shellArgs, , long] of shells) {
        App.emit('open-session', { id: null, name: `trace ${shell}`, protocol: 'local', shell, shellArgs });
        const t = App.active;
        const b = () => t.term._core._bufferService.buffers.normal;
        const dump = (what) => {
          const out = [];
          for (let i = 0; i < b().lines.length; i++) { const l = b().lines.get(i); const text = l.translateToString(true); if (text || l.isWrapped) out.push(`${i}${l.isWrapped ? 'w' : ''}:${short(text).slice(0, 40)}(${text.length})`); }
          log(`TRACE ${shell} ${what}: ${t.term.cols}x${t.term.rows} ybase ${b().ybase} y ${b().y} x ${b().x} lines ${b().lines.length} | ${out.join(' | ')}`);
        };
        const off = vytty.conn.onData((id, data) => { if (id === t.connId) log(`TRACE ${shell} data ${JSON.stringify(short(data)).slice(0, 3000)}`); });
        const size = async (cols, rows) => {
          t.fit.proposeDimensions = () => ({ cols, rows });
          log(`TRACE ${shell} == to ${cols}x${rows}`);
          t.fitNow(true);
          t.term.write('', () => dump('at once'));
          await wait(700);
          dump('later');
        };
        await wait(3500);
        dump('started');
        for (const cmd of ['echo one\r', 'echo two\r']) { t.send(cmd); await wait(400); }
        dump('two commands');
        for (const [c, r] of [[95, 18], [95, 36], [47, 36], [95, 36], [95, 6], [95, 36]]) await size(c, r);
        t.send(long);
        await wait(1500);
        dump('long lines');
        for (const [c, r] of [[47, 36], [30, 36], [70, 36], [95, 36], [95, 10], [60, 20], [95, 36]]) await size(c, r);
        t.send('echo three\r');
        await wait(500);
        dump('the end');
        off();
        t.close(true);
        await wait(300);
      }
      log(`TRACE build ${App.info.windowsBuild}`);
    }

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
    await press();
    await until(() => document.querySelector('.modal input[type=password]'), 'the password dialog');
    // Clicks and Enter meant for what was there before do not answer it.
    document.querySelector('.modal .btn.primary').click();
    document.querySelector('.modal input[type=password]').dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
    await wait(50);
    ok(document.querySelector('.modal input[type=password]'), 'the password dialog waits a moment');
    document.querySelector('.modal input[type=password]').value = 'e2e-pass';
    await press();
    await until(() => App.active && App.active.state === 'connected', 'the SSH connection');
    await until(() => termHas('E2E-SW1#'), 'the device prompt');
    // Auto: the device prompt adds the network rules; the local shell stays general.
    await until(() => App.active.hl.mode === 'network', 'Auto finding the network device');
    await until(() => /Auto · network device/.test(document.querySelector('#statusbar').textContent), 'the status bar naming it');
    eq(App.tabs[0].hl.mode, 'general', 'the local shell keeps the general rules');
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

    step = 'copy and paste: Ctrl+C / Ctrl+V, right click, Enter at the end, own keys';
    {
      const t = App.active;
      const sent = [];
      const send = t.send;
      t.send = function spy(d) { sent.push(d); return send.call(this, d); };
      const saved = ['copyOnSelect', 'smartCopyPaste', 'rightClick', 'confirmPasteEnter', 'keys'].map((k) => [k, App.settings[k]]);
      App.settings.copyOnSelect = false; // only the action under test copies
      const key = (k, mods) => new KeyboardEvent('keydown', { key: k, code: `Key${k}`, bubbles: true, cancelable: true, ...mods });
      const clip = (text, what) => until(async () => (await vytty.clipboard.read()) === text, what, 3000);
      // Lines of known text to select (the echo server's "\r" overwrites the prompt line).
      const show = async (text) => { t.receive(`\r\n${text}\r\n`); await until(() => termHas(text), `"${text}" on screen`); };
      const pick = (text) => {
        const b = t.term.buffer.active;
        for (let i = 0; i < b.length; i++) {
          const col = b.getLine(i).translateToString().indexOf(text);
          if (col >= 0) { t.term.select(col, i, text.length); return; }
        }
        throw new Error(`"${text}" is not on screen`);
      };
      const question = (title) => until(() => [...document.querySelectorAll('.modal h2')].some((h) => h.textContent === title), `"${title}"`);
      const answer = (label) => [...document.querySelectorAll('.modal-footer button')].find((b) => b.textContent === label).click();

      await vytty.clipboard.write('e2e-before');
      pick('GigabitEthernet1/0/1');
      ok(!App.handleShortcut(key('C', { ctrlKey: true }), t) && !App.handleShortcut(key('V', { ctrlKey: true }), t), 'Ctrl+C / Ctrl+V go to the terminal by default');
      App.settings.smartCopyPaste = true;
      ok(App.handleShortcut(key('C', { ctrlKey: true }), t), 'Ctrl+C copies the selection');
      await clip('GigabitEthernet1/0/1', 'Ctrl+C copying');
      ok(!t.term.hasSelection(), 'Ctrl+C clears the selection');
      ok(!App.handleShortcut(key('C', { ctrlKey: true }), t), 'Ctrl+C without a selection interrupts (^C)');
      await vytty.clipboard.write('echo smart-paste');
      ok(App.handleShortcut(key('V', { ctrlKey: true }), t), 'Ctrl+V pastes');
      await until(() => sent.join('').includes('echo smart-paste'), 'Ctrl+V pasting', 3000);

      App.settings.rightClick = 'smart';
      const right = () => t.wrap.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 40, clientY: 40 }));
      await show('e2e-right-click');
      pick('e2e-right-click');
      right();
      await clip('e2e-right-click', 'right click copying');
      ok(!t.term.hasSelection(), 'right click clears the selection');
      sent.length = 0;
      right();
      await until(() => sent.join('').includes('e2e-right-click'), 'right click pasting', 3000);
      App.settings.rightClick = 'smart-menu';
      right();
      await until(() => document.querySelector('.menu'), 'the menu');
      ok(/Ctrl\+Shift\+C/.test(document.querySelector('.menu').textContent), 'the menu names the copy key');
      UI.closeMenu();

      App.settings.confirmPasteEnter = true;
      sent.length = 0;
      let pasting = t.paste('show clock\n');
      await question('Paste and run?');
      await wait(300);
      checkAlignment('paste question');
      await shot('09-paste-enter');
      answer('Paste without Enter');
      await pasting;
      eq(sent.join(''), 'show clock', 'pasted without Enter');
      sent.length = 0;
      pasting = t.paste('show clock\n');
      await question('Paste and run?');
      answer('Paste');
      await pasting;
      eq(sent.join(''), 'show clock\r', 'pasted with Enter');
      sent.length = 0;
      await t.paste('show clock');
      eq(sent.join(''), 'show clock', 'no question without Enter');

      App.settings.keys = { copy: ['Ctrl+Shift+Y'] };
      await vytty.clipboard.write('e2e-before');
      await show('e2e-own-key');
      pick('e2e-own-key');
      ok(!App.handleShortcut(key('C', { ctrlKey: true, shiftKey: true }), t), 'the old copy key is free');
      ok(App.handleShortcut(key('Y', { ctrlKey: true, shiftKey: true }), t), 'the new copy key');
      await clip('e2e-own-key', 'copying with the new key');
      eq(App.keyFor('copy'), 'Ctrl+Shift+Y', 'menus show the new key');

      for (const [k, v] of saved) App.settings[k] = v;
      delete t.send;
      t.term.clearSelection();
    }

    step = 'upload over a file';
    {
      const t = App.active;
      const up = () => vytty.sftp.op(t.connId, 'uploadPaths', { locals: [E.upload], remoteDir: '/out' });
      const answer = async (label) => {
        await until(() => document.querySelector('.modal h2') && /on the server already/.test(document.querySelector('.modal h2').textContent), 'the question about the file');
        const box = document.querySelector('.modal');
        ok(box.textContent.includes('/out/a.txt'), 'it names the file');
        await wait(Math.max(0, (box._until || 0) - performance.now()) + 20);
        [...box.querySelectorAll('.modal-footer .btn')].find((b) => b.textContent === label).click();
      };
      let r = up();
      await until(() => document.querySelector('.modal'), 'the question');
      await wait(200);
      await shot('04-replace');
      await answer('Cancel');
      eq(await r.then(() => 'sent', (e) => e.message), 'Cancelled', 'cancelled');
      r = up();
      await answer('Keep both');
      eq((await r).files, 1, 'kept both');
      r = up();
      await answer('Skip');
      eq([(r = await r).files, r.kept], [0, 1], 'skipped');
      r = up();
      await answer('Replace');
      eq((await r).files, 1, 'replaced');
    }
    step = 'folder sync';
    App.emit('show-panel', 'sync');
    await wait(150);
    checkAlignment('sync panel (empty)');
    App.Sync.add({ sessionId: 's-ssh', remote: '/out' });
    await until(() => document.querySelector('.modal select') && document.querySelectorAll('.modal input[type=text]').length === 3, 'the sync dialog');
    const [, localDir] = document.querySelectorAll('.modal input[type=text]');
    localDir.value = E.sync;
    await wait(400);
    checkAlignment('sync dialog');
    await shot('07-sync-dialog');
    document.querySelector('.modal .btn.primary').click();
    await until(() => document.querySelector('#panel-sync .sync-row'), 'the sync row');
    // The background connection logs in with the saved password.
    const syncState = () => document.querySelector('#panel-sync .sync-row .state').textContent;
    await until(() => /Up to date.*2 files copied/.test(syncState()), 'the synced files', 15000);
    eq(App.settings.folderSync.length, 1, 'sync job saved');
    await wait(100);
    checkAlignment('sync panel');
    await shot('08-sync-panel');
    // Without the password it asks; when that is cancelled it waits for the user.
    const saved = await vytty.vault.get('s-ssh');
    await vytty.vault.set('s-ssh', {});
    const cancelLogin = async () => {
      await until(() => document.querySelector('.modal input[type=password]'), 'the question of the sync');
      ok(/Folder sync with e2e-switch/.test(document.querySelector('.modal').textContent), 'it says who asks');
      const box = document.querySelector('.modal');
      await wait(Math.max(0, (box._until || 0) - performance.now()) + 20);
      [...box.querySelectorAll('.modal-footer .btn')].find((b) => b.textContent === 'Cancel').click();
      await until(() => /Waiting for the login/.test(syncState()), 'the sync that waits');
    };
    await vytty.sync.start({ ...App.settings.folderSync[0], spec: { session: App.resolveSession(App.session('s-ssh')) } });
    await cancelLogin();
    await shot('08-sync-login');
    [...document.querySelectorAll('#panel-sync .sync-ask .btn')].find((b) => b.textContent === 'Log in…').click();
    await cancelLogin();
    await vytty.vault.set('s-ssh', saved);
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

    step = 'split view';
    {
      const [tA, tB] = App.tabs; // the local shell and the SSH tab
      ok(App.tabs.length === 2 && tA.state === 'connected' && tB.state === 'connected', 'two connected tabs');
      const area = document.querySelector('#terminals').getBoundingClientRect();
      const box = (t) => t.wrap.getBoundingClientRect();
      const onScreen = () => App.tabs.filter((t) => getComputedStyle(t.wrap).display !== 'none');
      const near = (a, b, tol = 4) => Math.abs(a - b) <= tol;
      const names = (list) => list.map((t) => t.title);
      // Pointer events as the mouse sends them (the tab drag listens to these);
      // a press on a tab also brings its mousedown (that is what selects it).
      const pe = (type, x, y, target) => (target || document.elementFromPoint(x, y) || document).dispatchEvent(new PointerEvent(type, {
        bubbles: true, cancelable: true, composed: true, pointerId: 7, pointerType: 'mouse', isPrimary: true, button: 0, buttons: type === 'pointerup' ? 0 : 1, clientX: x, clientY: y,
      }));
      // Press a tab, move through `via` points to (x, y), release.
      const dragTab = async (t, x, y, during, via = []) => {
        const r = t.tabEl.getBoundingClientRect();
        let [px, py] = [r.left + 30, r.top + r.height / 2];
        pe('pointerdown', px, py, t.tabEl);
        t.tabEl.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, cancelable: true, button: 0, clientX: px, clientY: py }));
        for (const [qx, qy] of [...via, [x, y]]) {
          for (let i = 1; i <= 8; i++) { pe('pointermove', px + ((qx - px) * i) / 8, py + ((qy - py) * i) / 8); await wait(16); }
          [px, py] = [qx, qy];
        }
        if (during) await during();
        pe('pointerup', x, y);
        await wait(250);
      };
      const resizes = [];
      const realResize = vytty.conn.resize;
      vytty.conn.resize = (id, cols, rows) => { resizes.push([id, cols, rows]); return realResize(id, cols, rows); };
      try {
        tB.activate();
        await wait(150);
        const fullCols = tB.term.cols;
        ok(onScreen().length === 1 && near(box(tB).width, area.width, 1), 'one pane fills the area');

        // Split by the API: the tab goes right, the one on screen stays left.
        ok(App.Split.split(tA, 'right'), 'split right');
        await wait(250);
        eq([App.Split.dir, names(App.Split.panes), App.active.title], ['row', names([tB, tA]), tA.title], 'panes after "Split right"');
        let [l, r] = [box(tB), box(tA)];
        ok(onScreen().length === 2, 'both terminals on screen');
        ok(near(l.width, area.width / 2) && near(r.width, area.width / 2), `half widths: ${l.width} + ${r.width} of ${area.width}`);
        ok(near(l.left, area.left, 1) && near(r.left, l.right, 1) && near(r.right, area.right, 1) && near(l.top, r.top, 1) && near(l.height, area.height, 1), 'side by side');
        ok(tA.term.cols < fullCols * 0.6 && tB.term.cols < fullCols * 0.6, `terminals refitted: ${tB.term.cols} + ${tA.term.cols} of ${fullCols} columns`);
        ok(tA.tabEl.classList.contains('active') && tB.tabEl.classList.contains('shown') && tA.wrap.classList.contains('focused') && !tB.wrap.classList.contains('focused'), 'focus marks');
        const inPane = (t) => {
          const sr = t.wrap.querySelector('.xterm-screen').getBoundingClientRect();
          const wr = box(t);
          return sr.left >= wr.left - 0.5 && sr.right <= wr.right + 0.5 && sr.top >= wr.top - 0.5 && sr.bottom <= wr.bottom + 0.5;
        };
        ok(inPane(tA) && inPane(tB), 'each terminal fits in its pane');

        // Focus: a click into a terminal, a click on a tab that is on screen.
        pe('pointerdown', l.left + 80, l.top + 60, tB.wrap);
        pe('pointerup', l.left + 80, l.top + 60, tB.wrap);
        await wait(100);
        ok(App.active === tB && tB.wrap.classList.contains('focused') && tB.tabEl.classList.contains('active') && tA.tabEl.classList.contains('shown'), 'a click into the left terminal focuses it');
        await until(() => document.querySelector('#statusbar').textContent.includes(`${tB.term.cols}×${tB.term.rows}`), 'the status bar of the focused pane', 2000);
        tA.tabEl.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, cancelable: true, button: 0 }));
        await wait(100);
        eq([App.active.title, names(App.Split.panes)], [tA.title, names([tB, tA])], 'a click on a tab on screen focuses its pane');
        App.emit('find');
        await wait(100);
        const findRight = () => document.querySelector('#findbar').getBoundingClientRect().right;
        ok(near(findRight(), box(tA).right - 18, 2), 'the find bar on the focused pane');
        tB.activate();
        await wait(100);
        ok(near(findRight(), box(tB).right - 18, 2), 'the find bar follows the focus');

        // The divider: each terminal gets its own size, and tells the backend.
        const dv = document.querySelector('#split-divider');
        const d = dv.getBoundingClientRect();
        resizes.length = 0;
        pe('pointerdown', d.left + d.width / 2, d.top + d.height / 2, dv);
        for (const f of [0.45, 0.38, 0.3]) { pe('pointermove', area.left + area.width * f, area.top + area.height / 2); await wait(20); }
        pe('pointerup', area.left + area.width * 0.3, area.top + area.height / 2);
        await wait(300);
        [l, r] = [box(tB), box(tA)];
        ok(near(l.width, area.width * 0.3) && near(r.width, area.width * 0.7), `divider moved: ${l.width} + ${r.width}`);
        ok(tB.term.cols < tA.term.cols, `narrow pane, fewer columns: ${tB.term.cols} < ${tA.term.cols}`);
        const sent = (t) => (resizes.filter((x) => x[0] === t.connId).pop() || []).slice(1);
        eq([sent(tA), sent(tB)], [[tA.term.cols, tA.term.rows], [tB.term.cols, tB.term.rows]], 'each pane sends its own size to the backend');
        App.Split.setRatio(0.05);
        await wait(150);
        ok(near(box(tB).width, area.width * 0.2), 'a pane keeps at least 20%');
        dv.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
        await wait(150);
        ok(near(box(tB).width, area.width / 2), 'double-click: back to half');
        checkAlignment('split');
        await shot('10-split');
        for (const style of ['compact', 'rounded', 'minimal']) {
          await App.setStyle(style);
          await wait(250);
          checkAlignment(`split, style ${style}`);
          if (style !== 'minimal') await shot(`10-split-${style}`);
        }

        // Unsplit by the API.
        App.Split.unsplit();
        await wait(250);
        ok(!App.Split.dir && onScreen().length === 1 && onScreen()[0] === App.active && near(box(App.active).width, area.width, 1), 'one pane again');
        ok(!document.querySelector('.tab.shown') && dv.classList.contains('hidden'), 'no split marks left');

        // Drag a tab onto the right half: it goes there, the tab on screen stays left.
        const shown = App.active;
        const other = App.tabs.find((t) => t !== shown);
        await dragTab(other, area.right - 40, area.top + area.height / 2, async () => {
          const z = document.querySelector('#split-drop:not(.hidden) .zone');
          const zr = z && z.getBoundingClientRect();
          ok(zr && near(zr.left, area.left + area.width / 2, 2) && near(zr.width, area.width / 2, 2), 'drop zone: the right half');
          ok(document.querySelector('.tab-ghost') && other.tabEl.classList.contains('dragging'), 'the tab follows the pointer');
          ok(App.active === shown && onScreen().length === 1, 'the tab on screen stays while dragging');
          checkAlignment('split, dragging a tab');
          await shot('10-split-drag');
        });
        eq([App.Split.dir, names(App.Split.panes), App.active.title], ['row', names([shown, other]), other.title], 'split by dragging a tab to the right');
        ok(!document.querySelector('.tab-ghost') && document.querySelector('#split-drop').classList.contains('hidden') && !other.tabEl.classList.contains('dragging'), 'drag cleaned up');
        // ...to the top: one above the other.
        await dragTab(other, area.left + area.width / 2, area.top + 20);
        [l, r] = [box(other), box(shown)];
        eq([App.Split.dir, names(App.Split.panes)], ['col', names([other, shown])], 'stacked by dragging to the top');
        ok(near(l.height, area.height / 2) && near(r.top, l.bottom, 1) && near(r.width, area.width, 1), `half heights: ${l.height} + ${r.height}`);
        ok(inPane(shown) && inPane(other), 'each terminal fits in its pane (stacked)');
        other.term.write(`\r\n${Array.from({ length: 60 }, (_, i) => `row ${i + 1}`).join('\r\n')}`);
        await wait(200);
        await shot('10-split-stacked');
        // ...into the middle: one pane again.
        await dragTab(other, area.left + area.width / 2, area.top + area.height / 2);
        ok(!App.Split.dir && App.active === other && onScreen().length === 1, 'a drag into the middle ends the split');

        // Reordering on the tab bar still works, and keeps the split.
        App.Split.split(tA, 'right');
        await wait(200);
        const order = () => names(App.tabs).join(',');
        const domOrder = () => [...document.querySelectorAll('#tabs .tab')].map((x) => x.title).join(',');
        let rb = tB.tabEl.getBoundingClientRect();
        await dragTab(tA, rb.right - 6, rb.top + rb.height / 2);
        eq([order(), domOrder(), App.Split.dir], [names([tB, tA]).join(','), names([tB, tA]).join(','), 'row'], 'tab dragged behind the other one');
        rb = tB.tabEl.getBoundingClientRect();
        await dragTab(tA, rb.left + 6, rb.top + rb.height / 2);
        eq([order(), domOrder()], [names([tA, tB]).join(','), names([tA, tB]).join(',')], 'and back in front');
        // A pane's tab taken out over the terminals and back to the tab bar ends the split.
        rb = tA.tabEl.getBoundingClientRect();
        await dragTab(tA, rb.left + 40, rb.top + rb.height / 2, null, [[area.right - 60, area.top + area.height / 2]]);
        ok(!App.Split.dir && App.active === tB && onScreen().length === 1, 'a pane\'s tab brought back to the tab bar ends the split');
        App.Split.split(tA, 'right');
        await wait(200);

        // The tab menu: Split down, Unsplit.
        const menuItem = (t, label) => {
          const tr = t.tabEl.getBoundingClientRect();
          t.tabEl.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: tr.left + 20, clientY: tr.bottom }));
          return [...document.querySelectorAll('.menu .menu-item')].find((m) => m.querySelector('.menu-label').textContent === label);
        };
        ok(menuItem(tB, 'Split down') && menuItem(tB, 'Split right') && menuItem(tB, 'Unsplit'), 'split entries in the tab menu');
        menuItem(tB, 'Split down').click();
        await wait(250);
        eq([App.Split.dir, names(App.Split.panes), App.active.title], ['col', names([tA, tB]), tB.title], 'menu: Split down');
        menuItem(tB, 'Unsplit').click();
        await wait(250);
        ok(!App.Split.dir && App.active === tB && onScreen().length === 1, 'menu: Unsplit');

        // A new tab opens in the focused pane; when it is closed, the hidden tab comes back.
        App.Split.split(tA, 'right');
        await wait(150);
        const tC = App.openSession(E.platform === 'win32'
          ? { id: null, name: 'cmd', protocol: 'local', shell: 'cmd.exe', shellArgs: '' }
          : { id: null, name: 'sh2', protocol: 'local', shell: '/bin/sh', shellArgs: '' });
        await until(() => tC.state === 'connected', 'the third tab', 20000);
        eq([names(App.Split.panes), App.active.title], [names([tB, tC]), tC.title], 'a new tab in the focused pane');
        ok(getComputedStyle(tA.wrap).display === 'none' && !tA.tabEl.classList.contains('shown'), 'the replaced tab is hidden');
        // A hidden tab dragged to the left: the panes stay as they were while dragging.
        await dragTab(tA, area.left + 40, area.top + area.height / 2, async () => {
          eq([names(App.Split.panes), App.active.title], [names([tB, tC]), tC.title], 'the panes while dragging a hidden tab');
        });
        eq([names(App.Split.panes), App.active.title], [names([tA, tC]), tA.title], 'a hidden tab dragged to the left');
        // Escape cancels a drag.
        await dragTab(tB, area.right - 40, area.top + area.height / 2, async () => {
          window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
        });
        eq([names(App.Split.panes), App.active.title, !!document.querySelector('.tab-ghost, #split-drop:not(.hidden)')], [names([tA, tC]), tA.title, false], 'Escape cancels the drag');
        // Closing the focused pane's tab: the hidden tab takes the pane and the focus.
        tC.activate();
        await wait(50);
        tC.close(true);
        await wait(250);
        eq([App.Split.dir, names(App.Split.panes), App.active.title], ['row', names([tA, tB]), tB.title], 'closing a pane brings back a hidden tab');
        App.Split.unsplit(tB);
        await wait(200);
        ok(App.active === tB && !App.Split.dir, 'back to the SSH tab alone');

        // A narrower terminal and back again: the text in it is the same.
        tA.activate();
        await wait(300);
        const text = () => {
          const b = tA.term.buffer.active;
          let out = '';
          for (let i = 0; i < b.length; i++) out += b.getLine(i).translateToString(true);
          return out.replace(/\s+/g, '');
        };
        const same = (want, msg) => {
          const got = text();
          let k = 0;
          while (k < got.length && got[k] === want[k]) k++;
          const at = (x) => JSON.stringify(x.slice(Math.max(0, k - 60), k + 100));
          ok(got === want, `${msg}: ${got.length} characters instead of ${want.length}, at ${k} ${at(got)} instead of ${at(want)}`);
        };
        tA.send(E.platform === 'win32'
          ? '1..12 | ForEach-Object { "row-$_ " + ("x" * 90) + "." }\r'
          : 'i=1; while [ $i -le 12 ]; do echo "row-$i $(printf %090d 0 | tr 0 x)."; i=$((i+1)); done\r');
        const rows = Array.from({ length: 12 }, (_, i) => `row-${i + 1}${'x'.repeat(90)}.`).join('');
        await until(() => text().includes(rows), 'twelve long lines');
        await wait(300);
        const before = text();
        eq(before.split('vytty-e2e-42').length, 2, 'the earlier output is there once');
        if (E.platform === 'win32') ok(/Startedpowershell\.exe.*?in([A-Z]:\\[^>]+?)PS\1>/.test(before), `the console does not write over the first line: ${before.slice(0, 250)}`);
        App.Split.split(tB, 'right');
        await wait(400);
        ok(tA.term.cols < 90, `narrow enough to wrap: ${tA.term.cols} columns`);
        same(before, 'the text in a narrower terminal');
        for (const ratio of [0.3, 0.7]) {
          App.Split.setRatio(ratio);
          await wait(600);
          same(before, `the text with the divider at ${ratio}`);
        }
        App.Split.setRatio(0.5);
        App.Split.unsplit(tA);
        await wait(800);
        same(before, 'the text after a split and back');
        tB.activate();
        await wait(150);

        // A menu finds an entry by typing.
        window.UI.contextMenu(100, 100, ['alpha', 'Lab / Core', 'Lab / Edge'].map((label) => ({ label, action: () => {} })));
        for (const key of 'lab / e') document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }));
        eq(document.activeElement.textContent, 'Lab / Edge', 'typing in a menu');
        window.UI.closeMenu();
      } finally {
        vytty.conn.resize = realResize;
      }
    }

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
    for (const section of ['Appearance', 'Mouse & clipboard', 'Keyboard', 'Integrations', 'Import / export', 'About']) {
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
    await wait(50);
    [...dlg.querySelectorAll('.modal-footer button')].find((b) => b.textContent === 'OK').click();
    await until(() => !dlg.querySelector('.notice.danger').classList.contains('hidden'), 'the refusal');
    eq(dlg.querySelector('.notice.danger').textContent, 'Set by VYTTY_DATA_DIR', 'refusal');
    checkAlignment('data folder dialog');
    await shot('06-data-folder');
    dlg._close(null);
    document.querySelector('.modal')._close(null);

    step = 'settings: own keys';
    App.emit('open-settings', 'Keyboard');
    await until(() => document.querySelector('.key-row'), 'the keyboard settings');
    const keyRow = (label) => [...document.querySelectorAll('.key-row')].find((r) => r.querySelector('.key-name').textContent === label);
    keyRow('Reconnect').querySelector('.key-add').click();
    await until(() => keyRow('Reconnect').querySelector('.key-add.recording'), 'recording a key');
    keyRow('Reconnect').querySelector('.key-add').dispatchEvent(new KeyboardEvent('keydown', { key: 'F', code: 'KeyF', ctrlKey: true, shiftKey: true, bubbles: true, cancelable: true }));
    eq(App.settings.keys, { find: [], reconnect: ['Ctrl+Shift+R', 'Ctrl+Shift+F'] }, 'the key moved from Find to Reconnect');
    await until(() => keyRow('Find').querySelectorAll('kbd').length === 0 && keyRow('Reconnect').querySelectorAll('kbd').length === 2, 'the rows repainted');
    eq(App.keyFor('find'), '', 'Find has no key now');
    await wait(300);
    checkAlignment('keyboard settings');
    await shot('06-settings-keyboard-own');
    [...document.querySelectorAll('.settings-content button')].find((b) => b.textContent === 'Restore all defaults').click();
    eq(App.settings.keys, {}, 'defaults restored');
    document.querySelector('.modal')._close(null);

    step = 'overlapping settings saves';
    {
      const sizes = Array.from({ length: 12 }, (_, i) => 10 + i);
      const saved = await Promise.all(sizes.map((fontSize) => vytty.settings.save({ ...App.settings, fontSize })));
      eq(saved.map((s) => s.fontSize), sizes, 'each save reads back its own settings');
      await App.saveSettings();
    }

    step = 'Vytty export and selective import';
    {
      const settings = App.Settings.open('Import / export');
      const dialog = async (label) => {
        const btn = [...document.querySelectorAll('.settings-content button')].find((b) => b.textContent.startsWith(label));
        btn.click();
        await until(() => document.querySelectorAll('.modal').length === 2, label);
        return document.querySelector('.modal:last-child');
      };
      const check = (box, label) => [...box.querySelectorAll('label.check')].find((l) => l.textContent.startsWith(label)).querySelector('input');
      const submit = (box) => box.querySelector('.modal-footer .btn.primary').click();
      const count = App.tree.sessions.length;
      const originalSize = App.settings.fontSize;
      const exportButton = 'Export sessions';
      const importButton = 'Import sessions';
      let box = await dialog(exportButton);
      ok(!box.querySelector(':checked'), 'export settings are opt-in');
      submit(box);
      await until(async () => (await vytty.sessions.importRead()).version === 1, 'sessions-only file');
      const old = await vytty.sessions.importRead();
      eq([old.format, old.sessions.length, 'settings' in old, 'secrets' in old], ['vytty-sessions', count, false, false], 'unchanged v1 export');
      box = await dialog(importButton);
      eq(box.querySelectorAll('input[type=checkbox]').length, 1, 'no settings in the old file');
      box._close(null);

      App.settings.snippets = [{ id: 'my-snippet', name: 'Time', text: 'date' }];
      box = await dialog(exportButton);
      check(box, 'Include application settings').click();
      box.querySelector('input[type=password]').value = 'export-pw';
      await wait(200); // let the webview paint the new dialog before capturing the display
      await shot('10-vytty-export');
      submit(box);
      await until(async () => !!(await vytty.sessions.importRead()).secrets, 'encrypted secrets in export');
      const file = await vytty.sessions.importRead();
      eq([file.settings.fontSize, file.settings.snippets[0].text, file.settings.customTheme.name], [originalSize, 'date', 'Night'], 'portable settings written');
      ok(!('dir' in file.settings.logging) && !('integrations' in file.settings) && !('folderSync' in file.settings), 'machine settings omitted');
      ok(!JSON.stringify(file).includes('e2e-pass'), 'no plaintext vault passwords');

      App.settings.snippets = [];
      App.settings.fontSize = originalSize + 1;
      await App.saveSettings();
      box = await dialog(importButton);
      eq(box.querySelectorAll(':checked').length, 1, 'only sessions selected by default');
      check(box, 'Replace selected').click();
      box.querySelector('.modal-footer .btn:not(.primary)').click();
      eq([App.tree.sessions.length, App.settings.snippets.length], [count, 0], 'cancel changes nothing');
      box = await dialog(importButton);
      check(box, 'Add sessions').click();
      check(box, 'Snippets').click();
      ok(check(box, 'Replace selected').indeterminate, 'partial selection');
      await wait(200);
      await shot('11-vytty-import');
      submit(box);
      await until(() => App.settings.snippets.length === 1, 'settings only');
      const saved = await vytty.settings.get();
      eq([saved.snippets[0].text, saved.fontSize, App.tree.sessions.length], ['date', originalSize + 1, count], 'only snippets restored');

      box = await dialog(importButton);
      submit(box);
      await until(() => document.querySelector('.modal:last-child input[type=password]'), 'export password prompt');
      box = document.querySelector('.modal:last-child');
      box.querySelector('input[type=password]').value = 'wrong';
      submit(box);
      await until(() => /Wrong export password/.test(box.querySelector('.notice').textContent), 'the refused password', 20000);
      eq(App.tree.sessions.length, count, 'nothing imported with a wrong password');
      box.querySelector('input[type=password]').value = 'export-pw';
      submit(box);
      await until(async () => (await vytty.sessions.get()).sessions.length === 2 * count, 'sessions added');
      const imported = App.tree.sessions.slice(count).find((s) => s.name === 'e2e-switch');
      // The passwords follow the saved sessions.
      await until(async () => (await vytty.vault.get(imported.id)).password, 'the imported password', 20000);
      eq([(await vytty.vault.get(imported.id)).password, App.settings.fontSize], ['e2e-pass', originalSize + 1], 'remapped secret, settings unchanged');
      box = await dialog(importButton);
      check(box, 'Add sessions').click();
      check(box, 'Appearance').click();
      submit(box);
      await until(() => App.settings.fontSize === originalSize, 'appearance restored');
      eq([App.active.term.options.fontSize, (await vytty.settings.get()).fontSize], [originalSize, originalSize], 'live and saved terminal preferences');
      document.querySelector('.modal')._close(null);
      await settings;
    }

    step = 'clicking faster than Vytty works';
    {
      // Two terminals side by side that both want the focus used to take turns
      // for ever: the window went grey and nothing worked any more.
      const [tA, tB] = App.tabs;
      App.Split.split(tB, 'right');
      await wait(200);
      let changes = 0;
      const off = App.on('tab-changed', () => { changes++; });
      for (let i = 0; i < 40; i++) (i % 2 ? tA : tB).activate();
      await wait(300);
      const settled = changes;
      await wait(500);
      eq(changes, settled, 'the focus comes to rest');
      if (typeof off === 'function') off();
      App.Split.unsplit(tB);

      // Random clicks on everything that is not a way out of the test, with
      // menus and dialogs in all states; the same ones in every run.
      let seed = 20;
      const rnd = (n) => { seed = (seed * 48271) % 2147483647; return Math.floor((seed / 2147483647) * n); };
      const skip = /close|quit|exit|delete|remove|trash|update|folder|browse|export|import|save|open|lock|vault|forget|clear|reset|default|log/i;
      const before = { tabs: App.tabs.length, sessions: App.tree.sessions.length, settings: JSON.stringify(App.settings), tree: JSON.stringify(App.tree) };
      let worst = 0;
      for (let round = 0; round < 60; round++) {
        const all = [...document.querySelectorAll('button, .tree-row, .tab, .menu-item, #terminals, .side-tab')].filter((n) => n.offsetParent !== null && !n.closest('[inert]') && !skip.test(`${n.title} ${n.textContent} ${n.id}`));
        if (!all.length) { UI.closeMenu(); for (const m of [...document.querySelectorAll('.modal')].reverse()) m._close(null); continue; }
        const n = all[rnd(all.length)];
        const r = n.getBoundingClientRect();
        const at = { bubbles: true, cancelable: true, clientX: r.left + r.width / 2, clientY: r.top + r.height / 2 };
        const burst = 1 + rnd(4);
        const t0 = performance.now();
        for (let k = 0; k < burst; k++) {
          for (const type of ['mousedown', 'mouseup', 'click']) n.dispatchEvent(new MouseEvent(type, { ...at, button: 0, detail: k + 1 }));
        }
        if (rnd(3) === 0) n.dispatchEvent(new MouseEvent('contextmenu', { ...at, button: 2 }));
        if (rnd(4) === 0) window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
        await wait(rnd(3) * 10);
        const took = performance.now() - t0;
        if (took > 400) log(`fast clicks: ${Math.round(took)} ms after ${burst} on "${(n.title || n.textContent || n.id).slice(0, 40)}"`);
        worst = Math.max(worst, took);
      }
      UI.closeMenu();
      for (let k = 0; k < 20 && document.querySelector('.modal'); k++) { for (const m of [...document.querySelectorAll('.modal')].reverse()) m._close(null); await wait(50); }
      await wait(200);
      ok(!document.querySelector('#overlay').classList.contains('show') && !document.querySelector('#main').inert && !document.body.classList.contains('modal-open'), 'nothing covers the window after the clicks');
      ok(worst < 5000, `the window answered all the time (longest wait ${Math.round(worst)} ms)`);
      for (const t of App.tabs.slice(before.tabs)) t.close(true);
      App.settings = JSON.parse(before.settings);
      App.tree = JSON.parse(before.tree);
      await App.saveSettings();
      await App.saveTree();
      App.applyTheme();
      tB.activate();
      await wait(200);
      tB.send('still-here\r');
      await until(() => termHas('still-here'), 'a terminal that still works');
      log(`fast clicks: longest wait ${Math.round(worst)} ms`);
    }

    step = 'icon alignment';
    if (alignment.length) throw new Error(`icons not centred on their text:\n  ${alignment.join('\n  ')}`);

    step = 'close';
    // Split view: closing a pane's tab with no hidden tab left ends the split.
    App.Split.split(App.tabs[0], 'left');
    const keep = App.Split.panes[1];
    App.tabs[0].close(true);
    await until(() => !App.Split.dir && App.active === keep && Math.abs(keep.wrap.getBoundingClientRect().width - document.querySelector('#terminals').clientWidth) < 2, 'the split to end with the last pane', 3000);
    for (const t of [...App.tabs]) t.close(true);
    await until(() => App.tabs.length === 0, 'the tabs to close');
    ok(!document.querySelector('#welcome').classList.contains('hidden'), 'the welcome page after the last tab');
    log(`OK (${E.platform})`);
  } catch (err) {
    code = 1;
    await log(`FAILED at "${step}": ${err.message}`);
    try { await shot('failure'); } catch { /* ignore */ }
  }
  report('done', code);
})();
