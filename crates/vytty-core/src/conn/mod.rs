//! All terminal backends: SSH (with jump host, port forwarding and SFTP),
//! Telnet (with a small option negotiator and auto-login), Serial and local
//! shells. Each connection has a backend task that talks to the device and a
//! "pump" task that turns its output into text for the window (logging,
//! auto-login and startup commands on the way).
//!
//! The steps of a connection (connecting, server, host key, logins, the shell,
//! the end) and every error are events: a "[Vytty HH:MM:SS]" line in the
//! terminal (grey, yellow for warnings, red for errors) and a plain line in
//! the app-wide events log (see the logger).
pub mod flow;
pub mod local;
pub mod serial;
pub mod sftp;
pub mod ssh;
pub mod sync;
pub mod telnet;

use crate::events::{Event, Ui};
use crate::logger::{fallback_host, one_line, time_stamp, Level, Logger, SessionLog};
use crate::store::Store;
use crate::util::{s, Obj};
use crate::vault::Vault;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

/// A terminal line of ours: "[Vytty 14:02:11] text", grey / yellow / red.
pub fn note_line(level: Level, time: &str, text: &str) -> String {
    let color = match level {
        Level::Info => "90",
        Level::Warn => "33",
        Level::Error => "31",
    };
    format!("\x1b[{color}m[Vytty {time}] {text}\x1b[0m\r\n")
}

/// Where the events of a connection go: the terminal (also kept in the
/// session log) and the app-wide events log. Headless connections (folder
/// sync) have no terminal, their events go to the events log only.
#[derive(Clone)]
pub struct Events {
    logger: Arc<Logger>,
    tag: Arc<str>,
    prefix: Arc<str>,
    out: Option<UnboundedSender<Out>>,
}

impl Events {
    pub fn new(logger: Arc<Logger>, tag: &str, out: Option<UnboundedSender<Out>>) -> Self {
        Events { logger, tag: tag.into(), prefix: "".into(), out }
    }

    /// The same events, each line starting with `prefix` ("Jump host j1: ").
    pub fn prefixed(&self, prefix: &str) -> Events {
        Events { prefix: format!("{}{prefix}", self.prefix).into(), ..self.clone() }
    }

    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    pub fn info(&self, text: impl AsRef<str>) {
        self.emit(Level::Info, text.as_ref(), true);
    }

    pub fn warn(&self, text: impl AsRef<str>) {
        self.emit(Level::Warn, text.as_ref(), true);
    }

    pub fn error(&self, text: impl AsRef<str>) {
        self.emit(Level::Error, text.as_ref(), true);
    }

    /// Events log only: details that would clutter the terminal, and anything
    /// once the shell runs (a line then would land in the middle of its output).
    pub fn quiet(&self, level: Level, text: impl AsRef<str>) {
        self.emit(level, text.as_ref(), false);
    }

    /// An error: in the terminal its text and the hint (the steps before it
    /// are there already), in the events log one line with the details too.
    pub fn fail(&self, d: &Diag) {
        let text = format!("{}{}", self.prefix, one_line(&d.text));
        let mut logged = text.clone();
        if let Some(x) = &d.detail {
            logged.push_str(&format!(" - {}", one_line(x)));
        }
        if let Some(h) = &d.hint {
            logged.push_str(&format!(" (hint: {})", one_line(h)));
        }
        self.logger.event(&self.tag, Level::Error, &logged);
        self.show(Level::Error, &text);
        if let Some(h) = &d.hint {
            self.show(Level::Info, &format!("Hint: {}", one_line(h)));
        }
    }

    fn emit(&self, level: Level, text: &str, terminal: bool) {
        let text = format!("{}{}", self.prefix, one_line(text));
        self.logger.event(&self.tag, level, &text);
        if terminal {
            self.show(level, &text);
        }
    }

    fn show(&self, level: Level, text: &str) {
        if let Some(o) = &self.out {
            let _ = o.send(Out::Note(note_line(level, &time_stamp(), text)));
        }
    }
}

/// An error with a precise text, details for the events log (what was
/// tried) and, where it helps, a hint for the user.
#[derive(Debug, Clone)]
pub struct Diag {
    pub text: String,
    pub detail: Option<String>,
    pub hint: Option<String>,
}

impl std::fmt::Display for Diag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for Diag {}

pub fn diag(text: impl Into<String>, hint: Option<&str>) -> anyhow::Error {
    anyhow::Error::new(Diag { text: text.into(), detail: None, hint: hint.map(String::from) })
}

/// A network error in words, with a hint.
pub fn io_explain(e: &std::io::Error) -> (String, Option<&'static str>) {
    use std::io::ErrorKind as K;
    let (text, hint) = match e.kind() {
        K::ConnectionRefused => ("Connection refused", Some("nothing listens on that port, or a firewall rejects the connection - check the port and that the service is running")),
        K::TimedOut => ("Connection timed out", Some("the host is down, or a firewall drops the connection")),
        K::NetworkUnreachable => ("Network unreachable", Some("this computer has no route to that network - check the network connection, the VPN and the address")),
        K::HostUnreachable => ("No route to host", Some("the host does not answer on its network - is it up, and is the address right?")),
        K::ConnectionReset => ("Connection reset by the remote side", Some("the server or a firewall on the way dropped the connection")),
        K::ConnectionAborted => ("Connection aborted", None),
        K::AddrNotAvailable => ("Address not available", Some("that address cannot be reached from this computer")),
        K::PermissionDenied => ("Permission denied", Some("a local firewall or security software blocks the connection")),
        K::UnexpectedEof | K::BrokenPipe => ("The connection was closed", None),
        _ => return (e.to_string(), None),
    };
    (text.to_string(), hint)
}

/// "host:port", with brackets around an IPv6 address.
pub fn host_port(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// "0.4 s", "42 s", "3m 12s", "1h 02m 03s", "2d 03h 04m".
pub fn fmt_duration(d: Duration) -> String {
    if d < Duration::from_secs(10) {
        return format!("{:.1} s", d.as_secs_f64());
    }
    let s = d.as_secs();
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{}m {:02}s", s / 60, s % 60),
        3600..86400 => format!("{}h {:02}m {:02}s", s / 3600, s / 60 % 60, s % 60),
        _ => format!("{}d {:02}h {:02}m", s / 86400, s / 3600 % 24, s / 60 % 60),
    }
}

/// Resolves `host` and connects to its addresses in turn, saying what the
/// name resolved to, which address answered and why the others did not.
pub async fn tcp_connect(ev: &Events, host: &str, port: u16, timeout: Duration) -> anyhow::Result<tokio::net::TcpStream> {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let (addrs, resolved) = match bare.parse::<std::net::IpAddr>() {
        Ok(ip) => (vec![SocketAddr::new(ip, port)], None),
        Err(_) => {
            let found = tokio::time::timeout(timeout, tokio::net::lookup_host((bare, port)))
                .await
                .map_err(|_| diag(format!("DNS lookup of {bare} timed out after {}", fmt_duration(timeout)), Some("check the DNS servers of this computer and the VPN")))?
                .map_err(|e| diag(format!("Cannot resolve the host name {bare}: {e}"), Some("check the spelling of the host name, the DNS servers and the VPN")))?;
            let mut v: Vec<SocketAddr> = vec![];
            for a in found {
                if !v.contains(&a) {
                    v.push(a);
                }
            }
            if v.is_empty() {
                return Err(diag(format!("The host name {bare} has no addresses"), Some("check the DNS records of the host")));
            }
            let list = v.iter().map(|a| a.ip().to_string()).collect::<Vec<_>>().join(", ");
            (v, Some(list))
        }
    };
    let deadline = Instant::now() + timeout;
    let mut last = (String::new(), None);
    for (i, a) in addrs.iter().enumerate() {
        let left = (addrs.len() - i) as u32;
        let remaining = deadline.saturating_duration_since(Instant::now());
        // Several addresses (IPv6 and IPv4): a silent one must leave time for the next.
        let wait = if left > 1 { (remaining / left).max(Duration::from_secs(2)) } else { remaining.max(Duration::from_secs(1)) };
        last = match tokio::time::timeout(wait, tokio::net::TcpStream::connect(a)).await {
            Ok(Ok(sock)) => {
                let names = resolved.as_ref().map(|r| format!(" ({bare} is {r})")).unwrap_or_default();
                ev.info(format!("Connected to {a}{names}"));
                return Ok(sock);
            }
            Ok(Err(e)) => {
                let (text, hint) = io_explain(&e);
                (format!("{text} ({a})"), hint)
            }
            Err(_) => (format!("No answer from {a} within {}", fmt_duration(wait)), Some("the host is down, or a firewall drops the connection")),
        };
        if i + 1 < addrs.len() {
            ev.warn(format!("{} - trying the next address", last.0));
        }
    }
    Err(diag(last.0, last.1))
}

/// How serious the end of a connection is, from its reason.
pub fn end_level(reason: &str) -> Level {
    if reason.starts_with("Error") {
        Level::Error
    } else if ["Connection lost", "The server disconnected", "Connection closed by remote host", "Serial port closed"].iter().any(|p| reason.starts_with(p)) {
        Level::Warn
    } else {
        Level::Info
    }
}

/// The end of a connection: (level, terminal line, events log line). The
/// terminal gets only how long it lasted, the window shows the reason right
/// below it. None after a failed attempt (its error is the last word).
pub fn end_event(reason: &str, connected: Option<Duration>, total: Duration) -> Option<(Level, String, String)> {
    let level = end_level(reason);
    match connected {
        Some(d) => {
            let short = format!("Session ended after {}", fmt_duration(d));
            Some((level, short.clone(), format!("{short}: {reason}")))
        }
        None if level == Level::Error => None,
        None => {
            let line = format!("Ended after {} without connecting: {reason}", fmt_duration(total));
            Some((level, line.clone(), line))
        }
    }
}

static CONN_SEQ: AtomicU64 = AtomicU64::new(0);

/// From the window to the backend.
#[derive(Debug)]
pub enum Cmd {
    Write(Vec<u8>),
    Resize(u16, u16),
}

/// Data from the window that a person did not type: the terminal's own
/// answers and mouse / focus reports start with ESC, and a bare Enter only
/// asks for a prompt.
fn is_typing(data: &str) -> bool {
    !data.starts_with('\x1b') && data.bytes().any(|b| b != b'\r' && b != b'\n')
}

/// From the backend to the pump.
pub enum Out {
    Data(Vec<u8>),
    /// Our own messages, shown in the terminal (and logged).
    Note(String),
    Status(&'static str, String),
    /// Connected: start auto-login (Telnet / Serial) and the startup commands.
    Connected { auto_login: bool },
    End(String),
}

pub struct Conn {
    pub id: String,
    pub session: Value,
    pub secret: Obj,
    size: Mutex<(u16, u16)>,
    tx: UnboundedSender<Cmd>,
    pub out: UnboundedSender<Out>,
    closed: AtomicBool,
    /// SSH: the client, for SFTP and port forwards.
    pub ssh: Mutex<Option<ssh::Client>>,
    pub sftp: tokio::sync::Mutex<Option<Arc<russh_sftp::client::SftpSession>>>,
    /// Stops the SFTP transfers that are running.
    pub(crate) cancel_transfers: tokio::sync::Notify,
    /// No terminal: the connection only serves SFTP (folder sync).
    pub headless: bool,
    /// Progress and errors, for the terminal and the events log.
    pub ev: Events,
    /// Output on its way to the terminal.
    pub flow: flow::Flow,
    /// The user typed something: auto-login leaves the rest to them.
    typed: AtomicBool,
    /// A question to the user was cancelled, or nobody has answered it.
    pub(crate) unanswered: AtomicBool,
    /// Why it could not connect.
    pub(crate) failed: Mutex<Option<String>>,
    /// Why to stop. Not part of the output queue, so it takes effect at once.
    stop: Mutex<Option<String>>,
    stopping: tokio::sync::Notify,
    tasks: Mutex<Vec<tokio::task::AbortHandle>>,
    kill: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
}

impl Conn {
    pub fn size(&self) -> (u16, u16) {
        *self.size.lock().unwrap()
    }
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }
    pub fn note(&self, text: impl Into<String>) {
        let _ = self.out.send(Out::Note(text.into()));
    }
    /// Output for the terminal.
    pub fn output(&self, data: Vec<u8>) {
        self.flow.add(data.len());
        let _ = self.out.send(Out::Data(data));
    }
    /// Ends the connection now, whatever is still queued.
    pub fn stop(&self, reason: &str) {
        self.stop.lock().unwrap().get_or_insert_with(|| reason.to_string());
        self.stopping.notify_one();
    }
    pub fn add_task(&self, h: tokio::task::AbortHandle) {
        if self.is_closed() {
            h.abort();
        } else {
            self.tasks.lock().unwrap().push(h);
        }
    }
    pub fn on_close(&self, f: Box<dyn FnOnce() + Send>) {
        if self.is_closed() {
            f();
        } else {
            self.kill.lock().unwrap().push(f);
        }
    }
    pub fn proto(&self) -> String {
        s(self.session.get("protocol"))
    }
}

pub fn describe(sess: &Value) -> String {
    let g = |k: &str| s(sess.get(k));
    let port = |d: &str| {
        let p = g("port");
        if p.is_empty() || p == "0" {
            d.to_string()
        } else {
            p
        }
    };
    match g("protocol").as_str() {
        "ssh" => format!("ssh {}{}:{}", if g("username").is_empty() { String::new() } else { format!("{}@", g("username")) }, g("host"), port("22")),
        "telnet" => format!("telnet {}:{}", g("host"), port("23")),
        "serial" => format!("serial {} {}", g("serialPath"), if g("baudRate").is_empty() { "9600".into() } else { g("baudRate") }),
        "local" => format!("local {}", if g("shell").is_empty() { local::default_shell() } else { g("shell") }),
        p => p.to_string(),
    }
}

pub fn split_args(s: &str) -> Vec<String> {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""([^"]*)"|'([^']*)'|(\S+)"#).unwrap());
    RE.captures_iter(s).map(|c| c.get(1).or(c.get(2)).or(c.get(3)).unwrap().as_str().to_string()).collect()
}

/// Downloads for dragging files out, shared by concurrent requests for the same files.
type DragCache = Mutex<HashMap<String, Arc<tokio::sync::OnceCell<Result<Vec<String>, String>>>>>;

/// Shared state of all connections.
pub struct Manager {
    pub ui: Arc<Ui>,
    pub store: Arc<Store>,
    pub vault: Arc<Vault>,
    pub settings: Arc<RwLock<Value>>,
    pub logger: Arc<Logger>,
    conns: Mutex<HashMap<String, Arc<Conn>>>,
    pub(crate) drag_cache: DragCache,
    pub(crate) syncs: Mutex<HashMap<String, sync::Running>>,
    pub(crate) syncs_state: Mutex<HashMap<String, Value>>,
    pub(crate) sync_answers: Mutex<HashMap<String, bool>>,
    /// Sync jobs look again now.
    pub(crate) sync_wake: tokio::sync::Notify,
}

impl Manager {
    pub fn new(ui: Arc<Ui>, store: Arc<Store>, vault: Arc<Vault>, settings: Arc<RwLock<Value>>, logger: Arc<Logger>) -> Arc<Self> {
        Arc::new(Manager { ui, store, vault, settings, logger, conns: Mutex::new(HashMap::new()), drag_cache: Mutex::new(HashMap::new()), syncs: Mutex::new(HashMap::new()), syncs_state: Mutex::new(HashMap::new()), sync_answers: Mutex::new(HashMap::new()), sync_wake: tokio::sync::Notify::new() })
    }

    pub fn setting(&self, path: &[&str]) -> Value {
        let s = self.settings.read().unwrap();
        let mut v = &*s;
        for p in path {
            match v.get(*p) {
                Some(x) => v = x,
                None => return Value::Null,
            }
        }
        v.clone()
    }

    pub fn get(&self, id: &str) -> Option<Arc<Conn>> {
        self.conns.lock().unwrap().get(id).cloned()
    }

    /// The stored secret of a session, falling back to its credential profile.
    pub fn secret_for(&self, session: &Value, overrides: Option<&Value>) -> Obj {
        let mut secret = Obj::new();
        let id = s(session.get("id"));
        if !id.is_empty() {
            if let Ok(v) = self.vault.get(&id) {
                secret = v;
            }
        }
        let cred = s(session.get("credentialId"));
        if !crate::util::truthy(secret.get("password")) && !cred.is_empty() {
            if let Ok(c) = self.vault.get(&format!("cred:{cred}")) {
                if let Some(pw) = c.get("password").filter(|p| crate::util::truthy(Some(p))) {
                    secret.insert("password".into(), pw.clone());
                }
            }
        }
        if let Some(Value::Object(o)) = overrides {
            for (k, v) in o {
                secret.insert(k.clone(), v.clone());
            }
        }
        secret
    }

    /// Merges `patch` into the stored secret of `id` (ignored while the vault is locked).
    pub fn save_secret(&self, id: &str, patch: Obj) {
        let save = || {
            let mut cur = self.vault.get(id)?;
            cur.extend(patch);
            self.vault.set(id, &cur)
        };
        if let Err(e) = save() {
            self.ui.emit(Event::Notice { kind: "error".into(), text: format!("The password was not saved: {e}") });
        }
    }

    pub fn status(&self, id: &str, state: &str, message: &str) {
        self.ui.emit(Event::Status { id: id.into(), state: state.into(), message: message.into() });
    }

    /// conn:open - returns at once; progress and output arrive as events.
    pub fn open(self: &Arc<Self>, id: String, spec: Value) {
        let session = spec.get("session").cloned().unwrap_or(json!({}));
        let secret = self.secret_for(&session, spec.get("secret"));
        let cols = spec.get("cols").and_then(|v| v.as_u64()).unwrap_or(80).clamp(1, 1000) as u16;
        let rows = spec.get("rows").and_then(|v| v.as_u64()).unwrap_or(24).clamp(1, 1000) as u16;
        let log_enabled = spec.get("logEnabled").and_then(|v| v.as_bool()) != Some(false);
        let log_name = [s(spec.get("logName")), s(session.get("name")), s(session.get("host"))].into_iter().find(|x| !x.is_empty()).unwrap_or_else(|| "session".into());
        let (tx, cmd_rx) = unbounded_channel();
        let (out, out_rx) = unbounded_channel();
        let headless = spec.get("headless").and_then(|v| v.as_bool()).unwrap_or(false);
        let desc = describe(&session);
        // "sw1 (ssh admin@10.0.0.1:22) #3" in the events log: the number tells two tabs to one device apart.
        let tag = format!("{}{log_name} ({desc}) #{}", if headless { "sync " } else { "" }, CONN_SEQ.fetch_add(1, Ordering::Relaxed) + 1);
        let ev = Events::new(self.logger.clone(), &tag, if headless { None } else { Some(out.clone()) });
        let conn = Arc::new(Conn {
            id: id.clone(),
            session: session.clone(),
            secret,
            size: Mutex::new((cols, rows)),
            tx,
            out,
            closed: AtomicBool::new(false),
            ssh: Mutex::new(None),
            sftp: tokio::sync::Mutex::new(None),
            cancel_transfers: tokio::sync::Notify::new(),
            headless,
            ev,
            flow: flow::Flow::default(),
            typed: AtomicBool::new(false),
            unanswered: AtomicBool::new(false),
            failed: Mutex::new(None),
            stop: Mutex::new(None),
            stopping: tokio::sync::Notify::new(),
            tasks: Mutex::new(vec![]),
            kill: Mutex::new(vec![]),
        });
        if headless {
            conn.flow.release();
        }
        if let Some(old) = self.conns.lock().unwrap().insert(id.clone(), conn.clone()) {
            old.stop("Replaced");
        }
        self.status(&id, "connecting", &format!("Connecting: {desc}"));
        let log = SessionLog::new(self.logger.clone(), &log_name, &desc, log_enabled, &fallback_host(&session));
        let me = self.clone();
        let c2 = conn.clone();
        tokio::spawn(async move { me.pump(c2, out_rx, log).await });

        let me = self.clone();
        let c2 = conn.clone();
        let backend = tokio::spawn(async move {
            let res = match c2.proto().as_str() {
                "ssh" => ssh::run(me.clone(), c2.clone(), cmd_rx).await,
                "telnet" => telnet::run(me.clone(), c2.clone(), cmd_rx).await,
                "serial" => serial::run(me.clone(), c2.clone(), cmd_rx).await,
                "local" => local::run(me.clone(), c2.clone(), cmd_rx).await,
                p => Err(anyhow::anyhow!("Unknown protocol {p}")),
            };
            if let Err(e) = res {
                let d = ssh::explain(&e);
                c2.ev.fail(&d);
                *c2.failed.lock().unwrap() = Some(d.text.clone());
                let _ = c2.out.send(Out::End(format!("Error: {}", d.text)));
            }
        });
        conn.add_task(backend.abort_handle());
    }

    pub fn write(&self, id: &str, data: &str) {
        if let Some(c) = self.get(id) {
            if !c.is_closed() {
                if is_typing(data) {
                    c.typed.store(true, Ordering::SeqCst);
                }
                let _ = c.tx.send(Cmd::Write(data.as_bytes().to_vec()));
            }
        }
    }

    /// conn:ack - the terminal has drawn `total` bytes of output.
    pub fn drawn(&self, id: &str, total: u64) {
        if let Some(c) = self.get(id) {
            c.flow.drawn(total);
        }
    }

    pub fn write_bytes(&self, conn: &Conn, data: Vec<u8>) {
        if !conn.is_closed() {
            let _ = conn.tx.send(Cmd::Write(data));
        }
    }

    pub fn resize(&self, id: &str, cols: u16, rows: u16) {
        if let Some(c) = self.get(id) {
            if c.is_closed() || cols == 0 || rows == 0 {
                return;
            }
            *c.size.lock().unwrap() = (cols, rows);
            let _ = c.tx.send(Cmd::Resize(cols, rows));
        }
    }

    pub fn close(&self, id: &str) {
        if let Some(c) = self.get(id) {
            c.stop("Closed by user");
        }
    }

    /// Connections open right now (without the folder syncs).
    pub fn live(&self) -> usize {
        self.conns.lock().unwrap().values().filter(|c| !c.headless).count()
    }

    /// The page was loaded again: nobody shows these connections any more
    /// (folder syncs go on).
    pub fn close_tabs(&self) {
        let all: Vec<Arc<Conn>> = self.conns.lock().unwrap().values().filter(|c| !c.headless).cloned().collect();
        for c in all {
            c.stop("The window was loaded again");
        }
    }

    pub fn close_all(&self) {
        for (_, r) in self.syncs.lock().unwrap().drain() {
            r.abort();
        }
        let all: Vec<Arc<Conn>> = self.conns.lock().unwrap().values().cloned().collect();
        for c in all {
            c.stop("Application closed");
        }
    }

    /// `close_all`, and waits a moment until every session log has its end.
    pub fn close_all_and_wait(&self, timeout: Duration) {
        self.close_all();
        let end = Instant::now() + timeout;
        while !self.conns.lock().unwrap().is_empty() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        self.logger.flush();
    }

    /// Ends a connection for good: aborts its tasks, closes ports, removes its
    /// drag copies and tells the window. Idempotent.
    fn finish(&self, conn: &Arc<Conn>, reason: &str) {
        if conn.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        conn.flow.release();
        self.ui.cancel_for(&conn.id);
        for t in conn.tasks.lock().unwrap().drain(..) {
            t.abort();
        }
        for k in conn.kill.lock().unwrap().drain(..) {
            k();
        }
        if let Some(c) = conn.ssh.lock().unwrap().take() {
            tokio::spawn(async move { c.close().await });
        }
        {
            let mut map = self.conns.lock().unwrap();
            if map.get(&conn.id).map(|c| Arc::ptr_eq(c, conn)).unwrap_or(false) {
                map.remove(&conn.id);
            }
        }
        self.drop_drag_cache(&conn.id);
        self.ui.emit(Event::Closed { id: conn.id.clone(), reason: if reason.is_empty() { "Connection closed".into() } else { reason.into() } });
    }

    /// The last event of a connection: why and after how long it ended. Written
    /// here and not through `conn.ev` (the pump stops reading notes now).
    fn end_note(&self, conn: &Conn, log: &mut SessionLog, reason: &str, connected: Option<Instant>, opened: Instant) {
        let Some((level, short, full)) = end_event(reason, connected.map(|c| c.elapsed()), opened.elapsed()) else { return };
        conn.ev.quiet(level, &full);
        if !conn.headless && reason != "Replaced" {
            let text = note_line(level, &time_stamp(), &short);
            log.write(&text);
            self.ui.emit(Event::Data { id: conn.id.clone(), data: text, total: 0 });
        }
    }

    async fn pump(self: Arc<Self>, conn: Arc<Conn>, mut rx: UnboundedReceiver<Out>, mut log: SessionLog) {
        let mut dec = Utf8Stream::default();
        let mut auto: Option<AutoLogin> = None;
        let mut startup: Option<Startup> = None;
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        let mut pending: Option<Out> = None;
        let opened = Instant::now();
        let mut connected: Option<Instant> = None;
        // Bytes of output handled so far.
        let mut total = 0u64;
        loop {
            let deadline = startup.as_ref().and_then(|s| s.deadline);
            let msg = if let Some(m) = pending.take() {
                Some(m)
            } else {
                tokio::select! {
                    biased;
                    _ = conn.stopping.notified() => {
                        // What has already arrived still belongs in the session log.
                        for _ in 0..rx.len() {
                            if let Ok(Out::Data(b)) = rx.try_recv() {
                                log.write(&dec.push(&b));
                            }
                        }
                        Some(Out::End(conn.stop.lock().unwrap().clone().unwrap_or_default()))
                    }
                    _ = sleep_until_opt(deadline) => {
                        match startup.as_mut().map(|st| st.due()) {
                            Some(true) => {
                                if let Some(st) = startup.take() {
                                    self.fire_startup(&conn, st.lines);
                                }
                            }
                            Some(false) => conn.ev.quiet(Level::Info, "Startup commands: the last line asks for a login - waiting until it is done"),
                            None => {}
                        }
                        continue;
                    }
                    _ = tick.tick() => { log.tick(); continue; }
                    m = rx.recv() => m,
                }
            };
            let Some(msg) = msg else {
                self.end_note(&conn, &mut log, "Connection closed", connected, opened);
                log.close("Connection closed");
                self.finish(&conn, "Connection closed");
                return;
            };
            match msg {
                Out::Data(bytes) => {
                    total += bytes.len() as u64;
                    let mut text = dec.push(&bytes);
                    // Output that arrives in one burst goes to the window as one message.
                    loop {
                        match rx.try_recv() {
                            Ok(Out::Data(more)) => {
                                total += more.len() as u64;
                                text.push_str(&dec.push(&more));
                            }
                            Ok(other) => {
                                pending = Some(other);
                                break;
                            }
                            Err(_) => break,
                        }
                        if text.len() > 512 * 1024 {
                            break;
                        }
                    }
                    if text.is_empty() || conn.is_closed() {
                        continue;
                    }
                    log.write(&text);
                    if let Some(a) = auto.as_mut() {
                        // Events log only: a line in the terminal would land right after the prompt.
                        match a.step(&text, conn.typed.load(Ordering::SeqCst)) {
                            Some(AutoStep::Reply(reply, what)) => {
                                conn.ev.quiet(Level::Info, what);
                                self.write_bytes(&conn, reply.into_bytes());
                            }
                            Some(AutoStep::Note(level, what)) => conn.ev.quiet(level, what),
                            None => {}
                        }
                    }
                    if auto.as_ref().is_some_and(|a| a.failed) && startup.take().is_some() {
                        conn.ev.quiet(Level::Warn, "Startup commands not sent: the login failed");
                        self.ui.emit(Event::Notice { kind: "warn".into(), text: format!("{}: startup commands not sent, the login failed", tab_name(&conn)) });
                    }
                    if let Some(st) = startup.as_mut() {
                        st.output(&text, auto.as_ref().is_none_or(|a| a.done));
                    }
                    self.ui.emit(Event::Data { id: conn.id.clone(), data: text, total });
                }
                Out::Note(text) => {
                    log.write(&text);
                    self.ui.emit(Event::Data { id: conn.id.clone(), data: text, total: 0 });
                }
                Out::Status(state, message) => {
                    if state == "connected" && connected.is_none() {
                        connected = Some(Instant::now());
                    }
                    self.status(&conn.id, state, &message)
                }
                Out::Connected { auto_login } => {
                    if auto_login {
                        auto = AutoLogin::arm(&conn, &self);
                        if let Some(a) = &auto {
                            let what = match (a.user_sent, a.pass_sent) {
                                (false, false) => "username and password",
                                (false, true) => "username",
                                _ => "password",
                            };
                            conn.ev.quiet(Level::Info, format!("Auto-login: waiting for the {what} prompt"));
                        }
                    }
                    let text = s(conn.session.get("startupCommands"));
                    let lines: Vec<String> = text.trim().lines().map(|l| l.trim_end_matches('\r').to_string()).collect();
                    if !text.trim().is_empty() {
                        startup = Some(Startup::new(lines, auto_login, auto.is_none()));
                    }
                }
                Out::End(reason) => {
                    self.end_note(&conn, &mut log, &reason, connected, opened);
                    log.close(&reason);
                    self.finish(&conn, &reason);
                    return;
                }
            }
        }
    }

    /// Startup commands: sent line by line once the output has been quiet for a moment.
    fn fire_startup(self: &Arc<Self>, conn: &Arc<Conn>, lines: Vec<String>) {
        let me = self.clone();
        let c = conn.clone();
        let h = tokio::spawn(async move {
            for line in lines {
                me.write_bytes(&c, format!("{line}\r").into_bytes());
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        });
        conn.add_task(h.abort_handle());
    }
}

async fn sleep_until_opt(deadline: Option<Instant>) {
    match deadline {
        Some(d) => tokio::time::sleep_until(tokio::time::Instant::from_std(d)).await,
        None => std::future::pending().await,
    }
}

/// The name of a connection in messages.
fn tab_name(conn: &Conn) -> String {
    [s(conn.session.get("name")), s(conn.session.get("host"))].into_iter().find(|x| !x.is_empty()).unwrap_or_else(|| describe(&conn.session))
}

static CSI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b(?:\[[0-9;?]*[A-Za-z]|\][^\x07\x1b]*(?:\x07|\x1b\\))").unwrap());
static USER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(user ?name|login)\s*:\s*$").unwrap());
static PASS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)pass(word|code)?\s*:\s*$").unwrap());
static LOGIN_FAILED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)((login|log in|authentication|authori[sz]ation|access|password|username|credentials)\b.{0,20}\b(invalid|incorrect|failed|failure|denied|rejected)|(invalid|incorrect|wrong|bad) (login|user ?name|password|credentials|secrets))").unwrap()
});

/// The end of the output without escape sequences, at most 400 characters.
fn push_tail(tail: &mut String, text: &str) {
    let start = text.char_indices().rev().nth(4000).map(|(i, _)| i).unwrap_or(0);
    tail.push_str(&CSI.replace_all(&text[start..], ""));
    if let Some((i, _)) = tail.char_indices().rev().nth(400) {
        tail.drain(..i);
    }
}

/// The last line with something on it.
fn last_line(tail: &str) -> &str {
    tail.rsplit(['\n', '\r']).find(|l| !l.trim().is_empty()).unwrap_or("")
}

/// The device waits for a login (or has just refused one).
fn asks_for_login(tail: &str) -> bool {
    let l = last_line(tail);
    USER.is_match(l) || PASS.is_match(l) || LOGIN_FAILED.is_match(l)
}

/// Startup commands wait for a quiet moment after the login.
struct Startup {
    lines: Vec<String>,
    deadline: Option<Instant>,
    tail: String,
}

impl Startup {
    const QUIET: Duration = Duration::from_millis(800);
    /// Telnet and serial: a device that shows nothing at all.
    const SILENT: Duration = Duration::from_secs(10);

    /// `console`: the login (if any) happens in the terminal; `now`: no auto-login to wait for.
    fn new(lines: Vec<String>, console: bool, now: bool) -> Self {
        let wait = if console { Self::SILENT } else { Self::QUIET };
        Startup { lines, deadline: now.then(|| Instant::now() + wait), tail: String::new() }
    }

    fn output(&mut self, text: &str, logged_in: bool) {
        push_tail(&mut self.tail, text);
        self.deadline = logged_in.then(|| Instant::now() + Self::QUIET);
    }

    /// The deadline passed: send now? Not into a login prompt - then more
    /// output has to come first.
    fn due(&mut self) -> bool {
        self.deadline = None;
        !asks_for_login(&self.tail)
    }
}

/// Auto-login for Telnet / Serial: answers Username:/Password: prompts once.
struct AutoLogin {
    tail: String,
    username: String,
    password: String,
    user_sent: bool,
    pass_sent: bool,
    done: bool,
    /// The device refused the login.
    failed: bool,
    started: Instant,
    /// After the login: a prompt for the username or password again means it failed.
    watch_until: Option<Instant>,
}

/// What auto-login did with the latest output (the text is for the events log).
enum AutoStep {
    Reply(String, String),
    Note(Level, String),
}

impl AutoLogin {
    fn arm(conn: &Conn, mgr: &Manager) -> Option<Self> {
        let username = s(conn.session.get("username"));
        let password = s(conn.secret.get("password"));
        let on = match conn.session.get("autoLogin") {
            Some(Value::Bool(b)) => *b,
            _ => mgr.setting(&["telnet", "autoLogin"]).as_bool().unwrap_or(true),
        };
        if !on || (username.is_empty() && password.is_empty()) {
            return None;
        }
        Some(AutoLogin {
            tail: String::new(),
            user_sent: username.is_empty(),
            pass_sent: password.is_empty(),
            username,
            password,
            done: false,
            failed: false,
            started: Instant::now(),
            watch_until: None,
        })
    }

    /// `typed`: the user has typed something in the terminal.
    fn step(&mut self, text: &str, typed: bool) -> Option<AutoStep> {
        if self.done && self.watch_until.is_none_or(|t| Instant::now() > t) {
            self.watch_until = None;
            return None;
        }
        if !self.done && typed {
            self.done = true;
            return Some(AutoStep::Note(Level::Info, "Auto-login: stopped, you are typing".into()));
        }
        if !self.done && self.started.elapsed() > Duration::from_secs(60) {
            self.done = true;
            return Some(AutoStep::Note(Level::Warn, "Auto-login: no login prompt within 60 s - stopped waiting".into()));
        }
        push_tail(&mut self.tail, text);
        let line = self.tail.rsplit(['\n', '\r']).next().unwrap_or("");
        if crate::logger::host_from_prompt(line, true).is_some() {
            // A shell: whatever asks for a password from here on is not the login.
            self.watch_until = None;
            if self.done {
                return None;
            }
            self.done = true;
            return Some(AutoStep::Note(Level::Info, "Auto-login: the shell is there, nothing more to send".into()));
        }
        if self.done {
            let again = if USER.is_match(&self.tail) {
                "username"
            } else if PASS.is_match(&self.tail) {
                "password"
            } else {
                return None;
            };
            self.watch_until = None;
            self.failed = !typed;
            return Some(AutoStep::Note(Level::Warn, format!("Auto-login: the device asks for the {again} again - check the saved username and password")));
        }
        let mut reply = None;
        if self.user_sent && !self.username.is_empty() && USER.is_match(&self.tail) {
            self.done = true;
            self.failed = true;
            return Some(AutoStep::Note(Level::Warn, "Auto-login: the device asks for the username again - check the saved username".into()));
        }
        if !self.user_sent && USER.is_match(&self.tail) {
            self.user_sent = true;
            self.tail.clear();
            reply = Some(AutoStep::Reply(format!("{}\r", self.username), format!("Auto-login: username prompt seen, sent the username {}", self.username)));
        } else if !self.pass_sent && PASS.is_match(&self.tail) {
            self.pass_sent = true;
            self.tail.clear();
            reply = Some(AutoStep::Reply(format!("{}\r", self.password), "Auto-login: password prompt seen, sent the saved password".into()));
        }
        if self.user_sent && self.pass_sent {
            self.done = true;
            self.watch_until = Some(Instant::now() + Duration::from_secs(20));
        }
        reply
    }
}

/// Incremental UTF-8 decoding: a character split across two reads is kept
/// until its last byte arrives; invalid bytes become U+FFFD.
#[derive(Default)]
pub struct Utf8Stream {
    rest: Vec<u8>,
}

impl Utf8Stream {
    pub fn push(&mut self, bytes: &[u8]) -> String {
        let mut buf = std::mem::take(&mut self.rest);
        buf.extend_from_slice(bytes);
        let mut out = String::with_capacity(buf.len());
        let mut i = 0;
        while i < buf.len() {
            match std::str::from_utf8(&buf[i..]) {
                Ok(t) => {
                    out.push_str(t);
                    break;
                }
                Err(e) => {
                    let good = e.valid_up_to();
                    out.push_str(std::str::from_utf8(&buf[i..i + good]).unwrap());
                    i += good;
                    match e.error_len() {
                        Some(bad) => {
                            out.push('\u{fffd}');
                            i += bad;
                        }
                        None => {
                            self.rest = buf[i..].to_vec();
                            break;
                        }
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_split_across_reads() {
        let mut d = Utf8Stream::default();
        let bytes = "zażółć".as_bytes();
        let a = d.push(&bytes[..3]);
        let b = d.push(&bytes[3..]);
        assert_eq!(format!("{a}{b}"), "zażółć");
        assert_eq!(d.push(&[b'a', 0xff, b'b']), "a\u{fffd}b");
    }

    #[test]
    fn event_lines_and_durations() {
        assert_eq!(note_line(Level::Info, "14:02:11", "Connecting to h:22"), "\x1b[90m[Vytty 14:02:11] Connecting to h:22\x1b[0m\r\n");
        assert!(note_line(Level::Warn, "t", "x").starts_with("\x1b[33m[Vytty t] x"));
        assert!(note_line(Level::Error, "t", "x").starts_with("\x1b[31m[Vytty t] x"));
        assert_eq!(fmt_duration(Duration::from_millis(400)), "0.4 s");
        assert_eq!(fmt_duration(Duration::from_secs(42)), "42 s");
        assert_eq!(fmt_duration(Duration::from_secs(192)), "3m 12s");
        assert_eq!(fmt_duration(Duration::from_secs(3723)), "1h 02m 03s");
        assert_eq!(fmt_duration(Duration::from_secs(2 * 86400 + 3 * 3600 + 4 * 60)), "2d 03h 04m");
        assert_eq!(host_port("::1", 22), "[::1]:22");
        assert_eq!(host_port("sw1", 23), "sw1:23");
    }

    #[test]
    fn end_of_a_connection() {
        let (level, short, full) = end_event("Closed by user", Some(Duration::from_secs(75)), Duration::from_secs(76)).unwrap();
        assert_eq!((level, short.as_str(), full.as_str()), (Level::Info, "Session ended after 1m 15s", "Session ended after 1m 15s: Closed by user"));
        assert_eq!(end_event("Connection lost: no answer to 5 keepalives", Some(Duration::from_secs(1)), Duration::ZERO).unwrap().0, Level::Warn);
        assert_eq!(end_event("Error: Broken pipe", Some(Duration::from_secs(1)), Duration::ZERO).unwrap().0, Level::Error);
        assert!(end_event("Error: Connection refused (127.0.0.1:1)", None, Duration::ZERO).is_none(), "the error itself was the last line");
        assert_eq!(end_event("Closed by user", None, Duration::from_millis(100)).unwrap().2, "Ended after 0.1 s without connecting: Closed by user");
        assert_eq!(end_level("The server closed the session (exit status 0)"), Level::Info);
        assert_eq!(end_level("Serial port closed (Input/output error)"), Level::Warn);
    }

    #[test]
    fn auto_login_steps_and_failed_login() {
        let mut a = AutoLogin {
            tail: String::new(),
            username: "netops".into(),
            password: "t3lnet".into(),
            user_sent: false,
            pass_sent: false,
            done: false,
            failed: false,
            started: Instant::now(),
            watch_until: None,
        };
        let Some(AutoStep::Reply(reply, what)) = a.step("User Access Verification\r\n\r\nUsername: ", false) else { panic!("username") };
        assert_eq!(reply, "netops\r");
        assert_eq!(what, "Auto-login: username prompt seen, sent the username netops");
        let Some(AutoStep::Reply(reply, what)) = a.step("netops\r\nPassword: ", false) else { panic!("password") };
        assert_eq!(reply, "t3lnet\r");
        assert!(!what.contains("t3lnet"), "{what}");
        assert!(a.done && !a.failed);
        let Some(AutoStep::Note(Level::Warn, what)) = a.step("\r\n% Login invalid\r\n\r\nUsername: ", false) else { panic!("failed login") };
        assert!(what.contains("asks for the username again"), "{what}");
        assert!(a.failed);
        assert!(a.step("Username: ", false).is_none(), "said once");
    }

    #[test]
    fn auto_login_ends_at_the_shell_or_when_the_user_types() {
        let new = || AutoLogin {
            tail: String::new(),
            username: "netops".into(),
            password: "t3lnet".into(),
            user_sent: false,
            pass_sent: false,
            done: false,
            failed: false,
            started: Instant::now(),
            watch_until: None,
        };
        // A device that needs no login: later prompts are not the login.
        let mut a = new();
        assert!(matches!(a.step("Welcome\r\nrouter1>", false), Some(AutoStep::Note(Level::Info, _))));
        assert!(a.done && !a.failed);
        assert!(a.step("telnet other\r\nUsername: ", false).is_none());
        assert!(a.step("x\r\nPassword: ", false).is_none());
        // The user logs in by hand.
        let mut a = new();
        assert!(a.step("banner\r\n", false).is_none());
        assert!(matches!(a.step("Username: ", true), Some(AutoStep::Note(Level::Info, _))));
        assert!(a.step("bob\r\nPassword: ", true).is_none());
        assert!(is_typing("x") && is_typing("show\r") && !is_typing("\r") && !is_typing("\x1b[3;8R") && !is_typing(""));
    }

    #[test]
    fn startup_commands_wait_for_the_login() {
        let mut st = Startup::new(vec!["enable".into()], true, true);
        assert!(st.deadline.unwrap() > Instant::now() + Duration::from_secs(5), "nothing shown yet");
        st.output("\r\nUser Access Verification\r\n\r\nUsername: ", true);
        assert!(st.deadline.is_some());
        assert!(!st.due() && st.deadline.is_none(), "not into the login prompt");
        st.output("bob\r\nPassword: ", true);
        assert!(!st.due());
        st.output("\r\n", true);
        assert!(!st.due(), "the password was sent, the answer is not there yet");
        st.output("% Login invalid\r\n\r\n", true);
        assert!(!st.due());
        st.output("Last login: Mon from 10.0.0.1\r\n\x1b[1mrouter1\x1b[0m#", true);
        assert!(st.due());
        let mut ssh = Startup::new(vec![], false, true);
        assert!(ssh.due(), "SSH without a word from the server");
        let mut waiting = Startup::new(vec![], true, false);
        assert!(waiting.deadline.is_none(), "auto-login first");
        waiting.output("Username: ", false);
        assert!(waiting.deadline.is_none());
        for ok in ["$ ", "login successful", "Failed login attempts: 0, last login: never\r\n$ "] {
            assert!(!asks_for_login(ok), "{ok}");
        }
    }

    #[tokio::test]
    async fn tcp_connect_says_what_failed() {
        let dir = std::env::temp_dir().join(format!("vytty-ev-{}", crate::util::uid()));
        let (tx, mut rx) = unbounded_channel();
        let ev = Events::new(Logger::new(dir.clone()), "test", Some(tx));
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        // Windows takes ~2 s to report a closed local port.
        let e = tcp_connect(&ev, "127.0.0.1", port, Duration::from_secs(10)).await.unwrap_err();
        let d = e.downcast_ref::<Diag>().unwrap();
        assert_eq!(d.text, format!("Connection refused (127.0.0.1:{port})"));
        assert!(d.hint.as_deref().unwrap().contains("nothing listens"));
        let e = tcp_connect(&ev, "no-such-host.invalid", 22, Duration::from_secs(3)).await.unwrap_err();
        assert!(e.to_string().contains("no-such-host.invalid"), "{e}");
        let ok = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = ok.local_addr().unwrap().port();
        tcp_connect(&ev, "localhost", port, Duration::from_secs(10)).await.unwrap();
        let mut notes = String::new();
        while let Ok(Out::Note(n)) = rx.try_recv() {
            notes.push_str(&n);
        }
        assert!(notes.contains(&format!("] Connected to 127.0.0.1:{port} (localhost is ")), "{notes:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn args_and_descriptions() {
        assert_eq!(split_args(r#"-NoLogo "C:\My Dir" 'x y' z"#), vec!["-NoLogo", r"C:\My Dir", "x y", "z"]);
        assert_eq!(describe(&json!({"protocol": "ssh", "host": "h", "username": "u", "port": 2222})), "ssh u@h:2222");
        assert_eq!(describe(&json!({"protocol": "telnet", "host": "h"})), "telnet h:23");
    }
}
