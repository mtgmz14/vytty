//! Connections against real servers started by the test: an SSH server (russh)
//! with password login, an echoing shell and direct-tcpip forwarding (for the
//! jump host), and a Telnet server that negotiates NAWS and asks for a login.
use russh::server::{Auth, Msg, Session};
use russh::{Channel, ChannelId, MethodKind, MethodSet};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use vytty_core::conn::Manager;
use vytty_core::events::{Event, Ui};
use vytty_core::logger::Logger;
use vytty_core::paths::Paths;
use vytty_core::store::Store;
use vytty_core::vault::Vault;

// ------------------------------------------------------------------ harness

struct Rec {
    events: Mutex<Vec<Event>>,
    answers: Mutex<HashMap<String, Value>>,
    ui: OnceLock<Weak<Ui>>,
}

impl Rec {
    fn text(&self, id: &str) -> String {
        self.events.lock().unwrap().iter().filter_map(|e| match e { Event::Data { id: i, data } if i == id => Some(data.clone()), _ => None }).collect()
    }
    fn closed(&self, id: &str) -> Option<String> {
        self.events.lock().unwrap().iter().find_map(|e| match e { Event::Closed { id: i, reason } if i == id => Some(reason.clone()), _ => None })
    }
    fn status(&self, id: &str) -> Option<String> {
        self.events.lock().unwrap().iter().rev().find_map(|e| match e { Event::Status { id: i, state, .. } if i == id => Some(state.clone()), _ => None })
    }
    fn prompts(&self, kind: &str) -> Vec<Value> {
        self.events.lock().unwrap().iter().filter_map(|e| match e { Event::Prompt { kind: k, payload, .. } if k == kind => Some(payload.clone()), _ => None }).collect()
    }
}

impl Harness {
    /// Today's events log (Vytty-events#YYYY-MM-DD.log in the log folder).
    fn events_log(&self) -> String {
        self.mgr.logger.flush();
        let file = self.mgr.logger.events_file();
        assert!(file.starts_with(self.dir.join("logs")), "{file:?}");
        std::fs::read_to_string(file).unwrap_or_default()
    }
}

/// The lines in the terminal text that are ours, without colours.
fn notes(text: &str) -> Vec<String> {
    text.split("\r\n").filter_map(|l| l.find("[Vytty ").map(|i| l[i..].replace("\x1b[0m", ""))).collect()
}

struct Harness {
    mgr: Arc<Manager>,
    rec: Arc<Rec>,
    dir: PathBuf,
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn harness(answers: &[(&str, Value)]) -> Harness {
    let dir = std::env::temp_dir().join(format!("vytty-conn-{}", vytty_core::util::uid()));
    let paths = Paths::new(dir.clone());
    paths.ensure_dirs().unwrap();
    let rec = Arc::new(Rec { events: Mutex::new(vec![]), answers: Mutex::new(answers.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()), ui: OnceLock::new() });
    let r2 = rec.clone();
    let ui = Ui::new(Arc::new(move |ev: Event| {
        if let Event::Prompt { req_id, kind, .. } = &ev {
            let answer = r2.answers.lock().unwrap().get(kind).cloned().unwrap_or(Value::Null);
            if let Some(ui) = r2.ui.get().and_then(|w| w.upgrade()) {
                ui.reply(*req_id, answer);
            }
        }
        r2.events.lock().unwrap().push(ev);
    }));
    rec.ui.set(Arc::downgrade(&ui)).ok();
    let store = Arc::new(Store::new(paths.clone()));
    let vault = Arc::new(Vault::new(paths.vault.clone()));
    vault.create("").unwrap();
    let settings = Arc::new(RwLock::new(store.get_settings()));
    let logger = Logger::new(paths.default_logs.clone());
    Harness { mgr: Manager::new(ui, store, vault, settings, logger), rec, dir }
}

async fn until(what: &str, ms: u64, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("timed out waiting for {what}");
}

fn secret(pw: &str) -> Map<String, Value> {
    [("password".to_string(), json!(pw))].into_iter().collect()
}

// --------------------------------------------------------------- SSH server

#[derive(Clone)]
struct SshServer {
    prompt: String,
    forward: bool,
    live: Arc<AtomicUsize>,
}

struct SshConn(SshServer, std::collections::HashSet<ChannelId>);

impl Drop for SshConn {
    fn drop(&mut self) {
        self.0.live.fetch_sub(1, Ordering::SeqCst);
    }
}

impl russh::server::Handler for SshConn {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        if user == "admin" && password == "secret" {
            Ok(Auth::Accept)
        } else {
            Ok(Auth::Reject { proceed_with_methods: Some(MethodSet::from(&[MethodKind::Password][..])), partial_success: false })
        }
    }

    async fn channel_open_session(&mut self, _channel: Channel<Msg>, reply: russh::server::ChannelOpenHandle, _s: &mut Session) -> Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }

    async fn shell_request(&mut self, channel: ChannelId, session: &mut Session) -> Result<(), Self::Error> {
        self.1.insert(channel);
        session.data(channel, format!("Welcome\r\n{}", self.0.prompt).into_bytes())?;
        Ok(())
    }

    async fn data(&mut self, channel: ChannelId, data: &[u8], session: &mut Session) -> Result<(), Self::Error> {
        // Echo on the shell only (forwarded channels carry their own data).
        if self.1.contains(&channel) {
            match data {
                // The shell exits: exit status, EOF, close.
                b"exit\r" => {
                    session.exit_status_request(channel, 3)?;
                    session.eof(channel)?;
                    session.close(channel)?;
                }
                // The server goes away without a word.
                b"crash\r" => return Err(russh::Error::Disconnect),
                _ => session.data(channel, data.to_vec())?,
            }
        }
        Ok(())
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host: &str,
        port: u32,
        _oa: &str,
        _op: u32,
        reply: russh::server::ChannelOpenHandle,
        _s: &mut Session,
    ) -> Result<(), Self::Error> {
        if !self.0.forward {
            reply.reject(russh::ChannelOpenFailure::AdministrativelyProhibited).await;
            return Ok(());
        }
        match tokio::net::TcpStream::connect((host, port as u16)).await {
            Ok(mut tcp) => {
                reply.accept().await;
                tokio::spawn(async move {
                    let mut st = channel.into_stream();
                    let _ = tokio::io::copy_bidirectional(&mut tcp, &mut st).await;
                });
            }
            Err(_) => reply.reject(russh::ChannelOpenFailure::ConnectFailed).await,
        }
        Ok(())
    }
}

async fn ssh_server(prompt: &str, forward: bool) -> (SocketAddr, Arc<AtomicUsize>) {
    let key = russh::keys::decode_secret_key(include_str!("data/host_ed25519"), None).unwrap();
    let config = Arc::new(russh::server::Config {
        keys: vec![key],
        auth_rejection_time: Duration::from_millis(10),
        auth_rejection_time_initial: Some(Duration::from_millis(0)),
        ..Default::default()
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let live = Arc::new(AtomicUsize::new(0));
    let srv = SshServer { prompt: prompt.to_string(), forward, live: live.clone() };
    tokio::spawn(async move {
        loop {
            let Ok((sock, _)) = listener.accept().await else { break };
            srv.live.fetch_add(1, Ordering::SeqCst);
            let cfg = config.clone();
            let h = SshConn(srv.clone(), Default::default());
            tokio::spawn(async move {
                if let Ok(running) = russh::server::run_stream(cfg, sock, h).await {
                    let _ = running.await;
                }
            });
        }
    });
    (addr, live)
}

fn ssh_session(id: &str, addr: SocketAddr) -> Value {
    json!({ "id": id, "name": "sw1", "protocol": "ssh", "host": "127.0.0.1", "port": addr.port(), "username": "admin" })
}

// -------------------------------------------------------------------- tests

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ssh_host_key_prompt_stored_password_echo_close() {
    let (addr, _) = ssh_server("SW1#", false).await;
    let h = harness(&[("hostkey", json!(true))]);
    h.mgr.vault.set("s1", &secret("secret")).unwrap();
    h.mgr.open("c1".into(), json!({ "session": ssh_session("s1", addr), "cols": 100, "rows": 30 }));
    until("prompt", 10000, || h.rec.text("c1").contains("SW1#")).await;
    assert_eq!(h.rec.prompts("hostkey").len(), 1);
    let known = h.mgr.store.known_host(&format!("[127.0.0.1]:{}", addr.port())).expect("host key remembered");
    assert!(known.starts_with("SHA256:"), "{known}");
    h.mgr.write("c1", "show ver\r");
    until("echo", 5000, || h.rec.text("c1").contains("show ver")).await;
    h.mgr.close("c1");
    until("closed", 5000, || h.rec.closed("c1").is_some()).await;
    assert_eq!(h.rec.closed("c1").unwrap(), "Closed by user");

    // The terminal: a handful of grey lines, each with the time.
    let port = addr.port();
    let lines = notes(&h.rec.text("c1"));
    eprintln!("{}", lines.join("\n"));
    for want in [
        format!("Connecting to 127.0.0.1:{port} as admin"),
        format!("Connected to 127.0.0.1:{port}"),
        "Server SSH-2.0-".into(),
        ", new host key ssh-ed25519 SHA256:".into(),
        "Host key trusted and saved".into(),
        "Server offers authentication: ".into(),
        "Authenticated as admin with the saved password".into(),
        "Opened a shell (xterm-256color, 100x30)".into(),
        "Session ended after ".into(),
    ] {
        assert!(lines.iter().any(|l| l.contains(&want)), "{want:?} in {lines:#?}");
    }
    assert!(lines.len() <= 8, "{lines:#?}");
    assert!(lines.iter().all(|l| regex::Regex::new(r"^\[Vytty \d\d:\d\d:\d\d\] ").unwrap().is_match(l)), "{lines:#?}");
    assert!(!h.rec.text("c1").contains("\x1b[33m[Vytty") && !h.rec.text("c1").contains("\x1b[31m[Vytty"), "no warnings or errors");
    assert!(h.rec.text("c1").contains("\x1b[90m[Vytty "));

    // Second connection: the key is known now, no question.
    h.mgr.open("c2".into(), json!({ "session": ssh_session("s1", addr) }));
    until("prompt 2", 10000, || h.rec.text("c2").contains("SW1#")).await;
    assert_eq!(h.rec.prompts("hostkey").len(), 1);
    assert!(notes(&h.rec.text("c2")).iter().any(|l| l.contains(", host key ssh-ed25519 SHA256:") && l.ends_with("(known)")), "{:#?}", notes(&h.rec.text("c2")));
    h.mgr.close_all();
    until("closed 2", 5000, || h.rec.closed("c2").is_some()).await;

    // The same in the events log: plain lines, one per event, tagged with the session.
    let log = h.events_log();
    eprintln!("{log}");
    assert!(!log.contains('\x1b'));
    let tag = format!("[sw1 (ssh admin@127.0.0.1:{port}) #");
    assert!(log.lines().all(|l| l.contains(&tag)), "{log}");
    for want in [
        format!("INFO  {tag}"),
        format!("Connecting to 127.0.0.1:{port} as admin"),
        "Negotiated kex ".to_string(),
        "Authenticated as admin with the saved password".into(),
        "Opened a shell (xterm-256color, 100x30)".into(),
        "Session ended after".into(),
        ": Closed by user".into(),
        ": Application closed".into(),
    ] {
        assert!(log.contains(&want), "{want:?} in {log}");
    }
    assert!(!log.contains("secret"), "no passwords in the log");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ssh_disconnect_reasons() {
    let (addr, _) = ssh_server("SW1#", false).await;
    let h = harness(&[("hostkey", json!(true))]);
    h.mgr.vault.set("s1", &secret("secret")).unwrap();
    // The shell exits on the server.
    h.mgr.open("c1".into(), json!({ "session": ssh_session("s1", addr) }));
    until("prompt", 10000, || h.rec.text("c1").contains("SW1#")).await;
    h.mgr.write("c1", "exit\r");
    until("closed", 5000, || h.rec.closed("c1").is_some()).await;
    assert_eq!(h.rec.closed("c1").unwrap(), "The server closed the session (exit status 3)");
    assert!(notes(&h.rec.text("c1")).last().unwrap().contains("Session ended after "), "{:#?}", notes(&h.rec.text("c1")));
    // The server goes away without closing the session.
    h.mgr.open("c2".into(), json!({ "session": ssh_session("s1", addr) }));
    until("prompt 2", 10000, || h.rec.text("c2").contains("SW1#")).await;
    h.mgr.write("c2", "crash\r");
    until("closed 2", 5000, || h.rec.closed("c2").is_some()).await;
    let lost = h.rec.closed("c2").unwrap();
    eprintln!("{lost}");
    assert!(lost.starts_with("Connection lost: ") || lost.starts_with("The server disconnected"), "{lost}");
    assert!(h.rec.text("c2").contains("\x1b[33m[Vytty"), "a warning: {:?}", h.rec.text("c2"));
    let log = h.events_log();
    eprintln!("{log}");
    assert!(log.contains("Session ended after") && log.contains(": The server closed the session (exit status 3)"), "{log}");
    assert!(log.lines().any(|l| l.contains(" WARN  ") && l.contains(&lost)), "{log}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ssh_refused_port_and_failed_login() {
    let h = harness(&[("hostkey", json!(true)), ("secret", json!({ "value": "nope", "save": false }))]);
    // Nothing listens on that port.
    let closed_port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    h.mgr.open("r1".into(), json!({ "session": { "id": "", "name": "sw1", "protocol": "ssh", "host": "127.0.0.1", "port": closed_port, "username": "admin" } }));
    until("refused", 10000, || h.rec.closed("r1").is_some()).await;
    assert_eq!(h.rec.closed("r1").unwrap(), format!("Error: Connection refused (127.0.0.1:{closed_port})"));
    let text = h.rec.text("r1");
    assert!(text.contains("\x1b[31m[Vytty ") && text.contains(&format!("] Connection refused (127.0.0.1:{closed_port})")), "{text:?}");
    assert!(notes(&text).iter().any(|l| l.contains("Hint: nothing listens on that port")), "{:#?}", notes(&text));
    let log = h.events_log();
    assert!(log.contains(&format!("ERROR [sw1 (ssh admin@127.0.0.1:{closed_port}) #")) && log.contains(&format!("Connection refused (127.0.0.1:{closed_port}) (hint: nothing listens")), "{log}");

    // A wrong saved password, then wrong typed ones: what was offered and tried.
    let (addr, _) = ssh_server("SW1#", false).await;
    h.mgr.vault.set("s1", &secret("wrong-pw")).unwrap();
    h.mgr.open("a1".into(), json!({ "session": ssh_session("s1", addr) }));
    until("auth failed", 10000, || h.rec.closed("a1").is_some()).await;
    assert_eq!(h.rec.closed("a1").unwrap(), "Error: Authentication failed for admin@127.0.0.1");
    assert_eq!(h.rec.prompts("secret").len(), 2);
    let lines = notes(&h.rec.text("a1"));
    eprintln!("{}", lines.join("\n"));
    for want in ["Server offers authentication: ", "The saved password for admin was not accepted", "Password for admin not accepted", "Authentication failed for admin@127.0.0.1", "Hint: check the username and the password"] {
        assert!(lines.iter().any(|l| l.contains(want)), "{want:?} in {lines:#?}");
    }
    let log = h.events_log();
    eprintln!("{log}");
    let failed = log.lines().find(|l| l.contains("ERROR") && l.contains("Authentication failed for admin@127.0.0.1 - the server offers ")).unwrap_or_else(|| panic!("{log}"));
    assert!(failed.contains("tried: the saved password - not accepted; password - not accepted; password - not accepted (hint: check the username and the password)"), "{failed}");
    assert!(!log.contains("wrong-pw") && !log.contains("nope") && !h.rec.text("a1").contains("wrong-pw"), "no passwords anywhere");
}

/// Key files that cannot be used are explained, and the login goes on with the password.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ssh_unusable_key_files() {
    let (addr, _) = ssh_server("SW1#", false).await;
    let h = harness(&[("hostkey", json!(true))]);
    h.mgr.vault.set("s1", &secret("secret")).unwrap();
    let locked = h.dir.join("locked_key");
    std::fs::write(&locked, "-----BEGIN OPENSSH PRIVATE KEY-----\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    }
    let public = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/host_ed25519.pub");
    let missing = h.dir.join("no-such-key");
    let cases = [
        (locked.clone(), format!("Cannot read the private key {}: Permission denied", locked.display())),
        (public.clone(), format!("Cannot use the private key {}: ", public.display())),
        (missing.clone(), format!("Private key not found: {}", missing.display())),
    ];
    for (i, (key, want)) in cases.iter().enumerate() {
        if i == 0 && std::fs::read(key).is_ok() {
            eprintln!("running as root - the unreadable key case is skipped");
            continue;
        }
        let id = format!("k{i}");
        let mut s = ssh_session("s1", addr);
        s["keyPath"] = json!(key);
        h.mgr.open(id.clone(), json!({ "session": s }));
        until("prompt", 10000, || h.rec.text(&id).contains("SW1#") || h.rec.closed(&id).is_some()).await;
        let lines = notes(&h.rec.text(&id));
        assert!(lines.iter().any(|l| l.contains(want.as_str())), "{want:?} in {lines:#?}");
        assert!(lines.iter().any(|l| l.contains("Authenticated as admin with the saved password")), "{lines:#?}");
        if i == 1 {
            assert!(lines.iter().any(|l| l.contains("this is a public key")), "{lines:#?}");
        }
        h.mgr.close(&id);
    }
}

/// A folder sync connection has no terminal: its events go to the events log only.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn headless_connection_logs_events() {
    let (addr, _) = ssh_server("SW1#", false).await;
    let h = harness(&[("hostkey", json!(true))]);
    h.mgr.vault.set("s1", &secret("secret")).unwrap();
    h.mgr.open("sync:j1".into(), json!({ "session": ssh_session("s1", addr), "headless": true, "logEnabled": false }));
    until("connected", 10000, || h.rec.status("sync:j1").as_deref() == Some("connected") || h.rec.closed("sync:j1").is_some()).await;
    assert_eq!(h.rec.status("sync:j1").as_deref(), Some("connected"), "{:?}", h.rec.closed("sync:j1"));
    h.mgr.close("sync:j1");
    until("closed", 5000, || h.rec.closed("sync:j1").is_some()).await;
    assert!(!h.rec.text("sync:j1").contains("[Vytty"), "no terminal lines");
    let log = h.events_log();
    let tag = format!("[sync sw1 (ssh admin@127.0.0.1:{}) #", addr.port());
    assert!(log.lines().any(|l| l.contains(&tag) && l.contains("Authenticated as admin")), "{log}");
    assert!(log.lines().any(|l| l.contains(&tag) && l.contains("Session ended after") && l.contains("Closed by user")), "{log}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn events_log_off_with_logging() {
    let (addr, _) = ssh_server("SW1#", false).await;
    let h = harness(&[("hostkey", json!(true))]);
    h.mgr.logger.configure(&json!({ "enabled": false }));
    h.mgr.vault.set("s1", &secret("secret")).unwrap();
    h.mgr.open("c1".into(), json!({ "session": ssh_session("s1", addr) }));
    until("prompt", 10000, || h.rec.text("c1").contains("SW1#")).await;
    h.mgr.close("c1");
    until("closed", 5000, || h.rec.closed("c1").is_some()).await;
    assert!(notes(&h.rec.text("c1")).iter().any(|l| l.contains("Authenticated as admin")), "the terminal still shows the steps");
    assert_eq!(h.events_log(), "", "logging.enabled = false: no events log");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ssh_changed_host_key_refused() {
    let (addr, _) = ssh_server("SW1#", false).await;
    let h = harness(&[("hostkey", json!(false))]);
    h.mgr.store.save_known_host(&format!("[127.0.0.1]:{}", addr.port()), "SHA256:somethingelse").unwrap();
    h.mgr.vault.set("s1", &secret("secret")).unwrap();
    h.mgr.open("c1".into(), json!({ "session": ssh_session("s1", addr) }));
    until("closed", 10000, || h.rec.closed("c1").is_some()).await;
    assert!(h.rec.closed("c1").unwrap().starts_with("Error"), "{:?}", h.rec.closed("c1"));
    assert_eq!(h.rec.prompts("hostkey")[0]["previous"], json!("SHA256:somethingelse"), "the UI is told the key changed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ssh_password_asked_and_retried() {
    let (addr, _) = ssh_server("SW1#", false).await;
    let h = harness(&[("hostkey", json!(true)), ("secret", json!({ "value": "secret", "save": true }))]);
    h.mgr.vault.set("s1", &secret("wrong")).unwrap();
    h.mgr.open("c1".into(), json!({ "session": ssh_session("s1", addr) }));
    until("prompt", 10000, || h.rec.text("c1").contains("SW1#")).await;
    let asked = h.rec.prompts("secret");
    assert_eq!(asked.len(), 1);
    assert!(asked[0]["label"].as_str().unwrap().starts_with("Wrong password"));
    assert_eq!(h.mgr.vault.get("s1").unwrap()["password"], json!("secret"), "the corrected password was saved");
    h.mgr.close("c1");
    until("closed", 5000, || h.rec.closed("c1").is_some()).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ssh_via_jump_host_closes_both() {
    let (target, target_live) = ssh_server("TARGET#", false).await;
    let (jump, jump_live) = ssh_server("JUMP#", true).await;
    let h = harness(&[("hostkey", json!(true))]);
    h.mgr.vault.set("s1", &secret("secret")).unwrap();
    h.mgr.vault.set("j1", &secret("secret")).unwrap();
    let mut s = ssh_session("s1", target);
    s["jump"] = json!({ "session": ssh_session("j1", jump) });
    h.mgr.open("c1".into(), json!({ "session": s }));
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end && !h.rec.text("c1").contains("TARGET#") && h.rec.closed("c1").is_none() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(h.rec.text("c1").contains("TARGET#"), "text {:?} closed {:?} prompts {:?}", h.rec.text("c1"), h.rec.closed("c1"), h.rec.prompts("hostkey"));
    let lines = notes(&h.rec.text("c1"));
    eprintln!("{}", lines.join("\n"));
    let (tp, jp) = (target.port(), jump.port());
    for want in [
        format!("Connecting to 127.0.0.1:{tp} as admin via jump host sw1"),
        format!("Jump host sw1: Connecting to 127.0.0.1:{jp} as admin"),
        format!("Jump host sw1: Connected to 127.0.0.1:{jp}"),
        "Jump host sw1: Authenticated as admin with the saved password".into(),
        format!("Jump host sw1: Tunnel to 127.0.0.1:{tp} open"),
        "] Authenticated as admin with the saved password".into(),
    ] {
        assert!(lines.iter().any(|l| l.contains(&want)), "{want:?} in {lines:#?}");
    }
    assert_eq!(jump_live.load(Ordering::SeqCst), 1);
    h.mgr.close("c1");
    until("closed", 5000, || h.rec.closed("c1").is_some()).await;
    until("jump connection closed with the tab", 5000, || jump_live.load(Ordering::SeqCst) == 0 && target_live.load(Ordering::SeqCst) == 0).await;

    // A failing target must not leave the jump connection open.
    let mut s = ssh_session("s1", target);
    s["port"] = json!(1); // nothing listens there
    s["jump"] = json!({ "session": ssh_session("j1", jump) });
    h.mgr.open("c2".into(), json!({ "session": s }));
    until("closed 2", 10000, || h.rec.closed("c2").is_some()).await;
    assert_eq!(h.rec.closed("c2").unwrap(), "Error: Jump host sw1 cannot open a connection to 127.0.0.1:1: connect failed");
    assert!(notes(&h.rec.text("c2")).iter().any(|l| l.contains("Hint: the target is down or unreachable from there")), "{:#?}", notes(&h.rec.text("c2")));
    until("jump connection ended", 5000, || jump_live.load(Ordering::SeqCst) == 0).await;

    // A jump host that cannot be reached: its errors carry its name.
    let closed_port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut s = ssh_session("s1", target);
    let mut j = ssh_session("j1", jump);
    j["port"] = json!(closed_port);
    s["jump"] = json!({ "session": j });
    h.mgr.open("c3".into(), json!({ "session": s }));
    until("closed 3", 10000, || h.rec.closed("c3").is_some()).await;
    assert_eq!(h.rec.closed("c3").unwrap(), format!("Error: Jump host sw1: Connection refused (127.0.0.1:{closed_port})"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn telnet_naws_auto_login_and_utf8() {
    const IAC: u8 = 255;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let received = Arc::new(Mutex::new(Vec::<u8>::new()));
    let rx = received.clone();
    tokio::spawn(async move {
        let (mut s, _) = listener.accept().await.unwrap();
        s.write_all(&[IAC, 253, 31]).await.unwrap(); // DO NAWS
        s.write_all(b"\r\nUser Access Verification\r\n\r\nUsername: ").await.unwrap();
        let mut buf = [0u8; 4096];
        let mut stage = 0;
        loop {
            let n = match s.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            rx.lock().unwrap().extend_from_slice(&buf[..n]);
            let all = rx.lock().unwrap().clone();
            let text = String::from_utf8_lossy(&all).to_string();
            if stage == 0 && text.contains("netops\r") {
                stage = 1;
                s.write_all(b"Password: ").await.unwrap();
            } else if stage == 1 && text.contains("t3lnet\r") {
                stage = 2;
                s.write_all(b"\r\nR1#").await.unwrap();
            } else if stage == 2 {
                s.write_all(&buf[..n]).await.unwrap();
            }
        }
    });
    let h = harness(&[]);
    h.mgr.vault.set("t1", &secret("t3lnet")).unwrap();
    h.mgr.open("c1".into(), json!({ "session": { "id": "t1", "name": "r1", "protocol": "telnet", "host": "127.0.0.1", "port": port, "username": "netops" }, "cols": 100, "rows": 30 }));
    until("logged in", 10000, || h.rec.text("c1").contains("R1#")).await;
    h.mgr.write("c1", "ÿ");
    until("echo", 5000, || received.lock().unwrap().windows(2).any(|w| w == [0xc3, 0xbf])).await;
    let all = received.lock().unwrap().clone();
    assert!(all.windows(3).any(|w| w == [IAC, 251, 31]), "WILL NAWS");
    assert!(all.windows(9).any(|w| w == [IAC, 250, 31, 0, 100, 0, 30, IAC, 240]), "window size 100x30");
    h.mgr.resize("c1", 120, 40);
    until("new size", 5000, || received.lock().unwrap().windows(9).any(|w| w == [IAC, 250, 31, 0, 120, 0, 40, IAC, 240])).await;
    h.mgr.close("c1");
    until("closed", 5000, || h.rec.closed("c1").is_some()).await;
    // The session log went to the device's file (prompt "R1#").
    h.mgr.logger.flush();
    let logs = vytty_core::logger::read_dir_file_names(&h.dir.join("logs"));
    assert!(logs.iter().any(|f| f.starts_with("R1#")), "{logs:?}");
    let lines = notes(&h.rec.text("c1"));
    assert!(lines.iter().any(|l| l.contains(&format!("Connecting to 127.0.0.1:{port}"))) && lines.iter().any(|l| l.contains(&format!("Connected to 127.0.0.1:{port}"))), "{lines:#?}");
    // Auto-login steps go to the events log only (a line in the terminal would land after the prompt).
    assert!(!lines.iter().any(|l| l.contains("Auto-login")), "{lines:#?}");
    let log = h.events_log();
    assert!(log.contains("Auto-login: username prompt seen, sent the username netops") && log.contains("Auto-login: password prompt seen, sent the saved password"), "{log}");
    assert!(!log.contains("t3lnet"), "no passwords in the log");
    let session_log = std::fs::read_to_string(h.dir.join("logs").join(logs.iter().find(|f| f.starts_with("R1#")).unwrap())).unwrap();
    assert!(session_log.contains(&format!("Connected to 127.0.0.1:{port}")), "the steps are in the session log too: {session_log}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn telnet_failed_auto_login_and_remote_close() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut s, _) = listener.accept().await.unwrap();
        s.write_all(b"Username: ").await.unwrap();
        let mut buf = [0u8; 256];
        let mut seen = String::new();
        let mut stage = 0;
        loop {
            let n = match s.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            seen.push_str(&String::from_utf8_lossy(&buf[..n]));
            if stage == 0 && seen.contains('\r') {
                stage = 1;
                seen.clear();
                s.write_all(b"Password: ").await.unwrap();
            } else if stage == 1 && seen.contains('\r') {
                s.write_all(b"\r\n% Login invalid\r\n\r\nUsername: ").await.unwrap();
                tokio::time::sleep(Duration::from_millis(300)).await;
                break; // and hang up
            }
        }
    });
    let h = harness(&[]);
    h.mgr.vault.set("t2", &secret("wrong")).unwrap();
    h.mgr.open("c1".into(), json!({ "session": { "id": "t2", "name": "r2", "protocol": "telnet", "host": "127.0.0.1", "port": port, "username": "netops" } }));
    until("closed", 10000, || h.rec.closed("c1").is_some()).await;
    assert_eq!(h.rec.closed("c1").unwrap(), "Connection closed by remote host");
    let log = h.events_log();
    assert!(log.lines().any(|l| l.contains(" WARN  ") && l.contains("Auto-login: the device asks for the username again")), "{log}");
    assert!(log.lines().any(|l| l.contains(" WARN  ") && l.contains("Session ended after") && l.contains("Connection closed by remote host")), "{log}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn telnet_unreachable_times_out() {
    let h = harness(&[]);
    {
        let mut s = h.mgr.settings.write().unwrap();
        s["ssh"]["readyTimeout"] = json!(1500);
    }
    let started = Instant::now();
    h.mgr.open("c1".into(), json!({ "session": { "protocol": "telnet", "host": "10.255.255.1", "port": 23 } }));
    until("closed", 6000, || h.rec.closed("c1").is_some()).await;
    assert!(started.elapsed() < Duration::from_secs(4));
    assert!(h.rec.closed("c1").unwrap().starts_with("Error"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_while_connecting_is_immediate() {
    // A server that accepts the TCP connection and then never says a word.
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = silent.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut keep = vec![];
        while let Ok((s, _)) = silent.accept().await {
            keep.push(s);
        }
    });
    let h = harness(&[]);
    h.mgr.open("c1".into(), json!({ "session": { "protocol": "ssh", "host": "127.0.0.1", "port": port, "username": "x" } }));
    tokio::time::sleep(Duration::from_millis(100)).await;
    h.mgr.close("c1");
    until("closed", 2000, || h.rec.closed("c1").is_some()).await;
    assert_eq!(h.rec.closed("c1").unwrap(), "Closed by user");
    assert!(h.events_log().contains(" without connecting: Closed by user"), "{}", h.events_log());
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_shell_runs_and_reports_exit() {
    let h = harness(&[]);
    h.mgr.open("c1".into(), json!({ "session": { "protocol": "local", "shell": "/bin/sh", "shellArgs": "-c 'echo hello-from-pty; exit 3'" } }));
    until("exit", 10000, || h.rec.closed("c1").is_some()).await;
    assert!(h.rec.text("c1").contains("hello-from-pty"));
    assert_eq!(h.rec.closed("c1").unwrap(), "Process exited with code 3");
    let lines = notes(&h.rec.text("c1"));
    assert!(lines.iter().any(|l| l.contains("Started /bin/sh -c 'echo hello-from-pty; exit 3' (pid ")), "{lines:#?}");
    assert!(h.events_log().contains("Session ended after") && h.events_log().contains(": Process exited with code 3"), "{}", h.events_log());

    // A shell that does not exist.
    h.mgr.open("c2".into(), json!({ "session": { "protocol": "local", "shell": "/no/such/shell" } }));
    until("failed", 10000, || h.rec.closed("c2").is_some()).await;
    assert!(h.rec.closed("c2").unwrap().starts_with("Error: Cannot start /no/such/shell"), "{:?}", h.rec.closed("c2"));
    assert!(notes(&h.rec.text("c2")).iter().any(|l| l.contains("Hint: check the shell")), "{:#?}", notes(&h.rec.text("c2")));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn serial_port_that_does_not_exist() {
    let h = harness(&[]);
    h.mgr.open("c1".into(), json!({ "session": { "protocol": "serial", "serialPath": "/dev/vytty-no-such-port", "baudRate": 115200 } }));
    until("failed", 10000, || h.rec.closed("c1").is_some()).await;
    let reason = h.rec.closed("c1").unwrap();
    assert!(reason.starts_with("Error: Cannot open /dev/vytty-no-such-port"), "{reason}");
    let lines = notes(&h.rec.text("c1"));
    eprintln!("{}", lines.join("\n"));
    assert!(lines.iter().any(|l| l.contains("Opening /dev/vytty-no-such-port: 115200 baud, 8 data bits, no parity, 1 stop bit, no flow control")), "{lines:#?}");
    assert!(lines.iter().any(|l| l.contains("Hint: ") && l.contains("ports on this computer")), "{lines:#?}");
}
