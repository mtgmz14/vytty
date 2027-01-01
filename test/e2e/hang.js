// A damaged session file (run.js) was set aside for the copy; then the page
// hangs: the close button works all the same (src-tauri/src/watch.rs).
(async () => {
  const end = Date.now() + 15000;
  const title = () => { const h = document.querySelector('.modal h2'); return h ? h.textContent : ''; };
  while (title() !== 'Damaged files' && Date.now() < end) await new Promise((r) => setTimeout(r, 50));
  const text = document.querySelector('.modal') ? document.querySelector('.modal').textContent : '';
  if (App.tree.sessions.length !== 1 || !/sessions\.json is damaged\. The copy from the last start is used/.test(text)) {
    await vytty.e2e('log', `FAIL: the damaged session file: ${App.tree.sessions.length} sessions, "${text}"`);
    return; // not closed, so the test fails
  }
  const t0 = performance.now();
  await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
  await vytty.e2e('log', `drawn after ${Math.round(performance.now() - t0)} ms`);
  await new Promise((r) => setTimeout(r, 300));
  await vytty.e2e('shot', '19-damaged').catch(() => {});
  await vytty.e2e('log', 'the page hangs now');
  await vytty.e2e('close', 500);
  for (;;); // eslint-disable-line no-empty
})();
