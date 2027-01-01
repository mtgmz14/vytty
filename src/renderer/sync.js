'use strict';
// Folder sync: folders on SSH servers mirrored to folders on this computer
// (reports and files from Claude Code, build output...). The jobs live in
// settings.folderSync; the Rust side runs each one on its own background
// connection and reports its state.
(() => {
  const { el, $, icon, help, modal, confirmBox, contextMenu, toast, uid } = UI;
  const DEFAULT_EXCLUDE = '.git; node_modules; __pycache__; .venv; *.swp; *~';
  const states = new Map(); // job id -> last state from the backend

  const jobs = () => {
    if (!Array.isArray(App.settings.folderSync)) App.settings.folderSync = [];
    return App.settings.folderSync;
  };
  const openLocal = (j) => vytty.openPath(j.local).catch((e) => toast(e.message, 'error'));
  const sessionName = (j) => { const s = App.session(j.sessionId); return s ? s.name : 'Missing session'; };

  async function start(j) {
    const s = App.session(j.sessionId);
    if (!s) { states.set(j.id, { state: 'error', message: 'The session of this sync was deleted' }); render(); return; }
    try {
      await vytty.sync.start({ ...j, spec: { session: App.resolveSession(s) } });
    } catch (e) {
      states.set(j.id, { state: 'error', message: e.message });
      render();
    }
  }

  async function setEnabled(j, on) {
    j.enabled = on;
    await App.saveSettings();
    if (on) start(j); else vytty.sync.stop(j.id);
    render();
  }

  async function remove(j) {
    if (!(await confirmBox('Remove folder sync', `Stop syncing ${j.remote} to ${j.local}?\nFiles already copied stay where they are.`, { okLabel: 'Remove' }))) return;
    await vytty.sync.remove(j.id);
    App.settings.folderSync = jobs().filter((x) => x !== j);
    states.delete(j.id);
    await App.saveSettings();
    render();
  }

  // One local folder is the other one or inside it.
  function overlaps(a, b) {
    const norm = (p) => { const x = `${p.trim().replace(/[\\/]+/g, '/').replace(/\/$/, '')}/`; return App.info.platform === 'linux' ? x : x.toLowerCase(); };
    return norm(a).startsWith(norm(b)) || norm(b).startsWith(norm(a));
  }

  // New job (prefilled from the active SFTP tab) or edit of an existing one.
  async function edit(j, prefill = {}) {
    const isNew = !j;
    const ssh = App.tree.sessions.filter((s) => s.protocol === 'ssh');
    if (!ssh.length) { toast('Save an SSH session first - folder sync uses its login', 'error', 5000); return; }
    const t = App.active;
    const fromTab = t && t.source.protocol === 'ssh' && App.session(t.source.id) ? t : null;
    // A folder of a server that is not saved must not end up with another server.
    if (prefill.remote && !App.session(prefill.sessionId)) { toast('Save this session first - folder sync uses its login', 'error', 5000); return; }
    const cur = j || {
      sessionId: prefill.sessionId || (fromTab && fromTab.source.id) || ssh[0].id,
      remote: prefill.remote || (fromTab && fromTab.sftp && fromTab.sftp.cwd) || '~',
      local: '',
      exclude: DEFAULT_EXCLUDE,
      mirrorDeletes: false,
    };
    const session = el('select.input', ssh.map((s) => el('option', { value: s.id, text: `${s.name}  (${s.username ? `${s.username}@` : ''}${s.host})`, selected: s.id === cur.sessionId })));
    const remote = el('input.input', { type: 'text', spellcheck: false, value: cur.remote, placeholder: '~/projects/report' });
    const local = el('input.input', { type: 'text', spellcheck: false, value: cur.local, placeholder: App.info.platform === 'win32' ? 'C:\\Users\\you\\Documents\\Reports' : '/home/you/Reports' });
    const browse = el('button.btn', { type: 'button', on: { click: async () => { const d = await vytty.sync.pickLocal(local.value); if (d) local.value = d; } } }, icon('folderOpen', 14), 'Browse…');
    const exclude = el('input.input', { type: 'text', spellcheck: false, value: cur.exclude ?? DEFAULT_EXCLUDE });
    const del = el('input', { type: 'checkbox', checked: !!cur.mirrorDeletes });
    const err = el('div.notice.danger.hidden', { role: 'alert' });
    const res = await modal({
      title: isNew ? 'Sync a server folder to this computer' : 'Edit folder sync',
      width: 560,
      body: [
        err,
        el('label.field', el('span', { text: 'SSH session' }), session),
        el('label.field', el('span', 'Folder on the server', help('~ is your home folder on the server.')), remote),
        el('label.field', el('span', { text: 'Folder on this computer' }), el('div.input-row', local, browse)),
        el('label.field', el('span', 'Skip', help('File or folder names, separated by ";" - * and ? work.')), exclude),
        el('label.check', del, el('span', { text: 'Delete files here that were deleted on the server' })),
      ],
      buttons: [{ label: 'Cancel', value: null }, { label: isNew ? 'Start syncing' : 'Save', value: 'ok', primary: true, validate: () => {
        const l = local.value.trim();
        const abs = /^[a-zA-Z]:[\\/]|^\\\\|^\//.test(l);
        const same = l && jobs().find((x) => x !== j && overlaps(x.local, l));
        const msg = !remote.value.trim() ? 'Enter the folder on the server' : !l ? 'Choose the folder on this computer' : !abs ? 'Use a full path for the folder on this computer' : same ? `Already used by the sync of ${same.remote}` : '';
        err.textContent = msg;
        err.classList.toggle('hidden', !msg);
        return !msg;
      } }],
    });
    if (res !== 'ok') return;
    const data = { sessionId: session.value, remote: remote.value.trim(), local: local.value.trim(), exclude: exclude.value.trim(), mirrorDeletes: del.checked };
    if (isNew) {
      j = { id: uid(), enabled: true, ...data };
      jobs().push(j);
    } else {
      Object.assign(j, data);
    }
    await App.saveSettings();
    App.emit('show-panel', 'sync');
    if (j.enabled) start(j);
    render();
  }

  // ------------------------------------------------------------ render
  const dotClass = (st, j) => {
    if (!j.enabled) return '';
    if (!st) return 'connecting';
    return { watching: 'connected', warning: 'connecting', question: 'connecting', connecting: 'connecting', login: 'closed', error: 'closed' }[st.state] || '';
  };

  function render() {
    const scroll = $('#panel-sync .panel-scroll');
    if (!scroll) return;
    const list = jobs();
    if (!list.length) {
      scroll.replaceChildren(el('div.panel-empty', el('button.btn.small.primary', { on: { click: () => edit() } }, icon('plus', 14), 'Sync a folder…')));
      return;
    }
    scroll.replaceChildren(...list.map((j) => {
      const st = states.get(j.id);
      const ask = j.enabled && st && st.state === 'question';
      const login = j.enabled && st && st.state === 'login'; // the user cancelled it
      const info = !j.enabled ? 'Paused' : st ? st.message : 'Starting…';
      const files = st && st.files ? `${st.files} file${st.files === 1 ? '' : 's'} copied${st.last ? ` · last: ${st.last.split('/').pop()}` : ''}` : '';
      return el(`div.sync-row${j.enabled ? '' : '.paused'}`, {
        title: `${sessionName(j)}\n${j.remote}  →  ${j.local}\n${info}${st && st.errors && st.errors.length > 1 ? `\n${st.errors.slice(1, 12).join('\n')}` : ''}${files ? `\n${files}` : ''}\n\nDouble-click to open the local folder`,
        on: {
          dblclick: () => openLocal(j),
          contextmenu: (e) => { e.preventDefault(); menu(e.clientX, e.clientY, j); },
        },
      },
      el(`span.status-dot${dotClass(st, j) ? `.${dotClass(st, j)}` : ''}`),
      el('div.body',
        el('span.name', { text: sessionName(j) }),
        el('span.path', { text: `${j.remote}  →  ${j.local}` }),
        el('span.state', { text: files && !ask ? `${info} · ${files}` : info }),
        ask ? el('div.sync-ask',
          el('button.btn.small', { on: { click: () => vytty.sync.answer(j.id, false) } }, 'Keep them here'),
          el('button.btn.small.danger', { on: { click: () => vytty.sync.answer(j.id, true) } }, 'Delete here too')) : null,
        login ? el('div.sync-ask', el('button.btn.small', { on: { click: () => start(j) } }, 'Log in…')) : null),
      el('button.icon-btn', { title: j.enabled ? 'Pause' : 'Resume', on: { click: (e) => { e.stopPropagation(); setEnabled(j, !j.enabled); } } }, icon(j.enabled ? 'pause' : 'play', 13)),
      el('button.icon-btn', { title: 'More', on: { click: (e) => { e.stopPropagation(); const r = e.currentTarget.getBoundingClientRect(); menu(r.left, r.bottom, j); } } }, icon('more', 13)));
    }));
  }

  function menu(x, y, j) {
    contextMenu(x, y, [
      { label: 'Open folder on this computer', icon: 'folderOpen', action: () => openLocal(j) },
      j.enabled ? { label: 'Sync now', icon: 'refresh', action: () => start(j) } : null,
      { label: j.enabled ? 'Pause' : 'Resume', icon: j.enabled ? 'pause' : 'play', action: () => setEnabled(j, !j.enabled) },
      { label: 'Edit…', icon: 'edit', action: () => edit(j) },
      '-',
      { label: 'Remove', icon: 'trash', danger: true, action: () => remove(j) },
    ]);
  }

  function init() {
    $('#panel-sync').append(
      el('div.panel-head', el('span', { style: { flex: 1 } }),
        el('button.icon-btn', { title: 'Sync a folder…', on: { click: () => edit() } }, icon('plus'))),
      el('div.panel-scroll'));
    vytty.sync.onStatus((id, s) => {
      const prev = states.get(id);
      if (s.state === 'question' && (!prev || prev.state !== 'question')) { App.emit('show-panel', 'sync'); toast(s.message, 'info', 6000); }
      states.set(id, s);
      const j = jobs().find((x) => x.id === id);
      if (j && s.downloaded && s.downloaded.length && prev && prev.state !== 'connecting') {
        const n = s.downloaded.length;
        toast(n === 1 ? `Synced ${s.downloaded[0].split('/').pop()}` : `Synced ${n} files`, 'ok', 2500);
      }
      if (j && s.keptLocal && s.keptLocal.length) toast(`Your local copy was kept as ${s.keptLocal[0]}`, 'info', 6000);
      render();
    });
    App.on('settings', render);
    App.on('tree', render);
    // Start after the vault is open: the background connection logs in with the saved password.
    App.on('booted', async () => {
      try { for (const [id, s] of Object.entries(await vytty.sync.states())) states.set(id, s); } catch { /* ignore */ }
      for (const j of jobs()) if (j.enabled && !states.has(j.id)) start(j);
      render();
    });
    render();
  }

  App.Sync = { init, add: (prefill) => edit(null, prefill) };
})();
