'use strict';
// Folder sync: folders on SSH servers mirrored to folders on this computer
// (reports and files from Claude Code, build output...). The jobs live in
// settings.folderSync; the Rust side runs each one on its own background
// connection and reports its state.
(() => {
  const { el, $, icon, modal, confirmBox, contextMenu, toast, uid } = UI;
  const DEFAULT_EXCLUDE = '.git; node_modules; __pycache__; .venv; *.swp; *~';
  const states = new Map(); // job id -> last state from the backend

  const jobs = () => {
    if (!Array.isArray(App.settings.folderSync)) App.settings.folderSync = [];
    return App.settings.folderSync;
  };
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

  // New job (prefilled from the active SFTP tab) or edit of an existing one.
  async function edit(j, prefill = {}) {
    const isNew = !j;
    const ssh = App.tree.sessions.filter((s) => s.protocol === 'ssh');
    if (!ssh.length) { toast('Save an SSH session first - folder sync uses its login', 'error', 5000); return; }
    const t = App.active;
    const fromTab = t && t.source.protocol === 'ssh' && t.source.id ? t : null;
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
    const err = el('div.notice.danger.hidden');
    const res = await modal({
      title: isNew ? 'Sync a server folder to this computer' : 'Edit folder sync',
      width: 560,
      body: [
        el('p.muted', { text: 'New and changed files in the server folder are copied here as soon as they appear - for example the reports and files Claude Code writes. Vytty keeps its own background connection, so no tab has to stay open.' }),
        err,
        el('label.field', el('span', { text: 'SSH session' }), session),
        el('label.field', el('span', { text: 'Folder on the server' }), remote, el('span.hint', { text: '~ is your home folder on the server.' })),
        el('label.field', el('span', { text: 'Folder on this computer' }), el('div.input-row', local, browse)),
        el('label.field', el('span', { text: 'Skip' }), exclude, el('span.hint', { text: 'File or folder names, separated by ";" - * and ? work.' })),
        el('label.check', del, el('span', { text: 'Delete files here that were deleted on the server' })),
        el('p.muted', { style: { fontSize: '12px' }, text: 'One direction: server → this computer. A file changed here is kept as "name (local <time>)" before the server version replaces it.' }),
      ],
      buttons: [{ label: 'Cancel', value: null }, { label: isNew ? 'Start syncing' : 'Save', value: 'ok', primary: true, validate: () => {
        const l = local.value.trim();
        const abs = /^[a-zA-Z]:[\\/]|^\\\\|^\//.test(l);
        const msg = !remote.value.trim() ? 'Enter the folder on the server' : !l ? 'Choose the folder on this computer' : !abs ? 'Use a full path for the folder on this computer' : '';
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
    return { watching: 'connected', warning: 'connecting', connecting: 'connecting', error: 'closed' }[st.state] || '';
  };

  function render() {
    const scroll = $('#panel-sync .panel-scroll');
    if (!scroll) return;
    const list = jobs();
    if (!list.length) {
      scroll.replaceChildren(el('div.panel-empty',
        'Mirror a folder on a server to this computer: files Claude Code (or anything else) writes there show up here right away.',
        el('br'), el('button.btn.small.primary', { on: { click: () => edit() } }, icon('plus', 14), 'Sync a folder…')));
      return;
    }
    scroll.replaceChildren(...list.map((j) => {
      const st = states.get(j.id);
      const info = !j.enabled ? 'Paused' : st ? st.message : 'Starting…';
      const files = st && st.files ? `${st.files} file${st.files === 1 ? '' : 's'} copied${st.last ? ` · last: ${st.last.split('/').pop()}` : ''}` : '';
      return el(`div.sync-row${j.enabled ? '' : '.paused'}`, {
        title: `${sessionName(j)}\n${j.remote}  →  ${j.local}\n${info}${files ? `\n${files}` : ''}\n\nDouble-click to open the local folder`,
        on: {
          dblclick: () => vytty.openPath(j.local),
          contextmenu: (e) => { e.preventDefault(); menu(e.clientX, e.clientY, j); },
        },
      },
      el(`span.status-dot${dotClass(st, j) ? `.${dotClass(st, j)}` : ''}`),
      el('div.body',
        el('span.name', { text: sessionName(j) }),
        el('span.path', { text: `${j.remote}  →  ${j.local}` }),
        el('span.state', { text: files ? `${info} · ${files}` : info })),
      el('button.icon-btn', { title: j.enabled ? 'Pause' : 'Resume', on: { click: (e) => { e.stopPropagation(); setEnabled(j, !j.enabled); } } }, icon(j.enabled ? 'pause' : 'play', 13)),
      el('button.icon-btn', { title: 'More', on: { click: (e) => { e.stopPropagation(); const r = e.currentTarget.getBoundingClientRect(); menu(r.left, r.bottom, j); } } }, icon('more', 13)));
    }));
  }

  function menu(x, y, j) {
    contextMenu(x, y, [
      { label: 'Open folder on this computer', icon: 'folderOpen', action: () => vytty.openPath(j.local) },
      j.enabled ? { label: 'Sync now', icon: 'refresh', action: () => start(j) } : null,
      { label: j.enabled ? 'Pause' : 'Resume', icon: j.enabled ? 'pause' : 'play', action: () => setEnabled(j, !j.enabled) },
      { label: 'Edit…', icon: 'edit', action: () => edit(j) },
      '-',
      { label: 'Remove', icon: 'trash', danger: true, action: () => remove(j) },
    ]);
  }

  function init() {
    $('#panel-sync').append(
      el('div.panel-head', el('span.muted', { text: 'Server folders mirrored here', style: { flex: 1, fontSize: '12px', paddingLeft: '4px' } }),
        el('button.icon-btn', { title: 'Sync a folder…', on: { click: () => edit() } }, icon('plus'))),
      el('div.panel-scroll'));
    vytty.sync.onStatus((id, s) => {
      const prev = states.get(id);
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
