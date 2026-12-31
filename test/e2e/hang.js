// The page hangs: the close button works all the same (src-tauri/src/watch.rs).
(async () => {
  await vytty.e2e('log', 'the page hangs now');
  await vytty.e2e('close', 500);
  for (;;); // eslint-disable-line no-empty
})();
