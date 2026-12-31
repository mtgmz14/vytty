'use strict';
// Sessions and settings as the rest of the page expects them. One bad entry -
// a file edited by hand, damaged or made by another program - must not stop
// the start: it is repaired or left out.
(() => {
  const record = (v) => v !== null && typeof v === 'object' && !Array.isArray(v);
  const text = (v) => (typeof v === 'string' ? v : typeof v === 'number' ? String(v) : '');
  const records = (v) => (Array.isArray(v) ? v.filter(record) : []);
  const texts = (o, keys) => { for (const k of keys) if (o[k] !== undefined && o[k] !== null && typeof o[k] !== 'string') o[k] = text(o[k]); };

  // Every entry with an id of its own: the vault and the tree go by it.
  const ownIds = (list, uid) => {
    const seen = new Set();
    for (const x of list) {
      const id = text(x.id);
      x.id = !id || seen.has(id) ? uid() : id;
      seen.add(x.id);
    }
    return list;
  };

  function tree(t, uid) {
    const folders = ownIds(records(t && t.folders).map((f) => ({ ...f })), uid);
    const byId = new Map(folders.map((f) => [f.id, f]));
    for (const f of folders) {
      f.name = text(f.name).trim() || 'Folder';
      f.parentId = byId.has(f.parentId) ? f.parentId : null;
    }
    // Folders inside each other: the circle is opened at one of them.
    for (const f of folders) {
      const way = new Set([f.id]);
      for (let at = f; at.parentId; at = byId.get(at.parentId)) {
        if (way.has(at.parentId)) { at.parentId = null; break; }
        way.add(at.parentId);
      }
    }
    const sessions = ownIds(records(t && t.sessions).map((s) => ({ ...s })), uid);
    for (const s of sessions) {
      texts(s, ['host', 'username', 'keyPath', 'serialPath', 'shell', 'shellArgs', 'cwd', 'color', 'notes', 'startupCommands', 'highlight', 'jumpId', 'credentialId']);
      s.protocol = text(s.protocol) || (s.serialPath ? 'serial' : s.shell !== undefined ? 'local' : 'ssh');
      s.name = text(s.name).trim() || s.host || s.serialPath || s.shell || 'Session';
      s.folderId = byId.has(s.folderId) ? s.folderId : null;
      if (s.lastUsed !== undefined && !Number.isFinite(s.lastUsed)) delete s.lastUsed;
      if (s.forwards !== undefined) s.forwards = records(s.forwards);
    }
    const credentials = ownIds(records(t && t.credentials).map((c) => ({ ...c })), uid);
    for (const c of credentials) {
      c.username = text(c.username);
      c.name = text(c.name).trim() || c.username || 'Credential';
    }
    return { folders, sessions, credentials };
  }

  function settings(s, uid) {
    s.snippets = ownIds(records(s.snippets).filter((x) => typeof x.text === 'string'), uid);
    for (const x of s.snippets) x.name = text(x.name) || x.text.slice(0, 30);
    s.folderSync = ownIds(records(s.folderSync), uid);
    s.externalTools = ownIds(records(s.externalTools), uid);
    for (const x of s.externalTools) {
      texts(x, ['name', 'path', 'args']);
      if (x.protocols !== undefined && !Array.isArray(x.protocols)) delete x.protocols;
    }
    s.highlight.customRules = records(s.highlight.customRules);
    for (const r of s.highlight.customRules) texts(r, ['name', 'pattern', 'flags', 'style']);
    if (s.qcHistory !== undefined) s.qcHistory = Array.isArray(s.qcHistory) ? s.qcHistory.filter((x) => typeof x === 'string') : [];
    for (const [k, v] of Object.entries(s.keys)) if (!Array.isArray(v) || v.some((x) => typeof x !== 'string')) delete s.keys[k];
    s.sidebarWidth = Math.max(180, Math.min(560, s.sidebarWidth || 260));
    s.lineHeight = Math.max(1, Math.min(2, s.lineHeight || 1.1));
    s.fontSize = Math.max(6, Math.min(48, s.fontSize || 14));
    s.scrollback = Math.max(100, Math.min(500000, s.scrollback || 20000));
    return s;
  }

  window.VyttyClean = { tree, settings };
})();
