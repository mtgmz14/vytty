//! Folder sync: a folder on an SSH server mirrored to a folder on this
//! computer as files appear or change there (reports and files written by
//! Claude Code, build output, logs...). One direction, server -> here.
//!
//! Each sync job keeps its own background SSH connection (no terminal, no
//! log), so it runs whether or not a tab is open. Changes are noticed at once
//! with `inotifywait` when the server has it (inotify-tools), otherwise the
//! folder is scanned every two seconds. A scan compares size and modification
//! time with the local copy, so a restart or a reconnect picks up where it
//! left off. Downloads go to a temporary file that is renamed when complete.
//!
//! Local files are never lost. Vytty remembers what it downloaded (size and
//! time, in sync/<job>.json in the data folder); a local file that differs from that -
//! changed here - is kept as "name (local <time>).ext" before the server
//! version replaces it. Deletions are mirrored only when asked to and only
//! for files that are still exactly as they were downloaded.
use super::{sftp, Manager};
use crate::events::Event;
use crate::util::{s, truthy};
use anyhow::{anyhow, bail, Result};
use regex::Regex;
use russh_sftp::client::SftpSession;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const S_IFMT: u32 = 0o170000;
const S_IFDIR: u32 = 0o040000;
const S_IFREG: u32 = 0o100000;
const MAX_ENTRIES: usize = 50_000;
const PART: &str = ".vytty-part";

#[derive(Clone, Debug)]
pub struct Job {
    pub id: String,
    /// What conn:open gets: { session, ... } (the UI resolves jump hosts and credentials).
    pub spec: Value,
    pub remote: String,
    pub local: PathBuf,
    pub mirror_deletes: bool,
    pub exclude: Vec<Regex>,
}

impl Job {
    pub fn from_value(v: &Value) -> Result<Job> {
        let id = s(v.get("id"));
        let remote = s(v.get("remote")).trim().to_string();
        let local = s(v.get("local")).trim().to_string();
        if id.is_empty() {
            bail!("A sync job needs an id");
        }
        if remote.is_empty() || local.is_empty() {
            bail!("Choose the folder on the server and the folder on this computer");
        }
        if !Path::new(&local).is_absolute() {
            bail!("The local folder must be a full path");
        }
        let spec = v.get("spec").cloned().filter(|x| x.get("session").is_some()).ok_or_else(|| anyhow!("The sync job has no session"))?;
        if s(spec["session"].get("protocol")) != "ssh" {
            bail!("Folder sync works with SSH sessions");
        }
        let exclude = s(v.get("exclude")).split([';', ',', '\n']).map(str::trim).filter(|p| !p.is_empty()).filter_map(glob).collect();
        Ok(Job { id, spec, remote, local: PathBuf::from(local), mirror_deletes: truthy(v.get("mirrorDeletes")), exclude })
    }

    fn excluded(&self, name: &str) -> bool {
        name.ends_with(PART) || self.exclude.iter().any(|r| r.is_match(name))
    }
}

/// "*.tmp", "node_modules", "build?" -> a regex for one file or folder name.
fn glob(p: &str) -> Option<Regex> {
    let mut re = String::from("(?i)^");
    for c in p.chars() {
        match c {
            '*' => re.push_str(".*"),
            '?' => re.push('.'),
            c => re.push_str(&regex::escape(&c.to_string())),
        }
    }
    re.push('$');
    Regex::new(&re).ok()
}

/// A remote file as last seen: size and modification time (seconds).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Seen {
    pub size: u64,
    pub mtime: u64,
}

fn local_seen(p: &Path) -> Option<Seen> {
    let m = std::fs::metadata(p).ok().filter(|m| m.is_file())?;
    let mtime = m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs();
    Some(Seen { size: m.len(), mtime })
}

/// "a/b/c.txt" -> local path, refusing anything that could leave the folder.
fn local_path(root: &Path, rel: &str) -> Option<PathBuf> {
    let mut p = root.to_path_buf();
    for part in rel.split('/') {
        if part.is_empty() || part == "." || part == ".." || part.contains(['\\', ':']) || (cfg!(windows) && part.ends_with(['.', ' '])) {
            return None;
        }
        p.push(part);
    }
    Some(p)
}

fn stamp() -> String {
    chrono::Local::now().format("%Y-%m-%d %H%M%S").to_string()
}

/// "report.md" -> "report (local 2026-12-03 140501).md"
fn backup_name(p: &Path) -> PathBuf {
    let stem = p.file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
    let ext = p.extension().map(|x| format!(".{}", x.to_string_lossy())).unwrap_or_default();
    p.with_file_name(format!("{stem} (local {}){ext}", stamp()))
}

/// Remote folder listing, recursively: relative path -> size / mtime of every file.
async fn scan(sftp: &SftpSession, job: &Job, root: &str) -> Result<(HashMap<String, Seen>, Vec<String>)> {
    let mut files = HashMap::new();
    let mut dirs = vec![];
    let mut queue = vec![String::new()];
    while let Some(rel) = queue.pop() {
        let path = if rel.is_empty() { root.to_string() } else { format!("{}/{rel}", root.trim_end_matches('/')) };
        let entries = match sftp.read_dir(path.clone()).await {
            Ok(e) => e,
            Err(e) if rel.is_empty() => bail!("{path}: {e}"),
            Err(_) => continue, // a folder that vanished or cannot be read
        };
        for e in entries {
            let name = e.file_name().to_string();
            if name == "." || name == ".." || job.excluded(&name) {
                continue;
            }
            let m = e.metadata();
            let kind = m.permissions.unwrap_or(0) & S_IFMT;
            let child = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            if kind == S_IFDIR {
                dirs.push(child.clone());
                queue.push(child);
            } else if kind == S_IFREG {
                files.insert(child, Seen { size: m.size.unwrap_or(0), mtime: m.mtime.unwrap_or(0) as u64 });
            }
            if files.len() + dirs.len() > MAX_ENTRIES {
                bail!("More than {MAX_ENTRIES} files and folders - choose a smaller folder or exclude some");
            }
        }
    }
    Ok((files, dirs))
}

async fn fetch(sftp: &SftpSession, remote: &str, local: &Path, seen: Seen) -> Result<()> {
    if let Some(dir) = local.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let mut part = local.as_os_str().to_owned();
    part.push(PART);
    let part = PathBuf::from(part);
    let res = async {
        let mut src = sftp.open(remote.to_string()).await.map_err(|e| anyhow!("{remote}: {e}"))?;
        let mut dst = tokio::fs::File::create(&part).await.map_err(|e| anyhow!("{}: {e}", part.display()))?;
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = src.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            dst.write_all(&buf[..n]).await?;
        }
        dst.flush().await?;
        let f = dst.into_std().await;
        let _ = f.set_modified(UNIX_EPOCH + Duration::from_secs(seen.mtime));
        drop(f);
        crate::util::rename_retry(&part, local)?;
        anyhow::Ok(())
    }
    .await;
    if res.is_err() {
        let _ = tokio::fs::remove_file(&part).await;
    }
    res
}

/// What one pass did.
#[derive(Default, Debug)]
pub struct Pass {
    pub downloaded: Vec<String>,
    pub deleted: Vec<String>,
    pub kept_local: Vec<String>,
    pub errors: Vec<String>,
}

/// What was downloaded: relative path -> size / mtime as written here.
pub type Record = HashMap<String, Seen>;

fn load_record(file: &Path) -> Record {
    let Some(Value::Object(m)) = crate::util::read_json(file) else { return Record::new() };
    m.into_iter()
        .filter_map(|(k, v)| Some((k, Seen { size: v.get(0)?.as_u64()?, mtime: v.get(1)?.as_u64()? })))
        .collect()
}

fn save_record(file: &Path, r: &Record) {
    let m: serde_json::Map<String, Value> = r.iter().map(|(k, v)| (k.clone(), json!([v.size, v.mtime]))).collect();
    let _ = crate::util::write_json(file, &Value::Object(m));
}

/// One pass: brings the local folder up to date with `now` (the remote
/// listing). `before` is the previous listing (to let files that are still
/// being written settle), `record` what was downloaded so far.
async fn apply(sftp: &SftpSession, job: &Job, root: &str, before: &HashMap<String, Seen>, now: &HashMap<String, Seen>, dirs: &[String], record: &mut Record) -> Pass {
    let mut pass = Pass::default();
    let _ = tokio::fs::create_dir_all(&job.local).await;
    for d in dirs {
        if let Some(p) = local_path(&job.local, d) {
            let _ = tokio::fs::create_dir_all(p).await;
        }
    }
    let mut todo: Vec<(&String, &Seen)> = now.iter().collect();
    todo.sort_by_key(|(rel, _)| rel.as_str());
    for (rel, seen) in todo {
        let Some(local) = local_path(&job.local, rel) else {
            pass.errors.push(format!("{rel}: file name not allowed here"));
            continue;
        };
        let cur = local_seen(&local);
        if cur == Some(*seen) {
            continue;
        }
        // Still being written on the server: it changed since the last look. Next pass.
        if before.get(rel).is_some_and(|b| b != seen) && seen.mtime + 2 > now_secs() {
            continue;
        }
        if let Some(c) = cur {
            // Changed here since it was downloaded (or, never downloaded, newer here): keep it.
            let edited = match record.get(rel) {
                Some(r) => *r != c,
                None => c.mtime > seen.mtime,
            };
            if edited {
                let b = backup_name(&local);
                if std::fs::rename(&local, &b).is_ok() {
                    pass.kept_local.push(b.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
                }
            }
        }
        match fetch(sftp, &format!("{}/{rel}", root.trim_end_matches('/')), &local, *seen).await {
            Ok(()) => {
                record.insert(rel.clone(), local_seen(&local).unwrap_or(*seen));
                pass.downloaded.push(rel.clone());
            }
            Err(e) => pass.errors.push(format!("{rel}: {e}")),
        }
    }
    let gone: Vec<(String, Seen)> = record.iter().filter(|(rel, _)| !now.contains_key(*rel)).map(|(k, v)| (k.clone(), *v)).collect();
    for (rel, was) in gone {
        record.remove(&rel);
        let Some(local) = local_path(&job.local, &rel).filter(|_| job.mirror_deletes) else { continue };
        // Only a file that is still exactly what was downloaded.
        if local_seen(&local) == Some(was) && std::fs::remove_file(&local).is_ok() {
            pass.deleted.push(rel.clone());
            let mut dir = local.parent();
            while let Some(d) = dir.filter(|d| *d != job.local.as_path() && d.starts_with(&job.local)) {
                if std::fs::remove_dir(d).is_err() {
                    break;
                }
                dir = d.parent();
            }
        }
    }
    pass
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn sh_quote(p: &str) -> String {
    format!("'{}'", p.replace('\'', "'\\''"))
}

impl Manager {
    fn sync_emit(&self, id: &str, st: Value) {
        self.syncs_state.lock().unwrap().insert(id.to_string(), st.clone());
        self.ui.emit(Event::SyncStatus { id: id.to_string(), s: st });
    }

    /// Starts (or restarts) a sync job.
    pub fn sync_start(self: &Arc<Self>, v: &Value) -> Result<()> {
        let job = Job::from_value(v)?;
        self.sync_stop(&job.id);
        let me = self.clone();
        let id = job.id.clone();
        let task = tokio::spawn(async move { me.sync_loop(job).await });
        self.syncs.lock().unwrap().insert(id, task.abort_handle());
        Ok(())
    }

    pub fn sync_stop(&self, id: &str) {
        if let Some(t) = self.syncs.lock().unwrap().remove(id) {
            t.abort();
        }
        self.close(&format!("sync:{id}"));
        if self.syncs_state.lock().unwrap().remove(id).is_some() {
            self.ui.emit(Event::SyncStatus { id: id.to_string(), s: json!({ "state": "stopped", "message": "Stopped" }) });
        }
    }

    /// Stops a job for good and forgets what it downloaded (the files stay).
    pub fn sync_remove(&self, id: &str) {
        self.sync_stop(id);
        let _ = std::fs::remove_file(self.sync_record_file(id));
    }

    fn sync_record_file(&self, id: &str) -> PathBuf {
        self.store.paths.data_dir.join("sync").join(format!("{}.json", id.replace(|c: char| !c.is_ascii_alphanumeric() && c != '-', "_")))
    }

    pub fn sync_states(&self) -> Value {
        Value::Object(self.syncs_state.lock().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect())
    }

    async fn sync_loop(self: Arc<Self>, job: Job) {
        let mut total = 0u64;
        let mut last = String::new();
        let mut wait = 5u64;
        loop {
            let started = std::time::Instant::now();
            let res = self.sync_run(&job, &mut total, &mut last).await;
            self.close(&format!("sync:{}", job.id));
            let msg = match res {
                Ok(()) => "Connection closed".to_string(),
                Err(e) => super::ssh::error_text(&e),
            };
            if started.elapsed() > Duration::from_secs(120) {
                wait = 5;
            }
            // The connection's own events are in the log already; this says what the job does next.
            let name = [s(job.spec["session"].get("name")), s(job.spec["session"].get("host"))].into_iter().find(|x| !x.is_empty()).unwrap_or_default();
            self.logger.event(&format!("sync job {} {name}", job.id), crate::logger::Level::Warn, &format!("Folder sync of {} stopped: {msg} - retrying in {wait} s", job.remote));
            self.sync_emit(&job.id, json!({ "state": "error", "message": format!("{msg} - retrying in {wait} s"), "files": total, "last": last }));
            tokio::time::sleep(Duration::from_secs(wait)).await;
            wait = (wait * 2).min(120);
        }
    }

    async fn sync_run(self: &Arc<Self>, job: &Job, total: &mut u64, last: &mut String) -> Result<()> {
        let cid = format!("sync:{}", job.id);
        self.sync_emit(&job.id, json!({ "state": "connecting", "message": "Connecting…", "files": *total, "last": last }));
        let mut spec = job.spec.clone();
        spec["headless"] = json!(true);
        spec["logEnabled"] = json!(false);
        self.open(cid.clone(), spec);
        let conn = loop {
            let c = self.get(&cid).ok_or_else(|| anyhow!("Could not connect"))?;
            if c.is_closed() {
                bail!("Could not connect");
            }
            if c.ssh.lock().unwrap().is_some() {
                break c;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        };
        let sftp = sftp::session(&conn).await?;
        let mut root = job.remote.clone();
        if root == "~" || root.starts_with("~/") {
            let home = sftp.canonicalize(".".to_string()).await.map_err(|e| anyhow!("{e}"))?;
            root = format!("{}{}", home.trim_end_matches('/'), &root[1..]);
        }
        let root = sftp.canonicalize(root.clone()).await.map_err(|e| anyhow!("{root}: {e}"))?;

        // Change notification: inotifywait on the server, if it is there.
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<()>();
        let mut inotify = false;
        let client = conn.ssh.lock().unwrap().clone();
        if let Some(client) = client {
            let cmd = format!(
                "command -v inotifywait >/dev/null 2>&1 || {{ echo VYTTY-NO-INOTIFY; exit 0; }}; echo VYTTY-INOTIFY; exec inotifywait -m -r -q -e close_write,moved_to,moved_from,create,delete --format x {}",
                sh_quote(&root)
            );
            let (ready_tx, ready_rx) = tokio::sync::oneshot::channel::<bool>();
            let task = tokio::spawn(async move {
                let mut ready = Some(ready_tx);
                let Ok(mut ch) = client.handle.channel_open_session().await else { return };
                if ch.exec(true, cmd).await.is_err() {
                    return;
                }
                let mut buf = String::new();
                while let Some(m) = ch.wait().await {
                    match m {
                        russh::ChannelMsg::Data { data } => {
                            buf.push_str(&String::from_utf8_lossy(&data));
                            if let Some(r) = ready.take() {
                                if buf.contains("VYTTY-INOTIFY") {
                                    let _ = r.send(true);
                                } else if buf.contains("VYTTY-NO-INOTIFY") {
                                    let _ = r.send(false);
                                    return;
                                } else {
                                    ready = Some(r);
                                }
                            }
                            if ready.is_none() && buf.contains('x') {
                                buf.clear();
                                let _ = tx.send(());
                            }
                        }
                        russh::ChannelMsg::Close | russh::ChannelMsg::Eof => break,
                        _ => {}
                    }
                }
            });
            conn.add_task(task.abort_handle());
            inotify = tokio::time::timeout(Duration::from_secs(5), ready_rx).await.ok().and_then(|r| r.ok()).unwrap_or(false);
        }
        let how = if inotify { "instant (inotify)" } else { "every 2 s" };
        let poll = Duration::from_secs(if inotify { 30 } else { 2 });

        let record_file = self.sync_record_file(&job.id);
        let mut record = load_record(&record_file);
        let mut before: HashMap<String, Seen> = HashMap::new();
        let mut first = true;
        loop {
            if conn.is_closed() {
                return Ok(());
            }
            let (now, dirs) = scan(&sftp, job, &root).await?;
            let pass = apply(&sftp, job, &root, &before, &now, &dirs, &mut record).await;
            if conn.is_closed() {
                return Ok(());
            }
            *total += pass.downloaded.len() as u64;
            if let Some(l) = pass.downloaded.last() {
                *last = l.clone();
            }
            let pending = now.iter().any(|(rel, seen)| local_path(&job.local, rel).and_then(|p| local_seen(&p)) != Some(*seen));
            before = now;
            let changed = !pass.downloaded.is_empty() || !pass.deleted.is_empty() || !pass.kept_local.is_empty();
            if changed || first {
                save_record(&record_file, &record);
            }
            if changed || first || !pass.errors.is_empty() {
                self.sync_emit(&job.id, json!({
                    "state": if pass.errors.is_empty() { "watching" } else { "warning" },
                    "message": if let Some(e) = pass.errors.first() { e.clone() } else { format!("Up to date - watching {how}") },
                    "files": *total, "last": last, "root": root,
                    "downloaded": pass.downloaded, "deleted": pass.deleted, "keptLocal": pass.kept_local,
                }));
            }
            first = false;
            // Wait for a change (then a moment for the writer to finish), or the next scan.
            let wait = if pending { Duration::from_millis(1500) } else { poll };
            tokio::select! {
                r = rx.recv(), if inotify => {
                    if r.is_none() { inotify = false; }
                    tokio::time::sleep(Duration::from_millis(400)).await;
                    while rx.try_recv().is_ok() {}
                }
                _ = tokio::time::sleep(wait) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jobs_names_and_paths() {
        let spec = json!({ "session": { "protocol": "ssh", "host": "h" } });
        let j = Job::from_value(&json!({ "id": "a", "spec": spec, "remote": "~/out", "local": if cfg!(windows) { "C:\\Sync" } else { "/tmp/sync" }, "exclude": "*.tmp; node_modules ,.git" })).unwrap();
        assert!(j.excluded("x.TMP") && j.excluded("node_modules") && j.excluded(".git") && j.excluded("a.vytty-part"));
        assert!(!j.excluded("report.md") && !j.excluded("git"));
        assert!(Job::from_value(&json!({ "id": "a", "spec": spec, "remote": "/x", "local": "relative" })).is_err());
        assert!(Job::from_value(&json!({ "id": "a", "spec": { "session": { "protocol": "telnet" } }, "remote": "/x", "local": "/y" })).is_err());
        let root = Path::new("/base");
        assert_eq!(local_path(root, "a/b.txt"), Some(root.join("a").join("b.txt")));
        assert_eq!(local_path(root, "../etc/passwd"), None);
        assert_eq!(local_path(root, "a/../../x"), None);
        assert_eq!(local_path(root, "a\\b"), None);
        assert_eq!(local_path(root, "c:x"), None);
        let b = backup_name(Path::new("/d/report.md"));
        let n = b.file_name().unwrap().to_string_lossy().to_string();
        assert!(n.starts_with("report (local ") && n.ends_with(").md"), "{n}");
    }
}
