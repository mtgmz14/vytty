'use strict';
// Split view: two terminals side by side (or one above the other). Dragging a
// tab onto a half of the terminal area splits it; the tab bar keeps reordering.
// The drag uses pointer events and a floating copy of the tab: HTML5 drag and
// drop does not work in WebView2 next to Tauri's native file drop handler.
//
// A pane shows one tab. App.active is the tab of the focused pane, so the
// status bar, SFTP panel, find bar, multi-exec and the keyboard follow it.
(() => {
  const { el, $ } = UI;
  const MIN = 0.2; // smallest pane, as a share of the area
  // dir: null (one pane), 'row' (side by side) or 'col' (one above the other).
  // panes[0] is the left / top one. ratio: share of panes[0].
  const S = { dir: null, panes: [], ratio: 0.5 };
  let mru = []; // tabs, most recently focused first
  let divider = null;
  let dropEl = null;
  let zoneEl = null;

  const visibleTabs = () => (S.dir ? S.panes : App.active ? [App.active] : []);
  const isVisible = (t) => visibleTabs().includes(t);
  const pct = (v) => `${(v * 100).toFixed(3)}%`;
  const sideDir = (side) => (side === 'left' || side === 'right' ? 'row' : 'col');

  // Place of pane i, as the CSS inset of its terminal.
  function inset(i) {
    const a = pct(S.ratio);
    const b = pct(1 - S.ratio);
    if (S.dir === 'row') return i === 0 ? `0 ${b} 0 0` : `0 0 0 ${a}`;
    return i === 0 ? `0 0 ${b} 0` : `${a} 0 0 0`;
  }

  // ----------------------------------------------------------- layout
  function layout() {
    const vis = visibleTabs();
    for (const t of App.tabs) {
      const i = vis.indexOf(t);
      t.wrap.classList.toggle('active', i >= 0);
      t.wrap.classList.toggle('focused', !!S.dir && t === App.active);
      t.wrap.style.inset = S.dir && i >= 0 ? inset(i) : '';
      t.tabEl.classList.toggle('active', t === App.active);
      t.tabEl.classList.toggle('shown', !!S.dir && i >= 0 && t !== App.active);
      if (i >= 0) t.tabEl.classList.remove('activity');
    }
    $('#terminals').classList.toggle('split', !!S.dir);
    if (divider) {
      divider.classList.toggle('hidden', !S.dir);
      divider.classList.toggle('row', S.dir === 'row');
      divider.classList.toggle('col', S.dir === 'col');
      divider.style.left = S.dir === 'row' ? pct(S.ratio) : '';
      divider.style.top = S.dir === 'col' ? pct(S.ratio) : '';
    }
    placeFind();
    fitSoon();
  }

  function fit() {
    for (const t of visibleTabs()) t.fitNow();
    placeFind();
  }
  let fitQueued = false;
  function fitSoon() {
    if (fitQueued) return;
    fitQueued = true;
    requestAnimationFrame(() => { fitQueued = false; fit(); });
  }

  // The find bar sits on the focused pane.
  function placeFind() {
    const bar = $('#findbar');
    const w = S.dir && App.active && App.active.wrap;
    if (!w) { bar.style.top = ''; bar.style.right = ''; bar.style.maxWidth = ''; return; }
    const ws = $('#workspace').getBoundingClientRect();
    const r = w.getBoundingClientRect();
    bar.style.top = `${Math.round(r.top - ws.top + 8)}px`;
    bar.style.right = `${Math.round(ws.right - r.right + 18)}px`;
    bar.style.maxWidth = `${Math.round(r.width - 28)}px`;
  }

  // ------------------------------------------------------ pane changes
  // Called by Tab.activate(): a tab not on screen goes into the focused pane.
  function show(tab) {
    if (!S.dir || S.panes.includes(tab)) return;
    S.panes[Math.max(0, S.panes.indexOf(App.active))] = tab;
  }

  // Focus `tab` and lay out (activate() does both when the focus moves).
  function apply(tab) {
    if (tab && App.active !== tab) { tab.activate(); return; }
    layout();
    if (tab) tab.focus();
  }

  // Put `tab` on one side; the tab shown there before stays on the other side.
  function split(tab, side) {
    if (!App.tabs.includes(tab) || !['left', 'right', 'top', 'bottom'].includes(side)) return false;
    const dir = sideDir(side);
    const s = side === 'left' || side === 'top' ? 0 : 1;
    let other;
    if (S.dir) {
      const j = S.panes.indexOf(tab);
      other = j >= 0 ? S.panes[1 - j] : S.panes[1 - s];
    } else {
      other = App.active;
    }
    if (!other || other === tab) other = mru.find((t) => t !== tab && App.tabs.includes(t)) || App.tabs.find((t) => t !== tab);
    if (!other) return false;
    if (S.dir !== dir) S.ratio = 0.5;
    S.dir = dir;
    S.panes = s === 0 ? [tab, other] : [other, tab];
    apply(tab);
    return true;
  }

  function unsplit(keep) {
    if (!S.dir) return;
    const t = keep && S.panes.includes(keep) ? keep : App.active;
    S.dir = null;
    S.panes = [];
    apply(t);
  }

  // Called by Tab.close() once the tab is out of App.tabs (it was at `idx`).
  // Returns the tab to focus if the closed one had the focus.
  function removed(tab, idx) {
    mru = mru.filter((t) => t !== tab);
    if (!S.dir) return App.tabs[idx] || App.tabs[idx - 1] || null;
    const i = S.panes.indexOf(tab);
    if (i < 0) return null;
    // Another tab not on screen takes the pane (the nearest in the tab bar)...
    for (let k = 0; k < App.tabs.length; k++) {
      for (const t of [App.tabs[idx + k], App.tabs[idx - 1 - k]]) {
        if (t && !S.panes.includes(t)) { S.panes[i] = t; return t; }
      }
    }
    // ...or the other pane gets the whole area.
    const other = S.panes[1 - i];
    S.dir = null;
    S.panes = [];
    return other;
  }

  function setRatio(v) {
    S.ratio = Math.min(1 - MIN, Math.max(MIN, v));
    if (S.dir) layout();
  }

  function menuItems(tab) {
    const many = App.tabs.length > 1;
    return [
      many ? { label: 'Split right', action: () => split(tab, 'right') } : null,
      many ? { label: 'Split down', action: () => split(tab, 'bottom') } : null,
      S.dir ? { label: 'Unsplit', action: () => unsplit(tab) } : null,
    ];
  }

  // ----------------------------------------------------------- divider
  function initDivider() {
    divider = el('div#split-divider.hidden', { title: 'Drag to resize, double-click to reset' });
    $('#terminals').append(divider);
    divider.addEventListener('dblclick', () => setRatio(0.5));
    divider.addEventListener('pointerdown', (e) => {
      if (e.button !== 0 || !S.dir) return;
      e.preventDefault();
      const r = $('#terminals').getBoundingClientRect();
      const cls = `resizing-${S.dir}`;
      divider.classList.add('drag');
      document.body.classList.add(cls);
      try { divider.setPointerCapture(e.pointerId); } catch { /* synthetic event */ }
      const move = (ev) => setRatio(S.dir === 'row' ? (ev.clientX - r.left) / r.width : (ev.clientY - r.top) / r.height);
      const up = () => {
        window.removeEventListener('pointermove', move, true);
        window.removeEventListener('pointerup', up, true);
        window.removeEventListener('pointercancel', up, true);
        divider.classList.remove('drag');
        document.body.classList.remove(cls);
        if (App.active) App.active.focus();
      };
      window.addEventListener('pointermove', move, true);
      window.addEventListener('pointerup', up, true);
      window.addEventListener('pointercancel', up, true);
    });
  }

  // ---------------------------------------------------------- tab drag
  // Where a drop at (x, y) puts the tab: a side of the terminal area, its
  // middle (back to one pane) or null (nothing to do).
  function zoneAt(x, y) {
    const r = $('#terminals').getBoundingClientRect();
    if (!r.width || x < r.left || x > r.right || y < r.top || y > r.bottom) return null;
    const px = (x - r.left) / r.width;
    const py = (y - r.top) / r.height;
    if (App.tabs.length > 1) {
      const [side, score] = [['left', px / 0.3], ['right', (1 - px) / 0.3], ['top', py / 0.22], ['bottom', (1 - py) / 0.22]]
        .sort((a, b) => a[1] - b[1])[0];
      if (score < 1) return side;
    }
    return S.dir ? 'center' : null;
  }

  function showZone(zone) {
    dropEl.classList.toggle('hidden', !zone);
    if (!zone) return;
    // The half the tab will get (the current size when the split stays the same way).
    const r = S.dir === sideDir(zone) ? S.ratio : 0.5;
    const box = {
      left: [0, 0, r, 1], right: [r, 0, 1 - r, 1], top: [0, 0, 1, r], bottom: [0, r, 1, 1 - r], center: [0, 0, 1, 1],
    }[zone];
    Object.assign(zoneEl.style, { left: pct(box[0]), top: pct(box[1]), width: pct(box[2]), height: pct(box[3]) });
  }

  function clearMarks() {
    for (const t of App.tabs) t.tabEl.classList.remove('drop-before', 'drop-after');
  }

  // Reordering on the tab bar: before or after the tab under the pointer.
  function barTarget(d, hit, x) {
    const over = hit.closest('.tab');
    if (over && over !== d.tab.tabEl) {
      const ref = App.tabs.find((t) => t.tabEl === over);
      const r = over.getBoundingClientRect();
      return ref ? { ref, after: x > r.left + r.width / 2 } : {};
    }
    const last = App.tabs[App.tabs.length - 1];
    if (!over && last && last !== d.tab && x > last.tabEl.getBoundingClientRect().right) return { ref: last, after: true };
    return {};
  }

  function track(d, x, y) {
    d.ghost.style.transform = `translate(${Math.round(x - d.dx)}px, ${Math.round(y - d.dy)}px)`;
    clearMarks();
    const hit = document.elementFromPoint(x, y);
    let zone = null;
    if (hit && hit.closest('#tabbar')) {
      d.target = { kind: 'bar', ...barTarget(d, hit, x) };
      if (d.target.ref) d.target.ref.tabEl.classList.add(d.target.after ? 'drop-after' : 'drop-before');
    } else if ((zone = zoneAt(x, y))) {
      d.wentOut = true;
      d.target = { kind: 'zone', zone };
    } else {
      d.target = null;
    }
    showZone(zone);
  }

  function startDrag(tab, snap, down) {
    const r = tab.tabEl.getBoundingClientRect();
    const ghost = tab.tabEl.cloneNode(true);
    ghost.classList.remove('active', 'shown', 'dragging', 'drop-before', 'drop-after', 'activity');
    ghost.classList.add('tab-ghost');
    ghost.removeAttribute('title');
    Object.assign(ghost.style, { width: `${r.width}px`, height: `${r.height}px` });
    document.body.append(ghost);
    tab.tabEl.classList.add('dragging');
    document.body.classList.add('tab-dragging');
    try { tab.tabEl.setPointerCapture(down.pointerId); } catch { /* synthetic event */ }
    // The press showed the tab; while it is dragged, show again what was on
    // screen before - that is what stays next to it after a drop on a side.
    if (App.tabs.includes(snap.active) && (App.active !== snap.active || S.dir !== snap.dir || S.panes.some((t, i) => t !== snap.panes[i]))) {
      S.dir = snap.dir;
      S.panes = [...snap.panes];
      apply(snap.active);
    }
    return { tab, ghost, dx: down.clientX - r.left, dy: down.clientY - r.top, pointerId: down.pointerId, target: null, wentOut: false };
  }

  function endDrag(d) {
    d.ghost.remove();
    d.tab.tabEl.classList.remove('dragging');
    document.body.classList.remove('tab-dragging');
    clearMarks();
    showZone(null);
    try { d.tab.tabEl.releasePointerCapture(d.pointerId); } catch { /* not captured */ }
  }

  function drop(d) {
    const t = d.target || {};
    if (!App.tabs.includes(d.tab)) return;
    if (t.kind === 'zone' && t.zone !== 'center') { split(d.tab, t.zone); return; }
    if (t.kind === 'zone') {
      // The middle of a split area: this tab alone.
      S.dir = null;
      S.panes = [];
      apply(d.tab);
      return;
    }
    if (t.ref && t.ref !== d.tab) {
      App.tabs.splice(App.tabs.indexOf(d.tab), 1);
      App.tabs.splice(App.tabs.indexOf(t.ref) + (t.after ? 1 : 0), 0, d.tab);
      if (t.after) t.ref.tabEl.after(d.tab.tabEl);
      else t.ref.tabEl.before(d.tab.tabEl);
    }
    // A pane's tab taken out over the terminals and brought back to the tab
    // bar: the split ends, the other pane gets the area. Anything else ends
    // like a click on the tab.
    if (S.dir && d.wentOut && t.kind === 'bar' && S.panes.includes(d.tab)) unsplit(S.panes.find((x) => x !== d.tab));
    else apply(d.tab);
  }

  function initDrag() {
    $('#tabs').addEventListener('pointerdown', (e) => {
      if (e.button !== 0 || e.target.closest('.close, input')) return;
      const tabEl = e.target.closest('.tab');
      const tab = tabEl && App.tabs.find((t) => t.tabEl === tabEl);
      if (!tab) return;
      const snap = { dir: S.dir, panes: [...S.panes], active: App.active };
      let d = null;
      const stop = () => {
        window.removeEventListener('pointermove', move, true);
        window.removeEventListener('pointerup', up, true);
        window.removeEventListener('pointercancel', stop, true);
        window.removeEventListener('keydown', key, true);
        window.removeEventListener('blur', stop);
        if (d) endDrag(d);
      };
      const move = (ev) => {
        if (!d) {
          if (Math.abs(ev.clientX - e.clientX) + Math.abs(ev.clientY - e.clientY) < 6) return;
          d = startDrag(tab, snap, e);
        }
        track(d, ev.clientX, ev.clientY);
      };
      const up = (ev) => {
        const dd = d;
        if (dd) track(dd, ev.clientX, ev.clientY);
        stop();
        if (dd) drop(dd);
      };
      const key = (ev) => {
        if (!d || ev.key !== 'Escape') return;
        ev.preventDefault();
        ev.stopPropagation();
        stop();
      };
      window.addEventListener('pointermove', move, true);
      window.addEventListener('pointerup', up, true);
      window.addEventListener('pointercancel', stop, true);
      window.addEventListener('keydown', key, true);
      window.addEventListener('blur', stop);
    });
  }

  function init() {
    initDivider();
    zoneEl = el('div.zone');
    dropEl = el('div#split-drop.hidden', zoneEl);
    $('#terminals').append(dropEl);
    initDrag();
    App.on('tab-changed', (t) => { if (t) mru = [t, ...mru.filter((x) => x !== t)]; });
  }

  App.Split = {
    init, layout, fit, show, removed, split, unsplit, setRatio, menuItems, isVisible,
    get dir() { return S.dir; },
    get panes() { return [...S.panes]; },
    get ratio() { return S.ratio; },
  };
})();
