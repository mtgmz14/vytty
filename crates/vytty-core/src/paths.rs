//! Where Vytty keeps its data: release builds in <Documents>/Vytty or the
//! folder chosen in the settings (see datadir.rs), development builds in ./data.
//! The program file itself stands alone: nothing is created next to it.
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Paths {
    pub data_dir: PathBuf,
    pub settings: PathBuf,
    pub sessions: PathBuf,
    pub vault: PathBuf,
    pub known_hosts: PathBuf,
    pub update_state: PathBuf,
    pub default_logs: PathBuf,
    /// The web view's profile (local storage, caches).
    pub webview: PathBuf,
}

impl Paths {
    pub fn new(data_dir: PathBuf) -> Self {
        Paths {
            settings: data_dir.join("settings.json"),
            sessions: data_dir.join("sessions.json"),
            vault: data_dir.join("vault.json"),
            known_hosts: data_dir.join("known_hosts.json"),
            update_state: data_dir.join("update-state.json"),
            default_logs: data_dir.join("logs"),
            webview: data_dir.join(".webview"),
            data_dir,
        }
    }

    /// The web view's profile of a release build: caches and what is folded in
    /// the tree, for this computer only - not something to carry in Documents,
    /// which may be synchronized or on a share. Takes along the one of 0.19.
    pub fn local_webview(mut self, source: DataSource, dirs: &UserDirs) -> Self {
        let Some(local) = dirs.local_data.as_ref().filter(|_| matches!(source, DataSource::Chosen | DataSource::Default)) else { return self };
        let to = local.join("Vytty").join("WebView");
        let old = std::mem::replace(&mut self.webview, to.clone());
        if old.is_dir() {
            if !to.exists() {
                let _ = std::fs::create_dir_all(local.join("Vytty"));
                let _ = std::fs::rename(&old, &to);
            }
            // Another drive, or both are there: only caches are lost.
            let _ = std::fs::remove_dir_all(&old);
        }
        self
    }

    pub fn ensure_dirs(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.data_dir)?;
        std::fs::create_dir_all(&self.default_logs)?;
        Ok(())
    }
}

/// How this copy was installed; decides how it updates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallMode {
    /// Windows, Vytty-x.y.z-portable.exe (a single file).
    Portable,
    /// Windows, Vytty.exe from the zip (or renamed).
    Folder,
    /// Linux AppImage.
    AppImage,
    /// Installed with winget: updated by winget.
    Winget,
    /// Windows, installed from the MSI package (Program Files): updated by
    /// running the new package (see msi.rs).
    Msi,
}

impl InstallMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            InstallMode::Portable => "portable",
            InstallMode::Folder => "folder",
            InstallMode::AppImage => "appimage",
            InstallMode::Winget => "winget",
            InstallMode::Msi => "msi",
        }
    }
}

/// What the process was started as; collected once in main and passed around.
#[derive(Clone, Debug)]
pub struct Launch {
    pub exe: PathBuf,
    /// A release build (development builds keep data in ./data and never update).
    pub packaged: bool,
    pub smoke_test: bool,
    pub appimage: Option<PathBuf>,
    pub env_data_dir: Option<PathBuf>,
    pub windows: bool,
    /// Installed from the MSI package: the program is in the folder Windows
    /// Installer has on record for Vytty.
    pub msi: bool,
}

impl Launch {
    pub fn from_env(packaged: bool) -> Self {
        let args: Vec<String> = std::env::args().collect();
        let exe = std::env::current_exe().unwrap_or_default();
        let msi = cfg!(windows) && packaged && crate::msi::is_installed(&exe, &crate::msi::install_dirs());
        Launch {
            exe,
            packaged,
            smoke_test: args.iter().any(|a| a == "--smoke-test"),
            appimage: std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|p| !p.as_os_str().is_empty()),
            env_data_dir: std::env::var_os("VYTTY_DATA_DIR").map(PathBuf::from).filter(|p| !p.as_os_str().is_empty()).map(|p| std::path::absolute(&p).unwrap_or(p)),
            windows: cfg!(windows),
            msi,
        }
    }

    /// The file the user starts (and the updater replaces).
    pub fn user_file(&self) -> PathBuf {
        match &self.appimage {
            Some(a) if !self.windows => a.clone(),
            _ => self.exe.clone(),
        }
    }

    pub fn install_mode(&self) -> Option<InstallMode> {
        if !self.packaged {
            return None;
        }
        if self.windows {
            if is_winget_path(&self.exe) {
                return Some(InstallMode::Winget);
            }
            if self.msi {
                return Some(InstallMode::Msi);
            }
            let full = self.exe.to_string_lossy();
            let name = full.rsplit(['\\', '/']).next().unwrap_or("");
            return Some(if crate::update_verify::is_old_build_name(name) { InstallMode::Portable } else { InstallMode::Folder });
        }
        if self.appimage.is_some() {
            return Some(InstallMode::AppImage);
        }
        None
    }

    /// The data folder when it is not the user's to choose: VYTTY_DATA_DIR,
    /// the smoke test's throw-away folder or ./data of a development build.
    /// `None` for a release build (see `datadir::resolve`).
    pub fn fixed_data_dir(&self, dev_dir: &Path) -> Option<(PathBuf, DataSource)> {
        // CI smoke test of a packaged build: never touch a real data folder.
        // First, because that folder is deleted afterwards.
        if self.smoke_test {
            return Some((std::env::temp_dir().join(format!("vytty-smoke-{}", std::process::id())), DataSource::Smoke));
        }
        if let Some(d) = &self.env_data_dir {
            return Some((d.clone(), DataSource::Env));
        }
        if !self.packaged {
            return Some((dev_dir.to_path_buf(), DataSource::Dev));
        }
        None
    }
}

/// What decided where the data folder is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataSource {
    /// The VYTTY_DATA_DIR environment variable.
    Env,
    Smoke,
    /// A development build: ./data.
    Dev,
    /// Chosen in the settings (or kept where it was when a move failed).
    Chosen,
    /// <Documents>/Vytty.
    Default,
}

/// The per-user folders of the system, collected once (a struct so tests can
/// point them elsewhere).
#[derive(Clone, Debug, Default)]
pub struct UserDirs {
    pub documents: Option<PathBuf>,
    /// Roaming application data on Windows, ~/.local/share on Linux.
    pub data: Option<PathBuf>,
    /// %LOCALAPPDATA% on Windows.
    pub local_data: Option<PathBuf>,
    /// Where the pointer to a chosen data folder is kept (%APPDATA%, ~/.config).
    pub config: Option<PathBuf>,
}

impl UserDirs {
    pub fn from_system() -> Self {
        UserDirs { documents: dirs::document_dir(), data: dirs::data_dir(), local_data: dirs::data_local_dir(), config: dirs::config_dir() }
    }
}

pub fn is_winget_path(p: &Path) -> bool {
    let s = p.to_string_lossy().replace('/', "\\").to_lowercase();
    s.contains("\\microsoft\\winget\\packages\\")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch(exe: &str, windows: bool) -> Launch {
        Launch { exe: PathBuf::from(exe), packaged: true, smoke_test: false, appimage: None, env_data_dir: None, windows, msi: false }
    }

    #[test]
    fn install_modes() {
        assert_eq!(launch(r"D:\Tools\Vytty-0.11.0-portable.exe", true).install_mode(), Some(InstallMode::Portable));
        assert_eq!(launch(r"D:\Tools\Vytty\Vytty.exe", true).install_mode(), Some(InstallMode::Folder));
        assert_eq!(
            launch(r"C:\Users\me\AppData\Local\Microsoft\WinGet\Packages\mtgmz14.Vytty_x\Vytty.exe", true).install_mode(),
            Some(InstallMode::Winget)
        );
        let mut installed = launch(r"C:\Program Files\Vytty\Vytty.exe", true);
        assert_eq!(installed.install_mode(), Some(InstallMode::Folder));
        installed.msi = true;
        assert_eq!(installed.install_mode(), Some(InstallMode::Msi));
        assert_eq!(installed.user_file(), PathBuf::from(r"C:\Program Files\Vytty\Vytty.exe"));
        let mut l = launch("/tmp/.mount_x/vytty", false);
        assert_eq!(l.install_mode(), None);
        l.appimage = Some(PathBuf::from("/home/me/Apps/Vytty-0.11.0.AppImage"));
        assert_eq!(l.install_mode(), Some(InstallMode::AppImage));
        assert_eq!(l.user_file(), PathBuf::from("/home/me/Apps/Vytty-0.11.0.AppImage"));
        let mut dev = l.clone();
        dev.packaged = false;
        assert_eq!(dev.install_mode(), None);
    }

    #[test]
    fn the_web_view_profile_is_kept_on_this_computer() {
        let root = std::env::temp_dir().join(format!("vytty-paths-{}", crate::util::uid()));
        let (data, local) = (root.join("Documents/Vytty"), root.join("Local"));
        std::fs::create_dir_all(data.join(".webview/x")).unwrap();
        let dirs = UserDirs { local_data: Some(local.clone()), ..Default::default() };
        let p = Paths::new(data.clone()).local_webview(DataSource::Env, &dirs);
        assert_eq!(p.webview, data.join(".webview"), "a folder of its own brings its own profile");
        let p = Paths::new(data.clone()).local_webview(DataSource::Default, &dirs);
        assert_eq!(p.webview, local.join("Vytty/WebView"));
        assert!(p.webview.join("x").is_dir() && !data.join(".webview").exists(), "moved along");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn fixed_data_dirs() {
        let mut l = launch(r"D:\Tools\Vytty.exe", true);
        assert_eq!(l.fixed_data_dir(Path::new("/dev")), None, "a release build: the user's folder");
        l.env_data_dir = Some(PathBuf::from("/custom"));
        assert_eq!(l.fixed_data_dir(Path::new("/dev")), Some((PathBuf::from("/custom"), DataSource::Env)));
        l.env_data_dir = None;
        l.smoke_test = true;
        assert_eq!(l.fixed_data_dir(Path::new("/dev")).map(|d| d.1), Some(DataSource::Smoke));
        l.smoke_test = false;
        l.packaged = false;
        assert_eq!(l.fixed_data_dir(Path::new("/dev")), Some((PathBuf::from("/dev"), DataSource::Dev)));
    }
}
