'use strict';
// "Add passwords in bulk": the lines the user pastes, and the sessions they
// mean. No DOM here (test/unit/bulk.test.js).
(() => {
  // The separator that comes first in the line counts for the whole line, and
  // what follows the last column belongs to the password, whatever is in it.
  const SEPARATORS = [/\t/, /\s*,\s*/, /\s{2,}/];
  function columns(line) {
    const text = line.replace(/\r$/, '').trim();
    const at = (re) => { const m = re.exec(text); return m ? m.index : Infinity; };
    const sep = SEPARATORS.reduce((a, b) => (at(b) < at(a) ? b : a));
    const m = sep.exec(text);
    if (!m) return [text];
    const rest = text.slice(m.index + m[0].length).trim();
    const n = sep.exec(rest);
    return n && n.index > 0 ? [text.slice(0, m.index), rest.slice(0, n.index).trim(), rest.slice(n.index + n[0].length).trim()] : [text.slice(0, m.index), rest];
  }

  const same = (a, b) => String(a || '').toLowerCase() === String(b || '').toLowerCase();

  // `said`: the username of the line, for a session that has none.
  // -> { sets: [{ session, password, line, said }], problems: [{ line, what, why }] }
  function match(text, sessions) {
    const sets = [];
    const problems = [];
    text.split('\n').forEach((raw, i) => {
      if (!raw.trim()) return;
      const line = i + 1;
      const [first, user, last] = columns(raw);
      const bad = (why) => problems.push({ line, what: first, why });
      // One column: it may be a password, so it is not shown.
      if (user === undefined || !user) { problems.push({ line, what: '', why: 'only one column' }); return; }
      let found = sessions.filter((s) => s.host && same(s.host, first));
      if (!found.length) found = sessions.filter((s) => same(s.name, first));
      if (!found.length) { bad('no such host or session'); return; }
      let password = user;
      let said = '';
      if (last !== undefined) {
        const own = found.filter((s) => same(s.username, user));
        const without = found.filter((s) => !s.username);
        if (own.length || without.length) { found = own.length ? own : without; password = last; said = own.length ? '' : user; } else {
          bad('no session with this username');
          return;
        }
      }
      if (!password) { bad('no password'); return; }
      const users = new Set(found.map((s) => `${String(s.host || '').toLowerCase()}|${String(s.username || '').toLowerCase()}`));
      if (users.size > 1) { bad(`${found.length} sessions with different hosts or usernames - add the username`); return; }
      for (const session of found) {
        const before = sets.findIndex((x) => x.session === session);
        if (before >= 0) sets.splice(before, 1); // the last line counts
        sets.push({ session, password, line, said });
      }
    });
    return { sets, problems };
  }

  window.VyttyBulk = { columns, match };
})();
