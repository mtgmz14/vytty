//! SSH: host key check against known_hosts.json, the authentication dialogue
//! (key, agent, password, keyboard-interactive), jump host, shell channel and
//! local / dynamic (SOCKS5) port forwards. Every step is an event (see conn):
//! what the name resolved to, the server's identification and host key, the
//! methods it offers and what each attempt gave, the shell, the forwards and
//! why the connection ended. Passwords, passphrases and keys are never shown,
//! only key files, types and fingerprints.
use super::{describe, diag, fmt_duration, host_port, io_explain, tcp_connect, Cmd, Conn, Diag, Events, Manager, Out};
use crate::logger::{one_line, Level};
use crate::util::{num, s, truthy, Obj};
use anyhow::{anyhow, bail, Result};
use russh::client::{AuthResult, DisconnectReason, Handle, KeyboardInteractiveAuthResponse};
use russh::keys::{HashAlg, PrivateKey, PrivateKeyWithHashAlg};
use russh::{cipher, kex, mac, ChannelMsg, ChannelOpenFailure, MethodKind, Preferred};
use serde_json::{json, Value};
use std::borrow::Cow;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

const TERM: &str = "xterm-256color";
const KEEPALIVE_MAX: usize = 5;

/// A connected client (and its jump host), shared with SFTP and forwards.
#[derive(Clone)]
pub struct Client {
    pub handle: Arc<Handle<Handler>>,
    /// The jump hosts on the way, the nearest one first.
    pub jumps: Vec<Arc<Handle<Handler>>>,
}

/// Why the connection ended, set by the first handler that sees it end (the
/// jump host's reason beats the end of the tunnel through it).
pub type EndSlot = Arc<Mutex<Option<String>>>;

/// The handshake timeout pauses while a question is open in the window
/// (a timer that kept running during a host key or password dialog would
/// abort the connection while the user is typing).
pub struct Pause {
    /// The connection that asks.
    owner: String,
    count: AtomicUsize,
    last: Mutex<Instant>,
}

impl Pause {
    fn new(owner: &str) -> Arc<Self> {
        Arc::new(Pause { owner: owner.to_string(), count: AtomicUsize::new(0), last: Mutex::new(Instant::now()) })
    }
    async fn ask(&self, mgr: &Manager, kind: &str, mut payload: Value) -> Option<Value> {
        let conn = mgr.get(&self.owner);
        if let Some(c) = &conn {
            c.unanswered.store(true, Ordering::SeqCst);
            if c.headless {
                payload["for"] = json!(format!("Folder sync with {}", [s(c.session.get("name")), s(c.session.get("host"))].into_iter().find(|x| !x.is_empty()).unwrap_or_default()));
            }
        }
        self.count.fetch_add(1, Ordering::SeqCst);
        let r = mgr.ui.ask(&self.owner, kind, payload).await;
        *self.last.lock().unwrap() = Instant::now();
        self.count.fetch_sub(1, Ordering::SeqCst);
        if let (Some(c), true) = (&conn, r.is_some()) {
            c.unanswered.store(false, Ordering::SeqCst);
        }
        r
    }
    async fn watchdog(&self, timeout: Duration) {
        loop {
            tokio::time::sleep(Duration::from_millis(200)).await;
            if self.count.load(Ordering::SeqCst) > 0 {
                *self.last.lock().unwrap() = Instant::now();
            } else if self.last.lock().unwrap().elapsed() > timeout {
                return;
            }
        }
    }
}

/// What the server sent before its first packet, and how far the handshake got.
#[derive(Default)]
pub struct Handshake {
    buf: Vec<u8>,
    sniffed: bool,
    /// Bytes received while looking for the identification.
    pub bytes: usize,
    /// "SSH-2.0-OpenSSH_9.6p1 Ubuntu-3ubuntu13".
    pub server_id: Option<String>,
    /// The first other line (a pre-banner, or what a non-SSH service said).
    pub other: Option<String>,
    pub kex_done: bool,
}

fn cut(text: &str, max: usize) -> String {
    if text.chars().count() > max {
        format!("{}…", text.chars().take(max).collect::<String>())
    } else {
        text.to_string()
    }
}

impl Handshake {
    /// Takes the bytes read from the server until its identification line has
    /// been seen; true when there is nothing more to look for.
    pub fn feed(&mut self, data: &[u8]) -> bool {
        if self.sniffed {
            return true;
        }
        self.bytes += data.len();
        self.buf.extend_from_slice(data);
        while let Some(i) = self.buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=i).collect();
            let text = one_line(&String::from_utf8_lossy(&line));
            if text.starts_with("SSH-") {
                self.server_id = Some(cut(&text, 120));
                self.sniffed = true;
                self.buf = vec![];
                return true;
            }
            if self.other.is_none() && !text.is_empty() {
                self.other = Some(cut(&text, 80));
            }
        }
        if self.buf.len() > 2048 {
            if self.other.is_none() {
                self.other = Some(cut(&one_line(&String::from_utf8_lossy(&self.buf)), 80));
            }
            self.sniffed = true;
            self.buf = vec![];
            return true;
        }
        false
    }

    /// What the server said instead of identifying itself, for messages.
    fn not_ssh(&self) -> String {
        match (&self.other, self.buf.is_empty()) {
            (Some(o), _) => format!(" (it sent \"{o}\")"),
            (None, false) => format!(" (it sent \"{}\")", cut(&one_line(&String::from_utf8_lossy(&self.buf)), 80)),
            _ => String::new(),
        }
    }
}

/// The transport, passed through unchanged; remembers the server's
/// identification line on the way.
struct Sniff<S> {
    inner: S,
    hs: Arc<Mutex<Handshake>>,
    done: bool,
}

impl<S> Sniff<S> {
    fn new(inner: S, hs: Arc<Mutex<Handshake>>) -> Self {
        Sniff { inner, hs, done: false }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Sniff<S> {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        let me = self.get_mut();
        let before = buf.filled().len();
        let r = Pin::new(&mut me.inner).poll_read(cx, buf);
        if !me.done && matches!(r, Poll::Ready(Ok(()))) {
            me.done = me.hs.lock().unwrap().feed(&buf.filled()[before..]);
        }
        r
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Sniff<S> {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.get_mut().inner).poll_write(cx, buf)
    }
    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(cx)
    }
    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }
    fn poll_write_vectored(self: Pin<&mut Self>, cx: &mut Context<'_>, bufs: &[std::io::IoSlice<'_>]) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.get_mut().inner).poll_write_vectored(cx, bufs)
    }
    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }
}

pub struct Handler {
    mgr: Arc<Manager>,
    host: String,
    port: u16,
    pause: Arc<Pause>,
    banner: Option<UnboundedSender<Out>>,
    ev: Events,
    hs: Arc<Mutex<Handshake>>,
    end: EndSlot,
    keepalive: Option<Duration>,
}

/// Host names do not distinguish upper and lower case.
pub fn host_id(host: &str, port: u16) -> String {
    format!("[{}]:{port}", host.trim_start_matches('[').trim_end_matches(']').to_lowercase())
}

/// Text from the server for a dialog: no control characters, not endless.
fn server_text(text: &str, max: usize) -> String {
    let clean: String = text.replace("\r\n", "\n").chars().filter(|c| *c == '\n' || !c.is_control()).collect();
    cut(clean.trim(), max)
}

impl russh::client::Handler for Handler {
    type Error = anyhow::Error;

    async fn check_server_key(&mut self, key: &russh::keys::PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let (data, cert) = match key {
            russh::keys::PublicKeyOrCertificate::PublicKey { key, .. } => (key.key_data().clone(), ""),
            russh::keys::PublicKeyOrCertificate::Certificate(c) => (c.public_key().clone(), " (certificate)"),
        };
        let fingerprint = data.fingerprint(HashAlg::Sha256).to_string();
        let alg = data.algorithm().to_string();
        let shown = format!("{alg} {fingerprint}{cert}");
        let server = self.hs.lock().unwrap().server_id.clone().unwrap_or_else(|| "(no identification)".into());
        let id = host_id(&self.host, self.port);
        let known = self.mgr.store.known_keys(&id);
        if let Some(k) = known.iter().find(|k| k.fingerprint == fingerprint) {
            self.ev.info(format!("Server {server}, host key {shown} (known)"));
            if k.alg.is_none() {
                // Saved by an older version, without the type of the key.
                let _ = self.mgr.store.save_known_key(&id, &alg, &fingerprint, false);
            }
            return Ok(true);
        }
        let previous = (!known.is_empty()).then(|| known.iter().map(|k| k.to_string()).collect::<Vec<_>>().join(", "));
        match previous.as_deref() {
            Some(p) => {
                self.ev.error(format!("Server {server}: THE HOST KEY HAS CHANGED - it is now {shown}, the saved one is {p}"));
                self.ev.info("Hint: unless the server was reinstalled or its keys were replaced, someone may be intercepting the connection - check with its administrator before you accept");
            }
            None => self.ev.info(format!("Server {server}, new host key {shown} - asking whether to trust it")),
        }
        let payload = json!({ "host": self.host, "port": self.port, "type": alg, "fingerprint": fingerprint, "previous": previous });
        let accepted = self.pause.ask(&self.mgr, "hostkey", payload).await.is_some();
        if accepted {
            self.mgr.store.save_known_key(&id, &alg, &fingerprint, true)?;
            self.ev.info("Host key trusted and saved");
        } else {
            self.ev.warn("Host key not trusted - connection cancelled");
        }
        Ok(accepted)
    }

    async fn kex_done(&mut self, _shared_secret: Option<&[u8]>, names: &russh::Names, _session: &mut russh::client::Session) -> Result<(), Self::Error> {
        let first = !std::mem::replace(&mut self.hs.lock().unwrap().kex_done, true);
        // Events log only: the algorithms rarely matter when the connection works.
        self.ev.quiet(Level::Info, format!("{} {}", if first { "Negotiated" } else { "Re-keyed:" }, negotiated(names)));
        Ok(())
    }

    async fn auth_banner(&mut self, banner: &str, _session: &mut russh::client::Session) -> Result<(), Self::Error> {
        if let Some(tx) = &self.banner {
            let text = banner.replace("\r\n", "\n").replace('\n', "\r\n");
            let _ = tx.send(Out::Note(text));
        }
        Ok(())
    }

    async fn disconnected(&mut self, reason: DisconnectReason<Self::Error>) -> Result<(), Self::Error> {
        let jump = self.ev.prefix().trim_end_matches(": ").to_string();
        let (text, ret) = match reason {
            DisconnectReason::ReceivedDisconnect(info) => {
                let msg = one_line(&info.message);
                let msg = if msg.is_empty() { String::new() } else { format!(": {msg}") };
                let text = if jump.is_empty() { format!("The server disconnected ({:?}){msg}", info.reason_code) } else { format!("Connection lost: {jump} disconnected ({:?}){msg}", info.reason_code) };
                (text, Ok(()))
            }
            DisconnectReason::Error(e) => {
                let why = lost_detail(&e, self.keepalive);
                (if jump.is_empty() { format!("Connection lost: {why}") } else { format!("Connection lost: {jump}: {why}") }, Err(e))
            }
        };
        let mut slot = self.end.lock().unwrap();
        if slot.is_none() {
            *slot = Some(text);
        }
        ret
    }
}

/// "kex curve25519-sha256, host key ssh-ed25519, cipher aes128-ctr, mac hmac-sha2-256".
pub fn negotiated(n: &russh::Names) -> String {
    let cipher = n.cipher.as_ref();
    let aead = cipher.contains("gcm") || cipher.contains("poly1305");
    let mut text = format!("kex {}, host key {}, cipher {cipher}", n.kex.as_ref(), n.key);
    if !aead {
        text.push_str(&format!(", mac {}", n.client_mac.as_ref()));
    }
    if !matches!(n.client_compression, russh::compression::Compression::None) {
        text.push_str(", compression zlib");
    }
    text
}

/// Why an established connection ended, from the error that ended it.
fn lost_detail(e: &anyhow::Error, keepalive: Option<Duration>) -> String {
    match e.downcast_ref::<russh::Error>() {
        Some(russh::Error::KeepaliveTimeout) => {
            format!("no answer to {KEEPALIVE_MAX} keepalives sent every {} (keepalive timeout)", keepalive.map(fmt_duration).unwrap_or_else(|| "?".into()))
        }
        Some(russh::Error::InactivityTimeout) => "inactivity timeout".into(),
        Some(russh::Error::Disconnect | russh::Error::HUP) => "the server closed the network connection".into(),
        Some(russh::Error::IO(io)) if matches!(io.kind(), std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionAborted) => {
            "the server closed the network connection".into()
        }
        Some(russh::Error::IO(io)) => lower_first(&io_explain(io).0),
        _ => lower_first(&explain(e).text),
    }
}

/// "Connection reset" -> "connection reset" for the middle of a sentence
/// ("SSH ..." stays).
fn lower_first(text: &str) -> String {
    let mut c = text.chars();
    match (c.next(), text.chars().nth(1)) {
        (Some(f), Some(second)) if second.is_lowercase() => f.to_lowercase().chain(c).collect(),
        _ => text.to_string(),
    }
}

fn upper_first(text: &str) -> String {
    let mut c = text.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// `known`: the types of the saved keys of this host. They are asked for
/// first, so a server that gets a second key does not look like a new one.
fn preferred(legacy: bool, known: &[String]) -> Preferred {
    let mut p = Preferred::DEFAULT.clone();
    let ext: Vec<kex::Name> = p.kex.iter().filter(|k| k.as_ref().starts_with("ext-info") || k.as_ref().starts_with("kex-strict")).cloned().collect();
    let mut kexes: Vec<kex::Name> = p.kex.iter().filter(|k| !ext.contains(k)).cloned().collect();
    // ECDH is what many network devices (IOS-XE, NX-OS) offer.
    let pos = kexes.iter().position(|k| *k == kex::DH_GEX_SHA256).unwrap_or(kexes.len());
    for (i, k) in [kex::ECDH_SHA2_NISTP256, kex::ECDH_SHA2_NISTP384, kex::ECDH_SHA2_NISTP521].into_iter().enumerate() {
        kexes.insert(pos + i, k);
    }
    if legacy {
        kexes.extend([kex::DH_G14_SHA1, kex::DH_GEX_SHA1, kex::DH_G1_SHA1]);
    }
    kexes.extend(ext);
    p.kex = Cow::Owned(kexes);

    let mut ciphers: Vec<cipher::Name> = p.cipher.to_vec();
    ciphers.insert(2, cipher::AES_128_GCM);
    if legacy {
        ciphers.extend([cipher::AES_128_CBC, cipher::AES_192_CBC, cipher::AES_256_CBC, cipher::TRIPLE_DES_CBC]);
    }
    p.cipher = Cow::Owned(ciphers);

    let mut macs: Vec<mac::Name> = p.mac.to_vec();
    macs.extend([mac::HMAC_SHA1_ETM, mac::HMAC_SHA1]);
    p.mac = Cow::Owned(macs);

    let mut keys = p.key.to_vec();
    if legacy {
        keys.push(russh::keys::Algorithm::Dsa);
    }
    // All RSA signature types use the same key.
    let is_known = |a: &russh::keys::Algorithm| known.iter().any(|k| *k == a.to_string() || (matches!(a, russh::keys::Algorithm::Rsa { .. }) && k.contains("rsa")));
    keys.sort_by_key(|a| !is_known(a));
    p.key = Cow::Owned(keys);
    p
}

fn legacy_of(mgr: &Manager, session: &Value) -> bool {
    match session.get("legacyAlgorithms") {
        Some(Value::Bool(b)) => *b,
        _ => mgr.setting(&["ssh", "legacyAlgorithms"]).as_bool().unwrap_or(false),
    }
}

fn config(mgr: &Manager, session: &Value) -> russh::client::Config {
    let known: Vec<String> = mgr.store.known_keys(&host_id(&s(session.get("host")), port_of(session))).into_iter().filter_map(|k| k.alg).collect();
    let keepalive = match session.get("keepalive") {
        Some(v @ Value::Number(_)) => num(Some(v)),
        _ => num(Some(&mgr.setting(&["ssh", "keepaliveInterval"]))),
    };
    russh::client::Config {
        client_id: russh::SshId::Standard(format!("SSH-2.0-Vytty_{}", env!("CARGO_PKG_VERSION")).into()),
        keepalive_interval: if keepalive > 0.0 { Some(Duration::from_secs_f64(keepalive)) } else { None },
        keepalive_max: KEEPALIVE_MAX,
        inactivity_timeout: None,
        // Output waiting for a terminal that is still drawing: Ctrl+C should not take seconds to show.
        channel_buffer_size: 32,
        // Without this each keystroke waits for the ACK of the previous one
        // (network gear delays ACKs ~200 ms), so typing lags.
        nodelay: true,
        preferred: preferred(legacy_of(mgr, session), &known),
        ..Default::default()
    }
}

fn port_of(session: &Value) -> u16 {
    let p = num(session.get("port"));
    if (1.0..=65535.0).contains(&p) {
        p as u16
    } else {
        22
    }
}

/// A private key ready for login, and how messages name it.
pub struct LoadedKey {
    key: PrivateKey,
    /// "/home/me/.ssh/id_ed25519 (ssh-ed25519 SHA256:...)" - never the key itself.
    desc: String,
}

fn key_desc(place: &str, k: &PrivateKey) -> String {
    format!("{place} ({} {})", k.algorithm(), k.public_key().fingerprint(HashAlg::Sha256))
}

fn looks_public(text: &str) -> bool {
    let t = text.trim_start();
    ["ssh-", "ecdsa-", "sk-ssh-", "sk-ecdsa-", "---- BEGIN SSH2 PUBLIC KEY"].iter().any(|p| t.starts_with(p))
}

/// The private key of a session, asking for its passphrase when needed. A
/// key that cannot be used is noted (in `tried` too) and the login goes on
/// with the other methods.
async fn load_private_key(mgr: &Arc<Manager>, pause: &Pause, ev: &Events, session: &Value, secret: &Obj, tried: &mut Vec<String>) -> Result<Option<LoadedKey>> {
    let path = s(session.get("keyPath"));
    // A key kept in the vault (imported from Tabby's vault).
    let in_vault = s(secret.get("privateKey"));
    if path.is_empty() && !in_vault.is_empty() {
        return decode_key(mgr, pause, ev, session, secret, &in_vault, "the key in the vault", tried).await;
    }
    if path.is_empty() {
        return Ok(None);
    }
    // Imported sessions (e.g. from MobaXterm) may point at keys that are not on
    // this machine: skip the key and fall back to password authentication.
    if !std::path::Path::new(&path).exists() {
        ev.warn(format!("Private key not found: {path} - trying the other methods"));
        tried.push(format!("public key {path} - the file does not exist"));
        return Ok(None);
    }
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => {
            ev.warn(format!("Cannot read the private key {path}: {e} - trying the other methods"));
            tried.push(format!("public key {path} - cannot read the file ({e})"));
            return Ok(None);
        }
    };
    decode_key(mgr, pause, ev, session, secret, &text, &path, tried).await
}

#[allow(clippy::too_many_arguments)]
async fn decode_key(mgr: &Arc<Manager>, pause: &Pause, ev: &Events, session: &Value, secret: &Obj, text: &str, place: &str, tried: &mut Vec<String>) -> Result<Option<LoadedKey>> {
    let stored = s(secret.get("passphrase"));
    let e = match russh::keys::decode_secret_key(text, if stored.is_empty() { None } else { Some(stored.as_str()) }) {
        Ok(k) => return Ok(Some(LoadedKey { desc: key_desc(place, &k), key: k })),
        Err(e) => e,
    };
    let encrypted = matches!(e, russh::keys::Error::KeyIsEncrypted) || !stored.is_empty() || e.to_string().to_lowercase().contains("encrypt");
    if !encrypted {
        let hint = if looks_public(text) { "this is a public key - choose the private key (the file without .pub)" } else { "is it a private key in OpenSSH, PEM, PKCS#8 or PuTTY format?" };
        ev.warn(format!("Cannot use the private key {place}: {e} - {hint}"));
        tried.push(format!("public key {place} - not a usable private key ({e})"));
        return Ok(None);
    }
    if !stored.is_empty() {
        ev.warn(format!("The saved passphrase does not open the private key {place}"));
    }
    let id = s(session.get("id"));
    for attempt in 0..3 {
        let label = if attempt == 0 && stored.is_empty() { format!("Passphrase for {place}") } else { format!("Wrong passphrase. Passphrase for {place}") };
        let ans = pause
            .ask(mgr, "secret", json!({ "title": "Key passphrase", "label": label, "allowSave": !id.is_empty() }))
            .await
            .ok_or_else(|| diag(format!("Cancelled: no passphrase for the private key {place}"), None))?;
        let pass = s(ans.get("value"));
        match russh::keys::decode_secret_key(text, Some(&pass)) {
            Ok(key) => {
                if truthy(ans.get("save")) && !id.is_empty() {
                    mgr.save_secret(&id, [("passphrase".to_string(), json!(pass))].into_iter().collect());
                }
                return Ok(Some(LoadedKey { desc: key_desc(place, &key), key }));
            }
            Err(_) => ev.warn(format!("Wrong passphrase for the private key {place}")),
        }
    }
    tried.push(format!("public key {place} - wrong passphrase"));
    Ok(None)
}

type DynAgent = russh::keys::agent::client::AgentClient<Box<dyn russh::keys::agent::client::AgentStream + Send + Unpin>>;

#[cfg(windows)]
const OPENSSH_PIPE: &str = r"\\.\pipe\openssh-ssh-agent";

/// Where an SSH agent may be listening, in the order they are tried.
enum AgentPlace {
    /// SSH_AUTH_SOCK: a Unix socket, on Windows a named pipe.
    Env(String),
    /// The OpenSSH agent built into Windows (service "ssh-agent").
    #[cfg(windows)]
    OpenSsh,
    #[cfg(windows)]
    Pageant,
}

impl AgentPlace {
    fn label(&self) -> String {
        match self {
            AgentPlace::Env(p) => format!("SSH agent at {p} (SSH_AUTH_SOCK)"),
            #[cfg(windows)]
            AgentPlace::OpenSsh => format!("OpenSSH agent ({OPENSSH_PIPE})"),
            #[cfg(windows)]
            AgentPlace::Pageant => "Pageant".into(),
        }
    }

    async fn connect(&self) -> Result<DynAgent> {
        use russh::keys::agent::client::AgentClient;
        Ok(match self {
            #[cfg(unix)]
            AgentPlace::Env(p) => AgentClient::connect_uds(p).await?.dynamic(),
            #[cfg(windows)]
            AgentPlace::Env(p) => AgentClient::connect_named_pipe(p).await?.dynamic(),
            #[cfg(windows)]
            AgentPlace::OpenSsh => AgentClient::connect_named_pipe(OPENSSH_PIPE).await?.dynamic(),
            // Never fails by itself (Pageant is only looked for on the first
            // request), which is why it is tried last.
            #[cfg(windows)]
            AgentPlace::Pageant => AgentClient::connect_pageant().await?.dynamic(),
        })
    }
}

fn agent_places() -> Vec<AgentPlace> {
    let mut v = vec![];
    let env = std::env::var("SSH_AUTH_SOCK").ok().map(|x| x.trim().to_string()).filter(|x| !x.is_empty());
    #[cfg(windows)]
    let env_is_openssh = env.as_deref().is_some_and(|e| e.eq_ignore_ascii_case(OPENSSH_PIPE));
    if let Some(e) = env {
        v.push(AgentPlace::Env(e));
    }
    #[cfg(windows)]
    {
        if !env_is_openssh {
            v.push(AgentPlace::OpenSsh);
        }
        v.push(AgentPlace::Pageant);
    }
    v
}

/// "not running" for a missing socket / pipe, otherwise the error itself.
fn agent_error(e: &anyhow::Error) -> String {
    let io = e.chain().find_map(|c| c.downcast_ref::<std::io::Error>()).or_else(|| match e.downcast_ref::<russh::keys::Error>() {
        Some(russh::keys::Error::IO(io)) => Some(io),
        _ => None,
    });
    match io.map(|i| i.kind()) {
        Some(std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused) => "not running".into(),
        Some(std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::BrokenPipe) => "not running or not answering".into(),
        _ => e.to_string(),
    }
}

/// An agent that offered keys.
pub struct FoundAgent {
    pub label: String,
    pub agent: DynAgent,
    pub keys: Vec<(russh::keys::PublicKey, String)>,
}

/// Every reachable SSH agent with keys, and a line for each one that was
/// missing, empty or failed.
pub async fn find_agents() -> (Vec<FoundAgent>, Vec<String>) {
    let mut found = vec![];
    let mut notes = vec![];
    for place in agent_places() {
        let label = place.label();
        let mut agent = match tokio::time::timeout(Duration::from_secs(5), place.connect()).await {
            Ok(Ok(a)) => a,
            Ok(Err(e)) => {
                notes.push(format!("{label}: {}", agent_error(&e)));
                continue;
            }
            Err(_) => {
                notes.push(format!("{label}: no answer"));
                continue;
            }
        };
        let ids = match tokio::time::timeout(Duration::from_secs(5), agent.request_identities()).await {
            Ok(Ok(ids)) => ids,
            Ok(Err(e)) => {
                notes.push(format!("{label}: {}", agent_error(&e.into())));
                continue;
            }
            Err(_) => {
                notes.push(format!("{label}: no answer"));
                continue;
            }
        };
        let keys: Vec<_> = ids
            .into_iter()
            .filter_map(|i| match i {
                russh::keys::agent::AgentIdentity::PublicKey { key, comment } => Some((key, comment)),
                _ => None,
            })
            .collect();
        if keys.is_empty() {
            notes.push(format!("{label}: running, but holds no keys (ssh-add)"));
            continue;
        }
        found.push(FoundAgent { label, agent, keys });
    }
    (found, notes)
}

fn key_name(k: &russh::keys::PublicKey, comment: &str) -> String {
    let fp = k.fingerprint(HashAlg::Sha256);
    if comment.is_empty() { format!("{} {fp}", k.algorithm()) } else { format!("{} {fp} ({comment})", k.algorithm()) }
}

/// Tries the keys of every SSH agent: the key that was accepted (with the
/// methods the server still wants after it), or None.
async fn agent_auth(h: &mut Handle<Handler>, user: &str, methods: &mut Vec<MethodKind>, notes: &mut Vec<String>) -> Result<Option<(String, Option<russh::MethodSet>)>> {
    let (found, mut problems) = find_agents().await;
    notes.append(&mut problems);
    if found.is_empty() {
        return Ok(None);
    }
    for mut a in found {
        for (pk, comment) in std::mem::take(&mut a.keys) {
            let name = key_name(&pk, &comment);
            let hash = rsa_hash(h, pk.algorithm().is_rsa()).await;
            match h.authenticate_publickey_with(user, pk, hash, &mut a.agent).await {
                Ok(AuthResult::Success) => return Ok(Some((format!("the agent key {name} from {}", a.label), None))),
                Ok(AuthResult::Failure { remaining_methods, partial_success: true }) => return Ok(Some((format!("the agent key {name} from {}", a.label), Some(remaining_methods)))),
                Ok(AuthResult::Failure { remaining_methods, .. }) => {
                    notes.push(format!("{}: key {name} was not accepted by the server", a.label));
                    *methods = remaining_methods.to_vec();
                    if !allows(methods, MethodKind::PublicKey) {
                        return Ok(None);
                    }
                }
                Err(russh::AgentAuthError::Send(e)) => return Err(anyhow!("Connection lost during authentication ({e})")),
                Err(russh::AgentAuthError::Key(e)) => notes.push(format!("{}: could not sign with {name}: {e}", a.label)),
            }
        }
    }
    Ok(None)
}

fn allows(methods: &[MethodKind], m: MethodKind) -> bool {
    methods.is_empty() || methods.contains(&m)
}

pub fn method_names(methods: &[MethodKind]) -> String {
    if methods.is_empty() {
        return "no list of methods".into();
    }
    methods.iter().map(<&str>::from).collect::<Vec<_>>().join(", ")
}

async fn rsa_hash(h: &Handle<Handler>, is_rsa: bool) -> Option<HashAlg> {
    if is_rsa {
        h.best_supported_rsa_hash().await.ok().flatten().flatten()
    } else {
        None
    }
}

/// The password, and whether to save it.
async fn ask_password(cx: &AuthCtx<'_>, sid: &str, label: String) -> Option<(String, bool)> {
    let ans = cx.pause.ask(cx.mgr, "secret", json!({ "title": format!("Log in to {}", cx.host), "label": label, "allowSave": !sid.is_empty() })).await?;
    Some((s(ans.get("value")), truthy(ans.get("save")) && !sid.is_empty()))
}

struct AuthCtx<'a> {
    mgr: &'a Arc<Manager>,
    ev: &'a Events,
    pause: &'a Pause,
    session: &'a Value,
    host: &'a str,
    username: &'a str,
}

fn authenticated(ev: &Events, user: &str, how: &str) -> Result<()> {
    ev.info(format!("Authenticated as {user} with {how}"));
    Ok(())
}

/// The error when no method logged in: what the server offers, what was
/// tried and why each failed (events log), and what to check.
pub fn auth_failed(user: &str, host: &str, offered: &[MethodKind], tried: &[String]) -> Diag {
    let text = format!("Authentication failed for {user}@{host}");
    let detail = format!("the server offers {}; tried: {}", method_names(offered), if tried.is_empty() { "nothing".to_string() } else { tried.join("; ") });
    let rejected = |what: &str| tried.iter().any(|t| t.starts_with(what) && (t.ends_with("not accepted") || t.ends_with("not accepted by the server")));
    let keys_only = !offered.is_empty() && offered.iter().all(|m| *m == MethodKind::PublicKey);
    let hint = if rejected("password") || rejected("the saved password") || rejected("keyboard-interactive") {
        "check the username and the password"
    } else if rejected("public key") || rejected("SSH agent") {
        "the server does not know the key - add the public key to ~/.ssh/authorized_keys of the user on the server, and check the username"
    } else if keys_only {
        "the server accepts only keys - set a private key it knows in the session, or turn on \"Use SSH agent\""
    } else if tried.is_empty() {
        "nothing Vytty could try is accepted by the server - set a password or a private key in the session"
    } else {
        "check the username and the credentials of the session"
    };
    Diag { text, detail: Some(detail), hint: Some(hint.into()) }
}

/// How one round over the methods ended.
enum Round {
    Done,
    /// A method was accepted, the server wants another one as well.
    More,
    Failed,
}

/// The state of a login that may take several steps.
struct Login<'a> {
    cx: AuthCtx<'a>,
    /// What the server accepts now.
    methods: Vec<MethodKind>,
    key: Option<(Arc<PrivateKey>, String)>,
    password: String,
    /// The user typed the password (the saved one is wrong or missing).
    asked: bool,
    /// The saved password answered a keyboard-interactive question.
    answered: bool,
    tried: Vec<String>,
}

/// An ordinary question for the password of the account. One-time codes and
/// password changes also have "password" in their text.
fn is_password_prompt(prompt: &str) -> bool {
    static PW: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)password\b").unwrap());
    static OTHER: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)\b(one[- ]?time|otp|totp|oath|token|code|pin|2fa|mfa|factor|duo|new|re-?type|re-?enter|repeat|again|confirm|verify|current|old|change|expired)\b").unwrap());
    PW.is_match(prompt) && !OTHER.is_match(prompt)
}

async fn authenticate(h: &mut Handle<Handler>, cx: AuthCtx<'_>, secret: &Obj, key: Option<LoadedKey>, tried: Vec<String>) -> Result<()> {
    let user = cx.username;
    let ev = cx.ev;
    // What does the server accept?
    let offered: Vec<MethodKind> = match h.authenticate_none(user).await? {
        AuthResult::Success => return authenticated(ev, user, "no credentials (the server asked for none)"),
        AuthResult::Failure { remaining_methods, .. } => remaining_methods.to_vec(),
    };
    ev.info(format!("Server offers authentication: {}", method_names(&offered)));
    let mut login = Login {
        cx,
        methods: offered.clone(),
        key: key.map(|k| (Arc::new(k.key), k.desc)),
        password: s(secret.get("password")),
        asked: false,
        answered: false,
        tried,
    };
    // Servers may want several methods in turn, in any order.
    for step in 0..6 {
        match login.round(h, step == 0).await? {
            Round::Done => return Ok(()),
            Round::More => {}
            Round::Failed => break,
        }
    }
    let d = auth_failed(user, login.cx.host, &offered, &login.tried);
    Err(anyhow::Error::new(d))
}

impl Login<'_> {
    fn accepted(&mut self, what: &str, remaining: russh::MethodSet) -> Round {
        self.methods = remaining.to_vec();
        self.cx.ev.info(format!("{what} accepted, the server also wants: {}", method_names(&self.methods)));
        Round::More
    }

    /// Tries what we have until the server accepts something. `first`: say
    /// also what could not be tried.
    async fn round(&mut self, h: &mut Handle<Handler>, first: bool) -> Result<Round> {
        let user = self.cx.username;
        let ev = self.cx.ev;
        if allows(&self.methods, MethodKind::PublicKey) {
            // Each key once: accepted or refused, a second try changes nothing.
            if let Some((key, desc)) = self.key.take() {
                let hash = rsa_hash(h, key.algorithm().is_rsa()).await;
                match h.authenticate_publickey(user, PrivateKeyWithHashAlg::new(key, hash)).await? {
                    AuthResult::Success => return authenticated(ev, user, &format!("public key {desc}")).map(|_| Round::Done),
                    AuthResult::Failure { remaining_methods, partial_success: true } => return Ok(self.accepted(&format!("Public key {desc}"), remaining_methods)),
                    AuthResult::Failure { remaining_methods, .. } => {
                        self.methods = remaining_methods.to_vec();
                        ev.warn(format!("Public key {desc} not accepted by the server"));
                        self.tried.push(format!("public key {desc} - not accepted"));
                    }
                }
            }
        } else if let (true, Some((_, desc))) = (first, &self.key) {
            self.tried.push(format!("public key {desc} - not tried, the server does not offer publickey"));
        }
        if truthy(self.cx.session.get("useAgent")) {
            if allows(&self.methods, MethodKind::PublicKey) {
                let mut notes = vec![];
                match agent_auth(h, user, &mut self.methods, &mut notes).await? {
                    Some((how, None)) => return authenticated(ev, user, &how).map(|_| Round::Done),
                    Some((how, Some(remaining))) => return Ok(self.accepted(&upper_first(&how), remaining)),
                    None => {}
                }
                // Say why the agent did not log in (in the terminal and the session log).
                if notes.is_empty() {
                    notes.push("no SSH agent found".into());
                }
                for n in notes {
                    ev.warn(format!("SSH agent - {n}"));
                    self.tried.push(format!("SSH agent - {n}"));
                }
            } else if first {
                self.tried.push("SSH agent - not tried, the server does not offer publickey".into());
            }
        }
        if allows(&self.methods, MethodKind::Password) {
            match self.password(h).await? {
                Round::Failed => {}
                done => return Ok(done),
            }
        } else if first && !self.password.is_empty() {
            self.tried.push("the saved password - not tried, the server does not offer password".into());
        }
        if allows(&self.methods, MethodKind::KeyboardInteractive) {
            return self.keyboard_interactive(h).await;
        }
        Ok(Round::Failed)
    }

    async fn password(&mut self, h: &mut Handle<Handler>) -> Result<Round> {
        let user = self.cx.username;
        let ev = self.cx.ev;
        let sid = s(self.cx.session.get("id"));
        let mut save = false;
        for attempt in 0..3 {
            if self.password.is_empty() || attempt > 0 {
                let label = if attempt == 0 { format!("Password for {user}@{}", self.cx.host) } else { format!("Wrong password. Password for {user}@{}", self.cx.host) };
                (self.password, save) = ask_password(&self.cx, &sid, label).await.ok_or_else(|| diag("Authentication cancelled", None))?;
                self.asked = true;
            }
            let which = if self.asked { "password" } else { "the saved password" };
            let res = h.authenticate_password(user, &self.password).await?;
            // Saved once the server has taken it, not before: a wrong one would
            // be tried first from then on.
            if save && matches!(res, AuthResult::Success | AuthResult::Failure { partial_success: true, .. }) {
                self.cx.mgr.save_secret(&sid, [("password".to_string(), json!(self.password))].into_iter().collect());
            }
            match res {
                AuthResult::Success => return authenticated(ev, user, which).map(|_| Round::Done),
                AuthResult::Failure { remaining_methods, partial_success: true } => return Ok(self.accepted("Password", remaining_methods)),
                AuthResult::Failure { remaining_methods, .. } => {
                    self.methods = remaining_methods.to_vec();
                    ev.warn(if self.asked { format!("Password for {user} not accepted") } else { format!("The saved password for {user} was not accepted") });
                    self.tried.push(format!("{which} - not accepted"));
                    if !allows(&self.methods, MethodKind::Password) {
                        break;
                    }
                }
            }
        }
        Ok(Round::Failed)
    }

    async fn keyboard_interactive(&mut self, h: &mut Handle<Handler>) -> Result<Round> {
        let user = self.cx.username;
        let ev = self.cx.ev;
        for _ in 0..3 {
            let mut used_saved = false;
            let mut resp = h.authenticate_keyboard_interactive_start(user, None).await?;
            loop {
                match resp {
                    KeyboardInteractiveAuthResponse::Success => return authenticated(ev, user, "keyboard-interactive").map(|_| Round::Done),
                    KeyboardInteractiveAuthResponse::Failure { remaining_methods, partial_success: true } => return Ok(self.accepted("Keyboard-interactive login", remaining_methods)),
                    KeyboardInteractiveAuthResponse::Failure { remaining_methods, .. } => {
                        self.methods = remaining_methods.to_vec();
                        ev.warn("Keyboard-interactive login not accepted");
                        self.tried.push(format!("keyboard-interactive{} - not accepted", if used_saved { " (the saved password)" } else { "" }));
                        break;
                    }
                    KeyboardInteractiveAuthResponse::InfoRequest { name, instructions, prompts } => {
                        if !prompts.is_empty() {
                            let asks: Vec<String> = prompts.iter().map(|p| format!("\"{}\"", cut(&one_line(&p.prompt), 200))).collect();
                            ev.quiet(Level::Info, format!("Keyboard-interactive: the server asks for {}", asks.join(", ")));
                        }
                        // The saved password answers one plain "Password:", once.
                        let plain = matches!(&prompts[..], [p] if !p.echo && is_password_prompt(&p.prompt));
                        let mut answers = vec![];
                        if plain && !self.password.is_empty() && !self.asked && !self.answered {
                            self.answered = true;
                            used_saved = true;
                            answers.push(self.password.clone());
                        } else {
                            // The texts come from the server: the window shows them as such.
                            let about = [server_text(&name, 200), server_text(&instructions, 2000)].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n");
                            for p in prompts {
                                let payload = json!({
                                    "title": format!("Log in to {}", self.cx.host),
                                    "label": format!("Answer for {user}@{}", self.cx.host),
                                    "server": { "about": about, "prompt": server_text(&p.prompt, 500) },
                                    "plain": p.echo,
                                });
                                let a = self.cx.pause.ask(self.cx.mgr, "secret", payload).await.ok_or_else(|| diag("Authentication cancelled", None))?;
                                answers.push(s(a.get("value")));
                            }
                        }
                        resp = h.authenticate_keyboard_interactive_respond(answers).await?;
                    }
                }
            }
            if !allows(&self.methods, MethodKind::KeyboardInteractive) {
                break;
            }
        }
        Ok(Round::Failed)
    }
}

/// "no common cipher" and the like.
fn algo_kind(k: &russh::AlgorithmKind) -> &'static str {
    match k {
        russh::AlgorithmKind::Kex => "key exchange",
        russh::AlgorithmKind::Key => "host key",
        russh::AlgorithmKind::Cipher => "cipher",
        russh::AlgorithmKind::Compression => "compression",
        russh::AlgorithmKind::Mac => "MAC",
    }
}

/// A handshake error in words, using what the server sent.
fn handshake_error(e: anyhow::Error, hs: &Handshake, legacy: bool, ev: &Events) -> anyhow::Error {
    let server = hs.server_id.as_deref().map(|i| format!(" ({i})")).unwrap_or_default();
    let eof = match e.downcast_ref::<russh::Error>() {
        Some(russh::Error::Disconnect | russh::Error::HUP) => true,
        Some(russh::Error::IO(io)) => matches!(io.kind(), std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::BrokenPipe),
        _ => false,
    };
    match e.downcast_ref::<russh::Error>() {
        Some(russh::Error::NoCommonAlgo { kind, ours, theirs }) => {
            let what = algo_kind(kind);
            ev.warn(format!("The server offers {what}: {}", theirs.join(", ")));
            ev.warn(format!("Vytty offers {what}: {}", ours.join(", ")));
            if legacy {
                diag(format!("No common {what} algorithm with the server{server}"), Some("the server only offers algorithms Vytty does not support"))
            } else {
                diag(
                    format!("No common {what} algorithm with the server{server} - try \"Legacy algorithms\" in the session"),
                    Some("older servers and devices (old OpenSSH versions, old firmware) need the SHA-1 key exchange, CBC ciphers or DSA host keys that \"Legacy algorithms\" turns on"),
                )
            }
        }
        Some(russh::Error::Version) => diag(format!("The server did not answer with an SSH identification{}", hs.not_ssh()), Some("check the port - this does not look like an SSH server")),
        Some(russh::Error::WrongServerSig) => diag("The server's host key signature is wrong", Some("the server may be misconfigured, or someone is intercepting the connection")),
        Some(russh::Error::Kex | russh::Error::KexInit) => diag(format!("The key exchange with the server{server} failed"), (!legacy).then_some("older servers and devices may need \"Legacy algorithms\" in the session")),
        _ if eof && hs.server_id.is_none() => diag(
            format!("The server closed the connection before identifying itself{}", hs.not_ssh()),
            Some("it may refuse new connections: too many at once (MaxStartups), fail2ban, TCP wrappers or an access list on the device"),
        ),
        _ if eof && !hs.kex_done => diag(
            format!("The server{server} closed the connection during the key exchange"),
            Some(if legacy { "the server's log says why" } else { "older servers and devices may need \"Legacy algorithms\" in the session; the server's log says why" }),
        ),
        _ => e,
    }
}

/// The handshake took too long: where it got stuck.
fn timeout_error(hs: &Handshake, timeout: Duration) -> anyhow::Error {
    let t = fmt_duration(timeout);
    match &hs.server_id {
        None if hs.bytes == 0 => diag(
            format!("The server accepted the connection but sent nothing within {t}"),
            Some("this may not be an SSH port, or the SSH server is overloaded or blocked by an access list"),
        ),
        None => diag(format!("The server did not identify as SSH within {t}{}", hs.not_ssh()), Some("check the port - this does not look like an SSH server")),
        Some(id) if !hs.kex_done => diag(format!("Timed out after {t} during the key exchange with {id}"), Some("the server or the network stalls; older servers and devices may need \"Legacy algorithms\"")),
        Some(_) => diag(format!("Timed out after {t} waiting for the login"), Some("the server did not answer the authentication in time")),
    }
}

enum Transport {
    Tcp(tokio::net::TcpStream),
    /// Through the jump host.
    Tunnel(russh::ChannelStream<russh::client::Msg>),
}

/// Connects and authenticates; `tunnel` is the way through a jump host.
async fn connect_client(
    mgr: &Arc<Manager>,
    conn: &Arc<Conn>,
    ev: &Events,
    session: &Value,
    secret: &Obj,
    tunnel: Option<russh::ChannelStream<russh::client::Msg>>,
    end: EndSlot,
) -> Result<Handle<Handler>> {
    let host = s(session.get("host"));
    if host.is_empty() {
        return Err(diag("No host name or address in the session", None));
    }
    let port = port_of(session);
    let pause = Pause::new(&conn.id);
    let mut username = s(session.get("username"));
    if username.is_empty() {
        let ans = pause.ask(mgr, "secret", json!({ "title": format!("Log in to {host}"), "label": format!("Username for {host}"), "plain": true })).await.ok_or_else(|| diag("Cancelled: no username", None))?;
        username = s(ans.get("value"));
    }
    if tunnel.is_none() {
        ev.info(format!("Connecting to {} as {username}", host_port(&host, port)));
    }
    let mut tried = vec![];
    let key = load_private_key(mgr, &pause, ev, session, secret, &mut tried).await?;
    let cfg = Arc::new(config(mgr, session));
    let legacy = legacy_of(mgr, session);
    let timeout = num(Some(&mgr.setting(&["ssh", "readyTimeout"])));
    let timeout = Duration::from_millis(if timeout > 0.0 { timeout as u64 } else { 20000 });
    let transport = match tunnel {
        Some(st) => Transport::Tunnel(st),
        None => {
            let sock = tcp_connect(ev, &host, port, timeout).await?;
            let _ = sock.set_nodelay(cfg.nodelay);
            Transport::Tcp(sock)
        }
    };
    let hs = Arc::new(Mutex::new(Handshake::default()));
    let handler = Handler { mgr: mgr.clone(), host: host.clone(), port, pause: pause.clone(), banner: Some(conn.out.clone()), ev: ev.clone(), hs: hs.clone(), end, keepalive: cfg.keepalive_interval };
    let work = async {
        let started = match transport {
            Transport::Tcp(sock) => russh::client::connect_stream(cfg.clone(), Sniff::new(sock, hs.clone()), handler).await,
            Transport::Tunnel(st) => russh::client::connect_stream(cfg.clone(), Sniff::new(st, hs.clone()), handler).await,
        };
        let mut h = started.map_err(|e| handshake_error(e, &hs.lock().unwrap(), legacy, ev))?;
        authenticate(&mut h, AuthCtx { mgr, ev, pause: &pause, session, host: &host, username: &username }, secret, key, tried).await?;
        Ok::<_, anyhow::Error>(h)
    };
    tokio::select! {
        r = work => r,
        _ = pause.watchdog(timeout) => Err(timeout_error(&hs.lock().unwrap(), timeout)),
    }
}

/// An error in words with a hint: our own `Diag`s as they are, russh and
/// network errors explained.
pub fn explain(e: &anyhow::Error) -> Diag {
    if let Some(d) = e.downcast_ref::<Diag>() {
        return d.clone();
    }
    let plain = |text: String, hint: Option<&str>| Diag { text, detail: None, hint: hint.map(String::from) };
    if let Some(r) = e.downcast_ref::<russh::Error>() {
        return match r {
            russh::Error::UnknownKey => plain("The host key was not accepted".into(), None),
            russh::Error::IO(io) => {
                let (t, h) = io_explain(io);
                plain(t, h)
            }
            russh::Error::NoCommonAlgo { kind, .. } => plain(format!("No common {} algorithm with the server - try \"Legacy algorithms\" in the session", algo_kind(kind)), None),
            russh::Error::Disconnect | russh::Error::HUP => plain("The server closed the connection".into(), None),
            russh::Error::KeepaliveTimeout => plain("The server stopped answering keepalives".into(), Some("the network or the server is down")),
            russh::Error::ChannelOpenFailure(f) => plain(format!("The server refused to open a channel ({})", channel_failure(f)), None),
            russh::Error::SendError | russh::Error::RecvError => plain("The connection was lost".into(), None),
            other => plain(other.to_string(), None),
        };
    }
    if let Some(io) = e.downcast_ref::<std::io::Error>() {
        let (t, h) = io_explain(io);
        return plain(t, h);
    }
    plain(e.to_string(), None)
}

pub fn error_text(e: &anyhow::Error) -> String {
    explain(e).text
}

fn channel_failure(f: &ChannelOpenFailure) -> String {
    match f {
        ChannelOpenFailure::AdministrativelyProhibited => "administratively prohibited".into(),
        ChannelOpenFailure::ConnectFailed => "connect failed".into(),
        ChannelOpenFailure::UnknownChannelType => "unknown channel type".into(),
        ChannelOpenFailure::ResourceShortage => "resource shortage".into(),
        ChannelOpenFailure::Other { code, reason } => format!("code {code}: {}", one_line(reason)),
    }
}

/// A direct-tcpip channel (jump host tunnel, port forward) was refused.
fn open_failed(e: russh::Error, through: &str, target: &str) -> anyhow::Error {
    match e {
        russh::Error::ChannelOpenFailure(f) => {
            let hint = match f {
                ChannelOpenFailure::AdministrativelyProhibited => "TCP forwarding is not allowed there (sshd: AllowTcpForwarding)",
                ChannelOpenFailure::ConnectFailed => "the target is down or unreachable from there, or refuses the connection",
                _ => "the server's log says why",
            };
            diag(format!("{through} cannot open a connection to {target}: {}", channel_failure(&f)), Some(hint))
        }
        other => diag(format!("{through} cannot open a connection to {target}: {}", explain(&other.into()).text), None),
    }
}

/// The connection is gone: why, as the handler saw it.
async fn lost_reason(end: &EndSlot) -> String {
    // The handler notes the reason just before the channels close.
    for _ in 0..15 {
        let r = end.lock().unwrap().take();
        if let Some(r) = r {
            return r;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    "Connection lost".into()
}

fn signal_text(sig: &russh::Sig, core: bool, msg: &str) -> String {
    let name = match sig {
        russh::Sig::Custom(c) => c.clone(),
        other => format!("{other:?}"),
    };
    let msg = one_line(msg);
    format!("ended by signal {name}{}{}", if core { ", core dumped" } else { "" }, if msg.is_empty() { String::new() } else { format!(": {msg}") })
}

/// The jump hosts of a session, the first one to connect to first. A jump
/// host that no longer exists is an error: going around it would send the
/// password somewhere else.
fn jump_route(session: &Value) -> Result<Vec<Value>> {
    const MAX: usize = 8;
    let mut route: Vec<Value> = vec![];
    let mut at = session;
    while let Some(j) = at.get("jump").filter(|j| j.is_object()) {
        let Some(js) = j.get("session").filter(|v| v.is_object()) else {
            if j.get("circle").and_then(|v| v.as_bool()) == Some(true) {
                return Err(diag("The jump hosts of this session lead in a circle", Some("check which jump host each of them uses")));
            }
            let of = if route.is_empty() { "this session".to_string() } else { format!("the jump host {}", s(at.get("name"))) };
            return Err(diag(format!("The jump host of {of} no longer exists"), Some("choose another jump host in the session, or \"None\" to connect directly")));
        };
        if s(js.get("protocol")) != "ssh" && js.get("protocol").is_some() {
            return Err(diag(format!("The jump host {} is not an SSH session", s(js.get("name"))), Some("choose another jump host in the session")));
        }
        if route.len() == MAX {
            return Err(diag("The jump hosts of this session lead in a circle", Some("check which jump host each of them uses")));
        }
        route.push(js.clone());
        at = js;
    }
    route.reverse();
    Ok(route)
}

pub async fn run(mgr: Arc<Manager>, conn: Arc<Conn>, mut cmds: UnboundedReceiver<Cmd>) -> Result<()> {
    let session = conn.session.clone();
    let ev = conn.ev.clone();
    let end: EndSlot = Arc::new(Mutex::new(None));
    let route = jump_route(&session)?;
    let title = |js: &Value| [s(js.get("name")), s(js.get("host"))].into_iter().find(|x| !x.is_empty()).unwrap_or_else(|| "?".into());
    if !route.is_empty() {
        let target = host_port(&s(session.get("host")), port_of(&session));
        let user = s(session.get("username"));
        let via = route.iter().map(title).collect::<Vec<_>>().join(", then ");
        ev.info(format!("Connecting to {target}{} via jump host {via}", if user.is_empty() { String::new() } else { format!(" as {user}") }));
    }
    let mut jumps: Vec<Arc<Handle<Handler>>> = vec![];
    let mut tunnel = None;
    for (i, js) in route.iter().enumerate() {
        let jname = title(js);
        let jev = ev.prefixed(&format!("Jump host {jname}: "));
        let jsecret = mgr.secret_for(js, None);
        let jh = connect_client(&mgr, &conn, &jev, js, &jsecret, tunnel.take(), end.clone()).await.map_err(|e| {
            let mut d = explain(&e);
            d.text = format!("Jump host {jname}: {}", d.text);
            anyhow::Error::new(d)
        })?;
        let next = route.get(i + 1).unwrap_or(&session);
        let target = host_port(&s(next.get("host")), port_of(next));
        let ch = jh.channel_open_direct_tcpip(s(next.get("host")), port_of(next) as u32, "127.0.0.1", 0).await.map_err(|e| open_failed(e, &format!("Jump host {jname}"), &target))?;
        jev.info(format!("Tunnel to {target} open"));
        jumps.insert(0, Arc::new(jh));
        tunnel = Some(ch.into_stream());
    }
    let h = connect_client(&mgr, &conn, &ev, &session, &conn.secret, tunnel, end.clone()).await?;
    let client = Client { handle: Arc::new(h), jumps };
    if conn.is_closed() {
        return Ok(());
    }
    *conn.ssh.lock().unwrap() = Some(client.clone());
    if conn.headless {
        let _ = conn.out.send(Out::Status("connected", describe(&session)));
        loop {
            tokio::select! {
                c = cmds.recv() => if c.is_none() { break },
                _ = tokio::time::sleep(Duration::from_secs(2)) => if client.handle.is_closed() {
                    let _ = conn.out.send(Out::End(lost_reason(&end).await));
                    break;
                },
            }
        }
        return Ok(());
    }

    let ch = client.handle.channel_open_session().await.map_err(|e| diag(format!("The server refused to open a session: {}", explain(&e.into()).text), None))?;
    let (cols, rows) = conn.size();
    ch.request_pty(false, TERM, cols as u32, rows as u32, 0, 0, &[]).await?;
    ch.request_shell(false).await?;
    ev.info(format!("Opened a shell ({TERM}, {cols}x{rows})"));
    let (mut read, write) = ch.split();
    let _ = conn.out.send(Out::Status("connected", describe(&session)));
    setup_forwards(&conn, &client);
    let _ = conn.out.send(Out::Connected { auto_login: false });
    // Writing has a task of its own: a server that does not take a long paste
    // until its output is read must not stop the reading.
    let writer = tokio::spawn(async move {
        while let Some(c) = cmds.recv().await {
            let sent = match c {
                Cmd::Write(b) => write.data_bytes(b).await,
                Cmd::Resize(c, r) => write.window_change(c as u32, r as u32, 0, 0).await,
            };
            // The reader reports a lost connection.
            if sent.is_err() {
                return;
            }
        }
    });
    conn.add_task(writer.abort_handle());
    let mut exit: Option<String> = None;
    loop {
        conn.flow.ready().await;
        match read.wait().await {
            Some(ChannelMsg::Data { data }) => conn.output(data.to_vec()),
            Some(ChannelMsg::ExtendedData { data, .. }) => conn.output(data.to_vec()),
            Some(ChannelMsg::ExitStatus { exit_status }) => exit = Some(format!("exit status {exit_status}")),
            Some(ChannelMsg::ExitSignal { signal_name, core_dumped, error_message, .. }) => exit = Some(signal_text(&signal_name, core_dumped, &error_message)),
            Some(ChannelMsg::Close) => {
                let why = exit.as_deref().map(|x| format!(" ({x})")).unwrap_or_default();
                let _ = conn.out.send(Out::End(format!("The server closed the session{why}")));
                break;
            }
            None => {
                let _ = conn.out.send(Out::End(lost_reason(&end).await));
                break;
            }
            _ => {}
        }
    }
    Ok(())
}

impl Client {
    pub async fn close(&self) {
        let _ = self.handle.disconnect(russh::Disconnect::ByApplication, "", "en").await;
        for j in &self.jumps {
            let _ = j.disconnect(russh::Disconnect::ByApplication, "", "en").await;
        }
    }
}

/// Failed connections through one forward, for the events log (a browser
/// behind a SOCKS proxy can make hundreds, so only the first ones).
struct ForwardLog {
    ev: Events,
    what: String,
    fails: AtomicUsize,
}

impl ForwardLog {
    const MAX: usize = 20;

    fn failed(&self, why: &str) {
        match self.fails.fetch_add(1, Ordering::Relaxed) {
            n if n < Self::MAX => self.ev.quiet(Level::Warn, format!("{}: {why}", self.what)),
            n if n == Self::MAX => self.ev.quiet(Level::Warn, format!("{}: more failed connections, not logged", self.what)),
            _ => {}
        }
    }
}

fn setup_forwards(conn: &Arc<Conn>, client: &Client) {
    let list = conn.session.get("forwards").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    for f in list {
        let lp = num(f.get("listenPort"));
        if !(1.0..=65535.0).contains(&lp) {
            continue;
        }
        let lp = lp as u16;
        let lh = s(f.get("listenHost"));
        let lh = match lh.trim() {
            "" | "localhost" => "127.0.0.1".to_string(),
            "*" => "0.0.0.0".to_string(),
            other => other.trim_matches(['[', ']']).to_string(),
        };
        let dynamic = s(f.get("type")) == "D";
        let dest_host = s(f.get("destHost"));
        let dest_port = num(f.get("destPort")) as u32;
        let what = if dynamic { format!("SOCKS5 proxy {}", host_port(&lh, lp)) } else { format!("Port forward {} -> {}", host_port(&lh, lp), host_port(&dest_host, dest_port as u16)) };
        let ev = conn.ev.clone();
        let flog = Arc::new(ForwardLog { ev: ev.clone(), what: what.clone(), fails: AtomicUsize::new(0) });
        let handle = client.handle.clone();
        let task = tokio::spawn(async move {
            let listener = match tokio::net::TcpListener::bind((lh.as_str(), lp)).await {
                Ok(l) => l,
                Err(e) => {
                    let hint = match e.kind() {
                        std::io::ErrorKind::AddrInUse => Some(format!("another program (or another tab) already uses port {lp}")),
                        std::io::ErrorKind::PermissionDenied => Some("ports below 1024 need administrator rights, and Windows reserves some port ranges".to_string()),
                        std::io::ErrorKind::AddrNotAvailable => Some(format!("{lh} is not an address of this computer")),
                        _ => None,
                    };
                    ev.fail(&Diag { text: format!("{what}: cannot listen: {e}"), detail: None, hint });
                    return;
                }
            };
            ev.info(format!("{what} listening"));
            loop {
                let Ok((sock, peer)) = listener.accept().await else { break };
                let handle = handle.clone();
                let dest_host = dest_host.clone();
                let flog = flog.clone();
                tokio::spawn(async move {
                    let _ = sock.set_nodelay(true);
                    let r = if dynamic { socks5(handle, sock).await } else { forward(handle, sock, peer, dest_host, dest_port).await };
                    // Only refused channels: errors at the end of a copy are how connections end.
                    if let Err(e) = r {
                        if let Some(d) = e.downcast_ref::<Diag>() {
                            flog.failed(&d.text);
                        }
                    }
                });
            }
        });
        conn.add_task(task.abort_handle());
    }
}

async fn forward(handle: Arc<Handle<Handler>>, sock: tokio::net::TcpStream, peer: std::net::SocketAddr, host: String, port: u32) -> Result<()> {
    let target = host_port(&host, port as u16);
    let ch = handle.channel_open_direct_tcpip(host, port, peer.ip().to_string(), peer.port() as u32).await.map_err(|e| open_failed(e, "The server", &target))?;
    relay(sock, ch, &target).await
}

/// What a forwarded connection may keep in memory for a local program that
/// reads more slowly than the server sends.
const RELAY_BUFFER: usize = 64 * 1024 * 1024;
const RELAY_STALL: Duration = Duration::from_secs(5);

/// Copies between a local program and its channel. All channels of a
/// connection share one queue in the SSH library: a channel nobody reads
/// stops the terminal and SFTP too. So what arrives is taken at once, and a
/// program that has stopped reading loses its connection when the buffer is full.
async fn relay(sock: tokio::net::TcpStream, ch: russh::Channel<russh::client::Msg>, target: &str) -> Result<()> {
    let (mut from_server, to_server) = ch.split();
    let (mut from_app, mut to_app) = sock.into_split();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let queued = AtomicUsize::new(0);
    let taken = tokio::sync::Notify::new();
    let upload = async {
        let mut buf = vec![0u8; 32 * 1024];
        loop {
            match from_app.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if to_server.data_bytes(buf[..n].to_vec()).await.is_err() {
                        break;
                    }
                }
            }
        }
        let _ = to_server.eof().await;
    };
    let receive = async {
        let tx = tx;
        while let Some(m) = from_server.wait().await {
            match m {
                ChannelMsg::Data { data } => {
                    queued.fetch_add(data.len(), Ordering::SeqCst);
                    if tx.send(data).is_err() {
                        break;
                    }
                    while queued.load(Ordering::SeqCst) > RELAY_BUFFER {
                        if tokio::time::timeout(RELAY_STALL, taken.notified()).await.is_err() {
                            return Err(diag(format!("The local program stopped reading from {target} - connection closed, so that the session goes on"), None));
                        }
                    }
                }
                ChannelMsg::Eof | ChannelMsg::Close => break,
                _ => {}
            }
        }
        Ok(())
    };
    let deliver = async {
        while let Some(data) = rx.recv().await {
            for part in data.chunks(64 * 1024) {
                if to_app.write_all(part).await.is_err() {
                    return;
                }
                queued.fetch_sub(part.len(), Ordering::SeqCst);
                taken.notify_one();
            }
        }
        let _ = to_app.shutdown().await;
    };
    let download = async {
        tokio::pin!(deliver);
        tokio::pin!(receive);
        tokio::select! {
            // The program is gone.
            _ = &mut deliver => Ok(()),
            r = &mut receive => {
                r?;
                deliver.await;
                Ok(())
            }
        }
    };
    let r = {
        tokio::pin!(upload);
        tokio::pin!(download);
        tokio::select! {
            r = &mut download => r,
            // Half closed: the rest of the answer still comes.
            _ = &mut upload => download.await,
        }
    };
    let _ = to_server.close().await;
    r
}

/// Minimal SOCKS5 (no authentication, CONNECT only) for dynamic forwarding.
async fn socks5(handle: Arc<Handle<Handler>>, mut sock: tokio::net::TcpStream) -> Result<()> {
    let mut head = [0u8; 2];
    sock.read_exact(&mut head).await?;
    if head[0] != 5 {
        bail!("not SOCKS5");
    }
    let mut methods = vec![0u8; head[1] as usize];
    sock.read_exact(&mut methods).await?;
    sock.write_all(&[5, 0]).await?;
    let mut req = [0u8; 4];
    sock.read_exact(&mut req).await?;
    if req[0] != 5 || req[1] != 1 {
        bail!("unsupported SOCKS request");
    }
    let host = match req[3] {
        1 => {
            let mut a = [0u8; 4];
            sock.read_exact(&mut a).await?;
            std::net::Ipv4Addr::from(a).to_string()
        }
        3 => {
            let mut len = [0u8; 1];
            sock.read_exact(&mut len).await?;
            let mut name = vec![0u8; len[0] as usize];
            sock.read_exact(&mut name).await?;
            String::from_utf8_lossy(&name).into_owned()
        }
        4 => {
            let mut a = [0u8; 16];
            sock.read_exact(&mut a).await?;
            std::net::Ipv6Addr::from(a).to_string()
        }
        _ => bail!("bad address type"),
    };
    let mut port = [0u8; 2];
    sock.read_exact(&mut port).await?;
    let port = u16::from_be_bytes(port);
    match handle.channel_open_direct_tcpip(host.clone(), port as u32, "127.0.0.1", 0).await {
        Ok(ch) => {
            sock.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
            relay(sock, ch, &host_port(&host, port)).await?;
        }
        Err(e) => {
            sock.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
            return Err(open_failed(e, "The server", &host_port(&host, port)));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_identification_is_sniffed() {
        let mut hs = Handshake::default();
        assert!(!hs.feed(b"Welcome to the \x1b[1mjump\x1b[0m box\r\nSSH-2.0-Open"));
        assert!(hs.feed(b"SSH_9.6p1 Ubuntu-3\r\n\x00\x00\x01\x14binary kexinit"));
        assert_eq!(hs.server_id.as_deref(), Some("SSH-2.0-OpenSSH_9.6p1 Ubuntu-3"));
        assert_eq!(hs.other.as_deref(), Some("Welcome to the jump box"));
        assert!(hs.feed(b"more"), "nothing more to look for");

        // A web server on the SSH port.
        let mut web = Handshake::default();
        assert!(!web.feed(b"HTTP/1.1 400 Bad Request\r\n"));
        assert_eq!(web.not_ssh(), " (it sent \"HTTP/1.1 400 Bad Request\")");
        let mut silent = Handshake::default();
        assert!(!silent.feed(b""));
        assert_eq!(silent.not_ssh(), "");
        let mut binary = Handshake::default();
        assert!(binary.feed(&[0xffu8; 3000]), "gives up without a line end");
    }

    #[test]
    fn timeouts_say_where_the_handshake_stopped() {
        let t = Duration::from_secs(20);
        let silent = Handshake::default();
        assert!(timeout_error(&silent, t).to_string().contains("sent nothing within 20 s"));
        let mut kex = Handshake::default();
        kex.feed(b"SSH-2.0-Cisco-1.25\r\n");
        assert_eq!(timeout_error(&kex, t).to_string(), "Timed out after 20 s during the key exchange with SSH-2.0-Cisco-1.25");
        kex.kex_done = true;
        assert!(timeout_error(&kex, t).to_string().contains("waiting for the login"));
    }

    #[test]
    fn auth_failure_lists_offered_and_tried() {
        let d = auth_failed("admin", "10.0.0.1", &[MethodKind::PublicKey], &["public key /k (ssh-ed25519 SHA256:x) - not accepted".into()]);
        assert_eq!(d.text, "Authentication failed for admin@10.0.0.1");
        assert_eq!(d.detail.as_deref(), Some("the server offers publickey; tried: public key /k (ssh-ed25519 SHA256:x) - not accepted"));
        assert!(d.hint.unwrap().contains("authorized_keys"));
        let d = auth_failed("admin", "h", &[MethodKind::PublicKey], &[]);
        assert!(d.detail.unwrap().ends_with("tried: nothing"));
        assert!(d.hint.unwrap().contains("only keys"));
        let d = auth_failed("admin", "h", &[MethodKind::Password, MethodKind::KeyboardInteractive], &["password - not accepted".into()]);
        assert_eq!(d.hint.as_deref(), Some("check the username and the password"));
        assert_eq!(method_names(&[MethodKind::PublicKey, MethodKind::KeyboardInteractive]), "publickey, keyboard-interactive");
    }

    #[test]
    fn errors_in_words() {
        let refused = anyhow::Error::new(russh::Error::IO(std::io::Error::from(std::io::ErrorKind::ConnectionRefused)));
        let d = explain(&refused);
        assert_eq!(d.text, "Connection refused");
        assert!(d.hint.unwrap().contains("nothing listens"));
        let algo = anyhow::Error::new(russh::Error::NoCommonAlgo { kind: russh::AlgorithmKind::Cipher, ours: vec!["aes128-ctr".into()], theirs: vec!["aes128-cbc".into()] });
        assert!(error_text(&algo).contains("No common cipher algorithm") && error_text(&algo).contains("Legacy algorithms"));
        assert_eq!(signal_text(&russh::Sig::TERM, false, ""), "ended by signal TERM");
        assert_eq!(signal_text(&russh::Sig::Custom("XCPU".into()), true, "bye\r\n"), "ended by signal XCPU, core dumped: bye");
        assert!(looks_public("ssh-ed25519 AAAA... me@host") && !looks_public("-----BEGIN OPENSSH PRIVATE KEY-----"));
        assert_eq!(lost_detail(&anyhow::Error::new(russh::Error::KeepaliveTimeout), Some(Duration::from_secs(30))), "no answer to 5 keepalives sent every 30 s (keepalive timeout)");
        let reset = anyhow::Error::new(russh::Error::IO(std::io::Error::from(std::io::ErrorKind::ConnectionReset)));
        assert_eq!(lost_detail(&reset, None), "connection reset by the remote side");
        assert_eq!(lower_first("SSH-2.0 x"), "SSH-2.0 x");
    }
}

/// CI on Windows starts the OpenSSH agent service with one key (no Pageant)
/// and sets VYTTY_EXPECT_SSH_AGENT; Vytty must find it and sign with it.
#[cfg(all(test, windows))]
mod windows_agent {
    #[tokio::test]
    async fn openssh_agent_found_and_signs() {
        if std::env::var_os("VYTTY_EXPECT_SSH_AGENT").is_none() {
            eprintln!("VYTTY_EXPECT_SSH_AGENT not set - skipped");
            return;
        }
        std::env::remove_var("SSH_AUTH_SOCK");
        let (mut found, notes) = super::find_agents().await;
        let a = found.iter_mut().find(|a| a.label.starts_with("OpenSSH agent")).unwrap_or_else(|| panic!("OpenSSH agent not found: {notes:?}"));
        assert!(!a.keys.is_empty());
        assert!(notes.iter().any(|n| n.starts_with("Pageant")), "Pageant is not running here: {notes:?}");
        let (pk, _) = a.keys[0].clone();
        let sig = a.agent.sign_request_signature(&pk, None, b"vytty agent test").await.expect("the agent signs");
        assert!(!sig.as_bytes().is_empty());
        assert_eq!(sig.algorithm().as_str(), pk.algorithm().as_str());
    }
}
