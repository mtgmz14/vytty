//! Vytty installed from the MSI package: in Program Files, with a Start menu
//! entry, uninstalled in Settings → Apps. Every version of the package has the
//! same upgrade code (bundle.windows.wix.upgradeCode in src-tauri/tauri.conf.json),
//! so Windows Installer replaces an older version instead of adding a second
//! one, and the code also tells a running copy that it was installed this way.
//!
//! Program Files can only be changed with administrator rights, so Vytty does
//! not swap the file itself: the downloaded and verified package goes to
//! msiexec, Windows asks for permission, and when msiexec is done Vytty is
//! started again as the user (not elevated). If the installation is cancelled
//! or fails, the old version is still in place and starts again.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The upgrade code shared by all versions of the package.
pub const UPGRADE_CODE: &str = "53544BE7-EB60-4B7A-8A9E-73062267EDE1";

/// The bundle identifier: the package gives the Start menu shortcut this
/// AppUserModelID, and an installed copy claims it too (see src-tauri).
pub const APP_ID: &str = "io.github.vytty";

/// Where an update package waits for msiexec (per user; removed by the next start).
pub fn staging_dir() -> PathBuf {
    std::env::temp_dir().join("vytty-update")
}

/// A verified package, held open until msiexec is done with it: msiexec runs as
/// administrator, so nobody may change or replace the file in between. Vytty
/// quits before that, so the handle is passed on to the processes it starts.
pub struct Held(std::fs::File);

/// The value of the handle, for the Vytty that starts afterwards.
#[cfg(windows)]
const LOCK_VAR: &str = "VYTTY_MSI_LOCK";

impl Held {
    /// From now on others may only read the file, not write, rename or delete it.
    pub fn open(file: &Path) -> std::io::Result<Held> {
        let mut o = std::fs::OpenOptions::new();
        o.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_SHARE_READ: u32 = 1;
            o.share_mode(FILE_SHARE_READ);
        }
        Ok(Held(o.open(file)?))
    }

    /// SHA-256 of what is in the file, read through this very handle.
    pub fn sha256(&mut self) -> std::io::Result<String> {
        use sha2::Digest;
        use std::io::{Read, Seek};
        self.0.rewind()?;
        let mut hash = sha2::Sha256::new();
        let mut buf = vec![0u8; 1 << 20];
        loop {
            match self.0.read(&mut buf)? {
                0 => return Ok(hex::encode(hash.finalize())),
                n => hash.update(&buf[..n]),
            }
        }
    }

    /// What `c` starts holds the file as well.
    #[cfg(windows)]
    pub fn pass_on(&self, c: &mut Command) -> std::io::Result<()> {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::{SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT};
        let h = self.0.as_raw_handle();
        unsafe { SetHandleInformation(HANDLE(h), HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT) }.map_err(std::io::Error::other)?;
        c.env(LOCK_VAR, (h as usize).to_string());
        Ok(())
    }

    #[cfg(not(windows))]
    pub fn pass_on(&self, _c: &mut Command) -> std::io::Result<()> {
        Ok(())
    }
}

/// Lets go of the package this Vytty was installed from, so it can be deleted.
/// The handle came along from the previous version; it is closed only when it
/// really is one of a package in `staging`.
#[cfg(windows)]
pub fn let_go(staging: &Path) {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Storage::FileSystem::{GetFinalPathNameByHandleW, GETFINALPATHNAMEBYHANDLE_FLAGS};
    let Some(n) = std::env::var(LOCK_VAR).ok().and_then(|v| v.parse::<usize>().ok()) else { return };
    std::env::remove_var(LOCK_VAR);
    let h = HANDLE(n as *mut std::ffi::c_void);
    let mut buf = [0u16; 1024];
    let len = unsafe { GetFinalPathNameByHandleW(h, &mut buf, GETFINALPATHNAMEBYHANDLE_FLAGS(0)) } as usize;
    if len == 0 || len >= buf.len() {
        return;
    }
    let path = key(&String::from_utf16_lossy(&buf[..len]));
    let folder = staging.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if path.ends_with(".msi") && path.split('/').any(|p| p == folder) {
        let _ = unsafe { CloseHandle(h) };
    }
}

#[cfg(not(windows))]
pub fn let_go(_staging: &Path) {}

/// The folders Windows Installer has on record for the Vytty package
/// (normally C:\Program Files\Vytty).
#[cfg(windows)]
pub fn install_dirs() -> Vec<PathBuf> {
    use windows::core::{HSTRING, PCWSTR, PWSTR};
    use windows::Win32::System::ApplicationInstallationAndServicing::{MsiEnumRelatedProductsW, MsiGetProductInfoW, INSTALLPROPERTY_INSTALLLOCATION};
    let code = HSTRING::from(format!("{{{UPGRADE_CODE}}}"));
    let mut out = vec![];
    for i in 0..8u32 {
        // A product code: 38 characters and the terminating zero.
        let mut product = [0u16; 39];
        if unsafe { MsiEnumRelatedProductsW(&code, None, i, PWSTR(product.as_mut_ptr())) } != 0 {
            break;
        }
        let product = PCWSTR(product.as_ptr());
        let mut len = 0u32;
        if unsafe { MsiGetProductInfoW(product, INSTALLPROPERTY_INSTALLLOCATION, None, Some(&mut len as *mut u32)) } != 0 || len == 0 {
            continue;
        }
        let mut buf = vec![0u16; len as usize + 1];
        let mut cap = buf.len() as u32;
        if unsafe { MsiGetProductInfoW(product, INSTALLPROPERTY_INSTALLLOCATION, Some(PWSTR(buf.as_mut_ptr())), Some(&mut cap as *mut u32)) } == 0 {
            out.push(PathBuf::from(String::from_utf16_lossy(&buf[..cap.min(len) as usize])));
        }
    }
    out
}

#[cfg(not(windows))]
pub fn install_dirs() -> Vec<PathBuf> {
    Vec::new()
}

/// Windows paths, compared the way Windows does: \ or /, any case, with or
/// without a trailing separator.
fn key(p: &str) -> String {
    p.replace('\\', "/").trim_end_matches('/').to_lowercase()
}

/// Is `exe` the program file of one of these installations?
pub fn is_installed(exe: &Path, dirs: &[PathBuf]) -> bool {
    let exe = exe.to_string_lossy();
    let Some((dir, _)) = exe.rsplit_once(['\\', '/']) else { return false };
    let dir = key(dir);
    !dir.is_empty() && dirs.iter().any(|d| key(&d.to_string_lossy()) == dir)
}

/// The command line of cmd.exe for `install_command`. /s and the outer
/// quotes: everything between them runs as written. The paths come in as
/// environment variables inside quotes, so spaces, & or % in them stay literal.
/// `start /wait` waits for msiexec (/passive: a progress bar and Windows'
/// permission prompt, no questions), then Vytty starts in its folder - the new
/// version, or the old one when the installation did not happen.
pub fn cmd_line(wait_pid: u32) -> String {
    format!(
        r#"/d /v:off /s /c "start "" /wait "%VYTTY_MSIEXEC%" /i "%VYTTY_MSI%" /passive /norestart & start "" /d "%VYTTY_DIR%" "%VYTTY_EXE%" --vytty-wait-pid={wait_pid}""#
    )
}

/// Installs `msi`, then starts `exe`. `wait_pid` is the running Vytty, which
/// quits right after starting this.
pub fn install_command(msi: &Path, exe: &Path, wait_pid: u32) -> Command {
    let system = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows")).join("System32");
    install_command_with(&system.join("cmd.exe"), &system.join("msiexec.exe"), msi, exe, wait_pid)
}

/// `install_command` with other programs (tests).
pub fn install_command_with(cmd: &Path, msiexec: &Path, msi: &Path, exe: &Path, wait_pid: u32) -> Command {
    let dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut c = Command::new(cmd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.raw_arg(cmd_line(wait_pid)).creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    c.arg(cmd_line(wait_pid));
    // Not the program's folder: msiexec replaces that one.
    c.current_dir(msi.parent().unwrap_or(Path::new(".")));
    c.env("VYTTY_MSIEXEC", msiexec).env("VYTTY_MSI", msi).env("VYTTY_EXE", exe).env("VYTTY_DIR", dir);
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_copy_is_recognised_by_its_folder() {
        let dirs = vec![PathBuf::from(r"C:\Program Files\Vytty\")];
        assert!(is_installed(Path::new(r"C:\Program Files\Vytty\Vytty.exe"), &dirs));
        assert!(is_installed(Path::new(r"c:\program files\vytty\vytty.exe"), &dirs));
        assert!(!is_installed(Path::new(r"C:\Program Files\Vytty\sub\Vytty.exe"), &dirs));
        assert!(!is_installed(Path::new(r"D:\Tools\Vytty\Vytty.exe"), &dirs));
        assert!(!is_installed(Path::new(r"D:\Tools\Vytty\Vytty.exe"), &[]));
        assert!(!is_installed(Path::new("Vytty.exe"), &[PathBuf::new()]));
        assert!(is_installed(Path::new(r"D:\Apps\Vytty/Vytty.exe"), &[PathBuf::from("d:/apps/vytty")]));
    }

    #[test]
    fn codes_match_the_package_config() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../../../src-tauri/tauri.conf.json")).unwrap();
        assert_eq!(conf["bundle"]["windows"]["wix"]["upgradeCode"].as_str().unwrap().to_uppercase(), UPGRADE_CODE);
        assert_eq!(conf["identifier"], APP_ID);
        // No PowerShell download of WebView2 in the package (it comes with Windows 10 and 11).
        assert_eq!(conf["bundle"]["windows"]["webviewInstallMode"]["type"], "skip");
    }

    /// The handle comes back as a number; only one of our packages is closed.
    #[cfg(windows)]
    #[test]
    fn the_next_version_lets_go_of_the_package() {
        use std::os::windows::io::IntoRawHandle;
        let staging = std::env::temp_dir().join(format!("vytty-staging-{}", crate::util::uid()));
        std::fs::create_dir_all(staging.join("x")).unwrap();
        let msi = staging.join("x").join("Vytty-1.0.0.msi");
        std::fs::write(&msi, b"package").unwrap();
        let raw = Held::open(&msi).unwrap().0.into_raw_handle() as usize;
        std::env::set_var(LOCK_VAR, raw.to_string());
        let_go(Path::new("elsewhere"));
        assert!(std::fs::remove_file(&msi).is_err());
        std::env::set_var(LOCK_VAR, raw.to_string());
        let_go(&staging);
        std::fs::remove_dir_all(&staging).unwrap();
    }

    #[test]
    fn command_line() {
        let l = cmd_line(42);
        assert!(l.starts_with(r#"/d /v:off /s /c "start "" /wait "%VYTTY_MSIEXEC%" /i "%VYTTY_MSI%" /passive /norestart & "#), "{l}");
        assert!(l.ends_with(r#" & start "" /d "%VYTTY_DIR%" "%VYTTY_EXE%" --vytty-wait-pid=42""#), "{l}");
        let c = install_command_with(Path::new("cmd.exe"), Path::new("msiexec.exe"), Path::new("/t/vytty-update/Vytty-1.0.0.msi"), Path::new("/p/Vytty/Vytty.exe"), 1);
        let env: Vec<(String, String)> = c.get_envs().map(|(k, v)| (k.to_string_lossy().into(), v.map(|v| v.to_string_lossy().into()).unwrap_or_default())).collect();
        assert!(env.contains(&("VYTTY_MSI".into(), "/t/vytty-update/Vytty-1.0.0.msi".into())));
        assert!(env.contains(&("VYTTY_DIR".into(), "/p/Vytty".into())));
        assert_eq!(c.get_current_dir(), Some(Path::new("/t/vytty-update")));
    }

    /// The real cmd.exe with stand-ins for msiexec.exe and Vytty.exe (a small
    /// program built here with rustc that writes down how it was started), in
    /// a folder whose name has a space, &, %, ! and brackets.
    #[cfg(windows)]
    #[test]
    fn cmd_waits_for_msiexec_then_starts_vytty() {
        use std::time::{Duration, Instant};
        const FAKE: &str = r#"fn main() {
    let me = std::env::current_exe().unwrap();
    let msiexec_done = me.with_file_name("msiexec.txt").exists();
    std::thread::sleep(std::time::Duration::from_millis(800));
    let args: Vec<String> = std::env::args().skip(1).collect();
    let msi = std::env::var_os("VYTTY_MSI").unwrap();
    let writable = std::fs::OpenOptions::new().write(true).open(&msi).is_ok() || std::fs::rename(&msi, me.with_extension("moved")).is_ok();
    let content = std::fs::read_to_string(&msi).unwrap_or_default();
    let text = format!("{}\n{}\n{}\n{writable}\n{content}\n", args.join("|"), std::env::current_dir().unwrap().display(), msiexec_done);
    std::fs::write(me.with_extension("tmp"), text).unwrap();
    std::fs::rename(me.with_extension("tmp"), me.with_extension("txt")).unwrap();
}
"#;
        let build = std::env::temp_dir().join(format!("vytty-fake-{}", crate::util::uid()));
        std::fs::create_dir_all(&build).unwrap();
        std::fs::write(build.join("fake.rs"), FAKE).unwrap();
        let fake = build.join("fake.exe");
        let built = Command::new("rustc").arg(build.join("fake.rs")).arg("-o").arg(&fake).current_dir(&build).status();
        if !built.map(|s| s.success()).unwrap_or(false) {
            assert!(std::env::var_os("CI").is_none(), "rustc could not build the stand-in");
            eprintln!("rustc not available: skipped");
            return;
        }
        let dir = std::env::temp_dir().join(format!("vytty msi & (100%)! {}", crate::util::uid()));
        std::fs::create_dir_all(&dir).unwrap();
        let (msiexec, exe, msi) = (dir.join("msiexec.exe"), dir.join("Vytty.exe"), dir.join("Vytty-1.0.0.msi"));
        std::fs::copy(&fake, &msiexec).unwrap();
        std::fs::copy(&fake, &exe).unwrap();
        std::fs::write(&msi, b"package").unwrap();

        let mut held = Held::open(&msi).unwrap();
        assert_eq!(held.sha256().unwrap(), hex::encode(<sha2::Sha256 as sha2::Digest>::digest(b"package")));
        assert!(std::fs::write(&msi, b"other").is_err() && std::fs::remove_file(&msi).is_err(), "nobody else can change it");
        let mut cmd = install_command_with(Path::new(r"C:\Windows\System32\cmd.exe"), &msiexec, &msi, &exe, 4242);
        held.pass_on(&mut cmd).unwrap();
        let mut child = cmd.spawn().unwrap();
        // Vytty quits here.
        drop(held);
        let end = Instant::now() + Duration::from_secs(60);
        let status = loop {
            if let Some(s) = child.try_wait().unwrap() {
                break s;
            }
            if Instant::now() > end {
                let _ = child.kill();
                panic!("cmd did not finish within 60 s");
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        assert!(status.success());
        let started = dir.join("Vytty.txt");
        let end = Instant::now() + Duration::from_secs(30);
        while !started.exists() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(100));
        }
        let name = key(&dir.file_name().unwrap().to_string_lossy());
        let m = std::fs::read_to_string(dir.join("msiexec.txt")).unwrap();
        let m: Vec<&str> = m.lines().collect();
        assert_eq!(m[0], format!("/i|{}|/passive|/norestart", msi.display()), "msiexec got {m:?}");
        assert_eq!((m[3], m[4]), ("false", "package"), "msiexec reads the package and nobody can change it");
        let v = std::fs::read_to_string(&started).unwrap();
        let v: Vec<&str> = v.lines().collect();
        assert_eq!(v[0], "--vytty-wait-pid=4242", "Vytty got {v:?}");
        assert!(key(v[1]).ends_with(&name), "Vytty started in {}", v[1]);
        assert_eq!(v[2], "true", "Vytty started before msiexec was done");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&build);
    }
}
