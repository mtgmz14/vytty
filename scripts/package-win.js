// After `cargo build --release -p vytty` on Windows: the release file is the
// executable itself, dist/Vytty-<version>-portable.exe (nothing to unpack).
// CI signs Vytty.exe first (SignPath, a .pfx or Azure) and then packages it.
// Usage: node scripts/package-win.js [path to the built exe]
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..');
const { version } = require(path.join(root, 'package.json'));
const built = path.resolve(process.argv[2] || path.join(root, 'target', 'release', 'vytty.exe'));
const dist = path.join(root, 'dist');
const stage = path.join(dist, 'win-unpacked');
const portable = path.join(dist, `Vytty-${version}-portable.exe`);

try {
  if (!fs.existsSync(built)) throw new Error(`${built} not found - run cargo build --release -p vytty first`);
  const staged = path.join(stage, 'Vytty.exe');
  fs.mkdirSync(stage, { recursive: true });
  // CI signs dist/win-unpacked/Vytty.exe in place and passes that file.
  if (path.resolve(built).toLowerCase() !== staged.toLowerCase()) fs.copyFileSync(built, staged);
  for (const f of fs.readdirSync(stage)) if (f !== 'Vytty.exe') fs.rmSync(path.join(stage, f), { recursive: true, force: true });
  for (const f of fs.readdirSync(dist)) if (/^Vytty-.*-win-x64\.zip$/i.test(f)) fs.rmSync(path.join(dist, f), { force: true });
  fs.copyFileSync(staged, portable);
  console.log(`built ${path.relative(root, portable)} (${(fs.statSync(portable).size / 1048576).toFixed(1)} MB)`);
} catch (err) {
  console.error(err.message);
  process.exit(1);
}
