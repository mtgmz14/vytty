//! The window has no title bar of its own system, so closing it goes through
//! the page - and a page that hangs, crashed or lost its event channel must not
//! keep the user from closing Vytty. The page answers every close request and
//! ping with win:pong; when it is silent, native dialogs take over.
use crate::App;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager as _, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use vytty_core::events::Event;

/// How long the page may take to answer a close request.
const CLOSE_ANSWER: Duration = Duration::from_secs(2);
const PING_EVERY: Duration = Duration::from_secs(5);
/// Unanswered pings in a row before the user is asked (20 s).
const PINGS_MISSED: u32 = 4;
/// A page that is not up by then has a problem worth telling.
const START_TIME: Duration = Duration::from_secs(20);

#[derive(Default)]
pub struct Watch {
    /// Pings sent since the last answer.
    missed: AtomicU32,
    /// The close request the page has not answered yet.
    unanswered: Mutex<Option<Instant>>,
    /// A native dialog is open.
    asking: AtomicBool,
    /// When the page crashed lately.
    crashes: Mutex<Vec<Instant>>,
}

impl Watch {
    /// win:pong
    pub fn pong(&self) {
        self.missed.store(0, Ordering::SeqCst);
        *self.unanswered.lock().unwrap() = None;
    }
}

fn main_window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("main")
}

/// Ends the process while the window still runs in its own thread. WebKitGTK
/// crashes when the C++ libraries are cleaned up under it, so that is left out.
pub fn exit_now(code: i32) -> ! {
    use std::io::Write;
    let _ = std::io::stdout().flush();
    #[cfg(target_os = "linux")]
    unsafe {
        libc::_exit(code)
    }
    #[cfg(not(target_os = "linux"))]
    std::process::exit(code)
}

/// Closes the window without asking the page.
pub fn force_close(app: &AppHandle, st: &App) {
    st.allow_close.store(true, Ordering::SeqCst);
    st.mgr.close_all();
    st.logger.flush();
    if let Some(w) = main_window(app) {
        let _ = w.close();
    }
    // A web view that is stuck as well does not keep the process alive.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(5));
        exit_now(0);
    });
}

/// The close button, Alt+F4, the taskbar: the page decides (it asks when
/// sessions are connected), as long as it answers.
pub fn close_requested(app: &AppHandle, st: &Arc<App>) {
    let asked = {
        let mut g = st.watch.unanswered.lock().unwrap();
        match *g {
            // The user insists, and the page has been silent for a while.
            Some(t) if t.elapsed() >= CLOSE_ANSWER => {
                drop(g);
                force_close(app, st);
                return;
            }
            Some(_) => return,
            None => *g.insert(Instant::now()),
        }
    };
    st.emit(Event::CloseRequest);
    let (app, st) = (app.clone(), st.clone());
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(CLOSE_ANSWER).await;
        if *st.watch.unanswered.lock().unwrap() != Some(asked) {
            return;
        }
        if st.mgr.live() == 0 {
            force_close(&app, &st);
            return;
        }
        let text = format!("The window does not respond.\n\n{}", still_connected(&st));
        ask(&app, &st, text, MessageDialogButtons::OkCancelCustom("Quit".into(), "Cancel".into()), |app, st, yes| {
            if yes {
                force_close(app, st);
            } else {
                *st.watch.unanswered.lock().unwrap() = None;
            }
        });
    });
}

fn still_connected(st: &App) -> String {
    let live = st.mgr.live();
    format!("{live} session{} still connected. Quit anyway?", if live == 1 { " is" } else { "s are" })
}

/// Closing again while the page has its question open: the page answers, but
/// perhaps nothing of it can be seen (a black window). This question does not
/// need the page.
pub fn close_insisted(app: &AppHandle, st: &Arc<App>) {
    let text = if st.mgr.live() > 0 { still_connected(st) } else { "Quit Vytty?".into() };
    ask(app, st, text, MessageDialogButtons::OkCancelCustom("Quit".into(), "Cancel".into()), |app, st, yes| {
        if yes {
            force_close(app, st);
        }
    });
}

/// One native question at a time.
fn ask(app: &AppHandle, st: &Arc<App>, text: String, buttons: MessageDialogButtons, done: impl FnOnce(&AppHandle, &Arc<App>, bool) + Send + 'static) {
    if st.watch.asking.swap(true, Ordering::SeqCst) {
        return;
    }
    let mut d = app.dialog().message(text).title("Vytty").kind(MessageDialogKind::Warning).buttons(buttons);
    if let Some(w) = main_window(app) {
        d = d.parent(&w);
    }
    let (app, st) = (app.clone(), st.clone());
    d.show(move |yes| {
        st.watch.asking.store(false, Ordering::SeqCst);
        done(&app, &st, yes);
    });
}

/// Loads the page again. Its tabs are gone then, so their connections are
/// closed when it subscribes (commands.rs).
fn reload(app: &AppHandle, st: &App) {
    st.watch.pong();
    if let Some(w) = main_window(app) {
        if let Err(e) = w.reload() {
            eprintln!("[vytty] reload: {e}");
        }
    }
}

/// Pings the page while the window is up, and helps when it does not start.
pub fn start(app: &AppHandle, st: &Arc<App>) {
    let (app, st) = (app.clone(), st.clone());
    tauri::async_runtime::spawn(async move {
        let started = Instant::now();
        while !st.ready.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(500)).await;
            if started.elapsed() > START_TIME && !st.launch.smoke_test && !st.failed.load(Ordering::SeqCst) {
                not_starting(&app, &st);
                break;
            }
        }
        loop {
            tokio::time::sleep(PING_EVERY).await;
            if !st.ready.load(Ordering::SeqCst) || st.allow_close.load(Ordering::SeqCst) {
                continue;
            }
            // Counted on the main thread: while that is busy (a native drag, a
            // moved window) the page cannot get the ping.
            let (a, s) = (app.clone(), st.clone());
            let _ = app.run_on_main_thread(move || {
                // Stopped in the debugger.
                if main_window(&a).is_none_or(|w| w.is_devtools_open()) {
                    s.watch.missed.store(0, Ordering::SeqCst);
                    return;
                }
                let missed = s.watch.missed.fetch_add(1, Ordering::SeqCst);
                s.emit(Event::Ping);
                if missed == PINGS_MISSED {
                    not_responding(&a, &s);
                }
            });
        }
    });
}

fn not_responding(app: &AppHandle, st: &Arc<App>) {
    let live = st.mgr.live();
    let lost = if live > 0 { format!("\n\nReloading closes {live} connected session{}.", if live == 1 { "" } else { "s" }) } else { String::new() };
    ask(app, st, format!("The window does not respond.{lost}"), MessageDialogButtons::OkCancelCustom("Reload".into(), "Wait".into()), |app, st, yes| {
        if yes {
            // It may have come back while the question was open.
            if st.watch.missed.load(Ordering::SeqCst) > 0 {
                reload(app, st);
            }
        } else {
            st.watch.missed.store(0, Ordering::SeqCst);
        }
    });
}

fn not_starting(app: &AppHandle, st: &Arc<App>) {
    let dir = st.paths.data_dir.clone();
    let text = format!("The window does not load.\n\nThe data folder is {}. If this happens at every start, a damaged file in it or the web view may be the cause.", dir.display());
    if let Some(w) = main_window(app) {
        let _ = w.show();
    }
    ask(app, st, text, MessageDialogButtons::OkCancelCustom("Open data folder".into(), "Close".into()), move |app, st, yes| {
        if yes {
            let _ = open::that_detached(&dir);
        } else if !st.ready.load(Ordering::SeqCst) {
            force_close(app, st);
        }
    });
}

/// The process that draws the page ended (out of memory, a driver, a crash).
/// Loads the page again, unless that does not help.
pub fn page_crashed(app: &AppHandle, st: &Arc<App>, why: &str) {
    eprintln!("[vytty] the page crashed: {why}");
    let often = {
        let mut g = st.watch.crashes.lock().unwrap();
        g.retain(|t| t.elapsed() < Duration::from_secs(60));
        g.push(Instant::now());
        g.len() > 3
    };
    if often {
        ask(app, st, format!("The window keeps crashing ({why})."), MessageDialogButtons::OkCancelCustom("Try again".into(), "Quit".into()), |app, st, yes| if yes { reload(app, st) } else { force_close(app, st) });
    } else {
        st.reloaded.store(true, Ordering::SeqCst);
        reload(app, st);
    }
}

/// The whole web view ended: only a new process brings it back.
#[cfg(windows)]
pub fn web_view_gone(app: &AppHandle, st: &Arc<App>) {
    ask(app, st, "WebView2, which draws the window, has stopped. Vytty has to start again.".into(), MessageDialogButtons::OkCancelCustom("Restart".into(), "Quit".into()), |app, st, yes| {
        st.allow_close.store(true, Ordering::SeqCst);
        st.mgr.close_all();
        st.logger.flush();
        if yes {
            app.request_restart();
        } else {
            force_close(app, st);
        }
    });
}

/// The page may only show the UI: a dropped file or a link must not replace it.
pub fn is_own_page(url: &tauri::Url) -> bool {
    match url.scheme() {
        "tauri" => url.host_str() == Some("localhost"),
        "http" | "https" => url.host_str() == Some("tauri.localhost"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::is_own_page;

    #[test]
    fn only_the_ui_is_shown() {
        for ok in ["tauri://localhost", "tauri://localhost/index.html", "http://tauri.localhost/", "https://tauri.localhost/index.html#x"] {
            assert!(is_own_page(&ok.parse().unwrap()), "{ok}");
        }
        for bad in ["file:///etc/hosts", "file:///C:/Users/me/a.png", "http://localhost/", "https://example.com/", "http://tauri.localhost.example.com/", "data:text/html,x", "about:blank"] {
            assert!(!is_own_page(&bad.parse().unwrap()), "{bad}");
        }
    }
}
