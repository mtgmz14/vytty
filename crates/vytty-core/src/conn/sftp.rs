//! SFTP on a connected SSH session: listing, transfers with progress (single
//! files and whole folders), rename / delete, and the temporary copies used
//! to drag files out of the window.
use super::{Conn, Manager};
use crate::events::Event;
use crate::logger::Level;
use crate::names;
use crate::util::{s, truthy};
use anyhow::{anyhow, bail, Result};
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::SftpString;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const S_IFMT: u32 = 0o170000;
const S_IFDIR: u32 = 0o040000;
const S_IFLNK: u32 = 0o120000;
const S_IFREG: u32 = 0o100000;

/// Ending of a file that is still being downloaded.
pub const PART: &str = ".vytty-part";
/// Files fetched before a drag starts, all together.
pub const DRAG_LIMIT: u64 = 64 << 20;
pub const CANCELLED: &str = "Cancelled";

pub async fn session(conn: &Arc<Conn>) -> Result<Arc<SftpSession>> {
    let mut g = conn.sftp.lock().await;
    if let Some(s) = g.as_ref() {
        return Ok(s.clone());
    }
    let client = conn.ssh.lock().unwrap().clone().ok_or_else(|| anyhow!("SFTP is available for connected SSH sessions only"))?;
    // Events log only: SFTP starts while the shell runs.
    let sftp = match open(&client).await {
        Ok(s) => {
            conn.ev.quiet(Level::Info, "SFTP subsystem started");
            Arc::new(s)
        }
        Err(e) => {
            conn.ev.quiet(Level::Error, format!("SFTP subsystem failed: {}", super::ssh::error_text(&e)));
            return Err(e);
        }
    };
    *g = Some(sftp.clone());
    Ok(sftp)
}

/// The next operation starts a new session.
async fn forget_session(conn: &Conn, sftp: &Arc<SftpSession>) {
    let mut g = conn.sftp.lock().await;
    if g.as_ref().is_some_and(|s| Arc::ptr_eq(s, sftp)) {
        *g = None;
    }
}

async fn open(client: &super::ssh::Client) -> Result<SftpSession> {
    let mut ch = client.handle.channel_open_session().await?;
    ch.request_subsystem(true, "sftp").await?;
    // A server without SFTP (network gear, a locked down account) says no -
    // or nothing at all: do not wait forever.
    loop {
        match tokio::time::timeout(Duration::from_secs(15), ch.wait()).await {
            Ok(Some(russh::ChannelMsg::Success)) => break,
            Ok(Some(russh::ChannelMsg::Failure)) => bail!("The server does not offer SFTP"),
            Ok(Some(_)) => continue,
            Ok(None) => bail!("The server closed the SFTP channel"),
            Err(_) => bail!("The server did not answer the SFTP request"),
        }
    }
    let cfg = russh_sftp::client::Config { max_concurrent_reads: 32, max_concurrent_writes: 32, request_timeout_secs: 60, ..Default::default() };
    tokio::time::timeout(Duration::from_secs(20), SftpSession::new_with_config(ch.into_stream(), cfg))
        .await
        .map_err(|_| anyhow!("SFTP: the server did not answer"))?
        .map_err(|e| anyhow!("SFTP: {e}"))
}

/// Runs in `/bin/sh` on the server (no single quotes inside). The exec
/// channel and the terminal's shell are both children of the same sshd
/// process, so the shell is the sibling whose stdin is a terminal. Its folder
/// is taken, in this order, from tmux (the active pane, when a tmux client
/// runs on that terminal), the terminal's foreground process (a nested shell)
/// and the shell itself. Output: "VYTTYCWD:<path>" (shell rc files may print
/// other lines before it).
pub const CWD_SCRIPT: &str = r##"P=$PPID
for c in $(cat /proc/$P/task/*/children 2>/dev/null; pgrep -P $P 2>/dev/null); do
  t=$(readlink /proc/$c/fd/0 2>/dev/null)
  case "$t" in /dev/pts/*|/dev/tty*) ;; *) continue ;; esac
  d=""
  if command -v tmux >/dev/null 2>&1; then d=$(tmux display-message -p -c "$t" "#{pane_current_path}" 2>/dev/null); fi
  if [ -z "$d" ]; then s=$(cat /proc/$c/stat 2>/dev/null); s=${s##*) }; set -- $s; [ -n "$6" ] && d=$(readlink /proc/$6/cwd 2>/dev/null); fi
  [ -z "$d" ] && d=$(readlink /proc/$c/cwd 2>/dev/null)
  echo "VYTTYCWD:$d"
  exit 0
done
echo VYTTYCWD:"##;

pub fn parse_cwd(out: &str) -> Option<String> {
    let line = out.lines().rev().find_map(|l| l.trim_end_matches('\r').strip_prefix("VYTTYCWD:"))?;
    let p = line.trim_end();
    p.starts_with('/').then(|| p.to_string())
}

fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// A path from the window (see names.rs) as the server knows it.
fn wire(p: &str) -> SftpString {
    names::to_bytes(p).into()
}

/// The last part of a path on this computer.
fn local_base(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

fn err(e: russh_sftp::client::error::Error) -> anyhow::Error {
    use russh_sftp::client::error::Error;
    match &e {
        // "Failure: Failure" says it twice.
        Error::Status(st) if st.error_message.trim().is_empty() || st.error_message.eq_ignore_ascii_case(&st.status_code.to_string()) => anyhow!("{}", st.status_code),
        _ => anyhow!("{e}"),
    }
}

/// Nothing more will work on this SFTP session: its process on the server ended.
fn session_gone(e: &anyhow::Error) -> bool {
    let t = e.to_string();
    ["session closed", "SendError", "RecvError", "channel closed"].iter().any(|x| t.contains(x))
}

/// Going on with the next file makes no sense.
fn hopeless(e: &anyhow::Error) -> bool {
    session_gone(e) || e.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::StorageFull) || e.is::<TooLarge>()
}

#[derive(Debug)]
struct TooLarge;

impl std::fmt::Display for TooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Too large to fetch before the drag")
    }
}

impl std::error::Error for TooLarge {}

/// Being downloaded: gone again unless the download is finished.
struct Part(PathBuf);

impl Part {
    fn of(local: &Path) -> Part {
        let mut p = local.as_os_str().to_owned();
        p.push(PART);
        Part(p.into())
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Being uploaded: gone again on the server unless it became the real file.
struct RemotePart {
    sftp: Arc<SftpSession>,
    path: String,
    done: bool,
}

impl Drop for RemotePart {
    fn drop(&mut self) {
        if let (false, Ok(rt)) = (self.done, tokio::runtime::Handle::try_current()) {
            let (sftp, path) = (self.sftp.clone(), wire(&self.path));
            rt.spawn(async move { sftp.remove_file(path).await });
        }
    }
}

/// What to do with a file that is in the way.
#[derive(Clone, Copy, PartialEq)]
enum Taken {
    Ask,
    Replace,
    Skip,
    Both,
}

/// One download or upload of any number of files and folders.
struct Transfer<'a> {
    mgr: &'a Manager,
    id: &'a str,
    sftp: &'a Arc<SftpSession>,
    taken: Taken,
    /// Files the user chose not to replace.
    kept: u64,
    /// Dragged out: empty files of these names are waiting for the content.
    placeholders: bool,
    op: &'static str,
    /// Bytes to read at most, all files together.
    limit: Option<u64>,
    bytes: u64,
    files: u64,
    /// What was left out, and why.
    skipped: Vec<String>,
    last: Instant,
}

impl<'a> Transfer<'a> {
    fn new(mgr: &'a Manager, id: &'a str, sftp: &'a Arc<SftpSession>, op: &'static str) -> Self {
        Transfer { mgr, id, sftp, taken: Taken::Ask, kept: 0, placeholders: false, op, limit: None, bytes: 0, files: 0, skipped: vec![], last: Instant::now() }
    }

    fn report(&mut self, name: &str, done: u64, total: u64, force: bool) {
        if force || self.last.elapsed() > Duration::from_millis(150) {
            self.last = Instant::now();
            self.mgr.ui.emit(Event::SftpProgress { id: self.id.into(), p: json!({ "name": name, "transferred": done, "total": total.max(done), "op": self.op, "files": self.files }) });
        }
    }

    /// Notes what could not be transferred; an error that ends everything is passed on.
    fn skip(&mut self, path: &str, e: anyhow::Error) -> Result<()> {
        if hopeless(&e) {
            return Err(e);
        }
        self.skipped.push(format!("{}: {e}", names::shown(path)));
        Ok(())
    }

    fn result(self) -> Value {
        json!({ "files": self.files, "skipped": self.skipped, "kept": self.kept })
    }

    /// `target` is there already: what now? Cancelling ends the transfer.
    async fn taken(&mut self, target: &str) -> Result<Taken> {
        if self.taken != Taken::Ask {
            return Ok(self.taken);
        }
        let a = self.mgr.ui.ask(self.id, "exists", json!({ "op": self.op, "target": target })).await.ok_or_else(|| anyhow!(CANCELLED))?;
        let choice = match s(a.get("choice")).as_str() {
            "replace" => Taken::Replace,
            "both" => Taken::Both,
            "skip" => Taken::Skip,
            _ => bail!(CANCELLED),
        };
        if truthy(a.get("all")) {
            self.taken = choice;
        }
        Ok(choice)
    }

    /// Where to save what should become `local`. None: not at all.
    async fn local_place(&mut self, remote: &str, local: &Path) -> Result<Option<PathBuf>> {
        let Ok(m) = std::fs::symlink_metadata(local) else { return Ok(Some(local.to_path_buf())) };
        if m.is_dir() {
            self.skip(remote, anyhow!("a folder with this name is there already"))?;
            return Ok(None);
        }
        if self.placeholders && m.is_file() && m.len() == 0 {
            return Ok(Some(local.to_path_buf()));
        }
        Ok(match self.taken(&local.to_string_lossy()).await? {
            Taken::Skip => {
                self.kept += 1;
                None
            }
            Taken::Both => (1..10_000).map(|n| local.with_file_name(names::numbered(&local_base(local), n))).find(|p| std::fs::symlink_metadata(p).is_err()),
            _ => Some(local.to_path_buf()),
        })
    }

    /// The same for a file on the server; the bool: it replaces the one there.
    async fn remote_place(&mut self, local: &Path, remote: String) -> Result<Option<(String, bool)>> {
        let Ok(m) = self.sftp.metadata(wire(&remote)).await else { return Ok(Some((remote, false))) };
        if is_dir_mode(m.permissions) {
            self.skip(&local.to_string_lossy(), anyhow!("a folder with this name is on the server already"))?;
            return Ok(None);
        }
        Ok(match self.taken(&names::shown(&remote)).await? {
            Taken::Skip => {
                self.kept += 1;
                None
            }
            Taken::Both => {
                let (dir, name) = remote.rsplit_once('/').unwrap_or((".", &remote));
                let mut n = 1;
                loop {
                    let other = join(if dir.is_empty() { "/" } else { dir }, &names::numbered(name, n));
                    if self.sftp.symlink_metadata(wire(&other)).await.is_err() {
                        break Some((other, false));
                    }
                    n += 1;
                }
            }
            _ => Some((remote, true)),
        })
    }

    async fn download(&mut self, remote: &str, local: &Path) -> Result<()> {
        let meta = self.sftp.metadata(wire(remote)).await.map_err(err)?;
        // A named pipe never answers and a device never ends.
        if !matches!(meta.permissions.unwrap_or(0) & S_IFMT, 0 | S_IFREG) {
            bail!("not a regular file");
        }
        let total = meta.size.unwrap_or(0);
        let mut src = self.sftp.open(wire(remote)).await.map_err(err)?;
        let part = Part::of(local);
        let mut dst = tokio::fs::File::create(&part.0).await?;
        let name = names::shown(names::base(remote));
        let mut buf = vec![0u8; 1 << 20];
        let mut done = 0u64;
        self.report(&name, 0, total, true);
        loop {
            let n = src.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            self.bytes += n as u64;
            if self.limit.is_some_and(|l| self.bytes > l) {
                return Err(TooLarge.into());
            }
            dst.write_all(&buf[..n]).await?;
            done += n as u64;
            self.report(&name, done, total, false);
        }
        dst.flush().await?;
        drop(dst.into_std().await);
        crate::util::rename_retry(&part.0, local)?;
        self.files += 1;
        self.report(&name, done, done, true);
        Ok(())
    }

    /// `replace`: there is a file of this name. An upload that is interrupted
    /// must not leave half a file, so it gets its name when it is complete.
    async fn upload(&mut self, local: &Path, remote: &str, replace: bool) -> Result<()> {
        // A link stays a link: the file it leads to is replaced.
        let target = match replace {
            true => self.sftp.canonicalize(wire(remote)).await.map(|p| names::from_bytes(p.as_bytes())).unwrap_or_else(|_| remote.to_string()),
            false => remote.to_string(),
        };
        if let Some((mut part, dst)) = self.start_part(&target, replace).await {
            self.send(local, dst).await?;
            if self.finish_part(&part.path, &target, replace).await? {
                part.done = true;
                self.files += 1;
                return Ok(());
            }
        }
        // Straight into the file: its folder takes no new files, or the new
        // file would belong to someone else.
        let dst = self.sftp.create(wire(&target)).await.map_err(err)?;
        self.send(local, dst).await?;
        self.files += 1;
        Ok(())
    }

    /// A new file next to the target, as readable as the one it replaces. None:
    /// that is not possible here.
    async fn start_part(&self, target: &str, replace: bool) -> Option<(RemotePart, russh_sftp::client::fs::File)> {
        let old = if replace { Some(self.sftp.metadata(wire(target)).await.ok()?) } else { None };
        let path = format!("{target}{PART}");
        let dst = self.sftp.create(wire(&path)).await.ok()?;
        let part = RemotePart { sftp: self.sftp.clone(), path, done: false };
        if let Some(old) = old {
            let new = self.sftp.metadata(wire(&part.path)).await.ok()?;
            if (old.uid, old.gid) != (new.uid, new.gid) {
                return None;
            }
            if let Some(p) = old.permissions.map(|p| p & 0o7777).filter(|p| new.permissions.map(|n| n & 0o7777) != Some(*p)) {
                let mode = russh_sftp::protocol::FileAttributes { permissions: Some(p), ..russh_sftp::protocol::FileAttributes::empty() };
                self.sftp.set_metadata(wire(&part.path), mode).await.ok()?;
            }
        }
        Some((part, dst))
    }

    /// Gives a finished upload its name. False: the server does not do that.
    async fn finish_part(&self, part: &str, target: &str, replace: bool) -> Result<bool> {
        let done = match replace {
            false => self.sftp.rename(wire(part), wire(target)).await.map(|_| true),
            true => match self.sftp.posix_rename(wire(part), wire(target)).await {
                // The older rename does not replace: the old file steps aside,
                // and comes back if the new one cannot take its place.
                Ok(false) => {
                    let aside = format!("{target}{PART}-old");
                    match self.sftp.rename(wire(target), wire(&aside)).await {
                        Ok(()) => match self.sftp.rename(wire(part), wire(target)).await {
                            Ok(()) => {
                                let _ = self.sftp.remove_file(wire(&aside)).await;
                                Ok(true)
                            }
                            Err(e) => {
                                let _ = self.sftp.rename(wire(&aside), wire(target)).await;
                                Err(e)
                            }
                        },
                        Err(e) => Err(e),
                    }
                }
                r => r,
            },
        };
        match done.map_err(err) {
            Err(e) if session_gone(&e) => Err(e),
            r => Ok(r.unwrap_or(false)),
        }
    }

    async fn send(&mut self, local: &Path, mut dst: russh_sftp::client::fs::File) -> Result<()> {
        let mut src = tokio::fs::File::open(local).await?;
        let total = src.metadata().await.map(|m| m.len()).unwrap_or(0);
        let name = local_base(local);
        let mut buf = vec![0u8; 1 << 20];
        let mut done = 0u64;
        self.report(&name, 0, total, true);
        loop {
            let n = src.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            dst.write_all(&buf[..n]).await?;
            done += n as u64;
            self.report(&name, done, total, false);
        }
        dst.shutdown().await?;
        self.report(&name, done, done, true);
        Ok(())
    }

    /// Files and folders into `dir`. One that fails is noted and the rest goes on.
    async fn download_items(&mut self, items: &[Value], dir: &Path) -> Result<Vec<PathBuf>> {
        tokio::fs::create_dir_all(dir).await?;
        let mut out = vec![];
        for (it, name) in items.iter().zip(local_names(items)) {
            let remote = s(it.get("path"));
            let Some(name) = name else {
                self.skip(&remote, anyhow!("not a file name"))?;
                continue;
            };
            let local = dir.join(name);
            // A link to a folder that was chosen itself is meant to be the folder.
            let is_dir = truthy(it.get("isDir")) || (truthy(it.get("isLink")) && self.sftp.metadata(wire(&remote)).await.is_ok_and(|m| is_dir_mode(m.permissions)));
            self.get(&remote, is_dir, &local).await?;
            out.push(local);
        }
        Ok(out)
    }

    fn get<'b>(&'b mut self, remote: &'b str, is_dir: bool, local: &'b Path) -> futures_util::future::BoxFuture<'b, Result<()>> {
        Box::pin(async move {
            if !is_dir {
                let Some(local) = self.local_place(remote, local).await? else { return Ok(()) };
                return match self.download(remote, &local).await {
                    Ok(()) => Ok(()),
                    Err(e) => self.skip(remote, e),
                };
            }
            if let Err(e) = tokio::fs::create_dir_all(local).await {
                return self.skip(remote, e.into());
            }
            let entries = match self.sftp.read_dir(wire(remote)).await {
                Ok(e) => e,
                Err(e) => return self.skip(remote, err(e)),
            };
            let mut children: Vec<(String, u32)> = entries.map(|e| (names::from_bytes(e.file_name().as_bytes()), e.metadata().permissions.unwrap_or(0))).collect();
            children.sort();
            let mut here = names::Folder::new(names::Rules::HERE);
            for (name, mode) in children {
                let path = join(remote, &name);
                let Some(as_name) = here.name(&name) else { continue };
                // Folders behind links are not followed: they may lead back up.
                if mode & S_IFMT == S_IFLNK && self.sftp.metadata(wire(&path)).await.is_ok_and(|m| is_dir_mode(m.permissions)) {
                    self.skip(&path, anyhow!("a link to a folder"))?;
                    continue;
                }
                self.get(&path, mode & S_IFMT == S_IFDIR, &local.join(as_name)).await?;
            }
            Ok(())
        })
    }

    /// `fresh`: the folder was made just now, nothing is in it.
    fn put(&mut self, local: PathBuf, remote_dir: String, fresh: bool) -> futures_util::future::BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            let remote = join(&remote_dir, &local_base(&local));
            let is_dir = match tokio::fs::metadata(&local).await {
                Ok(m) => m.is_dir(),
                Err(e) => return self.skip(&local.to_string_lossy(), e.into()),
            };
            if !is_dir {
                let place = if fresh { Some((remote, false)) } else { self.remote_place(&local, remote).await? };
                let Some((remote, replace)) = place else { return Ok(()) };
                return match self.upload(&local, &remote, replace).await {
                    Ok(()) => Ok(()),
                    Err(e) => self.skip(&local.to_string_lossy(), e),
                };
            }
            let made = self.sftp.create_dir(wire(&remote)).await;
            let fresh = made.is_ok();
            if let Err(e) = made {
                // It may be there already.
                if !self.sftp.metadata(wire(&remote)).await.is_ok_and(|m| is_dir_mode(m.permissions)) {
                    return self.skip(&local.to_string_lossy(), err(e));
                }
            }
            let mut children = vec![];
            match tokio::fs::read_dir(&local).await {
                Ok(mut rd) => {
                    while let Ok(Some(e)) = rd.next_entry().await {
                        children.push(e.path());
                    }
                }
                Err(e) => return self.skip(&local.to_string_lossy(), e.into()),
            }
            children.sort();
            for c in children {
                let link = tokio::fs::symlink_metadata(&c).await.is_ok_and(|m| m.file_type().is_symlink());
                if link && c.is_dir() {
                    self.skip(&c.to_string_lossy(), anyhow!("a link to a folder"))?;
                    continue;
                }
                self.put(c, remote.clone(), fresh).await?;
            }
            Ok(())
        })
    }
}

/// What the items are called here, in the same order; the placeholders of a
/// drag have to match the download that fills them.
pub fn local_names(items: &[Value]) -> Vec<Option<String>> {
    let mut dir = names::Folder::new(names::Rules::HERE);
    items.iter().map(|it| dir.name(names::base(&s(it.get("path"))))).collect()
}

fn is_dir_mode(mode: Option<u32>) -> bool {
    mode.map(|m| m & S_IFMT == S_IFDIR).unwrap_or(false)
}

async fn list(sftp: &SftpSession, path: &str) -> Result<Vec<Value>> {
    let mut out = vec![];
    for e in sftp.read_dir(wire(path)).await.map_err(err)? {
        let m = e.metadata();
        let mode = m.permissions.unwrap_or(0);
        let name = names::from_bytes(e.file_name().as_bytes());
        out.push((
            mode & S_IFMT != S_IFDIR,
            name.to_lowercase(),
            json!({
                "name": name,
                "size": m.size.unwrap_or(0),
                "mtime": m.mtime.map(|t| t as u64 * 1000).unwrap_or(0),
                "isDir": mode & S_IFMT == S_IFDIR,
                "isLink": mode & S_IFMT == S_IFLNK,
                "isFile": matches!(mode & S_IFMT, 0 | S_IFREG),
                "mode": mode,
            }),
        ));
    }
    out.sort_by(|a, b| (a.0, &a.1, a.2["name"].as_str()).cmp(&(b.0, &b.1, b.2["name"].as_str())));
    Ok(out.into_iter().map(|x| x.2).collect())
}

/// Deletes from the inside out; stops at the first thing that cannot be deleted and names it.
fn remove_tree<'a>(sftp: &'a SftpSession, path: String, is_dir: bool, count: &'a mut u64) -> futures_util::future::BoxFuture<'a, Result<()>> {
    Box::pin(async move {
        let failed = |e, count: u64| match count {
            0 => anyhow!("{}: {}", names::shown(&path), err(e)),
            n => anyhow!("{}: {} - {n} file{} already deleted", names::shown(&path), err(e), if n == 1 { " was" } else { "s were" }),
        };
        if is_dir {
            let entries = sftp.read_dir(wire(&path)).await.map_err(|e| failed(e, *count))?;
            for e in entries {
                let child = names::from_bytes(e.file_name().as_bytes());
                remove_tree(sftp, join(&path, &child), is_dir_mode(e.metadata().permissions), count).await?;
            }
            return sftp.remove_dir(wire(&path)).await.map_err(|e| failed(e, *count));
        }
        sftp.remove_file(wire(&path)).await.map_err(|e| failed(e, *count))?;
        *count += 1;
        Ok(())
    })
}

impl Manager {
    /// The folder the user is in, in the terminal of connection `id` (for
    /// "SFTP follows the terminal"). Asked on a separate exec channel, so
    /// nothing shows up in the terminal; see [`CWD_SCRIPT`]. None when the
    /// server cannot tell (not Linux, no /proc, exec not allowed...).
    pub async fn terminal_cwd(self: &Arc<Self>, id: &str) -> Result<Option<String>> {
        let conn = self.get(id).ok_or_else(|| anyhow!("Not connected"))?;
        let client = conn.ssh.lock().unwrap().clone().ok_or_else(|| anyhow!("Not an SSH connection"))?;
        let run = async {
            let mut ch = client.handle.channel_open_session().await?;
            ch.exec(true, format!("exec /bin/sh -c '{CWD_SCRIPT}'")).await?;
            let mut out = Vec::new();
            while let Some(m) = ch.wait().await {
                match m {
                    russh::ChannelMsg::Data { data } => {
                        out.extend_from_slice(&data);
                        if out.len() > 64 * 1024 {
                            break;
                        }
                    }
                    russh::ChannelMsg::Close | russh::ChannelMsg::Eof => break,
                    _ => {}
                }
            }
            let _ = ch.close().await;
            anyhow::Ok(parse_cwd(&String::from_utf8_lossy(&out)))
        };
        tokio::time::timeout(Duration::from_secs(5), run).await.map_err(|_| anyhow!("timed out"))?
    }

    /// The `sftp` channel of the window: one operation on connection `id`.
    pub async fn sftp_op(self: &Arc<Self>, id: &str, op: &str, args: &Value) -> Result<Value> {
        let conn = self.get(id).ok_or_else(|| anyhow!("SFTP is available for connected SSH sessions only"))?;
        match op {
            "cancel" => {
                conn.cancel_transfers.notify_waiters();
                return Ok(Value::Null);
            }
            "download" | "upload" | "uploadPaths" | "downloadPaths" => {
                return tokio::select! {
                    biased;
                    _ = conn.cancel_transfers.notified() => Err(anyhow!(CANCELLED)),
                    r = self.sftp_transfer(&conn, op, args) => r,
                };
            }
            _ => {}
        }
        let sftp = session(&conn).await?;
        let res = self.sftp_simple(&sftp, op, args).await;
        match &res {
            Err(e) if session_gone(e) => {
                forget_session(&conn, &sftp).await;
                // Nothing was done yet: the same again in a new session.
                let again = session(&conn).await?;
                self.sftp_simple(&again, op, args).await
            }
            _ => res,
        }
    }

    async fn sftp_transfer(&self, conn: &Arc<Conn>, op: &str, args: &Value) -> Result<Value> {
        let sftp = session(conn).await?;
        let a = |k: &str| s(args.get(k));
        let list = |k: &str| args.get(k).and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let mut t = Transfer::new(self, &conn.id, &sftp, if op.starts_with("up") { "upload" } else { "download" });
        t.placeholders = truthy(args.get("placeholders"));
        let res = match op {
            "download" => t.download(&a("remote"), Path::new(&a("local"))).await,
            "upload" => match t.remote_place(Path::new(&a("local")), a("remote")).await {
                Ok(Some((remote, replace))) => t.upload(Path::new(&a("local")), &remote, replace).await,
                r => r.map(|_| ()),
            },
            "downloadPaths" => t.download_items(&list("items"), Path::new(&a("localDir"))).await.map(|_| ()),
            _ => {
                let mut res = Ok(());
                for l in list("locals") {
                    res = t.put(PathBuf::from(s(Some(&l))), a("remoteDir"), false).await;
                    if res.is_err() {
                        break;
                    }
                }
                res
            }
        };
        match res {
            Ok(()) => Ok(t.result()),
            Err(e) => {
                let gone = session_gone(&e);
                drop(t);
                if gone {
                    forget_session(conn, &sftp).await;
                    bail!("The server ended the SFTP session");
                }
                Err(e)
            }
        }
    }

    async fn sftp_simple(&self, sftp: &SftpSession, op: &str, args: &Value) -> Result<Value> {
        let a = |k: &str| s(args.get(k));
        let p = |k: &str| wire(&a(k));
        Ok(match op {
            "realpath" => {
                let p = a("path");
                json!(names::from_bytes(sftp.canonicalize(wire(if p.is_empty() { "." } else { &p })).await.map_err(err)?.as_bytes()))
            }
            "list" => Value::Array(list(sftp, &a("path")).await?),
            "stat" => {
                let m = sftp.metadata(p("path")).await.map_err(err)?;
                json!({ "isDir": is_dir_mode(m.permissions), "size": m.size.unwrap_or(0) })
            }
            "mkdir" => {
                sftp.create_dir(p("path")).await.map_err(err)?;
                Value::Null
            }
            "rmdir" => {
                sftp.remove_dir(p("path")).await.map_err(err)?;
                Value::Null
            }
            "unlink" => {
                sftp.remove_file(p("path")).await.map_err(err)?;
                Value::Null
            }
            "rename" => {
                sftp.rename(p("from"), p("to")).await.map_err(err)?;
                Value::Null
            }
            "remove" => {
                let mut count = 0;
                for it in args.get("items").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
                    remove_tree(sftp, s(it.get("path")), truthy(it.get("isDir")), &mut count).await?;
                }
                json!(true)
            }
            other => bail!("Unknown SFTP op {other}"),
        })
    }

    /// Downloads remote items into a per-drag temp folder so they can be
    /// dragged out to the file manager. Cached by path + size + mtime, so
    /// dragging the same file again is instant.
    pub async fn prepare_drag(self: &Arc<Self>, id: &str, items: &[Value]) -> Result<Vec<String>> {
        let key = format!(
            "{id}|{}",
            items.iter().map(|i| format!("{}:{}:{}", s(i.get("path")), s(i.get("size")), s(i.get("mtime")))).collect::<Vec<_>>().join("|")
        );
        let cell = self.drag_cache.lock().unwrap().entry(key.clone()).or_default().clone();
        let me = self.clone();
        let id2 = id.to_string();
        let items2 = items.to_vec();
        let r = cell
            .get_or_init(|| async move {
                let dir = drag_root().join(format!("{}-{}", drag_prefix(&id2), hex::encode(crate::util::random_bytes::<6>())));
                let conn = me.get(&id2).ok_or_else(|| "Not connected".to_string())?;
                let sftp = session(&conn).await.map_err(|e| e.to_string())?;
                let mut t = Transfer::new(&me, &id2, &sftp, "download");
                t.limit = Some(DRAG_LIMIT);
                t.taken = Taken::Replace; // its own folder
                let files = tokio::select! {
                    biased;
                    _ = conn.cancel_transfers.notified() => Err(anyhow!(CANCELLED)),
                    r = t.download_items(&items2, &dir) => r,
                };
                match files {
                    Ok(f) if t.skipped.is_empty() => Ok(f.into_iter().map(|p| p.to_string_lossy().to_string()).collect::<Vec<_>>()),
                    other => {
                        let _ = std::fs::remove_dir_all(&dir);
                        Err(other.err().map(|e| e.to_string()).unwrap_or_else(|| t.skipped.join("\n")))
                    }
                }
            })
            .await
            .clone();
        if r.is_err() {
            self.drag_cache.lock().unwrap().remove(&key);
        }
        r.map_err(|e| anyhow!(e))
    }

    /// A closed connection's drag copies are no longer needed (they can be large).
    pub fn drop_drag_cache(&self, id: &str) {
        self.drag_cache.lock().unwrap().retain(|k, _| !k.starts_with(&format!("{id}|")));
        let prefix = format!("{}-", drag_prefix(id));
        if let Ok(rd) = std::fs::read_dir(drag_root()) {
            for e in rd.flatten() {
                if e.file_name().to_string_lossy().starts_with(&prefix) {
                    let p = e.path();
                    std::thread::spawn(move || {
                        let _ = std::fs::remove_dir_all(p);
                    });
                }
            }
        }
    }
}

pub fn drag_root() -> PathBuf {
    std::env::temp_dir().join("vytty-drag")
}

fn drag_prefix(id: &str) -> String {
    id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').take(40).collect()
}

pub fn cleanup_drag_temp() {
    let _ = std::fs::remove_dir_all(drag_root());
}
