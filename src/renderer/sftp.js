'use strict';
// SFTP browser in the sidebar, bound to the active SSH tab.
// Directory listings are cached per tab, so switching folders or tabs shows
// the last known content instantly while a fresh listing loads in the
// background. Hovering a folder prefetches it. Files can be dragged out to
// Explorer (downloaded to a temp folder first) and dropped in from the OS.
(() => {
  const { el, $, icon, confirmBox, inputBox, contextMenu, toast, fmtSize, fmtDate } = UI;

  const CACHE_FRESH_MS = 4000; // a listing younger than this is not re-fetched on navigation
  let listEl;
  let pathInput;
  let refreshBtn;
  let tab = null; // tab currently shown in the panel
  const inflight = new Map(); // `${connId}|${path}` -> Promise<entries>

  const join = (dir, name) => (dir.endsWith('/') ? dir + name : `${dir}/${name}`);
  const parent = (dir) => {
    if (!dir || dir === '/') return '/';
    const p = dir.replace(/\/+$/, '').split('/').slice(0, -1).join('/');
    return p || '/';
  };
  const usable = (t) => t && t.source.protocol === 'ssh' && t.state === 'connected' && t.connId;
  const stateOf = (t) => {
    if (!t.sftp) t.sftp = { cwd: null, cache: new Map(), selected: new Set(), anchor: null, shown: [], byName: new Map(), changes: new Map() };
    return t.sftp;
  };
  // Bytes that are no text and control characters, made visible (names.rs).
  const show = (name) => name.replace(/[\u0000-\u001f\u007f-\u009f\u200e\u200f\u202a-\u202e\u2066-\u2069\uf780-\uf7ff]/g, '\ufffd');
  const isVisible = () => $('#panel-sftp').classList.contains('active');
  const following = () => App.settings.sftpFollow !== false;

  // ------------------------------------------------ follow the terminal
  // The panel moves along when the user changes folders in the terminal
  // (cd, a tmux pane, a nested shell). The folder comes from OSC 7 when the
  // shell reports it, else Vytty asks the server on a side channel (nothing
  // is typed into the terminal). Browsing in the panel is left alone until
  // the terminal's folder changes again.
  // Only where SFTP works (a Linux / Unix server) and not on network gear: a
  // router would log the probe as a failed command (TACACS accounting).
  const probeable = (t) => !(t.hl && t.hl.isNetwork) && t.sftp && t.sftp.cache.size > 0;
  async function terminalCwd(t) {
    if (t.cwdHint) return t.cwdHint;
    if (t.cwdUnsupported >= 3 || !probeable(t)) return null;
    const p = await vytty.sftp.terminalCwd(t.connId).catch(() => null);
    t.cwdUnsupported = p ? 0 : (t.cwdUnsupported || 0) + 1;
    return p;
  }

  // Not under an open menu or question: those are about the files on the list.
  const busy = () => UI.hasMenu() || UI.hasModal();
  async function follow(t) {
    if (!following() || !usable(t) || t !== App.active || !isVisible() || busy()) return;
    const p = await terminalCwd(t);
    const st = stateOf(t);
    if (!p || p === st.lastTerminalCwd || busy()) return;
    st.lastTerminalCwd = p;
    if (p !== st.cwd && t === App.active && isVisible()) open(p);
  }

  let enterTimers = [];
  function followSoon(t) {
    enterTimers.forEach(clearTimeout);
    // A cd answers at once; give slower links and commands a second look.
    enterTimers = [350, 1500].map((ms) => setTimeout(() => follow(t), ms));
  }

  // ------------------------------------------------------------ loading
  function fetchDir(t, dir) {
    const key = `${t.connId}|${dir}`;
    if (inflight.has(key)) return inflight.get(key);
    const { cache, changes } = stateOf(t);
    const change = changes.get(dir);
    const p = vytty.sftp.op(t.connId, 'list', { path: dir })
      .then((entries) => {
        // Asked before the last change here: it may still show a deleted file.
        if (changes.get(dir) === change) cache.set(dir, { entries, ts: Date.now() });
        return entries;
      })
      .finally(() => { if (inflight.get(key) === p) inflight.delete(key); });
    inflight.set(key, p);
    return p;
  }

  function setBusy(on) {
    if (refreshBtn) refreshBtn.classList.toggle('spin', on);
  }

  // Navigate to `dir` (or the tab's current dir). Cached content is shown
  // immediately; the network result replaces it when it arrives.
  async function open(dir, { force = false } = {}) {
    const t = App.active;
    if (!usable(t)) { tab = t; render(); return; }
    tab = t;
    const st = stateOf(t);
    try {
      if (!dir) dir = st.cwd || await vytty.sftp.op(t.connId, 'realpath', { path: '.' });
    } catch (e) { toast(`SFTP: ${e.message}`, 'error'); return; }
    if (st.cwd !== dir) { st.selected.clear(); st.anchor = null; st.current = null; }
    st.cwd = dir;
    const cached = st.cache.get(dir);
    render();
    if (cached && !force && Date.now() - cached.ts < CACHE_FRESH_MS) return;
    setBusy(true);
    try {
      const first = st.cache.size === 0;
      await fetchDir(t, dir);
      if (tab === t && st.cwd === dir) render();
      if (first) follow(t); // SFTP works: from now on the panel can follow the terminal
    } catch (e) {
      if (tab === t && st.cwd === dir) {
        toast(`SFTP: ${e.message}`, 'error');
        if (!cached && dir !== '/') { st.cwd = parent(dir); open(st.cwd); }
      }
    } finally {
      setBusy(false);
    }
  }

  function prefetch(dir) {
    const t = tab;
    if (!usable(t) || stateOf(t).cache.has(dir)) return;
    fetchDir(t, dir).catch(() => {});
  }

  // Vytty changed something in `dir`: what is known or on its way is out of date.
  const invalidate = (t, dir) => {
    if (!t || !t.sftp) return;
    t.sftp.cache.delete(dir);
    t.sftp.changes.set(dir, (t.sftp.changes.get(dir) || 0) + 1);
    inflight.delete(`${t.connId}|${dir}`);
  };
  // The tab may show another folder by now, or not be the active one.
  function changed(t, dir) {
    const shown = t.sftp && t.sftp.cache.get(dir);
    invalidate(t, dir);
    if (shown && t.sftp.cwd === dir) t.sftp.cache.set(dir, { entries: shown.entries, ts: 0 }); // no flicker until the new list is here
    if (t === App.active && t.sftp && t.sftp.cwd === dir && isVisible()) open(dir, { force: true });
  }

  // ------------------------------------------------------------ render
  function render() {
    if (!listEl) return;
    const t = App.active;
    if (!usable(t)) {
      drawn = null;
      pathInput.value = '';
      pathInput.disabled = true;
      listEl.replaceChildren(el('div.panel-empty', t && t.source.protocol === 'ssh'
        ? 'Waiting for the SSH connection…'
        : 'No SSH session'));
      return;
    }
    const st = stateOf(t);
    pathInput.disabled = false;
    if (document.activeElement !== pathInput) pathInput.value = st.cwd || '';
    const cached = st.cache.get(st.cwd);
    if (!cached) { st.shown = []; st.byName = new Map(); drawn = null; listEl.replaceChildren(el('div.panel-empty', { text: 'Loading…' })); return; }
    if (st.shown !== cached.entries) {
      st.shown = cached.entries;
      st.byName = new Map(cached.entries.map((e) => [e.name, e]));
    }
    // The same list again (a tab or panel switch): nothing to build.
    if (drawn && drawn.entries === cached.entries && drawn.t === t && drawn.cwd === st.cwd) { paintSelection(); return; }
    drawn = { t, cwd: st.cwd, entries: cached.entries, rows: 0 };

    const frag = document.createDocumentFragment();
    if (st.cwd !== '/') {
      frag.append(el('div.file-row.dir.up', { dataset: { up: '1' }, title: 'Parent directory (Backspace)' }, icon('folder', 14), el('span.name', { text: '..' })));
    }
    if (!cached.entries.length) frag.append(el('div.panel-empty', { text: 'Empty folder' }));
    listEl.replaceChildren(frag);
    moreRows();
  }

  // Rows are added as the list is scrolled: a folder may have 20 000 files.
  const ROWS = 300;
  let drawn = null;
  function moreRows(upTo = 0) {
    if (!drawn || !drawn.t.sftp) return;
    const { selected } = drawn.t.sftp;
    while (drawn.rows < drawn.entries.length && (drawn.rows < upTo || listEl.scrollTop + listEl.clientHeight * 2 >= listEl.scrollHeight || !drawn.rows)) {
      const frag = document.createDocumentFragment();
      const next = drawn.entries.slice(drawn.rows, drawn.rows + ROWS);
      for (const e of next) {
        frag.append(el(`div.file-row${e.isDir ? '.dir' : ''}${selected.has(e.name) ? '.selected' : ''}`, {
          draggable: true,
          dataset: { name: e.name },
          title: `${show(e.name)}\n${e.isDir ? 'Directory' : fmtSize(e.size)} · ${fmtDate(e.mtime)} · ${(e.mode & 0o7777).toString(8)}`,
        }, icon(e.isDir ? 'folder' : e.isLink ? 'link' : 'file', 14), el('span.name', { text: show(e.name) }), el('span.size', { text: e.isDir ? '' : fmtSize(e.size) })));
      }
      listEl.append(frag);
      drawn.rows += next.length;
      if (!listEl.clientHeight) break; // not on screen
    }
  }

  // Toggle selection classes without rebuilding the list.
  function paintSelection() {
    const st = tab && tab.sftp;
    if (!st) return;
    for (const row of listEl.querySelectorAll('.file-row[data-name]')) {
      const on = st.selected.has(row.dataset.name);
      row.classList.toggle('selected', on);
      row.classList.toggle('current', row.dataset.name === st.current);
    }
  }

  // Arrow keys: the row they are on may not have been drawn yet.
  function goTo(name, e) {
    const st = tab.sftp;
    const i = entriesOf(tab).findIndex((x) => x.name === name);
    if (i < 0) return;
    st.current = name;
    if (e && e.shiftKey) { if (!st.anchor) st.anchor = name; select(name, { shiftKey: true }); } else select(name);
    moreRows(i + 1);
    paintSelection();
    const row = [...listEl.querySelectorAll('.file-row[data-name]')].find((r) => r.dataset.name === name);
    if (row) row.scrollIntoView({ block: 'nearest' });
  }
  function arrowKey(ev) {
    const list = entriesOf(tab);
    if (!list.length) return false;
    const at = list.findIndex((x) => x.name === tab.sftp.current);
    const page = Math.max(1, Math.floor(listEl.clientHeight / 26) - 1);
    const to = { ArrowDown: at + 1, ArrowUp: at < 0 ? list.length - 1 : at - 1, PageDown: at + page, PageUp: at - page, Home: 0, End: list.length - 1 }[ev.key];
    if (to === undefined) return false;
    goTo(list[Math.max(0, Math.min(list.length - 1, to))].name, ev);
    return true;
  }

  // Entries currently on screen (independent of cache invalidation).
  const entriesOf = (t) => (t.sftp ? t.sftp.shown : []);
  const entryByName = (t, name) => (t.sftp ? t.sftp.byName.get(name) : undefined);
  const selectedEntries = (t) => entriesOf(t).filter((e) => t.sftp.selected.has(e.name));
  const itemsIn = (dir, entries) => entries.map((e) => ({ path: join(dir, e.name), isDir: e.isDir, isLink: e.isLink, isFile: e.isFile, size: e.size, mtime: e.mtime }));
  const itemsFor = (t, entries) => itemsIn(t.sftp.cwd, entries);

  function select(name, e) {
    const st = stateOf(tab);
    st.current = name;
    const names = entriesOf(tab).map((x) => x.name);
    if (e && e.shiftKey && st.anchor) {
      const [a, b] = [names.indexOf(st.anchor), names.indexOf(name)].sort((x, y) => x - y);
      if (!e.ctrlKey) st.selected.clear();
      names.slice(a, b + 1).forEach((n) => st.selected.add(n));
    } else if (e && (e.ctrlKey || e.metaKey)) {
      if (st.selected.has(name)) st.selected.delete(name); else st.selected.add(name);
      st.anchor = name;
    } else {
      st.selected.clear();
      st.selected.add(name);
      st.anchor = name;
    }
    paintSelection();
  }

  // --------------------------------------------------------- transfers
  // A question or a file window may stay open for a while: the tab and the
  // folder are the ones from before it, whatever the panel shows by then.
  const failed = (what, err) => (err.message === 'Cancelled' ? toast('Cancelled', 'info') : toast(`${what}: ${err.message}`, 'error', 6000));

  // What a transfer had to leave out. True when there is nothing to report.
  function complete(r, what) {
    const list = (r && r.skipped) || [];
    if (!list.length) return true;
    UI.modal({
      title: `${what}: ${list.length} left out`,
      width: 560,
      body: el('div.skipped', list.slice(0, 500).map((x) => el('div', { text: x }))),
      buttons: [{ label: 'OK', value: null, primary: true }],
    });
    return false;
  }

  const files = (r) => `${App.count(r.files, 'file')}${r.kept ? ` (${r.kept} skipped)` : ''}`;

  async function saveTo(t, items) {
    try {
      const r = await vytty.sftp.downloadTo(t.connId, items);
      if (r && complete(r, 'Download')) toast(`Downloaded ${files(r)} to ${r.dir}`, 'ok');
    } catch (err) { failed('Download failed', err); }
    App.setTransfer(null);
  }

  async function download(entries) {
    const t = tab;
    if (entries.length > 1 || entries[0].isDir) return saveTo(t, itemsFor(t, entries));
    const [e] = entries;
    try {
      const saved = await vytty.sftp.download(t.connId, join(t.sftp.cwd, e.name), e.name);
      if (saved) toast(`Downloaded ${show(e.name)}`, 'ok');
    } catch (err) { failed('Download failed', err); }
    App.setTransfer(null);
  }

  async function upload(locals, t = tab, remoteDir) {
    if (!usable(t)) { toast('SFTP needs a connected SSH tab', 'error'); return; }
    if (!locals.length) return;
    const st = stateOf(t);
    let target = remoteDir || st.cwd;
    if (!target) {
      try { target = st.cwd = await vytty.sftp.op(t.connId, 'realpath', { path: '.' }); } catch (err) { toast(`SFTP: ${err.message}`, 'error'); return; }
    }
    try {
      const r = await vytty.sftp.op(t.connId, 'uploadPaths', { locals, remoteDir: target });
      if (complete(r, 'Upload')) toast(`Uploaded ${files(r)} → ${show(target)}`, 'ok');
    } catch (err) { failed('Upload failed', err); }
    App.setTransfer(null);
    changed(t, target);
  }

  // Asks for files first; the folder is the one shown when the user asked.
  let picking = false;
  async function pickAndUpload(folders, dir) {
    const t = tab;
    if (!usable(t)) { toast('SFTP needs a connected SSH tab', 'error'); return; }
    if (picking) return;
    const target = dir || (t.sftp && t.sftp.cwd);
    picking = true;
    let locals;
    try { locals = await vytty.sftp.pickUpload(folders); } finally { picking = false; }
    await upload(locals || [], t, target);
  }

  async function removeEntries(entries) {
    const t = tab;
    const dir = t.sftp.cwd;
    const items = itemsIn(dir, entries);
    const dirs = entries.filter((e) => e.isDir).length;
    const what = entries.length === 1 ? show(items[0].path) : `${entries.length} items in ${show(dir)}`;
    if (!(await confirmBox('Delete', `Delete ${what}?${dirs ? '\nFolders are deleted with everything inside.' : ''}`, { okLabel: 'Delete', danger: true }))) return;
    try { await vytty.sftp.op(t.connId, 'remove', { items }); } catch (err) { toast(err.message, 'error', 6000); }
    changed(t, dir);
  }

  async function mkdir() {
    const t = tab;
    if (!usable(t) || !t.sftp || !t.sftp.cwd) return;
    const dir = t.sftp.cwd;
    const r = await inputBox('New folder', `Name, in ${show(dir)}`);
    if (!r || !r.value.trim()) return;
    try { await vytty.sftp.op(t.connId, 'mkdir', { path: join(dir, r.value.trim()) }); } catch (err) { toast(err.message, 'error'); }
    changed(t, dir);
  }

  async function rename(e) {
    const t = tab;
    const dir = t.sftp.cwd;
    const r = await inputBox('Rename', `New name for ${show(join(dir, e.name))}`, { value: e.name });
    if (!r || !r.value.trim() || r.value === e.name) return;
    try { await vytty.sftp.op(t.connId, 'rename', { from: join(dir, e.name), to: join(dir, r.value.trim()) }); } catch (err) { toast(err.message, 'error'); }
    changed(t, dir);
  }

  async function activate(e) {
    const t = tab;
    const p = join(t.sftp.cwd, e.name);
    if (e.isDir) return open(p);
    if (e.isLink) {
      try {
        const st = await vytty.sftp.op(t.connId, 'stat', { path: p });
        if (t !== App.active) return;
        if (st.isDir) return open(p);
      } catch (err) { toast(err.message, 'error'); return; }
    }
    return download([e]);
  }

  function cdHere(t, dir) {
    // A line break or another control character in a name would act in the shell.
    if (show(dir) !== dir) { toast('The name of this folder has characters that cannot be typed safely', 'error', 6000); return; }
    t.send(`cd '${dir.replace(/'/g, "'\\''")}'\r`);
    t.focus();
  }

  function rowMenu(x, y, e) {
    const t = tab;
    const sel = e ? selectedEntries(t) : [];
    const many = sel.length > 1;
    const p = e ? join(t.sftp.cwd, e.name) : t.sftp.cwd;
    contextMenu(x, y, [
      e && !many && e.isDir ? { label: 'Open', icon: 'folderOpen', action: () => open(p) } : null,
      e ? { label: many ? `Download ${sel.length} items…` : 'Download…', icon: 'download', action: () => download(many ? sel : [e]) } : null,
      e && !many && !e.isDir ? { label: 'Download to folder…', action: () => saveTo(t, itemsFor(t, [e])) } : null,
      e ? '-' : null,
      { label: 'Upload files…', icon: 'upload', action: () => pickAndUpload(false, e && e.isDir && !many ? p : undefined) },
      { label: 'Upload folder…', icon: 'folderPlus', action: () => pickAndUpload(true, e && e.isDir && !many ? p : undefined) },
      { label: 'New folder…', icon: 'folderPlus', action: mkdir },
      { label: 'Refresh', icon: 'refresh', action: () => open(t.sftp.cwd, { force: true }) },
      '-',
      { label: 'Copy path', icon: 'copy', action: () => vytty.clipboard.write(many ? sel.map((x) => join(t.sftp.cwd, x.name)).join('\n') : p) },
      { label: 'Sync this folder to this computer…', icon: 'refresh', action: () => App.Sync.add({ sessionId: t.source.id, remote: e && e.isDir && !many ? p : t.sftp.cwd }) },
      { label: 'cd here in terminal', icon: 'terminal', action: () => cdHere(t, e && e.isDir ? p : t.sftp.cwd) },
      e && !many ? { label: 'Rename…', icon: 'edit', shortcut: 'F2', action: () => rename(e) } : null,
      e ? { label: many ? `Delete ${sel.length} items` : 'Delete', icon: 'trash', danger: true, shortcut: 'Del', action: () => removeEntries(many ? sel : [e]) } : null,
    ]);
  }

  // ------------------------------------------------------------- events
  function bindList() {
    const rowOf = (ev) => ev.target.closest('.file-row');

    listEl.addEventListener('click', (ev) => {
      const row = rowOf(ev);
      if (!row || row.dataset.up) return;
      select(row.dataset.name, ev);
    });
    listEl.addEventListener('dblclick', (ev) => {
      const row = rowOf(ev);
      if (!row) return;
      if (row.dataset.up) { open(parent(tab.sftp.cwd)); return; }
      const e = entryByName(tab, row.dataset.name);
      if (e) activate(e);
    });
    listEl.addEventListener('contextmenu', (ev) => {
      ev.preventDefault();
      if (!usable(tab)) return;
      const row = rowOf(ev);
      const e = row && !row.dataset.up ? entryByName(tab, row.dataset.name) : null;
      if (e && !tab.sftp.selected.has(e.name)) select(e.name);
      rowMenu(ev.clientX, ev.clientY, e);
    });
    // Prefetch folders the pointer rests on, so opening them is instant.
    let hoverTimer = null;
    listEl.addEventListener('mouseover', (ev) => {
      const row = rowOf(ev);
      clearTimeout(hoverTimer);
      if (!row || !tab || !tab.sftp) return;
      const dir = row.dataset.up ? parent(tab.sftp.cwd) : (row.classList.contains('dir') ? join(tab.sftp.cwd, row.dataset.name) : null);
      if (dir) hoverTimer = setTimeout(() => prefetch(dir), 120);
    });

    listEl.addEventListener('scroll', () => moreRows(), { passive: true });

    // Drag out to Explorer / desktop.
    const dragItems = (row) => {
      const st = tab.sftp;
      const names = st.selected.has(row.dataset.name) ? [...st.selected] : [row.dataset.name];
      return itemsFor(tab, names.map((n) => entryByName(tab, n)).filter(Boolean));
    };
    // Two drag modes:
    //  - small files, fetched when the drag begins, are dragged as real files,
    //    so they can be dropped into any app (mail, chat, editor...);
    //  - big files and folders are dragged as placeholders: drop them on the
    //    desktop or an Explorer folder and the download runs there in the
    //    background (progress in the status bar).
    // The native drag may only start while the button is still held.
    let buttonDown = false;
    window.addEventListener('mousedown', (ev) => { if (ev.button === 0) buttonDown = true; }, true);
    window.addEventListener('mouseup', (ev) => { if (ev.button === 0) buttonDown = false; }, true);
    const SMALL = 64 * 1024 * 1024; // all of them together (DRAG_LIMIT in sftp.rs)
    listEl.addEventListener('dragstart', async (ev) => {
      ev.preventDefault();
      const row = rowOf(ev);
      if (!row || row.dataset.up || !usable(tab)) return;
      const t = tab;
      const items = dragItems(row);
      if (!items.length) return;
      const small = items.length <= 200 && items.every((i) => i.isFile) && items.reduce((n, i) => n + i.size, 0) < SMALL;
      if (small) {
        // Use the real files if they are ready in a moment, else fall back to deferred.
        const prep = vytty.sftp.prepareDrag(t.connId, items).then(() => true, () => false);
        const ready = await Promise.race([prep, new Promise((r) => setTimeout(() => r(false), 600))]);
        App.setTransfer(null);
        if (!buttonDown) return;
        vytty.sftp.startDrag(t.connId, items, !ready);
      } else {
        vytty.sftp.startDrag(t.connId, items, true);
      }
    });

    vytty.sftp.onDragResult(async (r) => {
      const where = r.dest ? r.dest.replace(/^.*[\\/](Desktop|Pulpit)$/i, 'Desktop') : '';
      if (r.started) { toast(`Downloading ${r.count > 1 ? `${r.count} items` : 'file'} to ${where}…`, 'info', 2500); return; }
      App.setTransfer(null);
      if (r.ok) { if (complete(r, 'Download')) toast(`Downloaded to ${r.dest}`, 'ok', 4000); return; }
      if (r.error) { failed('Download failed', { message: r.error }); return; }
      if (r.unknown) {
        // Dropped somewhere we can't see (another app, a network folder...).
        const pick = await confirmBox('Where to save?', 'Vytty could not tell where the file was dropped. Choose a folder to download it to?', { okLabel: 'Choose folder…' });
        // The drag may have come from another tab than the one shown now.
        const source = App.tabs.find((t) => t.connId === r.id) || null;
        if (!pick || !source || !usable(source)) { if (pick) toast('That connection is closed', 'error'); return; }
        await saveTo(source, r.items);
      }
    });

    // Drop from the OS: onto a folder row -> into that folder, elsewhere -> current folder.
    const panel = $('#panel-sftp');
    let dropRow = null;
    const clearDrop = () => { if (dropRow) dropRow.classList.remove('drop-target'); dropRow = null; };
    panel.addEventListener('dragover', (ev) => {
      if (!ev.dataTransfer.types.includes('Files') || !usable(App.active)) return;
      ev.preventDefault();
      ev.dataTransfer.dropEffect = 'copy';
      panel.classList.add('drop-hover');
      const row = rowOf(ev);
      const target = row && row.classList.contains('dir') && !row.dataset.up ? row : null;
      if (target !== dropRow) { clearDrop(); dropRow = target; if (dropRow) dropRow.classList.add('drop-target'); }
    });
    panel.addEventListener('dragleave', (ev) => {
      if (!panel.contains(ev.relatedTarget)) { panel.classList.remove('drop-hover'); clearDrop(); }
    });
    const uploadDropped = (locals, target) => {
      // Ignore drops of our own temp files (a drag that started in this panel).
      if (!locals.length || locals.every((l) => /[\\/]vytty-drag[\\/]/.test(l))) return;
      upload(locals, App.active, target);
    };
    panel.addEventListener('drop', async (ev) => {
      panel.classList.remove('drop-hover');
      const target = dropRow ? join(tab.sftp.cwd, dropRow.dataset.name) : undefined;
      clearDrop();
      if (!ev.dataTransfer.files.length) return;
      ev.preventDefault();
      const files = [...ev.dataTransfer.files];
      uploadDropped(await vytty.pathsForFiles(files), target);
    });
    // Windows that report dropped files themselves (Linux) hand over paths.
    panel.addEventListener('vytty-file-drop', (ev) => {
      if (!usable(App.active)) return;
      const row = rowOf(ev);
      const target = row && row.classList.contains('dir') && !row.dataset.up ? join(tab.sftp.cwd, row.dataset.name) : undefined;
      uploadDropped(ev.detail.paths, target);
    });

    // Keyboard
    listEl.tabIndex = 0;
    listEl.addEventListener('keydown', (ev) => {
      if (!usable(tab)) return;
      const sel = selectedEntries(tab);
      if (ev.key === 'Enter' && sel.length === 1) activate(sel[0]);
      else if (ev.key === 'Backspace') open(parent(tab.sftp.cwd));
      else if (ev.key === 'Delete' && sel.length) removeEntries(sel);
      else if (ev.key === 'F2' && sel.length === 1) rename(sel[0]);
      else if (ev.key === 'F5') open(tab.sftp.cwd, { force: true });
      else if ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === 'a') {
        entriesOf(tab).forEach((e) => tab.sftp.selected.add(e.name));
        paintSelection();
      } else if (ev.ctrlKey || ev.metaKey || ev.altKey || !arrowKey(ev)) return;
      ev.preventDefault();
    });
  }

  function init() {
    const panel = $('#panel-sftp');
    pathInput = el('input', { type: 'text', spellcheck: false, placeholder: '/path' });
    pathInput.addEventListener('keydown', (e) => {
      if (e.key === 'Enter') { open(pathInput.value.trim() || '/', { force: true }); listEl.focus(); }
      if (e.key === 'Escape') { pathInput.value = (tab && tab.sftp && tab.sftp.cwd) || ''; listEl.focus(); }
    });
    const b = (ic, title, fn) => el('button.icon-btn', { title, on: { click: fn } }, icon(ic, 15));
    refreshBtn = b('refresh', 'Refresh (F5)', () => tab && tab.sftp && open(tab.sftp.cwd, { force: true }));
    const followBtn = b('terminal', 'Follow the terminal folder', async () => {
      App.settings.sftpFollow = !following();
      followBtn.classList.toggle('on', following());
      await App.saveSettings();
      if (following() && App.active && App.active.sftp) { App.active.sftp.lastTerminalCwd = null; follow(App.active); }
    });
    followBtn.classList.toggle('on', following());
    App.on('settings', () => followBtn.classList.toggle('on', following()));
    listEl = el('div.panel-scroll.sftp-list', { role: 'listbox', 'aria-label': 'Remote files', 'aria-multiselectable': 'true' });
    panel.append(
      el('div.panel-head',
        b('up', 'Parent directory (Backspace)', () => tab && tab.sftp && open(parent(tab.sftp.cwd))),
        b('home', 'Home directory', () => { if (usable(App.active)) { stateOf(App.active).cwd = null; open(); } }),
        refreshBtn,
        followBtn,
        el('span', { style: { flex: 1 } }),
        b('upload', 'Upload files…', () => pickAndUpload(false)),
        b('folderPlus', 'New folder', mkdir)),
      el('div.sftp-path', pathInput),
      listEl);
    bindList();

    vytty.sftp.onProgress((id, p) => App.setTransfer({ ...p, id }));
    vytty.sftp.onError((msg) => toast(`SFTP: ${msg}`, 'error'));

    // Only react to real transitions, not every tab status update.
    const lastState = new WeakMap();
    App.on('tab-changed', () => { if (isVisible()) open(); });
    App.on('tab-state', (t) => {
      const prev = lastState.get(t);
      lastState.set(t, t.state);
      if (prev === t.state) return;
      if (t.state !== 'connected') {
        if (t.sftp) { t.sftp.cache.clear(); t.sftp.lastTerminalCwd = null; }
        t.cwdHint = null;
        t.cwdUnsupported = 0;
      }
      if (t === App.active && isVisible()) open();
    });
    App.on('panel-shown', (name) => { if (name === 'sftp') { open(); if (App.active) follow(App.active); } });
    App.on('terminal-enter', (t) => { if (t === App.active) followSoon(t); });
    App.on('terminal-cwd', (t) => follow(t));
    App.on('tab-changed', () => { if (App.active) follow(App.active); });
    // tmux pane / window switches do not involve Enter: look every few seconds.
    setInterval(() => {
      const t = App.active;
      if (t && !t.cwdHint && !(t.cwdUnsupported >= 3) && document.hasFocus()) follow(t);
    }, 3000);
    App.on('sftp-upload', (t, files) => upload(files, t));
    render();
  }

  App.Sftp = { init };
})();
