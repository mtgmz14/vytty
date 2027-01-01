'use strict';
const test = require('node:test');
const assert = require('node:assert');
const fs = require('fs');
const path = require('path');
const vm = require('vm');

const ctx = { window: {}, setTimeout, clearTimeout };
vm.runInNewContext(fs.readFileSync(path.join(__dirname, '..', '..', 'src', 'renderer', 'highlight.js'), 'utf8'), ctx);
const H = ctx.window.VyttyHighlight;
const strip = (s) => s.replace(/\x1b\[[0-9;]*m/g, '');

test('Cisco output is coloured without changing the text', () => {
  const line = 'GigabitEthernet1/0/2   unassigned      YES unset  administratively down down\r\n%LINK-3-UPDOWN: Interface Gi1/0/7, changed state to up';
  const out = H.colorize(line, 'cisco-ios', []);
  assert.strictEqual(strip(out), line);
  assert.match(out, /\x1b\[34mGigabitEthernet1\/0\/2\x1b\[0m/);
  assert.match(out, /\x1b\[31madministratively down\x1b\[0m/);
  assert.match(out, /\x1b\[1;31m%LINK-3-UPDOWN\x1b\[0m/);
  assert.match(out, /\x1b\[32mup\x1b\[0m/);
});

test('remote colours, full-screen apps and split packets are respected', async () => {
  const hl = new H.Highlighter('auto', []);
  const got = [];
  hl.process('\x1b[31malready red down\x1b[0m plain down\r\n', (t) => got.push(t));
  const joined = got.join('');
  assert.ok(joined.startsWith('\x1b[31malready red down\x1b[0m'), 'remote SGR untouched');
  assert.match(joined, /plain \x1b\[31mdown/);
  got.length = 0;
  hl.process('\x1b[?1049hvim down\x1b[?1049l', (t) => got.push(t));
  assert.ok(got.join('').includes('vim down'), 'alternate screen is not painted');
  got.length = 0;
  hl.process('\r\ncore-sw01#', () => {}); // Auto: a device prompt brings the interface rules
  const long = `${'x '.repeat(40)}Gigabit`;
  hl.process(long, (t) => got.push(t));
  hl.process('Ethernet1/0/1 up\r\n', (t) => got.push(t));
  await new Promise((r) => setTimeout(r, 50));
  assert.match(got.join(''), /\x1b\[34mGigabitEthernet1\/0\/1\x1b\[0m/, 'a word split across packets is still matched');
});

test('custom rules run first and bad regexes are ignored', () => {
  const out = H.colorize('VLAN100 is up', 'none', [{ pattern: 'VLAN\\d+', style: 'bold magenta' }, { pattern: '(', style: 'red' }]);
  assert.match(out, /\x1b\[1;35mVLAN100\x1b\[0m/);
});

test('a long OSC string (tmux copy, window title) split over packets is never painted', () => {
  const hl = new H.Highlighter('cisco-ios', []);
  const got = [];
  const osc = `\x1b]2;${'sw1 10.0.0.1 down up '.repeat(40)}\x07`;
  hl.process(osc.slice(0, 400), (t) => got.push(t));
  hl.process(osc.slice(400), (t) => got.push(t));
  assert.strictEqual(got.join(''), osc);
});

test('Auto: general rules on servers, network rules while a device prompt is on screen', () => {
  const hl = new H.Highlighter('auto', []);
  const modes = [];
  hl.onMode = (m) => modes.push(m);
  const run = (data) => { const got = []; hl.process(data, (t) => got.push(t)); return got.join(''); };
  // A server: nothing from the switch rules ("Active" at the end of a line is
  // a BGP state on a router, "master" / "root" good states).
  let out = run('Status: Active\r\nOn branch master\r\nroot ok\r\nadmin@web-01:~$ ');
  assert.doesNotMatch(out, /\x1b\[31mActive/);
  assert.doesNotMatch(out, /\x1b\[32mmaster/);
  assert.match(out, /\x1b\[32mok\x1b\[0m/);
  assert.strictEqual(hl.mode, 'general');
  assert.strictEqual(hl.isNetwork, false);
  // ssh from there to a switch: its prompt switches the rules.
  run('ssh core-sw01\r\nPassword: ');
  assert.strictEqual(hl.mode, 'general', 'a password prompt says nothing');
  run('\r\ncore-sw01>');
  assert.strictEqual(hl.mode, 'network');
  assert.strictEqual(hl.isNetwork, true);
  out = run('show ip int brief\r\nGigabitEthernet1/0/1   10.10.0.1   YES manual up   up\r\n');
  assert.match(out, /\x1b\[34mGigabitEthernet1\/0\/1\x1b\[0m/);
  run('conf t\r\ncore-sw01(config-if)#');
  // Back on the server (a coloured prompt): general rules again.
  run('exit\r\nConnection to core-sw01 closed.\r\n\x1b[01;32madmin@web-01\x1b[00m:\x1b[01;34m~\x1b[00m$ ');
  assert.strictEqual(hl.mode, 'general');
  assert.deepStrictEqual(modes, ['network', 'general']);
  // Shells and programs with a prompt that looks like a device's.
  for (const p of ['bash-5.1# ', 'sh-4.4# ', 'mysql> ', 'sftp> ', 'SQL> ']) {
    run(`\r\n${p}`);
    assert.strictEqual(hl.mode, 'general', p);
  }
  // A device's message (e.g. a syslog server's file), then a new connection.
  run('Dec  9 10:14:02 sw1 %LINK-3-UPDOWN: Interface Gi1/0/7, changed state to down\r\n');
  assert.strictEqual(hl.mode, 'network');
  run('\r\nRP/0/RSP0/CPU0:pe1#');
  assert.strictEqual(hl.mode, 'network');
  hl.reset();
  assert.strictEqual(hl.mode, 'general');
  // A fixed profile never switches.
  const fixed = new H.Highlighter('linux', []);
  fixed.process('\r\ncore-sw01#', () => {});
  assert.strictEqual(fixed.isNetwork, false);
  assert.strictEqual(new H.Highlighter('cisco-nxos', []).isNetwork, true);
});

test('profiles: general ones first, the preview follows the prompts', () => {
  assert.deepStrictEqual(Object.keys(H.PROFILES), ['auto', 'linux', 'cisco-ios', 'cisco-nxos', 'none']);
  assert.strictEqual(H.PROFILES.linux, 'General');
  const sample = 'admin@web-01:~$ ufw status\nStatus: Active\nadmin@web-01:~$ ssh core-sw01\ncore-sw01#show ip interface brief\nGigabitEthernet1/0/1   10.10.0.1   YES manual up   up';
  const out = H.preview(sample, 'auto', []).split('\n');
  assert.doesNotMatch(out[1], /\x1b\[31mActive/);
  assert.match(out[4], /\x1b\[34mGigabitEthernet1\/0\/1\x1b\[0m/);
  assert.doesNotMatch(H.preview(sample, 'linux', []).split('\n')[4], /GigabitEthernet1\/0\/1\x1b/);
  assert.match(H.colorize('worker-5c 0/1 CrashLoopBackOff 14', 'linux', []), /\x1b\[31mCrashLoopBackOff\x1b\[0m/);
});

test('blank lines and very long lines do not hold up the window', () => {
  const time = (text, profile) => {
    const t = Date.now();
    const hl = new H.Highlighter(profile, []);
    let out = '';
    hl.process(text, (x) => { out += x; });
    assert.strictEqual(strip(out).length + hl.pending.length, text.length);
    clearTimeout(hl.timer);
    return Date.now() - t;
  };
  for (const profile of ['auto', 'cisco-ios', 'cisco-nxos']) {
    for (const [name, text] of Object.entries({
      'blank lines': '\r\n'.repeat(131072), 'blank lines with spaces': '   \r\n'.repeat(52428), spaces: ' '.repeat(262144),
      'one long word': 'a-'.repeat(131072), 'one long line': 'no error 10.0.0.1 '.repeat(14563), numbers: '1'.repeat(262144), colons: 'ab:'.repeat(87381),
    })) {
      const ms = time(text, profile);
      assert.ok(ms < 1500, `${name}, ${profile}: ${ms} ms`);
    }
  }
});

test('attributes set by the server survive', () => {
  const run = (hl, data) => { let out = ''; hl.process(data, (t) => { out += t; }); return out; };
  // Not painted while anything is still on: the reset after a word would end it.
  for (const text of ['\x1b[41;37mfail\x1b[39m error in red bar', '\x1b[1;44mx\x1b[22m error', '\x1b[7;1mx\x1b[22m error', '\x1b[48;5;31mx\x1b[39m error', '\x1b[4:3mx\x1b[39m error']) {
    assert.strictEqual(run(new H.Highlighter('linux', []), `${text}\r\n`), `${text}\r\n`);
  }
  for (const text of ['\x1b[41;37mx\x1b[39;49m', '\x1b[1mx\x1b[22m', '\x1b[38;2;1;2;3mx\x1b[39m', '\x1b[mx', '\x1b[1;31mx\x1bc', '\x1b7\x1b[31mx\x1b8']) {
    assert.match(run(new H.Highlighter('linux', []), `${text} error \r\n`), /\x1b\[31merror\x1b\[0m/, JSON.stringify(text));
  }
  // A connection that broke in vim: the next one starts clean.
  const hl = new H.Highlighter('linux', []);
  run(hl, '\x1b[?1049h\x1b[31m error');
  hl.reset();
  assert.match(run(hl, ' error \r\n'), /\x1b\[31merror/);
});

test('a custom rule sees one line at a time, and not all of a very long one', () => {
  const rules = [{ pattern: '\\s+ORDER', style: 'red' }];
  assert.strictEqual(H.colorize('x\nORDER', 'none', rules), 'x\nORDER');
  assert.match(H.colorize('x\n ORDER', 'none', rules), /\x1b\[31m ORDER/);
  assert.strictEqual(H.colorize(`${'x'.repeat(5000)} ORDER`, 'none', rules), `${'x'.repeat(5000)} ORDER`);
});
