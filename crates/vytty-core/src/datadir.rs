//! The data folder: where it is, and moving it.
//!
//! Release builds keep their data in <Documents>/Vytty (the per-user data
//! folder when there is no Documents folder), so the program file stands
//! alone and creates nothing next to itself. Settings -> About can put the
//! folder elsewhere: the choice is a pointer file in the system's settings
//! folder (Vytty/location.json, read before the default), and the folder is
//! moved at the next start, before the web view or anything else opens a file
//! in it.
//!
//! Vytty 0.14 and older kept the data next to the program (VyttyData next to
//! the .exe or the .AppImage), in %LOCALAPPDATA%\Vytty\VyttyData (winget) or
//! in the per-user data folder; the first start of a newer version moves it.
//!
//! A move is a rename when possible (same drive, nothing at the target yet),
//! otherwise a copy that is compared file by file (count and sizes) before the
//! old folder is deleted. If anything fails the old folder stays in use, so no
//! data is lost, and the window says so once.
use crate::paths::{DataSource, Launch, UserDirs};
use crate::util::{read_json, write_json};
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

pub const DEFAULT_NAME: &str = "Vytty";
const POINTER: &str = "location.json";
/// In a folder that a copy is filling: the folder the copy comes from. A folder
/// with it does not count as holding data (the copy has not finished).
const MOVING: &str = ".vytty-moving";
/// What makes a folder a Vytty data folder.
const DATA_FILES: [&str; 3] = ["settings.json", "sessions.json", "vault.json"];

/// Something to tell the user once, in the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub ok: bool,
    pub text: String,
}

/// The data folder of this start.
#[derive(Clone, Debug)]
pub struct Location {
    pub dir: PathBuf,
    pub source: DataSource,
    pub notice: Option<Notice>,
}

/// The pointer file: a chosen data folder, and a folder to move there at the
/// next start.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pointer {
    pub data_dir: Option<PathBuf>,
    pub move_from: Option<PathBuf>,
}

pub fn pointer_file(dirs: &UserDirs) -> Option<PathBuf> {
    dirs.config.as_ref().map(|c| c.join("Vytty").join(POINTER))
}

pub fn read_pointer(dirs: &UserDirs) -> Pointer {
    let v = pointer_file(dirs).and_then(|f| read_json(&f)).unwrap_or(Value::Null);
    let path = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::trim).filter(|x| !x.is_empty()).map(PathBuf::from).filter(|p| p.is_absolute());
    Pointer { data_dir: path("dataDir"), move_from: path("moveFrom") }
}

/// Writes the pointer; an empty one removes the file.
pub fn write_pointer(dirs: &UserDirs, p: &Pointer) -> Result<()> {
    let file = pointer_file(dirs).ok_or_else(|| anyhow!("This system has no settings folder for Vytty"))?;
    if p.data_dir.is_none() && p.move_from.is_none() {
        match fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => bail!("{}: {e}", file.display()),
            _ => {}
        }
        if let Some(dir) = file.parent() {
            let _ = fs::remove_dir(dir); // only when empty
        }
        return Ok(());
    }
    let mut o = serde_json::Map::new();
    if let Some(d) = &p.data_dir {
        o.insert("dataDir".into(), json!(d));
    }
    if let Some(m) = &p.move_from {
        o.insert("moveFrom".into(), json!(m));
    }
    write_json(&file, &Value::Object(o)).map_err(|e| anyhow!("{}: {e}", file.display()))
}

/// <Documents>/Vytty; the per-user data folder when there is no Documents folder.
pub fn default_dir(launch: &Launch, dirs: &UserDirs) -> PathBuf {
    dirs.documents.as_ref().or(dirs.data.as_ref()).map(|d| d.join(DEFAULT_NAME))
        // No home folder at all: next to the program, as the old versions did.
        .unwrap_or_else(|| launch.user_file().parent().unwrap_or(Path::new(".")).join("VyttyData"))
}

/// Where Vytty 0.14 and older kept the data.
pub fn legacy_dirs(launch: &Launch, dirs: &UserDirs) -> Vec<PathBuf> {
    let mut out = vec![];
    // Next to the .exe or the .AppImage file (not inside the AppImage's mount).
    if let Some(d) = launch.user_file().parent() {
        out.push(d.join("VyttyData"));
    }
    if launch.windows {
        if let Some(local) = &dirs.local_data {
            out.push(local.join("Vytty").join("VyttyData"));
        }
    }
    // Copies installed where they could not write (e.g. /usr/bin).
    if let Some(d) = &dirs.data {
        out.push(d.join("Vytty"));
    }
    out
}

pub fn has_data(dir: &Path) -> bool {
    !dir.join(MOVING).exists() && DATA_FILES.iter().any(|f| dir.join(f).is_file())
}

/// Why the data folder cannot be changed in the settings.
pub fn fixed_reason(source: DataSource) -> Option<&'static str> {
    match source {
        DataSource::Env => Some("Set by VYTTY_DATA_DIR"),
        DataSource::Dev => Some("Development builds use ./data"),
        DataSource::Smoke => Some("Test run"),
        DataSource::Chosen | DataSource::Default => None,
    }
}

/// Decides the data folder at start, after the move that is due, if any: one
/// chosen in the settings, or the data of an older version. Call it before
/// anything opens a file in the data folder (the web view's profile is in it).
pub fn resolve(launch: &Launch, dirs: &UserDirs, dev_dir: &Path) -> Location {
    if let Some((dir, source)) = launch.fixed_data_dir(dev_dir) {
        return Location { dir, source, notice: None };
    }
    let default = default_dir(launch, dirs);
    let pointer = read_pointer(dirs);
    if let Some(from) = &pointer.move_from {
        return finish_move(dirs, &default, from, pointer.data_dir.as_deref().unwrap_or(&default));
    }
    if let Some(dir) = pointer.data_dir {
        return Location { dir, source: DataSource::Chosen, notice: None };
    }
    if !has_data(&default) {
        if let Some(old) = legacy_dirs(launch, dirs).into_iter().find(|d| !same_path(d, &default) && has_data(d)) {
            return migrate(dirs, &old, &default);
        }
    }
    Location { dir: default, source: DataSource::Default, notice: None }
}

fn moved_notice(to: &Path, moved: &Moved) -> Notice {
    let mut text = format!("Data folder moved to {}", to.display());
    if let Moved::Copied { old_left: true, .. } = moved {
        text.push_str(" (the old folder could not be removed completely)");
    }
    Notice { ok: true, text }
}

fn failed_notice(from: &Path, to: &Path, e: &anyhow::Error) -> Notice {
    Notice { ok: false, text: format!("Could not move the data folder to {} ({e}). Vytty keeps using {}.", to.display(), from.display()) }
}

/// The first start after an update from 0.14 or older.
fn migrate(dirs: &UserDirs, old: &Path, new: &Path) -> Location {
    match move_dir(old, new) {
        Ok(moved) => {
            retarget_settings(new, old);
            Location { dir: new.to_path_buf(), notice: Some(moved_notice(new, &moved)), source: DataSource::Default }
        }
        Err(e) => {
            // Stay with the old folder, also at the next starts (instead of
            // trying again each time); it can still be moved in the settings.
            let _ = write_pointer(dirs, &Pointer { data_dir: Some(old.to_path_buf()), move_from: None });
            Location { dir: old.to_path_buf(), notice: Some(failed_notice(old, new, &e)), source: DataSource::Chosen }
        }
    }
}

/// The move asked for in the settings, at the start after it.
fn finish_move(dirs: &UserDirs, default: &Path, from: &Path, to: &Path) -> Location {
    let keep = |dir: &Path| Pointer { data_dir: (!same_path(dir, default)).then(|| dir.to_path_buf()), move_from: None };
    let source = |dir: &Path| if same_path(dir, default) { DataSource::Default } else { DataSource::Chosen };
    // Nothing (left) to move: done at a start that ended before it could
    // note that, or the old folder is gone. Data at the target is used as it is.
    if same_path(from, to) || !from.is_dir() || has_data(to) {
        let _ = write_pointer(dirs, &keep(to));
        return Location { dir: to.to_path_buf(), source: source(to), notice: None };
    }
    match move_dir(from, to) {
        Ok(moved) => {
            retarget_settings(to, from);
            // Should this fail, the next start finds the old folder gone and
            // tries again.
            let _ = write_pointer(dirs, &keep(to));
            Location { dir: to.to_path_buf(), source: source(to), notice: Some(moved_notice(to, &moved)) }
        }
        Err(e) => {
            let _ = write_pointer(dirs, &keep(from));
            Location { dir: from.to_path_buf(), source: source(from), notice: Some(failed_notice(from, to, &e)) }
        }
    }
}

/// A log folder set inside the old data folder moves along.
fn retarget_settings(new: &Path, old: &Path) {
    let file = new.join("settings.json");
    let Some(mut v) = read_json(&file) else { return };
    let dir = v.pointer("/logging/dir").and_then(|d| d.as_str()).unwrap_or("").trim().to_string();
    if dir.is_empty() {
        return;
    }
    let Ok(rest) = Path::new(&dir).strip_prefix(old) else { return };
    v["logging"]["dir"] = json!(if rest.as_os_str().is_empty() { new.to_path_buf() } else { new.join(rest) });
    let _ = write_json(&file, &v);
}

/// Settings -> About -> Change...: the folder `name` in `location`, if the
/// data folder can move there. It must not exist or be empty, must not be
/// inside the current folder, and must be writable.
pub fn check_target(current: &Path, location: &str, name: &str) -> Result<PathBuf> {
    let (location, name) = (location.trim(), name.trim());
    if location.is_empty() {
        bail!("Choose a location");
    }
    let loc = PathBuf::from(location);
    if !loc.is_absolute() {
        bail!("The location must be a full path");
    }
    if !loc.is_dir() {
        bail!("{location} does not exist");
    }
    check_name(name)?;
    let target = loc.join(name);
    if same_path(&target, current) {
        bail!("That is the current data folder");
    }
    if is_inside(&target, current) {
        bail!("The new folder cannot be inside the current data folder");
    }
    if target.exists() && !target.is_dir() {
        bail!("{} is a file", target.display());
    }
    if is_empty_dir(&target) == Some(false) {
        bail!("{} is not empty", target.display());
    }
    // Writable: create the folder and a file in it, then remove both again.
    let created = !target.exists();
    fs::create_dir_all(&target).map_err(|e| anyhow!("Cannot create {}: {e}", target.display()))?;
    let probe = target.join(format!(".vytty-write-test-{}", std::process::id()));
    let writable = fs::write(&probe, b"").is_ok();
    let _ = fs::remove_file(&probe);
    if created {
        let _ = fs::remove_dir(&target);
    }
    if !writable {
        bail!("No write access to {}", target.display());
    }
    Ok(target)
}

fn check_name(name: &str) -> Result<()> {
    if name.is_empty() {
        bail!("Enter a folder name");
    }
    // Windows' rules everywhere: the folder may be carried to another system.
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let device = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit()));
    let bad_char = name.chars().any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c));
    if bad_char || device || name == "." || name == ".." || name.ends_with(['.', ' ']) {
        bail!("\"{name}\" cannot be used as a folder name");
    }
    Ok(())
}

/// Notes the move for the next start; the caller then restarts Vytty.
/// Returns the pointer as it was, to put back should the restart fail.
pub fn request_move(launch: &Launch, dirs: &UserDirs, current: &Path, target: &Path) -> Result<Pointer> {
    let before = read_pointer(dirs);
    let default = default_dir(launch, dirs);
    write_pointer(dirs, &Pointer { data_dir: (!same_path(target, &default)).then(|| target.to_path_buf()), move_from: Some(current.to_path_buf()) })?;
    Ok(before)
}

/// For the window (Settings -> About).
pub fn ui_info(loc: &Location, launch: &Launch, dirs: &UserDirs) -> Value {
    let parts = |p: &Path| {
        let parent = p.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        (parent, name)
    };
    let (location, name) = parts(&loc.dir);
    let (default_location, default_name) = parts(&default_dir(launch, dirs));
    json!({
        "location": location,
        "name": name,
        "defaultLocation": default_location,
        "defaultName": default_name,
        "fixed": fixed_reason(loc.source),
        "notice": loc.notice.as_ref().map(|n| json!({ "ok": n.ok, "text": n.text })),
    })
}

/// How a folder was moved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Moved {
    Renamed,
    /// Copied and checked; `old_left`: the old folder could not be removed completely.
    Copied { files: u64, bytes: u64, old_left: bool },
}

/// Moves a folder; into `to` when that exists already. Never overwrites a
/// file, and removes the original only once every file is in place.
pub fn move_dir(from: &Path, to: &Path) -> Result<Moved> {
    if !from.is_dir() {
        bail!("{} is not a folder", from.display());
    }
    if same_path(from, to) || is_inside(to, from) {
        bail!("{} is inside {}", to.display(), from.display());
    }
    if to.exists() && !to.is_dir() {
        bail!("{} is a file", to.display());
    }
    // Nothing there yet: one rename, all or nothing (on the same drive).
    if is_empty_dir(to) != Some(false) {
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(|e| anyhow!("{}: {e}", parent.display()))?;
        }
        let _ = fs::remove_dir(to); // an empty folder
        if rename_dir(from, to).is_ok() {
            return Ok(Moved::Renamed);
        }
    }
    let (files, bytes) = copy_verified(from, to)?;
    let old_left = fs::remove_dir_all(from).is_err() && from.exists();
    Ok(Moved::Copied { files, bytes, old_left })
}

/// Windows does not rename a folder with open files in it, and the web view's
/// helper processes can outlive the previous Vytty for a moment: a few more
/// seconds for them. (Another drive fails at once, and is copied.)
fn rename_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match crate::util::rename_retry(from, to) {
            Err(e) if tries < 2 && (e.kind() == std::io::ErrorKind::PermissionDenied || matches!(e.raw_os_error(), Some(5 | 32 | 33))) => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(1000));
            }
            r => return r,
        }
    }
}

/// Copies the content of `from` into `to` and checks that every file arrived
/// (count and sizes). On failure, removes what it copied. Files in `to` are
/// never overwritten, except those of an earlier copy from the same folder
/// that was cut short (a power cut, say).
pub fn copy_verified(from: &Path, to: &Path) -> Result<(u64, u64)> {
    let existed = to.exists();
    fs::create_dir_all(to).map_err(|e| anyhow!("{}: {e}", to.display()))?;
    let marker = to.join(MOVING);
    let resumed = match fs::read_to_string(&marker) {
        Ok(prev) if same_path(Path::new(prev.trim()), from) => true,
        Ok(_) => bail!("{} is being filled from another folder", to.display()),
        Err(_) => false,
    };
    if !resumed {
        fs::write(&marker, from.to_string_lossy().as_bytes()).map_err(|e| anyhow!("{}: {e}", to.display()))?;
    }
    let mut created = vec![];
    let result = copy_tree(from, to, resumed, &mut created)
        .and_then(|()| verify_copy(from, to))
        .and_then(|stats| fs::remove_file(&marker).map(|()| stats).map_err(|e| anyhow!("{}: {e}", marker.display())));
    if result.is_err() {
        undo(&created);
        if !resumed {
            let _ = fs::remove_file(&marker);
            if !existed {
                let _ = fs::remove_dir(to);
            }
        }
    }
    result
}

/// Copies the content of `from` into `to`, noting every file and folder it
/// creates (for `undo`). Existing files are an error unless `overwrite`.
pub fn copy_tree(from: &Path, to: &Path, overwrite: bool, created: &mut Vec<PathBuf>) -> Result<()> {
    if !to.is_dir() {
        fs::create_dir_all(to).map_err(|e| anyhow!("{}: {e}", to.display()))?;
        created.push(to.to_path_buf());
    }
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let dir = from.join(&rel);
        for e in fs::read_dir(&dir).map_err(|e| anyhow!("{}: {e}", dir.display()))? {
            let e = e.map_err(|e| anyhow!("{}: {e}", dir.display()))?;
            if rel.as_os_str().is_empty() && e.file_name() == MOVING {
                continue;
            }
            let r = rel.join(e.file_name());
            let (src, dst) = (from.join(&r), to.join(&r));
            let kind = e.file_type().map_err(|e| anyhow!("{}: {e}", src.display()))?;
            let exists = dst.symlink_metadata().is_ok();
            if kind.is_dir() {
                if !dst.is_dir() {
                    fs::create_dir(&dst).map_err(|e| anyhow!("{}: {e}", dst.display()))?;
                    created.push(dst);
                }
                stack.push(r);
                continue;
            }
            if exists && !overwrite {
                bail!("{} already exists", dst.display());
            }
            if !exists {
                created.push(dst.clone());
            }
            if kind.is_symlink() {
                copy_link(&src, &dst)?;
            } else {
                fs::copy(&src, &dst).map_err(|e| anyhow!("{}: {e}", src.display()))?;
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
fn copy_link(src: &Path, dst: &Path) -> Result<()> {
    let target = fs::read_link(src).map_err(|e| anyhow!("{}: {e}", src.display()))?;
    if dst.symlink_metadata().is_ok() {
        fs::remove_file(dst).map_err(|e| anyhow!("{}: {e}", dst.display()))?;
    }
    std::os::unix::fs::symlink(&target, dst).map_err(|e| anyhow!("{}: {e}", dst.display()))?;
    Ok(())
}

/// Links (and junctions) are not something Vytty creates; rather than
/// guess what to do with one, the move is not done.
#[cfg(not(unix))]
fn copy_link(src: &Path, _dst: &Path) -> Result<()> {
    bail!("{} is a link", src.display())
}

/// Every file of `from` is in `to`, with the same size. Returns (files, bytes).
pub fn verify_copy(from: &Path, to: &Path) -> Result<(u64, u64)> {
    let (mut files, mut bytes) = (0u64, 0u64);
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let dir = from.join(&rel);
        for e in fs::read_dir(&dir).map_err(|e| anyhow!("{}: {e}", dir.display()))? {
            let e = e.map_err(|e| anyhow!("{}: {e}", dir.display()))?;
            if rel.as_os_str().is_empty() && e.file_name() == MOVING {
                continue;
            }
            let r = rel.join(e.file_name());
            let (src, dst) = (from.join(&r), to.join(&r));
            let kind = e.file_type().map_err(|e| anyhow!("{}: {e}", src.display()))?;
            if kind.is_dir() {
                if !dst.is_dir() {
                    bail!("{} was not copied", dst.display());
                }
                stack.push(r);
            } else if kind.is_symlink() {
                if fs::read_link(&dst).ok() != fs::read_link(&src).ok() {
                    bail!("{} was not copied", dst.display());
                }
                files += 1;
            } else {
                let len = e.metadata().map_err(|e| anyhow!("{}: {e}", src.display()))?.len();
                let got = fs::symlink_metadata(&dst).ok().filter(|m| m.is_file()).map(|m| m.len());
                if got != Some(len) {
                    bail!("{} was not copied completely", dst.display());
                }
                files += 1;
                bytes += len;
            }
        }
    }
    Ok((files, bytes))
}

fn undo(created: &[PathBuf]) {
    for p in created.iter().rev() {
        if p.symlink_metadata().map(|m| m.is_dir()).unwrap_or(false) {
            let _ = fs::remove_dir(p);
        } else {
            let _ = fs::remove_file(p);
        }
    }
}

/// `Some(true)` for an empty folder, `Some(false)` for one with something in
/// it, `None` when there is no (readable) folder.
fn is_empty_dir(p: &Path) -> Option<bool> {
    fs::read_dir(p).ok().map(|mut r| r.next().is_none())
}

/// The path with its deepest existing part resolved (links, `..`, the letter
/// case of Windows), for comparisons only.
fn resolved(p: &Path) -> PathBuf {
    let mut rest = vec![];
    let mut cur = p;
    loop {
        if let Ok(mut c) = cur.canonicalize() {
            for r in rest.iter().rev() {
                c.push(r);
            }
            return c;
        }
        match (cur.parent(), cur.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                cur = parent;
            }
            _ => return p.to_path_buf(),
        }
    }
}

fn path_key(p: &Path) -> String {
    let s = resolved(p).to_string_lossy().replace('\\', "/");
    let s = s.trim_end_matches('/');
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s.to_string()
    }
}

pub fn same_path(a: &Path, b: &Path) -> bool {
    path_key(a) == path_key(b)
}

/// `child` is somewhere below `parent`.
pub fn is_inside(child: &Path, parent: &Path) -> bool {
    let (c, p) = (path_key(child), path_key(parent));
    c.len() > p.len() && c.starts_with(&p) && (p.is_empty() || c.as_bytes()[p.len()] == b'/')
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Env {
        root: PathBuf,
        launch: Launch,
        dirs: UserDirs,
    }

    impl Env {
        /// A release build in <root>/apps, with its own Documents, data and config folders.
        fn new() -> Env {
            let root = std::env::temp_dir().join(format!("vytty-datadir-{}", crate::util::uid()));
            for d in ["apps", "home/Documents", "home/.local/share", "home/.config", "home/AppData/Local"] {
                fs::create_dir_all(root.join(d)).unwrap();
            }
            let launch = Launch { exe: root.join("apps/Vytty.exe"), packaged: true, smoke_test: false, appimage: None, env_data_dir: None, windows: false, msi: false };
            fs::write(&launch.exe, b"exe").unwrap();
            let dirs = UserDirs {
                documents: Some(root.join("home/Documents")),
                data: Some(root.join("home/.local/share")),
                local_data: Some(root.join("home/AppData/Local")),
                config: Some(root.join("home/.config")),
            };
            Env { root, launch, dirs }
        }

        fn default(&self) -> PathBuf {
            self.root.join("home/Documents/Vytty")
        }

        fn resolve(&self) -> Location {
            resolve(&self.launch, &self.dirs, Path::new("/dev-data"))
        }
    }

    impl Drop for Env {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    /// A data folder as Vytty leaves it, web view profile and remembered key included.
    fn fill(dir: &Path) {
        fs::create_dir_all(dir.join(".webview/EBWebView/Default")).unwrap();
        fs::create_dir_all(dir.join("logs")).unwrap();
        fs::write(dir.join("settings.json"), r#"{"logging":{"dir":""}}"#).unwrap();
        fs::write(dir.join("sessions.json"), r#"{"folders":[],"sessions":[{"id":"a"}]}"#).unwrap();
        fs::write(dir.join("vault.json"), b"{}").unwrap();
        fs::write(dir.join("vault.remember.json"), b"{\"store\":\"dpapi\"}").unwrap();
        fs::write(dir.join(".webview/EBWebView/Default/Cookies"), vec![7u8; 5000]).unwrap();
        fs::write(dir.join("logs/sw1#2026-12-01.log"), b"SW1#show run\n").unwrap();
    }

    fn assert_filled(dir: &Path) {
        assert!(has_data(dir), "{}", dir.display());
        assert_eq!(fs::read(dir.join(".webview/EBWebView/Default/Cookies")).unwrap(), vec![7u8; 5000]);
        assert_eq!(fs::read(dir.join("vault.remember.json")).unwrap(), b"{\"store\":\"dpapi\"}");
        assert!(dir.join("logs/sw1#2026-12-01.log").is_file());
    }

    #[test]
    fn default_is_in_documents() {
        let env = Env::new();
        let loc = env.resolve();
        assert_eq!(loc.dir, env.default());
        assert_eq!(loc.source, DataSource::Default);
        assert_eq!(loc.notice, None);
        assert!(!env.default().exists(), "resolving creates nothing");
        assert!(!env.root.join("apps/VyttyData").exists(), "nothing next to the program");
        // No Documents folder: the per-user data folder; no home at all: next to the program.
        let mut dirs = env.dirs.clone();
        dirs.documents = None;
        assert_eq!(default_dir(&env.launch, &dirs), env.root.join("home/.local/share/Vytty"));
        dirs.data = None;
        assert_eq!(default_dir(&env.launch, &dirs), env.root.join("apps/VyttyData"));
        // VYTTY_DATA_DIR and development builds are fixed, whatever the pointer says.
        let mut l = env.launch.clone();
        l.env_data_dir = Some(env.root.join("custom"));
        write_pointer(&env.dirs, &Pointer { data_dir: Some(env.root.join("chosen")), move_from: None }).unwrap();
        let loc = resolve(&l, &env.dirs, Path::new("/dev-data"));
        assert_eq!((loc.dir, loc.source), (env.root.join("custom"), DataSource::Env));
        l.env_data_dir = None;
        l.packaged = false;
        assert_eq!(resolve(&l, &env.dirs, Path::new("/dev-data")).dir, PathBuf::from("/dev-data"));
    }

    #[test]
    fn pointer_handling() {
        let env = Env::new();
        assert_eq!(read_pointer(&env.dirs), Pointer::default());
        let p = Pointer { data_dir: Some(env.root.join("D/Data")), move_from: Some(env.root.join("old")) };
        write_pointer(&env.dirs, &p).unwrap();
        assert!(env.root.join("home/.config/Vytty/location.json").is_file());
        assert_eq!(read_pointer(&env.dirs), p);
        // A chosen folder wins over the default.
        write_pointer(&env.dirs, &Pointer { data_dir: Some(env.root.join("D/Data")), move_from: None }).unwrap();
        let loc = env.resolve();
        assert_eq!((loc.dir, loc.source), (env.root.join("D/Data"), DataSource::Chosen));
        // Relative or empty paths are ignored.
        fs::write(env.root.join("home/.config/Vytty/location.json"), r#"{"dataDir":"rel/path","moveFrom":""}"#).unwrap();
        assert_eq!(read_pointer(&env.dirs), Pointer::default());
        // An empty pointer removes the file (and its folder).
        write_pointer(&env.dirs, &Pointer::default()).unwrap();
        assert!(!env.root.join("home/.config/Vytty").exists());
        assert!(write_pointer(&UserDirs::default(), &p).is_err(), "no settings folder");
    }

    #[test]
    fn migration_renames_the_old_folder() {
        let env = Env::new();
        let old = env.root.join("apps/VyttyData");
        fill(&old);
        let loc = env.resolve();
        assert_eq!(loc.dir, env.default());
        assert_eq!(loc.source, DataSource::Default);
        assert!(loc.notice.as_ref().is_some_and(|n| n.ok), "{:?}", loc.notice);
        assert_filled(&env.default());
        assert!(!old.exists(), "the exe stands alone again");
        assert!(env.root.join("apps/Vytty.exe").is_file());
        assert_eq!(read_pointer(&env.dirs), Pointer::default(), "the default needs no pointer");
        // The next start: nothing more to do.
        let again = env.resolve();
        assert_eq!((again.dir, again.notice), (env.default(), None));
    }

    #[test]
    fn migration_from_the_winget_appimage_and_fallback_folders() {
        // The AppImage runs from a read-only mount; its data was next to the .AppImage file.
        let env = Env::new();
        let mut l = env.launch.clone();
        l.exe = PathBuf::from("/tmp/.mount_vyttyX/usr/bin/vytty");
        l.appimage = Some(env.root.join("apps/Vytty-0.14.1.AppImage"));
        assert_eq!(legacy_dirs(&l, &env.dirs)[0], env.root.join("apps/VyttyData"));
        fill(&env.root.join("apps/VyttyData"));
        assert_eq!(resolve(&l, &env.dirs, Path::new("/dev-data")).dir, env.default());
        assert_filled(&env.default());
        assert!(!env.root.join("apps/VyttyData").exists());

        let env = Env::new();
        let mut l = env.launch.clone();
        l.windows = true;
        let winget = env.root.join("home/AppData/Local/Vytty/VyttyData");
        fill(&winget);
        let loc = resolve(&l, &env.dirs, Path::new("/dev-data"));
        assert_eq!(loc.dir, env.default());
        assert_filled(&env.default());
        assert!(!winget.exists());

        let env = Env::new();
        let fallback = env.root.join("home/.local/share/Vytty");
        fill(&fallback);
        assert_eq!(env.resolve().dir, env.default());
        assert!(!fallback.exists());
    }

    #[test]
    fn migration_leaves_old_data_alone_when_the_new_place_has_data() {
        let env = Env::new();
        let old = env.root.join("apps/VyttyData");
        fill(&old);
        fs::create_dir_all(env.default()).unwrap();
        fs::write(env.default().join("sessions.json"), b"{}").unwrap();
        let loc = env.resolve();
        assert_eq!((loc.dir, loc.notice), (env.default(), None));
        assert_filled(&old);
        // Not data: a folder without Vytty's files, or an unfinished copy.
        assert!(!has_data(&env.root.join("apps")));
        fs::write(env.default().join(MOVING), old.to_string_lossy().as_bytes()).unwrap();
        assert!(!has_data(&env.default()));
    }

    #[test]
    fn migration_into_a_folder_that_holds_the_program() {
        // Vytty.exe unpacked into Documents\Vytty, its data in VyttyData beside it.
        let env = Env::new();
        let mut l = env.launch.clone();
        l.exe = env.default().join("Vytty.exe");
        fs::create_dir_all(env.default()).unwrap();
        fs::write(&l.exe, b"exe").unwrap();
        let old = env.default().join("VyttyData");
        fill(&old);
        let loc = resolve(&l, &env.dirs, Path::new("/dev-data"));
        assert_eq!(loc.dir, env.default());
        assert!(loc.notice.as_ref().is_some_and(|n| n.ok && !n.text.contains("could not")), "{:?}", loc.notice);
        assert_filled(&env.default());
        assert!(!old.exists() && l.exe.is_file());
        assert!(!env.default().join(MOVING).exists());
    }

    #[test]
    fn failed_migration_keeps_the_old_folder_and_says_so_once() {
        let env = Env::new();
        let old = env.root.join("apps/VyttyData");
        fill(&old);
        // Documents\Vytty is a file: the move cannot be done.
        fs::write(env.default(), b"not a folder").unwrap();
        let loc = env.resolve();
        assert_eq!((loc.dir.clone(), loc.source), (old.clone(), DataSource::Chosen));
        let n = loc.notice.unwrap();
        assert!(!n.ok && n.text.contains("keeps using"), "{}", n.text);
        assert_filled(&old);
        // The next start uses the old folder without trying (and telling) again.
        let again = env.resolve();
        assert_eq!((again.dir, again.notice), (old, None));
    }

    #[test]
    fn copy_then_verify_then_delete() {
        let env = Env::new();
        let from = env.root.join("from");
        fill(&from);
        // Something unrelated at the target: no rename, a checked copy.
        let to = env.root.join("to");
        fs::create_dir_all(&to).unwrap();
        fs::write(to.join("readme.txt"), b"mine").unwrap();
        let (files, bytes) = verify_copy(&from, &from).unwrap();
        assert_eq!(files, 6);
        assert!(bytes > 5000);
        assert_eq!(move_dir(&from, &to).unwrap(), Moved::Copied { files, bytes, old_left: false });
        assert_filled(&to);
        assert_eq!(fs::read(to.join("readme.txt")).unwrap(), b"mine");
        assert!(!from.exists() && !to.join(MOVING).exists());
        // An empty or missing target: renamed.
        let back = env.root.join("missing/parent/back");
        assert_eq!(move_dir(&to, &back).unwrap(), Moved::Renamed);
        assert_filled(&back);
        // Into itself: refused.
        assert!(move_dir(&back, &back.join("sub")).is_err());
        assert!(move_dir(&env.root.join("nothing"), &to).is_err());
    }

    #[test]
    fn copy_never_overwrites_and_undoes_itself() {
        let env = Env::new();
        let from = env.root.join("from");
        fill(&from);
        let to = env.root.join("to");
        fs::create_dir_all(to.join("logs")).unwrap();
        fs::write(to.join("logs/sw1#2026-12-01.log"), b"someone else's").unwrap();
        let e = copy_verified(&from, &to).unwrap_err().to_string();
        assert!(e.contains("already exists"), "{e}");
        assert_eq!(fs::read(to.join("logs/sw1#2026-12-01.log")).unwrap(), b"someone else's");
        let left: Vec<_> = fs::read_dir(&to).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left, vec![std::ffi::OsString::from("logs")], "only what was there before");
        assert_eq!(fs::read_dir(to.join("logs")).unwrap().count(), 1);
        assert_filled(&from);
        // A check that finds a file missing or shorter fails.
        let copy = env.root.join("copy");
        let mut created = vec![];
        copy_tree(&from, &copy, false, &mut created).unwrap();
        assert_eq!(verify_copy(&from, &copy).unwrap().0, 6);
        fs::write(copy.join("vault.json"), b"{").unwrap();
        assert!(verify_copy(&from, &copy).unwrap_err().to_string().contains("not copied completely"));
        fs::remove_file(copy.join("vault.json")).unwrap();
        assert!(verify_copy(&from, &copy).is_err());
        undo(&created);
        assert!(!copy.exists(), "undo removes what the copy created");
    }

    #[test]
    fn an_interrupted_copy_is_picked_up_again() {
        let env = Env::new();
        let from = env.root.join("from");
        fill(&from);
        let to = env.root.join("to");
        fs::create_dir_all(&to).unwrap();
        fs::write(to.join(MOVING), from.to_string_lossy().as_bytes()).unwrap();
        fs::write(to.join("settings.json"), b"{\"half").unwrap();
        assert!(!has_data(&to));
        assert!(matches!(move_dir(&from, &to).unwrap(), Moved::Copied { .. }));
        assert_filled(&to);
        assert!(!from.exists());
        // A marker from another folder: hands off.
        let other = env.root.join("other");
        fill(&other);
        let busy = env.root.join("busy");
        fs::create_dir_all(&busy).unwrap();
        fs::write(busy.join(MOVING), b"/somewhere/else").unwrap();
        assert!(copy_verified(&other, &busy).is_err());
        assert!(busy.join(MOVING).exists());
    }

    #[test]
    fn target_checks() {
        let env = Env::new();
        let current = env.default();
        fill(&current);
        let docs = env.root.join("home/Documents");
        let loc = docs.to_string_lossy().to_string();
        assert_eq!(check_target(&current, &loc, " VyttyNew ").unwrap(), docs.join("VyttyNew"));
        assert!(!docs.join("VyttyNew").exists(), "the check leaves nothing behind");
        // An empty folder is fine, and stays.
        fs::create_dir_all(docs.join("Empty")).unwrap();
        assert!(check_target(&current, &loc, "Empty").is_ok());
        assert!(docs.join("Empty").is_dir());
        let err = |l: &str, n: &str| check_target(&current, l, n).unwrap_err().to_string();
        fs::create_dir_all(docs.join("Full")).unwrap();
        fs::write(docs.join("Full/x.txt"), b"x").unwrap();
        assert!(err(&loc, "Full").contains("not empty"));
        assert!(err(&loc, "Vytty").contains("current data folder"));
        assert!(err(&current.to_string_lossy(), "logs2").contains("inside the current"));
        fs::write(docs.join("afile"), b"x").unwrap();
        assert!(err(&loc, "afile").contains("is a file"));
        assert!(err("", "Vytty").contains("Choose a location"));
        assert!(err("relative/dir", "Vytty").contains("full path"));
        assert!(err(&env.root.join("nope").to_string_lossy(), "Vytty").contains("does not exist"));
        for bad in ["", "  ", "a/b", "a\\b", "..", "con", "LPT1", "nul.txt", "x:y", "name."] {
            assert!(check_target(&current, &loc, bad).is_err(), "{bad:?}");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let ro = env.root.join("readonly");
            fs::create_dir_all(&ro).unwrap();
            fs::set_permissions(&ro, fs::Permissions::from_mode(0o555)).unwrap();
            // (root may write anyway)
            if fs::write(ro.join("probe"), b"").is_err() {
                assert!(err(&ro.to_string_lossy(), "Vytty").contains("Cannot create"));
            }
            fs::set_permissions(&ro, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[test]
    fn a_requested_move_happens_at_the_next_start() {
        let env = Env::new();
        let current = env.default();
        fill(&current);
        fs::write(current.join("settings.json"), format!(r#"{{"logging":{{"dir":{}}}}}"#, json!(current.join("logs")))).unwrap();
        let target = env.root.join("D/Data/MyVytty");
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        let before = request_move(&env.launch, &env.dirs, &current, &target).unwrap();
        assert_eq!(before, Pointer::default());
        assert_eq!(read_pointer(&env.dirs), Pointer { data_dir: Some(target.clone()), move_from: Some(current.clone()) });
        let loc = env.resolve();
        assert_eq!((loc.dir.clone(), loc.source), (target.clone(), DataSource::Chosen));
        assert!(loc.notice.is_some_and(|n| n.ok));
        assert_filled(&target);
        assert!(!current.exists());
        assert_eq!(read_pointer(&env.dirs), Pointer { data_dir: Some(target.clone()), move_from: None });
        // The log folder inside the data folder moved along.
        assert_eq!(read_json(&target.join("settings.json")).unwrap()["logging"]["dir"], json!(target.join("logs")));
        assert_eq!(env.resolve().notice, None);

        // "Use default": back to Documents\Vytty, and the pointer goes.
        request_move(&env.launch, &env.dirs, &target, &env.default()).unwrap();
        assert_eq!(read_pointer(&env.dirs), Pointer { data_dir: None, move_from: Some(target.clone()) });
        let loc = env.resolve();
        assert_eq!((loc.dir, loc.source), (env.default(), DataSource::Default));
        assert_filled(&env.default());
        assert!(!env.root.join("home/.config/Vytty/location.json").exists());
    }

    #[test]
    fn a_failed_requested_move_keeps_the_old_folder() {
        let env = Env::new();
        let current = env.root.join("D/Chosen");
        fill(&current);
        write_pointer(&env.dirs, &Pointer { data_dir: Some(current.clone()), move_from: None }).unwrap();
        let target = env.root.join("E/Vytty");
        fs::create_dir_all(env.root.join("E")).unwrap();
        request_move(&env.launch, &env.dirs, &current, &target).unwrap();
        fs::write(&target, b"a file took its place").unwrap();
        let loc = env.resolve();
        assert_eq!((loc.dir.clone(), loc.source), (current.clone(), DataSource::Chosen));
        assert!(loc.notice.is_some_and(|n| !n.ok));
        assert_filled(&current);
        assert_eq!(read_pointer(&env.dirs), Pointer { data_dir: Some(current.clone()), move_from: None });
        // Moved before, but the pointer was not updated (the start ended early):
        // the data at the target is used, the old folder is not touched.
        let target = env.root.join("F/Vytty");
        fs::create_dir_all(&target).unwrap();
        fill(&target);
        write_pointer(&env.dirs, &Pointer { data_dir: Some(target.clone()), move_from: Some(current.clone()) }).unwrap();
        let loc = env.resolve();
        assert_eq!((loc.dir, loc.notice), (target.clone(), None));
        assert_filled(&current);
        assert_eq!(read_pointer(&env.dirs).move_from, None);
    }

    #[test]
    fn paths_compare() {
        let env = Env::new();
        let a = env.root.join("home");
        assert!(same_path(&a, &env.root.join("home/./")));
        assert!(is_inside(&a.join("Documents/Vytty"), &a));
        assert!(is_inside(&a.join("not/yet/there"), &a));
        assert!(!is_inside(&a, &a));
        assert!(!is_inside(&env.root.join("homework"), &a));
    }
}
