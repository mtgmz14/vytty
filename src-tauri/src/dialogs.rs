//! Native file dialogs (on a worker thread, so the window keeps painting).
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::WebviewWindow;
use tauri_plugin_dialog::{DialogExt, FileDialogBuilder};

#[derive(Default)]
pub struct Opts {
    pub title: Option<String>,
    /// (name, extensions); an entry with "*" means any file and adds no filter.
    pub filters: Vec<(String, Vec<String>)>,
    pub directory: Option<PathBuf>,
    pub file_name: Option<String>,
}

fn builder(window: &WebviewWindow, o: &Opts) -> FileDialogBuilder<tauri::Wry> {
    let mut b = window.dialog().file().set_parent(window);
    if let Some(t) = &o.title {
        b = b.set_title(t);
    }
    for (name, exts) in &o.filters {
        if exts.iter().any(|e| e == "*") {
            continue;
        }
        let e: Vec<&str> = exts.iter().map(|s| s.as_str()).collect();
        b = b.add_filter(name, &e);
    }
    if !o.filters.is_empty() && o.filters.iter().all(|(_, e)| !e.iter().any(|x| x == "*")) {
        b = b.add_filter("All files", &["*"]);
    }
    if let Some(d) = &o.directory {
        b = b.set_directory(d);
    }
    if let Some(f) = &o.file_name {
        b = b.set_file_name(f);
    }
    b
}

/// One dialog at a time. Each disables the window until it is closed: with two
/// of them (a fast double click), one can end up behind the window, which then
/// takes no click.
static OPEN: AtomicBool = AtomicBool::new(false);

struct OneAtATime;

impl OneAtATime {
    fn start() -> Option<OneAtATime> {
        (!OPEN.swap(true, Ordering::SeqCst)).then_some(OneAtATime)
    }
}

impl Drop for OneAtATime {
    fn drop(&mut self) {
        OPEN.store(false, Ordering::SeqCst);
    }
}

/// Runs `show` on a worker thread; nothing chosen when a dialog is open already.
async fn ask<T: Default + Send + 'static>(show: impl FnOnce() -> T + Send + 'static) -> T {
    let Some(one) = OneAtATime::start() else { return T::default() };
    tokio::task::spawn_blocking(move || {
        let _one = one;
        show()
    })
    .await
    .unwrap_or_default()
}

fn path(p: Option<tauri_plugin_dialog::FilePath>) -> Option<PathBuf> {
    p.and_then(|f| f.into_path().ok())
}

pub async fn open_file(window: &WebviewWindow, o: Opts) -> Option<PathBuf> {
    let b = builder(window, &o);
    ask(move || path(b.blocking_pick_file())).await
}

pub async fn open_files(window: &WebviewWindow, o: Opts) -> Vec<PathBuf> {
    let b = builder(window, &o);
    ask(move || b.blocking_pick_files().unwrap_or_default().into_iter().filter_map(|f| f.into_path().ok()).collect()).await
}

pub async fn open_dir(window: &WebviewWindow, o: Opts) -> Option<PathBuf> {
    let b = builder(window, &o);
    ask(move || path(b.blocking_pick_folder())).await
}

pub async fn open_dirs(window: &WebviewWindow, o: Opts) -> Vec<PathBuf> {
    let b = builder(window, &o);
    ask(move || b.blocking_pick_folders().unwrap_or_default().into_iter().filter_map(|f| f.into_path().ok()).collect()).await
}

pub async fn save_file(window: &WebviewWindow, o: Opts) -> Option<PathBuf> {
    let b = builder(window, &o);
    ask(move || path(b.blocking_save_file())).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn one_dialog_at_a_time() {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let first = tokio::spawn(ask(move || rx.recv().is_ok()));
        while !OPEN.load(Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
        assert!(!ask(|| true).await, "the second one is not shown");
        tx.send(()).unwrap();
        assert!(first.await.unwrap());
        assert!(ask(|| true).await, "free again");
    }
}
