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
//! time, in sync/<job>.json in the data folder); a local file that is not that
//! (changed here, or never downloaded) and has other content is kept as
//! "name (local <time>).ext" before the server version replaces it. When it
//! cannot be kept (a program holds it open), it stays and the server version
//! waits. Deletions are mirrored only when asked to, only for files that are
//! still exactly as they were downloaded, and not without a question when most
//! of the files are gone at once.
use super::sftp::{self, PART};
use super::Manager;
use crate::events::Event;
use crate::names::{self, Rules};
use crate::util::{s, truthy};
use anyhow::{anyhow, bail, Result};
use regex::Regex;
use russh_sftp::client::SftpSession;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const S_IFMT: u32 = 0o170000;
const S_IFDIR: u32 = 0o040000;
const S_IFREG: u32 = 0o100000;
const MAX_ENTRIES: usize = 50_000;
/// A file that keeps changing is copied after this time anyway.
const SETTLE: Duration = Duration::from_secs(5);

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

    /// What a record of downloaded files belongs to.
    fn subject(&self) -> String {
        let se = &self.spec["session"];
        json!([s(se.get("host")).to_lowercase(), s(se.get("port")), s(se.get("username")), self.remote, self.local]).to_string()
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

/// "a/b/c.txt" -> its path inside `root`, every part named so that it fits
/// this computer. None: there is no such name.
fn local_path(root: &Path, rel: &str, rules: &Rules) -> Option<PathBuf> {
    let mut p = root.to_path_buf();
    for part in rel.split('/') {
        p.push(rules.name(part)?);
    }
    Some(p)
}

fn stamp() -> String {
    chrono::Local::now().format("%Y-%m-%d %H%M%S").to_string()
}

/// "report.md" -> "report (local 2026-12-03 140501).md", never a name in use.
fn backup_name(p: &Path) -> PathBuf {
    let stem = p.file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
    let ext = p.extension().map(|x| format!(".{}", x.to_string_lossy())).unwrap_or_default();
    let at = stamp();
    (1..)
        .map(|n| p.with_file_name(if n == 1 { format!("{stem} (local {at}){ext}") } else { format!("{stem} (local {at} {n}){ext}") }))
        .find(|b| b.symlink_metadata().is_err())
        .expect("a free name")
}

/// The remote folder with everything in it.
#[derive(Default)]
struct Listing {
    files: HashMap<String, Seen>,
    dirs: Vec<String>,
    /// There, but not copied: links, devices, and names the job skips.
    others: HashSet<String>,
    /// Folders that could not be read: nobody knows what is in them.
    unread: Vec<String>,
}

impl Listing {
    fn is_unread(&self, rel: &str) -> bool {
        self.unread.iter().any(|d| rel.strip_prefix(d.as_str()).is_some_and(|r| r.starts_with('/')))
    }

    /// The file or a folder it was in is still there as something else.
    fn is_other(&self, rel: &str) -> bool {
        rel.match_indices('/').map(|(i, _)| &rel[..i]).chain([rel]).any(|p| self.others.contains(p))
    }
}

/// Remote folder listing, recursively: relative path -> size / mtime of every file.
async fn scan(sftp: &SftpSession, job: &Job, root: &str) -> Result<Listing> {
    use russh_sftp::{client::error::Error, protocol::StatusCode};
    let mut out = Listing::default();
    let mut queue = vec![String::new()];
    while let Some(rel) = queue.pop() {
        let path = remote_path(root, &rel);
        let entries = match sftp.read_dir(names::to_bytes(&path)).await {
            Ok(e) => e,
            Err(e) if rel.is_empty() => bail!("{path}: {e}"),
            // Deleted in the meantime.
            Err(Error::Status(st)) if st.status_code == StatusCode::NoSuchFile => continue,
            Err(Error::Status(_)) => {
                out.unread.push(rel);
                continue;
            }
            // The connection, not the folder.
            Err(e) => bail!("{path}: {e}"),
        };
        for e in entries {
            let name = names::from_bytes(e.file_name().as_bytes());
            let m = e.metadata();
            let kind = m.permissions.unwrap_or(0) & S_IFMT;
            let skip = job.excluded(&name);
            let child = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            if skip {
                out.others.insert(child);
            } else if kind == S_IFDIR {
                out.dirs.push(child.clone());
                queue.push(child);
            } else if kind == S_IFREG {
                out.files.insert(child, Seen { size: m.size.unwrap_or(0), mtime: m.mtime.unwrap_or(0) as u64 });
            } else {
                out.others.insert(child);
            }
            if out.files.len() + out.dirs.len() > MAX_ENTRIES {
                bail!("More than {MAX_ENTRIES} files and folders - choose a smaller folder or exclude some");
            }
        }
    }
    out.dirs.sort();
    Ok(out)
}

fn remote_path(root: &str, rel: &str) -> String {
    if rel.is_empty() {
        root.to_string()
    } else {
        format!("{}/{rel}", root.trim_end_matches('/'))
    }
}

/// Gone again unless it became the real file.
struct Part(PathBuf);

impl Drop for Part {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Downloads next to `local`, with the time of the file on the server.
async fn fetch(sftp: &SftpSession, remote: &str, local: &Path, seen: Seen) -> Result<Part> {
    if let Some(dir) = local.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let mut part = local.as_os_str().to_owned();
    part.push(PART);
    let part = Part(part.into());
    let mut src = sftp.open(names::to_bytes(remote)).await.map_err(|e| anyhow!("{e}"))?;
    let mut dst = tokio::fs::File::create(&part.0).await?;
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
    Ok(part)
}

fn same_content(a: &Path, b: &Path) -> bool {
    let compare = || -> std::io::Result<bool> {
        let (a, b) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
        if a.metadata()?.len() != b.metadata()?.len() {
            return Ok(false);
        }
        let (mut a, mut b) = (std::io::BufReader::with_capacity(1 << 16, a), std::io::BufReader::with_capacity(1 << 16, b));
        loop {
            let (x, y) = (a.fill_buf()?, b.fill_buf()?);
            let n = x.len().min(y.len());
            if n == 0 {
                return Ok(x.len() == y.len());
            }
            if x[..n] != y[..n] {
                return Ok(false);
            }
            a.consume(n);
            b.consume(n);
        }
    };
    compare().unwrap_or(false)
}

/// Puts a finished download in its place. What is there and did not come from
/// the server (`known`: what did) is kept under another name, which is
/// returned; when that fails, the file stays and the download is dropped.
fn place(part: Part, local: &Path, known: Option<Seen>) -> Result<Option<String>> {
    let mut kept = None;
    // As it is now: it may have been edited while the download ran.
    let cur = local_seen(local);
    if cur.is_some() && cur != known && !same_content(&part.0, local) {
        let b = backup_name(local);
        std::fs::rename(local, &b).map_err(|e| anyhow!("changed on this computer and in use, left as it is ({e})"))?;
        kept = Some(b.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
    }
    crate::util::rename_retry(&part.0, local)?;
    Ok(kept)
}

/// What one pass did.
#[derive(Default, Debug)]
pub struct Pass {
    pub downloaded: Vec<String>,
    pub deleted: Vec<String>,
    pub kept_local: Vec<String>,
    pub errors: Vec<String>,
    /// Files still being written on the server: look again soon.
    pub settling: bool,
    /// Files gone on the server that wait for the user's word.
    pub ask_delete: usize,
}

/// A file that was downloaded, as it was there and as it is here.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Copied {
    there: Seen,
    here: Seen,
}

/// What a job downloaded: relative path -> [`Copied`].
#[derive(Default)]
struct Record {
    files: HashMap<String, Copied>,
    /// Session and folders the record is about.
    of: String,
    /// Written by an older version, which did not note that.
    old: bool,
}

impl Record {
    /// A record of other folders says nothing about these: starts empty then.
    fn load(file: &Path, of: &str) -> Record {
        let n = |v: &Value, i: usize| v.get(i).and_then(|x| x.as_u64());
        let empty = Record { files: HashMap::new(), of: of.to_string(), old: false };
        let Some(Value::Object(mut m)) = crate::util::read_json(file) else { return empty };
        if let Some(was) = m.get("of").and_then(|x| x.as_str()) {
            if was != of {
                return empty;
            }
            let Some(Value::Object(files)) = m.remove("files") else { return empty };
            let files = files.into_iter().filter_map(|(k, v)| Some((k, Copied { there: Seen { size: n(&v, 0)?, mtime: n(&v, 1)? }, here: Seen { size: n(&v, 2)?, mtime: n(&v, 3)? } }))).collect();
            return Record { files, ..empty };
        }
        let files = m.into_iter().filter_map(|(k, v)| Some((k, Seen { size: n(&v, 0)?, mtime: n(&v, 1)? }))).map(|(k, s)| (k, Copied { there: s, here: s })).collect();
        Record { files, old: true, ..empty }
    }

    fn save(&self, file: &Path) {
        let files: serde_json::Map<String, Value> = self.files.iter().map(|(k, c)| (k.clone(), json!([c.there.size, c.there.mtime, c.here.size, c.here.mtime]))).collect();
        if let Err(e) = crate::util::write_json(file, &json!({ "of": self.of, "files": files })) {
            eprintln!("[vytty] sync record: {e}");
        }
    }
}

/// Between two passes of a running job.
#[derive(Default)]
struct Memory {
    before: HashMap<String, Seen>,
    /// Since when a file has been changing on the server.
    changing: HashMap<String, Instant>,
    /// Files that failed: how often, and when to try again.
    failed: HashMap<String, (u32, Instant)>,
    /// The user's answer to deleting many files: Some(true) = delete them.
    allow_delete: Option<bool>,
}

impl Memory {
    fn failed(&mut self, rel: &str) {
        let n = self.failed.get(rel).map(|x| x.0).unwrap_or(0) + 1;
        self.failed.insert(rel.to_string(), (n, Instant::now() + Duration::from_secs((5u64 << n.min(7)).min(300))));
    }

    /// When the next failed file is due.
    fn next_try(&self) -> Option<Duration> {
        self.failed.values().map(|x| x.1.saturating_duration_since(Instant::now())).min()
    }
}

/// Many files gone at once is more often a disk that is not mounted or a
/// folder that was renamed than something the user wants to happen here too.
fn too_many(gone: usize, known: usize, listing: &Listing) -> bool {
    (gone >= 10 && gone * 2 > known) || (gone >= 2 && gone == known && listing.files.is_empty())
}

/// One pass: brings the local folder up to date with `now` (the remote
/// listing), given what was downloaded so far.
async fn apply(sftp: &SftpSession, job: &Job, root: &str, now: &Listing, record: &mut Record, record_file: &Path, mem: &mut Memory) -> Pass {
    let rules = &Rules::HERE;
    let mut pass = Pass::default();
    let _ = tokio::fs::create_dir_all(&job.local).await;

    // Gone on the server. First, so that a new file can take the place of a folder.
    let mut gone: Vec<(String, Copied)> = record.files.iter().filter(|(rel, _)| !now.files.contains_key(*rel) && !now.is_unread(rel)).map(|(k, v)| (k.clone(), *v)).collect();
    gone.sort_by(|a, b| a.0.cmp(&b.0));
    let known = record.files.len();
    let mut delete = vec![];
    for (rel, was) in gone {
        // Skipped from now on, or a link there: no longer ours, and not deleted either.
        let ours = !record.old && !now.is_other(&rel) && !rel.split('/').any(|n| job.excluded(n));
        let local = local_path(&job.local, &rel, rules).filter(|p| ours && job.mirror_deletes && local_seen(p) == Some(was.here));
        match local {
            Some(local) => delete.push((rel, local)),
            None => {
                record.files.remove(&rel);
            }
        }
    }
    let answer = if too_many(delete.len(), known, now) { mem.allow_delete.take() } else { Some(true) };
    match answer {
        None => pass.ask_delete = delete.len(),
        Some(yes) => {
            for (rel, local) in delete {
                // Only a file that is still exactly what was downloaded.
                if yes && std::fs::remove_file(&local).is_err() {
                    continue;
                }
                record.files.remove(&rel);
                if !yes {
                    continue;
                }
                pass.deleted.push(rel);
                let mut dir = local.parent();
                while let Some(d) = dir.filter(|d| *d != job.local.as_path() && d.starts_with(&job.local)) {
                    if std::fs::remove_dir(d).is_err() {
                        break;
                    }
                    dir = d.parent();
                }
            }
        }
    }
    record.old = false;

    for d in &now.dirs {
        if let Some(p) = local_path(&job.local, d, rules) {
            let _ = tokio::fs::create_dir_all(p).await;
        }
    }
    let mut todo: Vec<(&String, &Seen)> = now.files.iter().collect();
    todo.sort_by_key(|(rel, _)| rel.as_str());
    let mut taken: HashMap<String, &str> = HashMap::new();
    let mut saved = Instant::now();
    for (rel, seen) in todo {
        let shown = names::shown(rel);
        let Some(local) = local_path(&job.local, rel, rules) else {
            pass.errors.push(format!("{shown}: not a file name"));
            continue;
        };
        // "Makefile" and "makefile" are one file on Windows: the first one it is.
        if let Some(other) = taken.insert(rules.key(&local.to_string_lossy()), rel) {
            pass.errors.push(format!("{shown}: has the same name here as {}", names::shown(other)));
            taken.insert(rules.key(&local.to_string_lossy()), other);
            continue;
        }
        let cur = local_seen(&local);
        let known = record.files.get(rel).copied();
        if known.is_some_and(|k| k.there == *seen && cur == Some(k.here)) {
            mem.changing.remove(rel);
            continue;
        }
        if known.is_none() && cur == Some(*seen) {
            record.files.insert(rel.clone(), Copied { there: *seen, here: *seen });
            continue;
        }
        if mem.failed.get(rel).is_some_and(|f| f.1 > Instant::now()) {
            pass.errors.push(format!("{shown}: could not be copied, trying again later"));
            continue;
        }
        // Still being written on the server: it changed since the last look. A
        // moment later then - but a log that never rests is copied now and then.
        if mem.before.get(rel).is_some_and(|b| b != seen) && seen.mtime + 2 > now_secs() {
            let since = *mem.changing.entry(rel.clone()).or_insert_with(Instant::now);
            if since.elapsed() < SETTLE {
                pass.settling = true;
                continue;
            }
        }
        mem.changing.remove(rel);
        let res = async {
            // An empty folder may go, one with files in it stays.
            if local.is_dir() && std::fs::remove_dir(&local).is_err() {
                bail!("there is a folder of that name here");
            }
            let part = fetch(sftp, &remote_path(root, rel), &local, *seen).await?;
            place(part, &local, known.map(|k| k.here))
        };
        match res.await {
            Ok(kept) => {
                mem.failed.remove(rel);
                pass.kept_local.extend(kept);
                record.files.insert(rel.clone(), Copied { there: *seen, here: local_seen(&local).unwrap_or(*seen) });
                pass.downloaded.push(shown);
            }
            Err(e) => {
                mem.failed(rel);
                pass.errors.push(format!("{shown}: {e}"));
            }
        }
        // A pause or a crash in a long first pass must not forget what is done.
        if saved.elapsed() > Duration::from_secs(2) {
            record.save(record_file);
            saved = Instant::now();
        }
    }
    mem.failed.retain(|rel, _| now.files.contains_key(rel));
    mem.changing.retain(|rel, _| now.files.contains_key(rel));
    mem.before = now.files.clone();
    pass
}

/// The user did not answer what the login needs.
#[derive(Debug)]
struct NotLoggedIn;

impl std::fmt::Display for NotLoggedIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Waiting for the login")
    }
}

impl std::error::Error for NotLoggedIn {}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn sh_quote(p: &str) -> String {
    format!("'{}'", p.replace('\'', "'\\''"))
}

/// One of the folders is the other one or inside it.
fn overlap(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| PathBuf::from(Rules::HERE.key(&p.components().collect::<PathBuf>().to_string_lossy()));
    let (a, b) = (norm(a), norm(b));
    a.starts_with(&b) || b.starts_with(&a)
}

/// A running job: its task and its folder here.
pub(crate) struct Running {
    task: tokio::task::AbortHandle,
    local: PathBuf,
}

impl Running {
    pub(crate) fn abort(&self) {
        self.task.abort();
    }
}

impl Manager {
    fn sync_emit(&self, id: &str, st: Value) {
        self.syncs_state.lock().unwrap().insert(id.to_string(), st.clone());
        self.ui.emit(Event::SyncStatus { id: id.to_string(), s: st });
    }

    /// Starts (or restarts) a sync job.
    pub fn sync_start(self: &Arc<Self>, v: &Value) -> Result<()> {
        let job = Job::from_value(v)?;
        // Two jobs in one folder would replace each other's files for ever.
        if self.syncs.lock().unwrap().iter().any(|(id, r)| *id != job.id && overlap(&r.local, &job.local)) {
            bail!("Another folder sync already uses {}", job.local.display());
        }
        self.sync_stop(&job.id);
        let me = self.clone();
        let (id, local) = (job.id.clone(), job.local.clone());
        let task = tokio::spawn(async move { me.sync_loop(job).await });
        self.syncs.lock().unwrap().insert(id, Running { task: task.abort_handle(), local });
        Ok(())
    }

    pub fn sync_stop(&self, id: &str) {
        if let Some(r) = self.syncs.lock().unwrap().remove(id) {
            r.abort();
        }
        self.sync_answers.lock().unwrap().remove(id);
        self.close(&format!("sync:{id}"));
        if self.syncs_state.lock().unwrap().remove(id).is_some() {
            self.ui.emit(Event::SyncStatus { id: id.to_string(), s: json!({ "state": "stopped", "message": "Stopped" }) });
        }
    }

    /// The answer to "delete these files here too?".
    pub fn sync_answer(&self, id: &str, delete: bool) {
        self.sync_answers.lock().unwrap().insert(id.to_string(), delete);
        self.sync_wake.notify_waiters();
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
                // Asking again and again helps nobody: the user logs in when they want to.
                Err(e) if e.is::<NotLoggedIn>() => {
                    self.logger.event(&format!("sync job {}", job.id), crate::logger::Level::Warn, &format!("Folder sync of {} waits: {e}", job.remote));
                    self.sync_emit(&job.id, json!({ "state": "login", "message": e.to_string(), "files": total, "last": last }));
                    return;
                }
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
        let conn = self.get(&cid).ok_or_else(|| anyhow!("Could not connect"))?;
        while conn.ssh.lock().unwrap().is_none() {
            if conn.is_closed() {
                if conn.unanswered.load(Ordering::SeqCst) {
                    return Err(NotLoggedIn.into());
                }
                bail!("{}", conn.failed.lock().unwrap().clone().unwrap_or_else(|| "Could not connect".into()));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let sftp = sftp::session(&conn).await?;
        let mut root = job.remote.clone();
        if root == "~" || root.starts_with("~/") {
            let home = names::from_bytes(sftp.canonicalize(".").await.map_err(|e| anyhow!("{e}"))?.as_bytes());
            root = format!("{}{}", home.trim_end_matches('/'), &root[1..]);
        }
        let root = names::from_bytes(sftp.canonicalize(names::to_bytes(&root)).await.map_err(|e| anyhow!("{root}: {e}"))?.as_bytes());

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
                if ch.exec(true, names::to_bytes(&cmd)).await.is_err() {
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
        let record_file = self.sync_record_file(&job.id);
        let mut record = Record::load(&record_file, &job.subject());
        let mut mem = Memory::default();
        let mut told = String::new();
        loop {
            if conn.is_closed() {
                return Ok(());
            }
            let now = scan(&sftp, job, &root).await?;
            if let Some(a) = self.sync_answers.lock().unwrap().remove(&job.id) {
                mem.allow_delete = Some(a);
            }
            let known = record.files.len();
            let pass = apply(&sftp, job, &root, &now, &mut record, &record_file, &mut mem).await;
            // An answer counts for the question it was given to.
            mem.allow_delete = None;
            let changed = !pass.downloaded.is_empty() || !pass.deleted.is_empty() || !pass.kept_local.is_empty();
            if changed || told.is_empty() || record.files.len() != known {
                record.save(&record_file);
            }
            if conn.is_closed() {
                return Ok(());
            }
            *total += pass.downloaded.len() as u64;
            if let Some(l) = pass.downloaded.last() {
                *last = l.clone();
            }
            let how = if inotify { "instant (inotify)" } else { "every 2 s" };
            let more = |n: usize| if n > 1 { format!(" (and {} more)", n - 1) } else { String::new() };
            let (state, message) = match pass.errors.first().map(|e| (e.clone(), pass.errors.len())) {
                _ if pass.ask_delete > 0 => ("question", format!("{} files are gone on the server", pass.ask_delete)),
                Some((e, n)) => ("warning", format!("{e}{}", more(n))),
                None if !now.unread.is_empty() => ("warning", format!("{}: cannot be read{}", names::shown(&now.unread[0]), more(now.unread.len()))),
                None => ("watching", format!("Up to date - watching {how}")),
            };
            if changed || told != message {
                self.sync_emit(&job.id, json!({
                    "state": state, "message": message, "files": *total, "last": last, "root": root,
                    "downloaded": pass.downloaded, "deleted": pass.deleted, "keptLocal": pass.kept_local, "errors": pass.errors, "askDelete": pass.ask_delete,
                }));
                told = message;
            }
            // Wait for a change (then a moment for the writer to finish), or the next scan.
            let poll = Duration::from_secs(if inotify { 30 } else { 2 });
            let wait = if pass.settling { Duration::from_millis(1500) } else { mem.next_try().map_or(poll, |t| t.clamp(Duration::from_secs(1), poll)) };
            tokio::select! {
                r = rx.recv(), if inotify => {
                    if r.is_none() { inotify = false; }
                    tokio::time::sleep(Duration::from_millis(400)).await;
                    while rx.try_recv().is_ok() {}
                }
                _ = self.sync_wake.notified() => {}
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
        let windows = Rules { windows: true, case_blind: true };
        for r in [&windows, &Rules::HERE] {
            assert_eq!(local_path(root, "a/b.txt", r), Some(root.join("a").join("b.txt")));
            assert_eq!(local_path(root, "../etc/passwd", r), None);
            assert_eq!(local_path(root, "a/../../x", r), None);
            assert_eq!(local_path(root, "a//x", r), None);
        }
        assert_eq!(local_path(root, "a\\b", &windows), Some(root.join("a_b")));
        assert_eq!(local_path(root, "logs/10:30/nul", &windows), Some(root.join("logs/10_30/_nul")));
        let b = backup_name(Path::new("/d/report.md"));
        let n = b.file_name().unwrap().to_string_lossy().to_string();
        assert!(n.starts_with("report (local ") && n.ends_with(").md"), "{n}");
    }

    #[test]
    fn records_belong_to_their_folders() {
        let dir = std::env::temp_dir().join(format!("vytty-record-{}", crate::util::uid()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("job.json");
        let (a, b) = (Seen { size: 1, mtime: 2 }, Seen { size: 1, mtime: 4 });
        Record { files: [("x".to_string(), Copied { there: a, here: b })].into(), of: "one".into(), old: false }.save(&f);
        let r = Record::load(&f, "one");
        assert_eq!((r.files["x"], r.old), (Copied { there: a, here: b }, false));
        assert!(Record::load(&f, "two").files.is_empty());
        // As versions before 0.20 wrote it.
        std::fs::write(&f, r#"{"x":[1,2]}"#).unwrap();
        let r = Record::load(&f, "one");
        assert_eq!((r.files["x"], r.old), (Copied { there: a, here: a }, true));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn own_files_are_kept() {
        let dir = std::env::temp_dir().join(format!("vytty-place-{}", crate::util::uid()));
        std::fs::create_dir_all(&dir).unwrap();
        let local = dir.join("README.md");
        let part = |text: &str| {
            let p = dir.join("README.md.vytty-part");
            std::fs::write(&p, text).unwrap();
            Part(p)
        };
        // Never downloaded, other content: kept.
        std::fs::write(&local, "mine").unwrap();
        let kept = place(part("theirs"), &local, None).unwrap().unwrap();
        assert_eq!((std::fs::read_to_string(dir.join(&kept)).unwrap(), std::fs::read_to_string(&local).unwrap()), ("mine".into(), "theirs".into()));
        // The same content, or what was downloaded: no copy.
        assert_eq!(place(part("theirs"), &local, None).unwrap(), None);
        assert_eq!(place(part("theirs 2"), &local, local_seen(&local)).unwrap(), None);
        // Twice in a second: both are kept.
        std::fs::write(&local, "mine 2").unwrap();
        let again = place(part("theirs 3"), &local, None).unwrap().unwrap();
        assert_ne!(again, kept);
        assert!(!dir.join("README.md.vytty-part").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn emptied_folders_ask_first() {
        let full = |n: usize| Listing { files: (0..n).map(|i| (i.to_string(), Seen { size: 0, mtime: 0 })).collect(), ..Default::default() };
        assert!(too_many(40, 40, &full(0)) && too_many(2, 2, &full(0)) && too_many(11, 20, &full(9)));
        assert!(!too_many(1, 1, &full(0)) && !too_many(9, 12, &full(3)) && !too_many(10, 40, &full(30)));
        let l = Listing { others: ["a/link".to_string()].into(), unread: vec!["b/c".into()], ..Default::default() };
        assert!(l.is_other("a/link") && l.is_other("a/link/x") && !l.is_other("a/linked"));
        assert!(l.is_unread("b/c/d") && !l.is_unread("b/cd"));
        assert!(overlap(Path::new("/a/b"), Path::new("/a/b/")) && overlap(Path::new("/a"), Path::new("/a/b")) && !overlap(Path::new("/a/b"), Path::new("/a/bc")));
    }
}
