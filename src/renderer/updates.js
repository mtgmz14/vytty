'use strict';
// Update check: on startup and every few hours (Settings → About can turn it
// off), plus "Check for updates" on demand. Asks before downloading anything.
(() => {
  const { el, modal, confirmBox, toast, fmtSize } = UI;
  const EVERY = 6 * 60 * 60 * 1000;
  let busy = false;
  let timer = null;

  async function check(manual = false) {
    if (busy) {
      if (manual) toast('An update is already being checked or downloaded', 'info');
      return;
    }
    busy = true;
    try {
      let info;
      try { info = await vytty.update.check(); } catch (e) {
        if (manual) toast(`Update check failed: ${e.message}`, 'error', 5000);
        return;
      }
      if (!info.available) {
        if (manual) toast(`Vytty ${info.current} is the latest version`, 'ok');
        return;
      }
      if (!manual && App.settings.updates.skipVersion === info.version) return;
      if (!manual && UI.hasModal()) return; // don't interrupt a dialog; the next check will ask
      // "Only tell me": never download from inside Vytty.
      if (App.settings.updates.install === 'notify') info = { ...info, canInstall: false, reason: info.reason || 'Download the new version from GitHub (Settings → About: updates set to "Only tell me").' };
      await offer(info);
    } finally {
      busy = false;
    }
  }

  async function offer(info) {
    const notes = info.notes.trim();
    const res = await modal({
      title: 'Update available',
      width: 540,
      body: [
        el('p', { text: `Vytty ${info.version} is available. You have ${info.current}.` }),
        notes ? el('div.pre.muted', { style: { maxHeight: '220px', overflow: 'auto', fontSize: '12px', marginBottom: '12px' }, text: notes }) : null,
        info.canInstall
          ? el('p.muted', { style: { fontSize: '12px' }, text: `The update${info.asset.size ? ` (${fmtSize(info.asset.size)})` : ''} is downloaded and checked against the release's signed checksums, then ${info.mode === 'msi' ? 'Windows asks for permission to install it and Vytty restarts' : 'Vytty restarts'}. Sessions, settings, the vault and logs are kept.` })
          : el('div.notice', { text: info.reason || 'Download the new version from GitHub.' }),
      ],
      buttons: [
        { label: 'Skip this version', value: 'skip', left: true },
        { label: 'Later', value: null },
        { label: info.canInstall ? 'Update now' : 'Open download page', value: 'go', primary: true },
      ],
    });
    if (res === 'skip') {
      App.settings.updates.skipVersion = info.version;
      await App.saveSettings();
      return;
    }
    if (res !== 'go') return;
    if (!info.canInstall) { vytty.openExternal(info.page); return; }
    const live = App.tabs.filter((t) => t.state === 'connected');
    if (live.length) {
      const ok = await confirmBox('Update Vytty', `Vytty restarts after the download. ${live.length} connected session${live.length > 1 ? 's' : ''} will be closed. Continue?`, { okLabel: 'Update' });
      if (!ok) return;
    }
    await install(info);
  }

  async function install(info) {
    const bar = el('div', { style: { height: '100%', width: '0%', background: 'var(--accent)', transition: 'width .15s' } });
    const label = el('p.muted', { style: { fontSize: '12px', marginTop: '8px' }, text: 'Starting download…' });
    const err = el('div.notice.danger.hidden', { role: 'alert' });
    let finished = false;
    const off = vytty.update.onProgress((got, total, phase) => {
      if (phase === 'extract') { bar.style.width = '100%'; label.textContent = 'Unpacking…'; return; }
      if (phase === 'verify') { bar.style.width = '100%'; label.textContent = 'Checking the signature…'; return; }
      bar.style.width = total ? `${Math.min(100, (got / total) * 100).toFixed(1)}%` : '0%';
      label.textContent = total ? `${fmtSize(got)} of ${fmtSize(total)}` : fmtSize(got);
    });
    const dialog = modal({
      title: `Downloading Vytty ${info.version}`,
      width: 460,
      body: [err, el('div', { style: { height: '8px', borderRadius: '4px', background: 'var(--hover)', overflow: 'hidden' } }, bar), label],
      buttons: [{ label: 'Cancel', value: null }],
    }).then(() => { if (!finished) vytty.update.cancel().catch(() => {}); });

    try {
      await vytty.update.download();
      finished = true;
      label.textContent = info.mode === 'msi' ? 'Starting the installer…' : 'Restarting…';
      await vytty.update.install();
      vytty.win.forceClose();
    } catch (e) {
      finished = true;
      if (/cancelled/i.test(e.message)) return;
      err.textContent = e.message;
      err.classList.remove('hidden');
      label.textContent = 'The update was not installed. You can download it from GitHub instead.';
      err.append(' ', el('a', { href: '#', text: 'Open the download page', on: { click: (ev) => { ev.preventDefault(); vytty.openExternal(info.page); } } }));
    } finally {
      off();
    }
    await dialog;
  }

  // Only a change of this option starts the count again, not every saved setting.
  function schedule() {
    const on = !!App.settings.updates.autoCheck;
    if (on === (timer !== null)) return;
    clearInterval(timer);
    timer = on ? setInterval(() => check(false), EVERY) : null;
  }

  App.checkUpdates = check;
  App.on('settings', schedule);
  App.on('booted', () => {
    schedule();
    if (App.settings.updates.autoCheck) setTimeout(() => check(false), 4000);
  });
})();
