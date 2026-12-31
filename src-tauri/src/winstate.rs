//! The window's size, position and maximized state across starts: read from
//! window-state.json when the window is built, kept up to date while it is
//! moved and resized (saved half a second after the last change, so a crash
//! keeps it too) and saved once more on close and exit. The logic is in
//! vytty_core::winstate.
use crate::App;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tauri::{PhysicalPosition, Runtime, WebviewWindow, WebviewWindowBuilder, Window};
use vytty_core::winstate::{self, Monitor, Placement, WindowState};

fn file(st: &App) -> PathBuf {
    st.paths.data_dir.join(winstate::FILE_NAME)
}

fn monitor(m: &tauri::Monitor) -> Monitor {
    let (pos, size) = (m.position(), m.size());
    let work = m.work_area();
    // Some systems report no work area: the whole monitor then.
    let (x, y, width, height) = if work.size.width > 0 && work.size.height > 0 { (work.position.x, work.position.y, work.size.width, work.size.height) } else { (pos.x, pos.y, size.width, size.height) };
    Monitor { x, y, width, height, scale: m.scale_factor() }
}

/// Size and position for the window builder (applied when the window is
/// created, so it never visibly jumps).
pub fn placement(app: &tauri::App, st: &App) -> Placement {
    let saved = winstate::load(&file(st));
    let monitors: Vec<Monitor> = app.available_monitors().unwrap_or_default().iter().map(monitor).collect();
    let primary = app.primary_monitor().ok().flatten().map(|m| monitor(&m));
    *st.win_state.lock().unwrap() = saved;
    winstate::placement(saved.as_ref(), &monitors, primary.as_ref())
}

pub fn apply_to_builder<'a, R: Runtime, M: tauri::Manager<R>>(b: WebviewWindowBuilder<'a, R, M>, p: &Placement) -> WebviewWindowBuilder<'a, R, M> {
    let b = b.inner_size(p.width, p.height);
    match p.position {
        Some((x, y)) => b.position(x, y),
        None => b.center(),
    }
}

/// After the build, while the window is still hidden: the exact position (in
/// physical pixels, right on monitors of any scale), then maximized if it was.
pub fn apply_to_window(window: &WebviewWindow, p: &Placement) {
    if let Some((x, y)) = p.physical {
        let _ = window.set_position(PhysicalPosition::new(x, y));
    }
    if p.maximized {
        let _ = window.maximize();
    }
}

/// Reads the window into the remembered state and writes the file when it
/// changed. Minimized and full-screen windows keep the state from before; a
/// maximized one keeps its restored size and position.
fn record(window: &Window, st: &App) {
    if window.is_minimized().unwrap_or(false) || window.is_fullscreen().unwrap_or(false) {
        return;
    }
    // Everything from the window first: asking it can run other events, and
    // those must not find the lock taken.
    let maximized = window.is_maximized().unwrap_or(false);
    let (Ok(pos), Ok(size)) = (window.outer_position(), window.inner_size()) else { return };
    let scale = window.scale_factor().unwrap_or(1.0);
    let on = if maximized { window.current_monitor().ok().flatten().map(|m| monitor(&m)) } else { None };
    let mut g = st.win_state.lock().unwrap();
    let next = match *g {
        // Maximized on another monitor: it comes back on that one.
        Some(s) if maximized => Some(WindowState { maximized: true, ..on.map_or(s, |m| winstate::brought_to(&s, &m)) }),
        _ => Some(WindowState { x: pos.x, y: pos.y, width: size.width, height: size.height, scale, maximized }),
    };
    if next == *g {
        return;
    }
    *g = next;
    if let Some(s) = next {
        if let Err(e) = winstate::save(&file(st), &s) {
            eprintln!("[vytty] window state: {e}");
        }
    }
}

/// A move or resize: recorded and saved once the window has been still for a
/// moment (also after a maximize, when the window reports its new state).
pub fn changed(window: &Window, st: &Arc<App>) {
    if !st.ready.load(Ordering::SeqCst) {
        return;
    }
    let generation = st.win_changes.fetch_add(1, Ordering::SeqCst) + 1;
    let (window, st) = (window.clone(), st.clone());
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        if st.win_changes.load(Ordering::SeqCst) != generation {
            return;
        }
        let w = window.clone();
        let _ = window.run_on_main_thread(move || record(&w, &st));
    });
}

/// Closing or quitting: the state as it is now.
pub fn save_now(window: &Window, st: &App) {
    st.win_changes.fetch_add(1, Ordering::SeqCst);
    record(window, st);
}
