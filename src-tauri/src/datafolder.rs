//! Settings -> About -> Change...: another place or name for the data folder.
//! The move itself happens at the next start, before anything opens a file
//! in the folder (vytty_core::datadir); this notes it and restarts Vytty.
use crate::App;
use anyhow::{bail, Result};
use serde_json::Value;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::{AppHandle, WebviewWindow};
use vytty_core::datadir;

pub fn info(st: &App) -> Value {
    datadir::ui_info(&st.location, &st.launch, &st.user_dirs)
}

/// The folder the data would move to; an error says why it cannot.
pub fn check(st: &App, location: &str, name: &str) -> Result<String> {
    if let Some(why) = datadir::fixed_reason(st.location.source) {
        bail!("{why}");
    }
    Ok(datadir::check_target(&st.paths.data_dir, location, name)?.to_string_lossy().to_string())
}

/// Notes the move and restarts: the new process waits until this one has
/// ended (and let go of every file in the folder) before it moves it.
pub fn change(app: &AppHandle, window: &WebviewWindow, st: &Arc<App>, location: &str, name: &str) -> Result<()> {
    let target = check(st, location, name)?;
    let before = datadir::request_move(&st.launch, &st.user_dirs, &st.paths.data_dir, Path::new(&target))?;
    let exe = st.launch.user_file();
    let started = std::process::Command::new(&exe)
        .arg(format!("--vytty-wait-pid={}", std::process::id()))
        .current_dir(exe.parent().unwrap_or(Path::new(".")))
        .spawn();
    if let Err(e) = started {
        let _ = datadir::write_pointer(&st.user_dirs, &before);
        bail!("Could not start {}: {e}", exe.display());
    }
    crate::winstate::save_now(&window.as_ref().window(), st);
    st.mgr.close_all();
    st.logger.flush();
    st.allow_close.store(true, Ordering::SeqCst);
    let h = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        h.exit(0);
    });
    Ok(())
}
