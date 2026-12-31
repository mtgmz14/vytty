'use strict';
// The data folder: Settings -> About -> Change… (another location or name),
// and the one-time notice after a move at startup. The backend checks the
// target, notes the move and restarts; the folder is moved at the next start,
// before anything opens a file in it.
(() => {
  const { el, modal, confirmBox, toast } = UI;

  async function change() {
    const d = App.info.data;
    const loc = el('input.input', { type: 'text', value: d.location, spellcheck: false });
    const name = el('input.input', { type: 'text', value: d.name, spellcheck: false });
    const err = el('div.notice.danger.hidden', { role: 'alert' });
    const show = (msg) => { err.textContent = msg; err.classList.toggle('hidden', !msg); };
    const browse = el('button.btn', { type: 'button', on: { click: async () => {
      try { const p = await vytty.dataDir.browse(loc.value.trim()); if (p) loc.value = p; } catch (e) { show(e.message); }
    } } }, 'Browse…');
    let target = null;
    const res = await modal({
      title: 'Data folder',
      width: 540,
      body: [
        err,
        el('label.field', el('span', { text: 'Location' }), el('div.with-btn', loc, browse)),
        el('label.field', el('span', { text: 'Folder name' }), name),
      ],
      buttons: [
        // Fills in the default; the dialog stays open.
        { label: 'Use default', left: true, validate: () => { loc.value = d.defaultLocation; name.value = d.defaultName; show(''); return false; } },
        { label: 'Cancel', value: null },
        { label: 'OK', value: 'ok', primary: true, validate: async () => {
          try { target = await vytty.dataDir.check(loc.value, name.value); show(''); return true; } catch (e) { show(e.message); return false; }
        } },
      ],
    });
    if (res !== 'ok' || !target) return;
    if (target.existing && !(await confirmBox('Use existing data', `${target.dir} holds sessions and settings of Vytty already. Use them from now on?\n\n${d.location} / ${d.name} stays as it is.`, { okLabel: 'Use them' }))) return;
    const live = App.tabs.filter((t) => t.state === 'connected');
    if (live.length) {
      const ok = await confirmBox('Move the data folder', `Vytty restarts to ${target.existing ? 'use' : 'move its data to'} ${target.dir}. ${App.count(live.length, 'connected session')} will be closed. Continue?`, { okLabel: 'Restart' });
      if (!ok) return;
    }
    try {
      await App.saveSettings();
      await vytty.dataDir.move(loc.value, name.value, target.existing);
      vytty.win.forceClose();
    } catch (e) { toast(e.message, 'error', 6000); }
  }

  // Next to the folder's path in Settings -> About.
  const button = () => {
    const fixed = App.info.data && App.info.data.fixed;
    return el('button.btn.small', { type: 'button', disabled: !!fixed, title: fixed || 'Move or rename the data folder', style: { marginLeft: '8px' }, on: { click: change } }, 'Change…');
  };

  App.on('booted', () => {
    const n = App.info.data && App.info.data.notice;
    if (n) toast(n.text, n.ok ? 'ok' : 'error', n.ok ? 6000 : 0);
  });

  App.DataFolder = { change, button };
})();
