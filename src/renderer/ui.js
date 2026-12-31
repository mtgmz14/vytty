'use strict';
// Small DOM toolkit: element builder, icons, modals, context menus, toasts.
(() => {
  const P = (d) => `<path d="${d}"/>`;
  const ICONS = {
    plus: P('M12 5v14M5 12h14'),
    folder: P('M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z'),
    folderOpen: P('M3 7a2 2 0 0 1 2-2h4l2 2h6a2 2 0 0 1 2 2v1H7.5a2 2 0 0 0-1.9 1.4L3 19zM3 19l2.6-7.6A2 2 0 0 1 7.5 10H21l-2.7 7.6a2 2 0 0 1-1.9 1.4H3z'),
    folderPlus: P('M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM12 10v6M9 13h6'),
    terminal: P('M4 17l6-5-6-5M12 19h8'),
    server: P('M4 4h16v6H4zM4 14h16v6H4zM8 7h.01M8 17h.01'),
    plug: P('M9 2v6M15 2v6M6 8h12v3a6 6 0 0 1-12 0zM12 17v5'),
    cable: P('M4 9h4v6H4zM16 9h4v6h-4zM8 12h8M6 9V5M18 15v4'),
    settings: P('M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6z') + P('M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z'),
    palette: P('M12 3a9 9 0 1 0 0 18c1 0 1.5-.7 1.5-1.5 0-.4-.2-.8-.4-1.1-.3-.3-.4-.6-.4-1 0-.8.7-1.5 1.5-1.5H16a5 5 0 0 0 5-5c0-4.4-4-7.9-9-7.9z') + P('M7.5 10.5h.01M10.5 7h.01M15 7.5h.01M17 11h.01'),
    broadcast: P('M4.9 19.1a10 10 0 0 1 0-14.2M7.8 16.2a6 6 0 0 1 0-8.4M16.2 7.8a6 6 0 0 1 0 8.4M19.1 4.9a10 10 0 0 1 0 14.2') + '<circle cx="12" cy="12" r="2"/>',
    file: P('M14 3H6a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V9zM14 3v6h6'),
    fileText: P('M14 3H6a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V9zM14 3v6h6M8 13h8M8 17h5'),
    link: P('M10 14a5 5 0 0 0 7 0l3-3a5 5 0 0 0-7-7l-1 1M14 10a5 5 0 0 0-7 0l-3 3a5 5 0 0 0 7 7l1-1'),
    upload: P('M12 16V4M6 10l6-6 6 6M4 20h16'),
    download: P('M12 4v12M6 10l6 6 6-6M4 20h16'),
    refresh: P('M20 11a8 8 0 1 0-2.3 5.7M20 4v7h-7'),
    up: P('M12 19V5M5 12l7-7 7 7'),
    home: P('M3 11l9-8 9 8M5 9.5V21h14V9.5'),
    x: P('M18 6L6 18M6 6l12 12'),
    min: P('M5 12h14'),
    max: '<rect x="5" y="5" width="14" height="14" rx="1"/>',
    restore: '<rect x="8" y="8" width="12" height="12" rx="1"/>' + P('M4 16V5a1 1 0 0 1 1-1h11'),
    search: '<circle cx="11" cy="11" r="7"/>' + P('M20 20l-3.5-3.5'),
    lock: '<rect x="4" y="11" width="16" height="10" rx="2"/>' + P('M8 11V7a4 4 0 0 1 8 0v4'),
    unlock: '<rect x="4" y="11" width="16" height="10" rx="2"/>' + P('M8 11V7a4 4 0 0 1 7.5-2'),
    zap: P('M13 2L4 14h7l-1 8 9-12h-7z'),
    code: P('M8 6l-6 6 6 6M16 6l6 6-6 6'),
    sidebar: '<rect x="3" y="4" width="18" height="16" rx="2"/>' + P('M9 4v16'),
    edit: P('M12 20h9M16.5 3.5a2.1 2.1 0 1 1 3 3L7 19l-4 1 1-4z'),
    trash: P('M3 6h18M8 6V4h8v2M6 6l1 14h10l1-14'),
    copy: '<rect x="9" y="9" width="12" height="12" rx="2"/>' + P('M5 15V5a2 2 0 0 1 2-2h10'),
    chevron: P('M9 6l6 6-6 6'),
    chevronDown: P('M6 9l6 6 6-6'),
    dot: '<circle cx="12" cy="12" r="4" fill="currentColor"/>',
    key: '<circle cx="8" cy="15" r="4"/>' + P('M10.8 12.2L20 3M16 7l3 3M14 9l2 2'),
    play: P('M6 4l14 8-14 8z'),
    pause: P('M8 5v14M16 5v14'),
    logs: P('M4 4h16v16H4zM8 8h8M8 12h8M8 16h5'),
    more: '<circle cx="5" cy="12" r="1.5" fill="currentColor"/><circle cx="12" cy="12" r="1.5" fill="currentColor"/><circle cx="19" cy="12" r="1.5" fill="currentColor"/>',
    info: '<circle cx="12" cy="12" r="9"/>' + P('M12 8h.01M11 12h1v5h1'),
    keyboard: P('M3 8a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM7 10h.01M11 10h.01M15 10h.01M7 14h.01M17 14h.01M10 14h4'),
  };

  const icon = (name, size = 16) => {
    const span = document.createElement('span');
    span.className = 'icon';
    span.innerHTML = `<svg viewBox="0 0 24 24" width="${size}" height="${size}" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">${ICONS[name] || ''}</svg>`;
    return span;
  };

  // el('div.cls#id', {attrs, on: {click}}, ...children)
  function el(tag, props, ...children) {
    const [, name = 'div', rest = ''] = /^([a-z0-9-]*)(.*)$/i.exec(tag);
    const node = document.createElement(name || 'div');
    for (const part of rest.match(/[.#][^.#]+/g) || []) {
      if (part[0] === '.') node.classList.add(part.slice(1)); else node.id = part.slice(1);
    }
    if (props && (typeof props !== 'object' || props instanceof Node || Array.isArray(props))) {
      children.unshift(props);
      props = null;
    }
    for (const [k, v] of Object.entries(props || {})) {
      if (v === undefined || v === null || v === false) continue;
      if (k === 'on') for (const [ev, fn] of Object.entries(v)) node.addEventListener(ev, fn);
      else if (k === 'style' && typeof v === 'object') Object.assign(node.style, v);
      else if (k === 'dataset') Object.assign(node.dataset, v);
      else if (k === 'text') node.textContent = v;
      else if (k in node && typeof v !== 'string') node[k] = v;
      else node.setAttribute(k, v === true ? '' : v);
    }
    const add = (c) => {
      if (c === null || c === undefined || c === false) return;
      if (Array.isArray(c)) c.forEach(add);
      else node.append(c instanceof Node ? c : document.createTextNode(String(c)));
    };
    children.forEach(add);
    return node;
  }

  // Something to click that is not a <button>: also with Tab, Enter and Space.
  function pressable(node, role = 'button') {
    node.tabIndex = 0;
    node.setAttribute('role', role);
    node.addEventListener('keydown', (e) => {
      if (e.target !== node || (e.key !== 'Enter' && e.key !== ' ')) return;
      e.preventDefault();
      e.stopPropagation();
      node.click();
    });
    return node;
  }

  // One choice out of several (role radio): Tab goes to the chosen one, the
  // arrow keys go on to the next.
  function choices(box, label) {
    box.setAttribute('role', 'radiogroup');
    if (label) box.setAttribute('aria-label', label);
    box.addEventListener('keydown', (e) => {
      const dir = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
      const all = [...box.children];
      const i = all.indexOf(document.activeElement);
      if (!dir || i < 0) return;
      e.preventDefault();
      const next = all[(i + dir + all.length) % all.length];
      next.click();
      next.focus();
    });
    return box;
  }
  function choose(box, chosen) {
    for (const n of box.children) {
      n.setAttribute('aria-checked', String(n === chosen));
      n.tabIndex = n === chosen || (!chosen && n === box.firstChild) ? 0 : -1;
    }
  }

  const $ = (sel, root = document) => root.querySelector(sel);
  const $$ = (sel, root = document) => [...root.querySelectorAll(sel)];

  // ------------------------------------------------------------- modals
  const modalStack = [];
  // A dialog the user did not open (a host key question, a password prompt)
  // ignores Enter, Escape and clicks for a moment: they were meant for
  // whatever was there before.
  const GUARD_MS = 500;
  // What rests while a dialog is open: everything but the title bar itself and
  // the window buttons, so the window can always be moved and closed.
  const BEHIND = ['#main', '#statusbar', '#quickconnect', '#toolbar', '#btn-sidebar'];

  function syncOverlay() {
    const open = modalStack.length > 0;
    document.getElementById('overlay').classList.toggle('show', open);
    document.body.classList.toggle('modal-open', open);
    for (const sel of BEHIND) {
      const n = document.querySelector(sel);
      if (n) n.inert = open;
    }
    modalStack.forEach((box, i) => {
      box.inert = i < modalStack.length - 1;
      box.classList.toggle('below', box.inert);
    });
  }

  // focus: 'auto' (first field, then the main button, then Cancel), 'primary'
  // (the main button - for long dialogs such as Settings, so they open scrolled
  // to the top) or 'cancel'.
  // enter: false - Enter only presses the button that has the focus.
  // guard: true - see GUARD_MS.
  // The returned promise has close(value), for dialogs that become pointless.
  function modal({ title, body, buttons = [], width = 460, onClose, className = '', focus = 'auto', enter = true, guard = false }) {
    const overlay = document.getElementById('overlay');
    closeMenu();
    // Where the keyboard goes afterwards: back to a field, a terminal or what
    // was reached with the keyboard - not to a button clicked with the mouse.
    const opener = document.activeElement;
    const back = opener && opener !== document.body && opener.matches(':focus-visible');
    let close;
    const result = new Promise((resolve) => {
      let done = false;
      close = (value) => {
        if (done) return;
        done = true;
        const i = modalStack.indexOf(box);
        if (i >= 0) modalStack.splice(i, 1);
        box.remove();
        syncOverlay();
        try { if (onClose) onClose(value); } catch (e) { console.error(e); }
        resolve(value);
        const f = document.activeElement;
        if (back && (!f || f === document.body) && opener.isConnected && !opener.closest('[inert]')) opener.focus({ preventScroll: true });
        const top = modalStack[modalStack.length - 1];
        if (!top) window.dispatchEvent(new Event('vytty:modal-closed'));
        else if (!top.contains(document.activeElement)) top.focus({ preventScroll: true });
      };
      const footer = el('div.modal-footer');
      let running = false;
      for (const b of buttons) {
        const btn = el(`button.btn${b.primary ? '.primary' : ''}${b.danger ? '.danger' : ''}`, { type: 'button', text: b.label });
        if (b.left) btn.classList.add('left');
        btn.addEventListener('click', async () => {
          if (done || running) return; // a double click presses once
          const v = b.value !== undefined ? b.value : b.label;
          if (b.validate) {
            running = true;
            let ok = false;
            try { ok = await b.validate(); } catch (e) { console.error(e); toast(e.message, 'error', 6000); }
            running = false;
            if (!ok) return;
          }
          close(typeof b.result === 'function' ? b.result() : v);
        });
        footer.append(btn);
      }
      const h2 = el('h2', { text: title, id: `dlg-${uid()}` });
      const box = el(`div.modal${className ? `.${className}` : ''}`, {
        style: { width: typeof width === 'number' ? `${width}px` : width }, tabindex: '-1', role: 'dialog', 'aria-modal': 'true', 'aria-labelledby': h2.id,
      },
      el('div.modal-head', h2, el('button.icon-btn', { type: 'button', title: 'Close', on: { click: () => close(null) } }, icon('x'))),
      el('div.modal-body', body),
      buttons.length ? footer : null);
      box._close = close;
      box._until = guard ? performance.now() + GUARD_MS : 0;
      if (guard) {
        const early = (e) => {
          if (performance.now() >= box._until) return;
          if (e.type === 'keydown' && !['Enter', 'Escape'].includes(e.key) && !(e.key === ' ' && e.target.tagName === 'BUTTON')) return;
          e.preventDefault();
          e.stopPropagation();
        };
        for (const ev of ['keydown', 'keyup', 'mousedown', 'click']) box.addEventListener(ev, early, true);
      }
      box.addEventListener('keydown', (e) => {
        if (enter && e.key === 'Enter' && !e.shiftKey && !e.isComposing && !/^(TEXTAREA|BUTTON|A)$/.test(e.target.tagName)) {
          const primary = footer.querySelector('.btn.primary');
          if (primary) { e.preventDefault(); primary.click(); }
        }
      });
      modalStack.push(box);
      overlay.append(box);
      syncOverlay();
      const primary = footer.querySelector('.btn.primary');
      const cancel = footer.querySelector('.btn:not(.primary):not(.danger):not(.left)');
      const first = box.querySelector('[autofocus]') || box.querySelector('.modal-body :is(input:not([type=checkbox]), select, textarea):not([disabled])');
      const f = (focus === 'cancel' && cancel) || (focus === 'primary' && primary) || (focus !== 'cancel' && first) || primary || cancel || box;
      f.focus({ preventScroll: focus === 'primary' });
    });
    result.close = close;
    return result;
  }

  const hasModal = () => modalStack.length > 0;
  // Escape closes the top-most dialog wherever the focus is.
  window.addEventListener('keydown', (e) => {
    const top = modalStack[modalStack.length - 1];
    if (e.key !== 'Escape' || !top || menus.length || performance.now() < top._until) return;
    e.preventDefault();
    e.stopPropagation();
    top._close(null);
  });

  // With `checkbox: { label }` it resolves to { ok, checked } instead of a boolean.
  function confirmBox(title, message, { okLabel = 'OK', danger = false, cancelLabel = 'Cancel', checkbox } = {}) {
    const cb = checkbox ? el('input', { type: 'checkbox', checked: !!checkbox.checked }) : null;
    return modal({
      title,
      body: [el('p.pre', { text: message }), cb ? el('label.check', cb, el('span', { text: checkbox.label })) : null],
      buttons: [{ label: cancelLabel, value: false }, { label: okLabel, value: true, primary: !danger, danger }],
    }).then((v) => (cb ? { ok: v === true, checked: cb.checked } : v === true));
  }

  // A small "?" that shows a hint when pointed at (no text next to controls).
  function help(text) {
    return el('span.help-tip', { title: text, tabindex: '0', role: 'note', 'aria-label': text, on: { click: (e) => { e.preventDefault(); e.stopPropagation(); } } }, '?');
  }

  // `intro`: nodes above the field. The other options go to modal().
  function inputBox(title, label, { value = '', password = false, placeholder = '', okLabel = 'OK', checkbox, intro = null, ...rest } = {}) {
    const input = el('input.input', { type: password ? 'password' : 'text', value, placeholder, autofocus: true, spellcheck: false });
    const cb = checkbox ? el('input', { type: 'checkbox', checked: !!checkbox.checked }) : null;
    return modal({
      ...rest,
      title,
      body: [intro, el('label.field', el('span', { text: label }), input), cb ? el('label.check', cb, el('span', { text: checkbox.label })) : null],
      buttons: [{ label: 'Cancel', value: null }, { label: okLabel, primary: true, result: () => ({ value: input.value, checked: cb ? cb.checked : false }) }],
    });
  }

  // ------------------------------------------------------- context menu
  // The open chain: the menu, then its open submenus. All of them sit in
  // <body>, stay 6 px inside the window and scroll when they are taller.
  const EDGE = 6;
  const menus = [];
  let menuOpener = null;

  function closeMenu(from = 0) {
    if (menus.length <= from) return;
    const focused = menus.slice(from).some((m) => m.contains(document.activeElement));
    while (menus.length > from) {
      const m = menus.pop();
      if (m._row) { m._row.classList.remove('open'); m._row.setAttribute('aria-expanded', 'false'); }
      m.remove();
    }
    if (!focused) return;
    if (from > 0) { menus[from - 1].focus({ preventScroll: true }); return; }
    const back = menuOpener;
    menuOpener = null;
    if (back && back.isConnected && back !== document.body) back.focus({ preventScroll: true });
  }

  function placeMenu(m, x, y, anchor) {
    const r = m.getBoundingClientRect();
    const fit = (v, size, space) => Math.max(EDGE, Math.min(v, space - size - EDGE));
    m.style.left = `${fit(x, r.width, window.innerWidth)}px`;
    m.style.top = `${fit(anchor ? anchor.top - r.height - 4 : y, r.height, window.innerHeight)}px`;
  }

  function buildMenu(items, level) {
    const m = el('div.menu', { role: 'menu', tabindex: '-1' });
    let timer = null;
    const openSub = (row, it, focusFirst) => {
      clearTimeout(timer);
      if (menus[level + 1] && menus[level + 1]._row === row) return;
      closeMenu(level + 1);
      const sub = buildMenu(it.submenu, level + 1);
      sub.classList.add('submenu');
      sub._row = row;
      document.body.append(sub);
      menus.push(sub);
      row.classList.add('open');
      row.setAttribute('aria-expanded', 'true');
      const r = row.getBoundingClientRect();
      const w = sub.getBoundingClientRect().width;
      const right = r.right - 2;
      placeMenu(sub, right + w + EDGE > window.innerWidth && r.left - w + 2 >= EDGE ? r.left - w + 2 : right, r.top - 5);
      if (focusFirst) move(sub, 1, true);
    };
    for (const it of items) {
      if (!it) continue;
      if (it === '-') { m.append(el('div.menu-sep', { role: 'separator' })); continue; }
      if (it.header) { m.append(el('div.menu-header', { text: it.header })); continue; }
      const row = el(`div.menu-item${it.disabled ? '.disabled' : ''}${it.danger ? '.danger' : ''}`,
        { role: it.checked !== undefined ? 'menuitemcheckbox' : 'menuitem', tabindex: '-1', title: it.title || '', 'aria-checked': it.checked !== undefined ? String(!!it.checked) : null, 'aria-disabled': it.disabled ? 'true' : null, 'aria-haspopup': it.submenu ? 'menu' : null },
        it.icon ? icon(it.icon, 14) : el('span.icon-spacer'),
        el('span.menu-label', { text: it.label }),
        it.checked ? el('span.menu-check', { text: '✓' }) : null,
        it.shortcut ? el('span.menu-shortcut', { text: it.shortcut }) : null,
        it.submenu ? icon('chevron', 12) : null);
      row._run = it.disabled ? null : (byKey) => {
        if (it.submenu) { openSub(row, it, byKey); return; }
        closeMenu();
        if (it.action) it.action();
      };
      row.addEventListener('mouseenter', () => {
        clearTimeout(timer);
        if (it.submenu && !it.disabled) timer = setTimeout(() => { if (m.isConnected) openSub(row, it); }, 60);
        else timer = setTimeout(() => closeMenu(level + 1), 160);
      });
      row.addEventListener('click', (e) => { e.stopPropagation(); if (row._run) row._run(false); });
      m.append(row);
    }
    // On the way to the submenu the pointer may cross other entries.
    m.addEventListener('mouseleave', () => clearTimeout(timer));
    return m;
  }

  function move(m, dir, fromEnd) {
    const rows = [...m.querySelectorAll('.menu-item:not(.disabled)')];
    if (!rows.length) return;
    const i = fromEnd ? (dir > 0 ? -1 : 0) : rows.indexOf(document.activeElement);
    rows[(i + dir + rows.length) % rows.length].focus();
  }

  // Typing finds an entry: the next one with that text in it, so a long list
  // of folders needs no scrolling.
  let typed = '';
  let typedAt = 0;
  function find(m, key) {
    const now = Date.now();
    if (now - typedAt > 1000) typed = '';
    typedAt = now;
    typed += key.toLowerCase();
    const rows = [...m.querySelectorAll('.menu-item:not(.disabled)')];
    const text = (r) => r.querySelector('.menu-label').textContent.toLowerCase();
    const from = Math.max(0, rows.indexOf(document.activeElement) + (typed.length === 1 ? 1 : 0));
    const order = [...rows.slice(from), ...rows.slice(0, from)];
    const hit = order.find((r) => text(r).startsWith(typed)) || order.find((r) => text(r).includes(typed));
    if (hit) hit.focus();
  }

  // `anchor`: an element the menu opens above (the status bar).
  function contextMenu(x, y, items, { anchor } = {}) {
    closeMenu();
    typed = '';
    menuOpener = document.activeElement;
    const m = buildMenu(items, 0);
    m.classList.add('root-menu');
    document.body.append(m);
    menus.push(m);
    placeMenu(m, x, y, anchor ? anchor.getBoundingClientRect() : null);
    m.focus({ preventScroll: true });
  }

  window.addEventListener('mousedown', (e) => { if (menus.length && !menus.some((m) => m.contains(e.target))) closeMenu(); }, true);
  window.addEventListener('blur', () => closeMenu());
  window.addEventListener('resize', () => closeMenu());
  window.addEventListener('keydown', (e) => {
    if (!menus.length) return;
    const level = menus.length - 1;
    const m = menus[level];
    const row = document.activeElement && m.contains(document.activeElement) && document.activeElement.classList.contains('menu-item') ? document.activeElement : null;
    const keys = {
      Escape: () => closeMenu(level),
      Tab: () => closeMenu(),
      ArrowDown: () => move(m, 1),
      ArrowUp: () => move(m, -1, !row),
      Home: () => move(m, 1, true),
      End: () => move(m, -1, true),
      ArrowRight: () => { if (row && row.getAttribute('aria-haspopup')) row._run(true); },
      ArrowLeft: () => { if (level) { const back = m._row; closeMenu(level); back.focus(); } },
      Enter: () => { if (row && row._run) row._run(true); },
      ' ': () => { if (row && row._run) row._run(true); },
    };
    const letter = e.key.length === 1 && !e.ctrlKey && !e.altKey && !e.metaKey;
    if (letter && (e.key !== ' ' || (typed && Date.now() - typedAt < 1000))) find(m, e.key);
    else if (keys[e.key]) keys[e.key]();
    else if (['Control', 'Shift', 'Alt', 'Meta'].includes(e.key)) return;
    e.preventDefault();
    e.stopPropagation();
  }, true);

  // --------------------------------------------------------------- toast
  // At most four at a time; the oldest goes first. ms 0: stays until it is
  // clicked (or replaced by a newer one with the same `key`).
  const TOASTS = 4;
  function toast(message, kind = 'info', ms = 3200, { key } = {}) {
    const holder = document.getElementById('toasts');
    const drop = (t) => { if (t._gone) return; t._gone = true; t.classList.remove('show'); setTimeout(() => t.remove(), 300); };
    if (key) for (const t of holder.children) if (t._key === key) drop(t);
    const t = el(`div.toast.${kind}${ms ? '' : '.sticky'}`, { text: message, role: kind === 'error' ? 'alert' : 'status' });
    t._key = key;
    t._drop = () => drop(t);
    if (!ms) t.addEventListener('click', () => drop(t));
    holder.append(t);
    const live = [...holder.children].filter((x) => !x._gone);
    live.filter((x) => !x.classList.contains('sticky')).slice(0, Math.max(0, live.length - TOASTS)).forEach(drop);
    requestAnimationFrame(() => t.classList.add('show'));
    if (ms) setTimeout(() => drop(t), ms);
    return t;
  }

  // --------------------------------------------------------------- misc
  const uid = () => (crypto.randomUUID ? crypto.randomUUID() : `${Date.now().toString(36)}${Math.random().toString(36).slice(2)}`);
  const debounce = (fn, ms) => {
    let t;
    return (...a) => { clearTimeout(t); t = setTimeout(() => fn(...a), ms); };
  };
  const fmtSize = (n) => {
    if (n === undefined || n === null) return '';
    const u = ['B', 'KB', 'MB', 'GB', 'TB'];
    let i = 0;
    let v = n;
    while (v >= 1024 && i < u.length - 1) { v /= 1024; i++; }
    return `${i ? v.toFixed(v < 10 ? 1 : 0) : v} ${u[i]}`;
  };
  const fmtDate = (ms) => {
    if (!ms) return '';
    const d = new Date(ms);
    const pad = (x) => String(x).padStart(2, '0');
    return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
  };

  window.UI = { el, pressable, choices, choose, $, $$, icon, help, modal, hasModal, confirmBox, inputBox, contextMenu, closeMenu, hasMenu: () => menus.length > 0, toast, uid, debounce, fmtSize, fmtDate };
})();
