'use strict';
// Session tree (sidebar), session editor and quick connect.
(() => {
  const { el, pressable, choices, choose, help, $, icon, modal, confirmBox, inputBox, contextMenu, toast, uid } = UI;

  const PROTOCOLS = Object.assign(Object.create(null), {
    ssh: { label: 'SSH', icon: 'server', port: 22 },
    telnet: { label: 'Telnet', icon: 'plug', port: 23 },
    serial: { label: 'Serial', icon: 'cable' },
    local: { label: 'Local shell', icon: 'terminal' },
  });
  const COLORS = ['', '#ff6b7a', '#f5a35b', '#f5c46b', '#4fd18b', '#5fd4e8', '#6c8cff', '#c792ea', '#ff79c6', '#9aa3b5'];
  const BAUDS = [300, 1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600];

  // Names as people sort them: web-2 before web-10.
  const byName = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });
  const sorted = (list) => list.slice().sort((a, b) => byName.compare(a.name, b.name));

  // Multi-selection: click selects one, Ctrl+click toggles, Shift+click selects a range.
  // `rows` is what the tree shows, top to bottom; only those in view are drawn.
  const selected = new Set();
  let rows = []; // { key, session | folder, depth, sub, count, open }
  let current = null; // key of the row the keyboard is on
  let anchorId = null;
  let filter = '';
  const selectedSessions = () => App.tree.sessions.filter((s) => selected.has(s.id));
  const visibleSessionIds = () => rows.filter((r) => r.session).map((r) => r.session.id);
  function selectRow(id, e) {
    current = `s:${id}`;
    if (e && e.shiftKey && anchorId) {
      const ids = visibleSessionIds();
      const [a, b] = [ids.indexOf(anchorId), ids.indexOf(id)].sort((x, y) => x - y);
      if (a !== -1 && b !== -1) {
        if (!e.ctrlKey && !e.metaKey) selected.clear();
        ids.slice(a, b + 1).forEach((x) => selected.add(x));
      }
    } else if (e && (e.ctrlKey || e.metaKey)) {
      if (selected.has(id)) selected.delete(id); else selected.add(id);
      anchorId = id;
    } else {
      selected.clear();
      selected.add(id);
      anchorId = id;
    }
    paintSelection();
  }
  function paintSelection() {
    for (const [key, r] of drawn) {
      const on = key.startsWith('s:') && selected.has(key.slice(2));
      r.classList.toggle('selected', on);
      if (key.startsWith('s:')) r.setAttribute('aria-selected', String(on));
      r.classList.toggle('current', key === current);
    }
    const at = drawn.get(current);
    if (at) scroller.setAttribute('aria-activedescendant', at.id); else scroller.removeAttribute('aria-activedescendant');
  }
  const collapsed = new Set((() => { try { return JSON.parse(localStorage.getItem('vytty.collapsed') || '[]'); } catch { return []; } })());
  // Sessions from older or imported files may carry a protocol Vytty does not know.
  const protoOf = (s) => PROTOCOLS[s.protocol] || PROTOCOLS.ssh;
  const saveCollapsed = () => { try { localStorage.setItem('vytty.collapsed', JSON.stringify([...collapsed])); } catch { /* ignore */ } };
  function toggleFolder(f, open = collapsed.has(f.id)) {
    if (open) collapsed.delete(f.id); else collapsed.add(f.id);
    saveCollapsed();
    current = `f:${f.id}`;
    renderTree();
  }
  // Open the folders a session is in.
  function reveal(s) {
    for (let f = App.folder(s.folderId), n = 0; f && n < 100; f = App.folder(f.parentId), n++) collapsed.delete(f.id);
    saveCollapsed();
  }

  const subtitle = (s) => {
    if (s.protocol === 'serial') return `${s.serialPath || ''} ${s.baudRate || ''}`;
    if (s.protocol === 'local') return s.shell || 'shell';
    return `${s.username ? `${s.username}@` : ''}${s.host || ''}${s.port && Number(s.port) !== protoOf(s).port ? `:${s.port}` : ''}`;
  };

  // ------------------------------------------------------------- tree
  let scroller = null;
  let listEl = null;
  let drawn = new Map(); // key -> its element
  let range = '';

  function buildRows() {
    const { folders, sessions } = App.tree;
    if (filter) {
      const q = filter.toLowerCase();
      const paths = App.folderPaths();
      const has = (v) => v && String(v).toLowerCase().includes(q);
      return sessions.filter((s) => has(s.name) || has(s.host) || has(s.username) || has(s.serialPath) || has(paths.get(s.folderId)) || has(s.notes))
        .map((s) => ({ key: `s:${s.id}`, session: s, depth: 0, sub: paths.get(s.folderId) }));
    }
    const group = (list, key) => {
      const m = new Map();
      for (const x of list) { const k = x[key] || null; if (m.has(k)) m.get(k).push(x); else m.set(k, [x]); }
      return m;
    };
    const subfolders = group(folders, 'parentId');
    const inside = group(sessions, 'folderId');
    const out = [];
    const add = (parent, depth) => {
      for (const f of sorted(subfolders.get(parent) || [])) {
        const open = !collapsed.has(f.id);
        out.push({ key: `f:${f.id}`, folder: f, depth, open, count: (inside.get(f.id) || []).length });
        if (open && depth < 100) add(f.id, depth + 1);
      }
      for (const s of sorted(inside.get(parent) || [])) out.push({ key: `s:${s.id}`, session: s, depth });
    };
    add(null, 0);
    return out;
  }

  function renderTree() {
    rows = buildRows();
    // What cannot be seen is not selected: Delete means what is on screen.
    const visible = new Set(visibleSessionIds());
    for (const id of [...selected]) if (!visible.has(id)) selected.delete(id);
    if (!rows.some((r) => r.key === current)) current = null;
    drawn = new Map();
    range = '';
    if (!App.tree.sessions.length && !App.tree.folders.length) {
      listEl.style.padding = '';
      listEl.replaceChildren(el('div.panel-empty', 'No saved sessions yet.', el('br'), el('button.btn.small.primary', { on: { click: () => App.emit('new-session') } }, icon('plus', 14), 'New session')));
    } else if (!rows.length) {
      listEl.style.padding = '';
      listEl.replaceChildren(el('div.panel-empty', { text: 'No matches.' }));
    } else paintRows();
  }

  const rowHeight = () => parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--row-h')) || 24;

  // Draws the rows in view and a few around them. The others are only space.
  function paintRows() {
    if (!rows.length) return;
    const h = rowHeight();
    const view = scroller.clientHeight || 800;
    const from = Math.max(0, Math.min(rows.length - 1, Math.floor(scroller.scrollTop / h)) - 15);
    const to = Math.min(rows.length, Math.ceil((scroller.scrollTop + view) / h) + 15);
    const now = `${from}-${to}-${h}`;
    if (now === range) return;
    range = now;
    const next = new Map();
    for (const r of rows.slice(from, to)) next.set(r.key, drawn.get(r.key) || rowNode(r));
    drawn = next;
    listEl.style.padding = `${from * h}px 0 ${(rows.length - to) * h}px`;
    // A row that stays is not taken out: it may be the one being dragged.
    for (const n of [...listEl.children]) if (drawn.get(n._key) !== n) n.remove();
    let at = listEl.firstChild;
    for (const n of drawn.values()) { if (n === at) at = at.nextSibling; else listEl.insertBefore(n, at); }
    paintSelection();
  }

  function rowNode(r) {
    const node = r.folder ? folderRow(r) : sessionRow(r.session, r.sub);
    node._key = r.key;
    node.id = `row-${r.key.slice(0, 1)}-${r.key.slice(2)}`;
    node.setAttribute('role', 'treeitem');
    node.setAttribute('aria-level', String(r.depth + 1));
    if (r.depth) { node.style.setProperty('--depth', r.depth); node.classList.add('nested'); }
    return node;
  }

  function folderRow({ folder: f, open, count }) {
    const row = el('div.tree-row.folder', {
      draggable: true,
      dataset: { folder: f.id },
      'aria-expanded': String(open),
      on: {
        click: () => toggleFolder(f),
        contextmenu: (e) => { e.preventDefault(); current = `f:${f.id}`; paintSelection(); folderMenu(e.clientX, e.clientY, f); },
        dragstart: (e) => e.dataTransfer.setData('text/vytty-folder', f.id),
      },
    }, el(`span.caret${open ? '.open' : ''}`, icon('chevron', 12)), icon(open ? 'folderOpen' : 'folder', 15), el('span.name', { text: f.name }), el('span.count', { text: count || '' }));
    dropTarget(row, f.id);
    return row;
  }

  function sessionRow(s, sub) {
    return el('div.tree-row', {
      draggable: true,
      title: `${s.name}\n${protoOf(s).label} ${subtitle(s)}${s.notes ? `\n\n${s.notes}` : ''}`,
      dataset: { session: s.id },
      on: {
        click: (e) => selectRow(s.id, e),
        dblclick: (e) => { if (!e.ctrlKey && !e.shiftKey) App.emit('open-session', App.session(s.id)); },
        contextmenu: (e) => { e.preventDefault(); rowMenu(s, e.clientX, e.clientY); },
        dragstart: (e) => {
          const ids = selected.has(s.id) ? [...selected] : [s.id];
          e.dataTransfer.setData('text/vytty-session', ids.join(','));
        },
      },
    },
    el('span.color-dot', { style: { background: s.color || 'transparent' } }),
    el('span.proto', icon(protoOf(s).icon, 14)),
    el('span.name', { text: s.name }),
    el('span.sub', { text: sub || subtitle(s) }));
  }

  function rowMenu(s, x, y) {
    if (!selected.has(s.id)) selectRow(s.id);
    if (selected.size > 1) multiMenu(x, y, selectedSessions());
    else sessionMenu(x, y, s);
  }

  // The keyboard goes to row i (Shift: and selects up to it).
  function goRow(i, e) {
    const r = rows[Math.max(0, Math.min(rows.length - 1, i))];
    if (!r) return;
    const h = rowHeight();
    const top = rows.indexOf(r) * h;
    if (top < scroller.scrollTop) scroller.scrollTop = top;
    else if (top + h > scroller.scrollTop + scroller.clientHeight) scroller.scrollTop = top + h - scroller.clientHeight;
    paintRows();
    if (r.session) selectRow(r.session.id, e && e.shiftKey ? { shiftKey: true } : null);
    else { current = r.key; if (!e || !e.shiftKey) selected.clear(); paintSelection(); }
  }

  function treeKeys(e) {
    const i = rows.findIndex((r) => r.key === current);
    const r = rows[i];
    const page = Math.max(1, Math.floor(scroller.clientHeight / rowHeight()) - 1);
    const open = (list) => list.forEach((s) => App.emit('open-session', s));
    const list = selectedSessions();
    const keys = {
      ArrowDown: () => goRow(i + 1, e),
      ArrowUp: () => goRow(i < 0 ? rows.length - 1 : i - 1, e),
      PageDown: () => goRow(i + page, e),
      PageUp: () => goRow(i - page, e),
      Home: () => goRow(0, e),
      End: () => goRow(rows.length - 1, e),
      ArrowRight: () => { if (r && r.folder) { if (!r.open) toggleFolder(r.folder, true); else goRow(i + 1); } },
      ArrowLeft: () => {
        if (!r) return;
        if (r.folder && r.open) { toggleFolder(r.folder, false); return; }
        for (let k = i - 1; k >= 0; k--) if (rows[k].depth < r.depth) { goRow(k); return; }
      },
      Enter: () => { if (r && r.folder && !list.length) toggleFolder(r.folder); else open(list); },
      ' ': () => { if (!r) return; if (r.folder) toggleFolder(r.folder); else selectRow(r.session.id, { ctrlKey: true }); },
      F2: () => { if (r && r.folder && !list.length) renameFolder(r.folder); else if (list.length === 1) renameSession(list[0]); },
      Delete: () => { if (list.length) deleteSessions(list); else if (r && r.folder) deleteFolder(r.folder); },
      Escape: () => { selected.clear(); paintSelection(); },
      ContextMenu: () => {
        const n = drawn.get(current);
        if (!r || !n) return;
        const b = n.getBoundingClientRect();
        if (r.folder) folderMenu(b.left + 20, b.bottom, r.folder); else rowMenu(r.session, b.left + 20, b.bottom);
      },
    };
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'a') {
      e.preventDefault();
      for (const id of visibleSessionIds()) selected.add(id);
      paintSelection();
      return;
    }
    const fn = e.ctrlKey || e.altKey || e.metaKey ? null : keys[e.key === 'F10' && e.shiftKey ? 'ContextMenu' : e.key];
    if (!fn) return;
    e.preventDefault();
    fn();
  }

  function dropTarget(node, folderId) {
    node.addEventListener('dragover', (e) => {
      if (e.dataTransfer.types.includes('text/vytty-session') || e.dataTransfer.types.includes('text/vytty-folder')) {
        e.preventDefault();
        e.stopPropagation();
        node.classList.add('drop-target');
      }
    });
    node.addEventListener('dragleave', () => node.classList.remove('drop-target'));
    node.addEventListener('drop', (e) => {
      e.preventDefault();
      e.stopPropagation();
      node.classList.remove('drop-target');
      const sid = e.dataTransfer.getData('text/vytty-session');
      const fid = e.dataTransfer.getData('text/vytty-folder');
      if (sid) for (const id of sid.split(',')) { const s = App.session(id); if (s) s.folderId = folderId; }
      if (fid && fid !== folderId) {
        // refuse to move a folder into its own descendant
        let p = App.folder(folderId);
        for (let n = 0; p && n < 100; n++) { if (p.id === fid) return; p = App.folder(p.parentId); }
        if (App.folder(fid)) App.folder(fid).parentId = folderId;
      }
      App.saveTree();
    });
  }

  function sessionMenu(x, y, s) {
    contextMenu(x, y, [
      { label: 'Connect', icon: 'play', action: () => App.emit('open-session', s) },
      s.protocol === 'ssh' ? { label: 'Connect and open SFTP', icon: 'folder', action: () => { App.emit('open-session', s); App.emit('show-panel', 'sftp'); } } : null,
      '-',
      { label: 'Edit…', icon: 'edit', action: () => editSession(s) },
      { label: 'Duplicate', icon: 'copy', action: () => duplicateSession(s) },
      { label: 'Rename', action: () => renameSession(s) },
      { label: 'Move to', icon: 'folder', submenu: [{ label: '(root)', action: () => { s.folderId = null; App.saveTree(); } }, ...App.tree.folders.map((f) => ({ label: App.folderPath(f.id), checked: s.folderId === f.id, action: () => { s.folderId = f.id; App.saveTree(); } }))] },
      '-',
      s.host ? { label: 'Copy host', action: () => vytty.clipboard.write(s.host) } : null,
      ...App.Tools.menuItems(s),
      '-',
      { label: 'Delete', icon: 'trash', danger: true, action: () => deleteSession(s) },
    ]);
  }

  function multiMenu(x, y, list) {
    const folders = App.tree.folders.slice().sort((a, b) => App.folderPath(a.id).localeCompare(App.folderPath(b.id)));
    contextMenu(x, y, [
      { header: `${list.length} sessions selected` },
      { label: `Connect all (${list.length})`, icon: 'play', action: () => list.forEach((s) => App.emit('open-session', s)) },
      '-',
      { label: 'Move to', icon: 'folder', submenu: [
        { label: '(root)', action: () => { for (const s of list) s.folderId = null; App.saveTree(); } },
        ...folders.map((f) => ({ label: App.folderPath(f.id), action: () => { for (const s of list) s.folderId = f.id; App.saveTree(); } })),
      ] },
      { label: 'Set credential', icon: 'key', submenu: credentialSubmenu(list) },
      '-',
      { label: `Delete ${list.length} sessions`, icon: 'trash', danger: true, shortcut: 'Del', action: () => deleteSessions(list) },
    ]);
  }

  function credentialSubmenu(list) {
    const creds = App.tree.credentials || [];
    return [
      { label: 'Auto (match by username)', action: () => { for (const s of list) s.credentialId = null; App.saveTree(); } },
      { label: 'None', action: () => { for (const s of list) s.credentialId = 'none'; App.saveTree(); } },
      ...(creds.length ? ['-', ...creds.map((c) => ({ label: `${c.name} (${c.username})`, action: () => setCredential(list, c) }))] : []),
    ];
  }

  // Assign a credential to several sessions and adopt its username, so a
  // password already saved for that user is reused.
  async function setCredential(list, cred) {
    for (const s of list) { s.credentialId = cred.id; s.username = cred.username; }
    await App.saveTree();
    toast(`${list.length} session${list.length > 1 ? 's' : ''} → ${cred.name}`, 'ok');
  }

  // Sessions that connect through one of these and are not deleted themselves.
  function throughText(ids) {
    const users = App.tree.sessions.filter((s) => s.jumpId && ids.has(s.jumpId) && !ids.has(s.id));
    if (!users.length) return '';
    const names = users.slice(0, 8).map((s) => s.name).join(', ') + (users.length > 8 ? ', …' : '');
    return `\n\n${App.count(users.length, 'session connects', 'sessions connect')} through ${ids.size === 1 ? 'it' : 'them'} (jump host) and will not work until another one is chosen: ${names}`;
  }

  async function deleteSessions(list) {
    if (list.length === 1) return deleteSession(list[0]);
    const ids = new Set(list.map((s) => s.id));
    if (!(await confirmBox('Delete sessions', `Delete ${list.length} sessions and their stored passwords?${throughText(ids)}`, { okLabel: `Delete ${list.length}`, danger: true }))) return;
    App.tree.sessions = App.tree.sessions.filter((x) => !ids.has(x.id));
    for (const id of ids) { selected.delete(id); try { await vytty.vault.remove(id); } catch { /* ignore */ } }
    await App.saveTree();
    toast(`Deleted ${list.length} sessions`, 'ok');
  }

  function folderMenu(x, y, f) {
    const inFolder = App.tree.sessions.filter((s) => s.folderId === f.id);
    contextMenu(x, y, [
      { label: `Open all (${inFolder.length})`, icon: 'play', disabled: !inFolder.length, action: () => inFolder.forEach((s) => App.emit('open-session', s)) },
      '-',
      { label: 'New session here…', icon: 'plus', action: () => editSession(null, { folderId: f.id }) },
      { label: 'New subfolder…', icon: 'folderPlus', action: () => newFolder(f.id) },
      { label: 'Rename…', icon: 'edit', action: () => renameFolder(f) },
      '-',
      { label: 'Delete folder', icon: 'trash', danger: true, action: () => deleteFolder(f) },
    ]);
  }

  async function renameFolder(f) {
    const r = await inputBox('Rename folder', 'Name', { value: f.name });
    if (r && r.value.trim()) { f.name = r.value.trim(); App.saveTree(); }
  }

  async function deleteFolder(f) {
    if (!(await confirmBox('Delete folder', `Delete "${f.name}"? Sessions and subfolders inside are moved to the parent folder.`, { okLabel: 'Delete', danger: true }))) return;
    for (const s of App.tree.sessions) if (s.folderId === f.id) s.folderId = f.parentId || null;
    for (const c of App.tree.folders) if (c.parentId === f.id) c.parentId = f.parentId || null;
    App.tree.folders = App.tree.folders.filter((x) => x.id !== f.id);
    App.saveTree();
  }

  async function newFolder(parentId = null) {
    const r = await inputBox('New folder', 'Folder name', { placeholder: 'e.g. Production' });
    if (!r || !r.value.trim()) return;
    App.tree.folders.push({ id: uid(), name: r.value.trim(), parentId });
    collapsed.delete(parentId);
    App.saveTree();
  }

  async function renameSession(s) {
    const r = await inputBox('Rename session', 'Name', { value: s.name });
    if (r && r.value.trim()) { s.name = r.value.trim(); App.saveTree(); }
  }

  async function duplicateSession(s) {
    const copy = { ...JSON.parse(JSON.stringify(s)), id: uid(), name: `${s.name} (copy)`, lastUsed: 0 };
    delete copy.source; // the copy is the user's own, NetBox does not update it
    App.tree.sessions.push(copy);
    if (App.vault.unlocked) {
      try { const sec = await vytty.vault.get(s.id); if (Object.keys(sec).length) await vytty.vault.set(copy.id, sec); } catch { /* ignore */ }
    }
    reveal(copy);
    await App.saveTree();
    selectRow(copy.id);
  }

  async function deleteSession(s) {
    if (!(await confirmBox('Delete session', `Delete "${s.name}" and its stored credentials?${throughText(new Set([s.id]))}`, { okLabel: 'Delete', danger: true }))) return;
    App.tree.sessions = App.tree.sessions.filter((x) => x.id !== s.id);
    try { await vytty.vault.remove(s.id); } catch { /* ignore */ }
    App.saveTree();
  }

  // ----------------------------------------------------------- editor
  const portOk = (v) => /^\d{1,5}$/.test(String(v).trim()) && Number(v) >= 1 && Number(v) <= 65535;

  async function editSession(existing, defaults = {}) {
    const isNew = !existing;
    const s = existing ? JSON.parse(JSON.stringify(existing)) : {
      id: uid(), name: '', protocol: 'ssh', host: '', port: 22, username: '', folderId: null,
      highlight: App.settings.highlight.defaultProfile, color: '', logging: true, forwards: [], baudRate: 9600, dataBits: 8, parity: 'none', stopBits: 1, flowControl: 'none',
      ...defaults,
    };
    if (!PROTOCOLS[s.protocol]) s.protocol = 'ssh';
    // The passwords are only changed when they could be seen here.
    const vaultLocked = !App.vault.unlocked;
    let secret = {};
    if (!isNew && !vaultLocked) { try { secret = await vytty.vault.get(s.id); } catch { /* ignore */ } }

    const f = {};
    const input = (key, props = {}) => (f[key] = el('input.input', { type: 'text', value: s[key] ?? '', spellcheck: false, ...props }));
    // Hints sit behind a "?" next to the label: no descriptions next to the controls.
    const field = (label, control, hint, cls = '') => el(`label.field${cls}`, el('span', label, hint ? help(hint) : null), control);
    const check = (key, label, hint) => el('label.check', (f[key] = el('input', { type: 'checkbox', checked: !!s[key] })), el('span', { text: label }), hint ? help(hint) : null);
    const select = (key, options, value) => {
      const sel = el('select.input', options.map(([v, l]) => el('option', { value: v, text: l })));
      const v = String(value ?? s[key] ?? '');
      if (v && !options.some(([o]) => String(o) === v)) sel.append(el('option', { value: v, text: `${v} (not supported)` }));
      sel.value = v;
      return (f[key] = sel);
    };

    // protocol picker
    const picker = choices(el('div.proto-picker'), 'Protocol');
    const setProto = (p) => {
      const prevDefault = protoOf(s).port;
      s.protocol = p;
      if (f.port && (!f.port.value || Number(f.port.value) === prevDefault)) f.port.value = PROTOCOLS[p].port || '';
      for (const opt of picker.children) opt.classList.toggle('active', opt.dataset.p === p);
      choose(picker, [...picker.children].find((opt) => opt.dataset.p === p));
      for (const node of body.querySelectorAll('[data-only]')) node.classList.toggle('hidden', !node.dataset.only.split(' ').includes(p));
    };
    for (const [p, def] of Object.entries(PROTOCOLS)) {
      picker.append(pressable(el('div.proto-opt', { dataset: { p }, on: { click: () => setProto(p) } }, icon(def.icon, 18), def.label), 'radio'));
    }

    const folderOptions = [['', '(root)'], ...App.tree.folders.map((fo) => [fo.id, App.folderPath(fo.id)]).sort((a, b) => a[1].localeCompare(b[1]))];
    const pw = el('input.input', { type: 'password', value: secret.password || '', placeholder: vaultLocked ? 'Vault locked' : 'Stored encrypted in the vault', disabled: vaultLocked, autocomplete: 'new-password' });
    const pwToggle = el('button.icon-btn', { type: 'button', title: 'Show / hide', on: { click: () => { pw.type = pw.type === 'password' ? 'text' : 'password'; } } }, icon('key', 14));
    const passphrase = el('input.input', { type: 'password', value: secret.passphrase || '', placeholder: 'Only if the key is encrypted', disabled: vaultLocked, autocomplete: 'new-password' });

    // Credential profile: auto (match by username), none, or a specific one.
    const credSel = el('select.input');
    const credHint = el('div.cred-hint');
    const fillCreds = (value) => {
      credSel.replaceChildren(
        el('option', { value: '', text: 'Auto - match by username' }),
        el('option', { value: 'none', text: 'None - use only this session\'s password' }),
        ...(App.tree.credentials || []).map((c) => el('option', { value: c.id, text: `${c.name} (${c.username})` })),
        el('option', { value: '__new', text: 'New credential…' }));
      credSel.value = value || '';
    };
    fillCreds(s.credentialId);
    const syncCred = () => {
      const v = credSel.value;
      const picked = v && v !== 'none' ? App.credential(v) : null;
      f.username.disabled = !!picked;
      if (picked) f.username.value = picked.username;
      const match = v === '' ? App.credentialFor({ ...s, credentialId: null, protocol: s.protocol, username: f.username.value }) : picked;
      credHint.replaceChildren();
      if (match) credHint.append('Password comes from credential ', el('b', { text: match.name }), pw.value ? ' (the password below overrides it)' : '');
      else if (v === '' && f.username.value.trim()) credHint.append('No credential for this username - the session password is used.');
      pw.placeholder = match ? `From credential "${match.name}"` : (vaultLocked ? 'Vault locked' : 'Stored encrypted in the vault');
    };
    credSel.addEventListener('change', async () => {
      if (credSel.value === '__new') {
        const created = await App.Credentials.edit(null, { username: f.username.value.trim(), name: f.username.value.trim() });
        fillCreds(created ? created.id : '');
      }
      syncCred();
    });
    pw.addEventListener('input', syncCred);

    const keyInput = input('keyPath', { placeholder: secret.privateKey ? 'Key stored in the vault' : 'C:\\Users\\me\\.ssh\\id_ed25519' });
    const browseKey = el('button.btn', { type: 'button', on: { click: async () => { const p = await vytty.dialog.openFile({ title: 'Select private key' }); if (p) keyInput.value = p; } } }, 'Browse');

    // serial ports
    const serialSel = el('input.input', { type: 'text', value: s.serialPath || '', list: 'serial-ports', placeholder: 'COM3' });
    f.serialPath = serialSel;
    const serialList = el('datalist#serial-ports');
    const refreshPorts = async () => {
      const ports = await vytty.serialList();
      serialList.replaceChildren(...ports.map((p) => el('option', { value: p.path, text: p.label })));
      if (!serialSel.value && ports[0]) serialSel.value = ports[0].path;
    };
    refreshPorts();
    const baud = el('input.input', { type: 'text', value: s.baudRate || 9600, list: 'bauds' });
    f.baudRate = baud;
    const baudList = el('datalist#bauds', BAUDS.map((b) => el('option', { value: b })));

    // jump host
    const jumpOptions = [['', 'None (direct)'], ...App.tree.sessions.filter((x) => x.protocol === 'ssh' && x.id !== s.id).map((x) => [x.id, `${x.name} (${subtitle(x)})`])];

    // color
    let color = s.color || '';
    const colors = choices(el('div.colors', (COLORS.includes(color) ? COLORS : [...COLORS, color]).map((c) => pressable(el(`div.color-swatch${c ? '' : '.none'}${c === color ? '.sel' : ''}`, {
      style: c ? { background: c } : {},
      title: c || 'No color',
      'aria-label': c || 'No color',
      on: { click: (e) => { color = c; for (const n of colors.children) n.classList.remove('sel'); e.currentTarget.classList.add('sel'); choose(colors, e.currentTarget); } },
    }), 'radio'))), 'Tab color');
    choose(colors, colors.querySelector('.sel'));

    // port forwards
    const fwdBox = el('div');
    const addFwd = (fw = { type: 'L', listenPort: '', destHost: '', destPort: '' }) => {
      const type = el('select.input', [el('option', { value: 'L', text: 'Local' }), el('option', { value: 'D', text: 'SOCKS' })]);
      type.value = fw.type;
      const text = (value, placeholder, title, cls = '') => el(`input.input${cls}`, { type: 'text', value: value || '', placeholder, title, 'aria-label': title, spellcheck: false });
      const lh = text(fw.listenHost, '127.0.0.1', 'Listen on this address (0.0.0.0: reachable from other computers)');
      const lp = text(fw.listenPort, 'Port', 'Local port', '.port');
      const dh = text(fw.destHost, 'Remote host', 'Remote host');
      const dp = text(fw.destPort, 'Port', 'Remote port', '.port');
      const sync = () => { dh.disabled = dp.disabled = type.value === 'D'; };
      type.addEventListener('change', sync);
      sync();
      const row = el('div.fwd-row', type, lh, lp, dh, dp, el('button.icon-btn', { type: 'button', title: 'Remove', on: { click: () => row.remove() } }, icon('x', 14)));
      row._get = () => {
        const out = { ...fw, type: type.value, listenPort: Number(lp.value) || 0, destHost: dh.value.trim(), destPort: Number(dp.value) || 0 };
        if (lh.value.trim() || fw.listenHost !== undefined) out.listenHost = lh.value.trim();
        return out;
      };
      row._empty = () => !lp.value.trim() && !dh.value.trim() && !dp.value.trim();
      row._problem = () => {
        if (row._empty()) return null;
        if (!portOk(lp.value)) return [lp, 'Port forwarding: the local port must be between 1 and 65535'];
        if (type.value === 'D') return null;
        if (!dh.value.trim()) return [dh, 'Port forwarding: the remote host is missing'];
        return portOk(dp.value) ? null : [dp, 'Port forwarding: the remote port must be between 1 and 65535'];
      };
      fwdBox.append(row);
    };
    (s.forwards || []).forEach(addFwd);

    const hlSel = select('highlight', Object.entries(VyttyHighlight.PROFILES), s.highlight || App.settings.highlight.defaultProfile);

    const tabs = ['General', 'Terminal', 'Advanced'];
    const panes = {};
    const tabBar = el('div.mtabs', tabs.map((t, i) => el(`button.mtab${i === 0 ? '.active' : ''}`, {
      type: 'button',
      on: { click: (e) => {
        for (const b of tabBar.children) b.classList.remove('active');
        e.currentTarget.classList.add('active');
        for (const [k, p] of Object.entries(panes)) p.classList.toggle('active', k === t);
      } },
      text: t,
    })));

    panes.General = el('div.mpane.active',
      picker,
      el('div.field-row', field('Name', input('name', { placeholder: 'e.g. web-01', autofocus: true })), field('Folder', select('folderId', folderOptions, s.folderId || ''))),
      el('div.field-row', { dataset: { only: 'ssh telnet' } }, field('Host', input('host', { placeholder: 'hostname or IP' })), field('Port', input('port'), null, '.narrow')),
      el('div', { dataset: { only: 'ssh telnet serial' } }, field('Credential', credSel), credHint),
      el('div.field-row', { dataset: { only: 'ssh telnet serial' } },
        field('Username', input('username', { placeholder: 'optional' })),
        field('Password', el('div.with-btn', pw, pwToggle))),
      vaultLocked ? el('div.notice', { dataset: { only: 'ssh telnet serial' } }, 'The vault is locked. Unlock it (status bar) to store passwords.') : null,
      el('div', { dataset: { only: 'ssh' } },
        field('Private key (optional)', el('div.with-btn', keyInput, browseKey), 'OpenSSH / PEM / PuTTY .ppk key'),
        field('Key passphrase', passphrase),
        check('useAgent', 'Use SSH agent (Pageant / OpenSSH agent)')),
      el('div', { dataset: { only: 'telnet serial' } }, check('autoLogin', 'Auto-login: answer Username/Password prompts', '(first minute)')),
      el('div', { dataset: { only: 'serial' } },
        el('div.field-row', field('Port', el('div.with-btn', serialSel, el('button.btn', { type: 'button', on: { click: refreshPorts } }, 'Refresh'))), field('Baud rate', baud, null, '.narrow')),
        el('div.field-row',
          field('Data bits', select('dataBits', [['8', '8'], ['7', '7'], ['6', '6'], ['5', '5']], s.dataBits || 8)),
          field('Parity', select('parity', [['none', 'None'], ['even', 'Even'], ['odd', 'Odd']], s.parity || 'none')),
          field('Stop bits', select('stopBits', [['1', '1'], ['2', '2']], s.stopBits || 1)),
          field('Flow control', select('flowControl', [['none', 'None'], ['hardware', 'RTS/CTS'], ['software', 'XON/XOFF']], s.flowControl || 'none'))),
        serialList, baudList),
      el('div', { dataset: { only: 'local' } },
        field('Shell', input('shell', { placeholder: App.info.platform === 'win32' ? 'powershell.exe, cmd.exe, wsl.exe…' : '/bin/bash' })),
        el('div.field-row', field('Arguments', input('shellArgs', { placeholder: 'optional' })), field('Start directory', input('cwd', { placeholder: 'home directory' })))));

    panes.Terminal = el('div.mpane',
      el('div.field-row', field('Syntax highlighting', hlSel), field('Logging', select('logging', [['true', 'Log to the daily file'], ['false', 'Do not log this session']], String(s.logging !== false)))),
      field('Tab color', colors),
      field('Startup commands', (f.startupCommands = el('textarea.input', { rows: 4, placeholder: 'One command per line, sent after login.\ne.g. cd /var/log', value: s.startupCommands || '' }))),
      field('Notes', (f.notes = el('textarea.input', { rows: 3, placeholder: 'Anything worth remembering about this host', value: s.notes || '' }))));
    f.startupCommands.value = s.startupCommands || '';
    f.notes.value = s.notes || '';

    panes.Advanced = el('div.mpane',
      el('div', { dataset: { only: 'ssh' } },
        field('Jump host (bastion)', select('jumpId', jumpOptions, s.jumpId || ''), 'Connect through another saved SSH session'),
        el('div.field-row', field('Keepalive interval (s)', input('keepalive', { value: s.keepalive ?? '', placeholder: `default ${App.settings.ssh.keepaliveInterval}` }))),
        check('legacyAlgorithms', 'Allow legacy algorithms', 'For old devices and servers: diffie-hellman-group1, ssh-rsa, aes-cbc'),
        el('h4', { text: 'Port forwarding', style: { margin: '14px 0 8px', fontSize: '12px', color: 'var(--muted)' } }),
        fwdBox,
        el('button.btn.small', { type: 'button', on: { click: () => addFwd() } }, icon('plus', 12), 'Add forward')),
      el('div', { dataset: { only: 'telnet serial local' } }, el('p.muted', { text: 'No advanced options for this protocol.' })));
    // Not set in the session: the setting for all of them counts.
    if (s.legacyAlgorithms === undefined) f.legacyAlgorithms.checked = App.settings.ssh.legacyAlgorithms;
    if (s.autoLogin === undefined) f.autoLogin.checked = App.settings.telnet.autoLogin;

    const err = el('div.notice.danger.hidden', { role: 'alert' });
    const body = el('div', err, tabBar, ...Object.values(panes));
    setProto(s.protocol);
    f.username.addEventListener('input', syncCred);
    syncCred();

    const collect = () => {
      const out = { ...s };
      for (const k of ['name', 'host', 'username', 'keyPath', 'shell', 'shellArgs', 'cwd', 'serialPath']) out[k] = f[k].value.trim();
      out.port = Number(f.port.value) || protoOf(out).port || '';
      out.folderId = f.folderId.value || null;
      out.useAgent = f.useAgent.checked;
      out.autoLogin = f.autoLogin.checked;
      out.legacyAlgorithms = f.legacyAlgorithms.checked;
      out.baudRate = Number(f.baudRate.value) || 9600;
      out.dataBits = Number(f.dataBits.value);
      out.parity = f.parity.value;
      out.stopBits = Number(f.stopBits.value);
      out.flowControl = f.flowControl.value;
      out.highlight = f.highlight.value;
      out.logging = f.logging.value === 'true';
      out.color = color;
      out.startupCommands = f.startupCommands.value;
      out.notes = f.notes.value;
      out.jumpId = f.jumpId.value || null;
      out.credentialId = credSel.value || null;
      out.keepalive = f.keepalive.value === '' ? undefined : Number(f.keepalive.value);
      out.forwards = [...fwdBox.children].filter((r) => !r._empty()).map((r) => r._get());
      if (!out.name) out.name = out.protocol === 'serial' ? out.serialPath : out.protocol === 'local' ? (out.shell || 'Local shell') : out.host;
      // Keep only what belongs to the protocol (no baud rate on an SSH session).
      if (out.protocol !== 'serial') for (const k of ['serialPath', 'baudRate', 'dataBits', 'parity', 'stopBits', 'flowControl']) delete out[k];
      if (out.protocol !== 'local') for (const k of ['shell', 'shellArgs', 'cwd']) delete out[k];
      return out;
    };

    // Of a saved session only what was changed here is written: the rest - also
    // what this dialog does not show - stays exactly as it was.
    const start = isNew ? null : collect();
    const result = () => {
      const now = collect();
      if (isNew) return now;
      const out = { ...existing };
      for (const k of new Set([...Object.keys(start), ...Object.keys(now)])) {
        if (JSON.stringify(now[k]) === JSON.stringify(start[k])) continue;
        if (now[k] === undefined) delete out[k]; else out[k] = now[k];
      }
      return out;
    };

    const showTab = (name) => { const b = [...tabBar.children].find((x) => x.textContent === name); if (b) b.click(); };
    const fail = (text, input, tab) => {
      err.textContent = text;
      err.classList.remove('hidden');
      err.scrollIntoView({ block: 'nearest' });
      if (tab) showTab(tab);
      if (input) input.focus();
      return false;
    };
    const validate = () => {
      const p = s.protocol;
      const net = p === 'ssh' || p === 'telnet';
      if (net && !f.host.value.trim()) return fail('Host is required', f.host, 'General');
      if (net && f.port.value.trim() && !portOk(f.port.value)) return fail('The port must be a number between 1 and 65535', f.port, 'General');
      if (p === 'serial' && !f.serialPath.value.trim()) return fail('Serial port is required', f.serialPath, 'General');
      if (p === 'serial' && !/^[1-9]\d{0,7}$/.test(f.baudRate.value.trim())) return fail('The baud rate must be a number', f.baudRate, 'General');
      if (p !== 'ssh') return true;
      if (f.keepalive.value.trim() && !/^\d{1,4}$/.test(f.keepalive.value.trim())) return fail('The keepalive interval must be a number of seconds', f.keepalive, 'Advanced');
      const bad = [...fwdBox.children].map((r) => r._problem()).find(Boolean);
      return bad ? fail(bad[1], bad[0], 'Advanced') : true;
    };

    // The dialog closes when it is saved, not before.
    let saved = null;
    const save = async () => {
      if (!validate()) return false;
      const out = result();
      const before = App.tree.sessions;
      const i = before.findIndex((x) => x.id === out.id);
      App.tree.sessions = i >= 0 ? before.map((x, k) => (k === i ? out : x)) : [...before, out];
      if (isNew) reveal(out);
      try { await App.trySaveTree(); } catch (e) {
        App.tree.sessions = before;
        return fail(`Not saved: ${e.message}`);
      }
      saved = out;
      const changed = pw.value !== (secret.password || '') || passphrase.value !== (secret.passphrase || '');
      if (!vaultLocked && changed) {
        try { await vytty.vault.set(out.id, { ...await vytty.vault.get(out.id), password: pw.value, passphrase: passphrase.value }); } catch (e) {
          return fail(`The session is saved, its password is not: ${e.message}`);
        }
      }
      return true;
    };

    const res = await modal({
      title: isNew ? 'New session' : `Edit session: ${s.name}`,
      width: 620,
      className: 'tall',
      body,
      buttons: [
        { label: 'Cancel', value: null },
        { label: 'Save', value: 'save', validate: save },
        { label: 'Save & connect', value: 'connect', primary: true, validate: save },
      ],
    });
    if (saved) selectRow(saved.id);
    if (res === 'connect') App.emit('open-session', saved);
    return saved;
  }

  // ---------------------------------------------------- quick connect
  function parseQuick(str) {
    const s = str.trim();
    if (!s) return null;
    let m;
    if ((m = /^(powershell|pwsh|cmd|wsl|bash|zsh|sh|fish|local)(\.exe)?(?:\s+(.*))?$/i.exec(s))) {
      const shell = m[1].toLowerCase() === 'local' ? '' : `${m[1]}${m[2] || (App.info.platform === 'win32' && !/^(bash|zsh|sh|fish)$/i.test(m[1]) ? '.exe' : '')}`;
      return { protocol: 'local', name: m[1], shell, shellArgs: m[3] || '' };
    }
    if ((m = /^(?:serial\s+)?(COM\d+|\/dev\/\S+)(?:[\s:@,]+(\d+))?$/i.exec(s))) {
      return { protocol: 'serial', name: m[1].toUpperCase(), serialPath: m[1].toUpperCase().startsWith('COM') ? m[1].toUpperCase() : m[1], baudRate: Number(m[2]) || 9600 };
    }
    // The user name may hold an @ (a domain account); an IPv6 address may come
    // without brackets, then without a port.
    if ((m = /^telnet\s+(?:(\S+)@)?(\[[^\]]+\]|(?:[0-9a-f]{0,4}:){2,}[0-9a-f:.]*(?:%[\w.-]+)?|[^\s:@]+)(?::(\d+))?(?:\s+(\d+))?$/i.exec(s))) {
      return { protocol: 'telnet', name: m[2], username: m[1] || '', host: m[2].replace(/^\[|\]$/g, ''), port: Number(m[3] || m[4]) || 23 };
    }
    if ((m = /^(?:ssh\s+)?(?:-p\s*(\d+)\s+)?(?:(\S+)@)?(\[[^\]]+\]|(?:[0-9a-f]{0,4}:){2,}[0-9a-f:.]*(?:%[\w.-]+)?|[^\s:@]+)(?::(\d+))?(?:\s+(?:-p\s*)?(\d+))?$/i.exec(s))) {
      const host = m[3].replace(/^\[|\]$/g, '');
      return { protocol: 'ssh', name: `${m[2] ? `${m[2]}@` : ''}${host}`, username: m[2] || '', host, port: Number(m[1] || m[4] || m[5]) || 22 };
    }
    return null;
  }

  function initQuickConnect() {
    const qc = $('#qc-input');
    const list = el('datalist#qc-history');
    document.body.append(list);
    qc.setAttribute('list', 'qc-history');
    const refresh = () => list.replaceChildren(...(App.settings.qcHistory || []).map((h) => el('option', { value: h })));
    refresh();
    qc.addEventListener('keydown', async (e) => {
      if (e.key === 'Escape') { qc.value = ''; qc.blur(); App.emit('focus-terminal'); }
      if (e.key !== 'Enter') return;
      const spec = parseQuick(qc.value);
      if (!spec) { toast('Could not parse - try user@host or user@host:port', 'error'); return; }
      const hist = [qc.value.trim(), ...(App.settings.qcHistory || []).filter((h) => h !== qc.value.trim())].slice(0, 25);
      App.settings.qcHistory = hist;
      App.saveSettings();
      refresh();
      qc.value = '';
      if (spec.port && !portOk(spec.port)) { toast('The port must be between 1 and 65535', 'error'); return; }
      App.emit('open-session', { id: null, logging: true, ...spec });
    });
  }

  // Save a quick-connect tab as a real session: the editor opens prefilled and
  // nothing is stored if it is cancelled. The tab then belongs to the session.
  async function saveAsSession(spec, tab) {
    const defaults = { ...spec };
    delete defaults.jump;
    delete defaults.id;
    const created = await editSession(null, defaults);
    if (created && tab) { tab.ownTitle = false; tab.adopt(created); App.emit('tab-state', tab); }
    return created || null;
  }

  // ------------------------------------------------------------- init
  function initSessionsPanel() {
    const panel = $('#panel-sessions');
    const search = el('input', { type: 'text', placeholder: 'Search sessions', spellcheck: false });
    const find = () => { clearTimeout(searchTimer); if (filter === search.value.trim()) return; filter = search.value.trim(); scroller.scrollTop = 0; renderTree(); };
    let searchTimer = null;
    search.addEventListener('input', () => { clearTimeout(searchTimer); searchTimer = setTimeout(find, 150); });
    search.addEventListener('keydown', (e) => {
      if (e.key === 'Escape') { search.value = ''; find(); }
      if (e.key === 'Enter') {
        find();
        const first = rows.find((r) => r.session);
        if (first) App.emit('open-session', first.session);
      }
      if (e.key === 'ArrowDown') { e.preventDefault(); find(); scroller.focus(); goRow(0); }
    });
    listEl = el('div.tree-list');
    const scroll = scroller = el('div.panel-scroll', { tabIndex: 0, role: 'tree', 'aria-label': 'Sessions', 'aria-multiselectable': 'true' }, listEl);
    panel.append(
      el('div.panel-head',
        el('div.search-box', icon('search', 13), search),
        el('button.icon-btn', { title: 'New session', on: { click: () => editSession() } }, icon('plus')),
        el('button.icon-btn', { title: 'New folder', on: { click: () => newFolder() } }, icon('folderPlus'))),
      scroll);
    dropTarget(scroll, null);
    scroll.addEventListener('contextmenu', (e) => {
      if (e.target !== scroll && e.target !== listEl && !e.target.classList.contains('panel-empty')) return;
      e.preventDefault();
      contextMenu(e.clientX, e.clientY, [
        { label: 'New session…', icon: 'plus', action: () => editSession() },
        { label: 'New folder…', icon: 'folderPlus', action: () => newFolder() },
      ]);
    });
    scroll.addEventListener('keydown', (e) => { if (e.target === scroll) treeKeys(e); });
    scroll.addEventListener('scroll', paintRows, { passive: true });
    new ResizeObserver(paintRows).observe(scroll);
    App.on('theme', () => requestAnimationFrame(paintRows)); // another style: another row height
    App.on('panel-shown', (name) => { if (name === 'sessions') paintRows(); });
    App.on('tree', renderTree);
    App.on('new-session', () => editSession());
    App.on('edit-session', (s) => editSession(s));
    App.on('focus-session-search', () => { App.emit('show-panel', 'sessions'); search.focus(); search.select(); });
    renderTree();
    initQuickConnect();
  }

  App.Sessions = { init: initSessionsPanel, edit: editSession, parseQuick, saveAsSession, subtitle, PROTOCOLS };
})();
