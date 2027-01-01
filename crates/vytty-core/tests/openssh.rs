//! Against a real OpenSSH server (sshd started by the test as the current
//! user, public key login): a passphrase-protected key, a shell, SFTP up and
//! down, a local port forward, and the legacy algorithms older network gear
//! needs. Runs when VYTTY_TEST_SSHD points at sshd (CI installs it).
use serde_json::{json, Value};
use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak};
use std::time::{Duration, Instant};
use vytty_core::conn::Manager;
use vytty_core::events::{Event, Ui};
use vytty_core::logger::Logger;
use vytty_core::paths::Paths;
use vytty_core::store::Store;
use vytty_core::vault::Vault;

fn sshd_path() -> Option<String> {
    std::env::var("VYTTY_TEST_SSHD").ok().filter(|p| Path::new(p).exists())
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn user() -> String {
    let out = Command::new("id").arg("-un").output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

struct Sshd {
    child: Child,
    port: u16,
    dir: PathBuf,
}

impl Drop for Sshd {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn data(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(name)
}

fn start_sshd(sshd: &str, extra: &str) -> Sshd {
    let dir = std::env::temp_dir().join(format!("vytty-sshd-{}", vytty_core::util::uid()));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, kind) in [("host_rsa", "rsa"), ("host_ed25519", "ed25519")] {
        let st = Command::new("ssh-keygen").args(["-q", "-t", kind, "-N", "", "-f"]).arg(dir.join(name)).status().unwrap();
        assert!(st.success());
    }
    std::fs::copy(data("user_ed25519_encrypted.pub"), dir.join("authorized_keys")).unwrap();
    let port = free_port();
    let cfg = format!(
        "Port {port}\nListenAddress 127.0.0.1\nHostKey {d}/host_rsa\nHostKey {d}/host_ed25519\nPidFile {d}/sshd.pid\n\
AuthorizedKeysFile {d}/authorized_keys\nUsePAM no\nStrictModes no\nPasswordAuthentication no\nKbdInteractiveAuthentication no\n\
PubkeyAuthentication yes\nAllowTcpForwarding yes\n{sftp}LogLevel ERROR\n{extra}\n",
        d = dir.display(),
        sftp = if extra.contains("Subsystem") { "" } else { "Subsystem sftp internal-sftp\n" }
    );
    std::fs::File::create(dir.join("sshd_config")).unwrap().write_all(cfg.as_bytes()).unwrap();
    let child = Command::new(sshd).arg("-D").arg("-e").arg("-f").arg(dir.join("sshd_config")).spawn().unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(Instant::now() < end, "sshd did not start");
        std::thread::sleep(Duration::from_millis(50));
    }
    Sshd { child, port, dir }
}

struct Rec {
    events: Mutex<Vec<Event>>,
    /// Answers to "this file exists", one after the other.
    exists: Mutex<std::collections::VecDeque<Value>>,
    ui: OnceLock<Weak<Ui>>,
}

fn manager() -> (Arc<Manager>, Arc<Rec>, PathBuf) {
    let dir = std::env::temp_dir().join(format!("vytty-interop-{}", vytty_core::util::uid()));
    let paths = Paths::new(dir.clone());
    paths.ensure_dirs().unwrap();
    let rec = Arc::new(Rec { events: Mutex::new(vec![]), exists: Mutex::default(), ui: OnceLock::new() });
    let r2 = rec.clone();
    let ui = Ui::new(Arc::new(move |ev: Event| {
        if let Event::Prompt { req_id, kind, .. } = &ev {
            // Host key: yes. Key passphrase: the test key's.
            let answer = match kind.as_str() {
                "hostkey" => json!(true),
                "exists" => r2.exists.lock().unwrap().pop_front().unwrap_or(Value::Null),
                _ => json!({ "value": "key-pass", "save": false }),
            };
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
    let mgr = Manager::new(ui, store, vault, settings, Logger::new(paths.default_logs.clone()));
    (mgr, rec, dir)
}

impl Rec {
    fn text(&self, id: &str) -> String {
        self.events.lock().unwrap().iter().filter_map(|e| match e { Event::Data { id: i, data, .. } if i == id => Some(data.clone()), _ => None }).collect()
    }
    fn closed(&self, id: &str) -> Option<String> {
        self.events.lock().unwrap().iter().find_map(|e| match e { Event::Closed { id: i, reason } if i == id => Some(reason.clone()), _ => None })
    }
    fn status(&self, id: &str) -> Option<String> {
        self.events.lock().unwrap().iter().rev().find_map(|e| match e { Event::Status { id: i, state, .. } if i == id => Some(state.clone()), _ => None })
    }
}

/// Today's events log of the manager.
fn events_log(mgr: &Manager) -> String {
    mgr.logger.flush();
    std::fs::read_to_string(mgr.logger.events_file()).unwrap_or_default()
}

/// Our lines in the terminal text, without colours.
fn notes(text: &str) -> Vec<String> {
    text.split("\r\n").filter_map(|l| l.find("[Vytty ").map(|i| l[i..].replace("\x1b[0m", ""))).collect()
}

fn has(lines: &[String], want: &str) -> bool {
    lines.iter().any(|l| l.contains(want))
}

async fn until(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(15);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

fn session(port: u16, legacy: bool, forwards: Value) -> Value {
    json!({ "id": "s1", "name": "openssh", "protocol": "ssh", "host": "127.0.0.1", "port": port, "username": user(),
            "keyPath": data("user_ed25519_encrypted"), "legacyAlgorithms": legacy, "forwards": forwards })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn openssh_key_shell_sftp_and_forward() {
    let Some(sshd) = sshd_path() else {
        eprintln!("VYTTY_TEST_SSHD not set - skipped");
        return;
    };
    let srv = start_sshd(&sshd, "");
    // A TCP echo service for the port forward.
    let echo = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let echo_port = echo.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = echo.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = s.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    let fwd_port = free_port();
    let (mgr, rec, dir) = manager();
    let fw = json!([{ "type": "L", "listenHost": "127.0.0.1", "listenPort": fwd_port, "destHost": "127.0.0.1", "destPort": echo_port }]);
    mgr.open("c1".into(), json!({ "session": session(srv.port, false, fw), "cols": 120, "rows": 30 }));
    until("connected", || rec.status("c1").as_deref() == Some("connected") || rec.closed("c1").is_some()).await;
    assert_eq!(rec.status("c1").as_deref(), Some("connected"), "closed: {:?} text: {}", rec.closed("c1"), rec.text("c1"));
    let lines = notes(&rec.text("c1"));
    eprintln!("{}", lines.join("\n"));
    let key = data("user_ed25519_encrypted");
    assert!(has(&lines, "] Server SSH-2.0-OpenSSH_") && has(&lines, ", new host key ssh-ed25519 SHA256:"), "{lines:#?}");
    assert!(has(&lines, "Server offers authentication: publickey"), "{lines:#?}");
    assert!(has(&lines, &format!("Authenticated as {} with public key {} (ssh-ed25519 SHA256:", user(), key.display())), "{lines:#?}");
    assert!(has(&lines, "Opened a shell (xterm-256color, 120x30)"), "{lines:#?}");
    mgr.write("c1", "echo vytty-$((6*7))-interop\n");
    until("shell output", || rec.text("c1").contains("vytty-42-interop")).await;

    // SFTP follows the terminal: the folder of the shell, then of a tmux pane.
    let work = dir.join("cwd-a");
    let pane = dir.join("cwd-b");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(&pane).unwrap();
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap().to_string_lossy().to_string();
    mgr.write("c1", &format!("cd '{}'\n", work.display()));
    let mut last = None;
    for _ in 0..50 {
        last = mgr.terminal_cwd("c1").await.unwrap();
        if last.as_deref() == Some(canon(&work).as_str()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(last.as_deref(), Some(canon(&work).as_str()), "shell folder");
    if Command::new("tmux").arg("-V").output().is_ok() {
        mgr.write("c1", "tmux -f /dev/null new-session -s vytty-test\n");
        tokio::time::sleep(Duration::from_millis(800)).await;
        mgr.write("c1", &format!("cd '{}'\n", pane.display()));
        for _ in 0..50 {
            last = mgr.terminal_cwd("c1").await.unwrap();
            if last.as_deref() == Some(canon(&pane).as_str()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(last.as_deref(), Some(canon(&pane).as_str()), "tmux pane folder");
        mgr.write("c1", "exit\n");
        let _ = Command::new("tmux").args(["kill-session", "-t", "vytty-test"]).output();
    } else {
        eprintln!("tmux not installed - tmux part skipped");
    }

    // SFTP: upload, list, download, remove.
    let local = dir.join("up.bin");
    let payload: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&local, &payload).unwrap();
    let home = mgr.sftp_op("c1", "realpath", &json!({ "path": "." })).await.unwrap();
    let remote_dir = format!("{}/vytty-sftp-{}", home.as_str().unwrap(), std::process::id());
    mgr.sftp_op("c1", "mkdir", &json!({ "path": remote_dir })).await.unwrap();
    let n = mgr.sftp_op("c1", "uploadPaths", &json!({ "locals": [local], "remoteDir": remote_dir })).await.unwrap();
    assert_eq!(n, json!({ "files": 1, "skipped": [], "kept": 0 }));
    let list = mgr.sftp_op("c1", "list", &json!({ "path": remote_dir })).await.unwrap();
    assert_eq!(list[0]["name"], json!("up.bin"));
    assert_eq!(list[0]["size"], json!(payload.len()));
    let back = dir.join("back");
    mgr.sftp_op("c1", "downloadPaths", &json!({ "items": [{ "path": format!("{remote_dir}/up.bin"), "isDir": false }], "localDir": back })).await.unwrap();
    assert_eq!(std::fs::read(back.join("up.bin")).unwrap(), payload);
    mgr.sftp_op("c1", "remove", &json!({ "items": [{ "path": remote_dir, "isDir": true }] })).await.unwrap();
    assert!(mgr.sftp_op("c1", "stat", &json!({ "path": remote_dir })).await.is_err());

    // The local forward reaches the echo service through sshd.
    until("forward listening", || rec.text("c1").contains(&format!("Port forward 127.0.0.1:{fwd_port} -> 127.0.0.1:{echo_port} listening"))).await;
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", fwd_port)).await.unwrap();
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    s.write_all(b"through-the-tunnel").await.unwrap();
    let mut buf = [0u8; 18];
    tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut buf)).await.unwrap().unwrap();
    assert_eq!(&buf, b"through-the-tunnel");

    mgr.close("c1");
    until("closed", || rec.closed("c1").is_some()).await;
    let log = events_log(&mgr);
    eprintln!("{log}");
    for want in ["Negotiated kex ", "SFTP subsystem started", "Port forward 127.0.0.1:", "Session ended after", ": Closed by user"] {
        assert!(log.contains(want), "{want:?} in {log}");
    }
    assert!(!log.contains("key-pass"), "no passphrases in the log");
    let _ = std::fs::remove_dir_all(dir);
    drop(srv);
}

/// A key the server does not know, a missing key file, a wrong saved passphrase.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn openssh_key_problems_explained() {
    let Some(sshd) = sshd_path() else {
        eprintln!("VYTTY_TEST_SSHD not set - skipped");
        return;
    };
    let srv = start_sshd(&sshd, "");
    let (mgr, rec, dir) = manager();
    let other = dir.join("other_key");
    assert!(Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-f"]).arg(&other).status().unwrap().success());
    let mut sess = session(srv.port, false, json!([]));
    sess["keyPath"] = json!(other);
    mgr.open("w1".into(), json!({ "session": sess }));
    until("w1 closed", || rec.closed("w1").is_some()).await;
    let who = format!("{}@127.0.0.1", user());
    assert_eq!(rec.closed("w1").unwrap(), format!("Error: Authentication failed for {who}"));
    let lines = notes(&rec.text("w1"));
    eprintln!("{}", lines.join("\n"));
    assert!(has(&lines, &format!("Public key {} (ssh-ed25519 SHA256:", other.display())) && has(&lines, "not accepted by the server"), "{lines:#?}");
    assert!(has(&lines, "Hint: the server does not know the key"), "{lines:#?}");
    let log = events_log(&mgr);
    let failed = log.lines().find(|l| l.contains("ERROR") &&l.contains(&format!("Authentication failed for {who}"))).unwrap_or_else(|| panic!("{log}"));
    assert!(failed.contains(&format!("the server offers publickey; tried: public key {} (ssh-ed25519 SHA256:", other.display())) && failed.contains(") - not accepted (hint: "), "{failed}");

    let missing = dir.join("no-such-key");
    let mut sess = session(srv.port, false, json!([]));
    sess["keyPath"] = json!(missing);
    mgr.open("m1".into(), json!({ "session": sess }));
    until("m1 closed", || rec.closed("m1").is_some()).await;
    let lines = notes(&rec.text("m1"));
    assert!(has(&lines, &format!("Private key not found: {}", missing.display())), "{lines:#?}");
    assert!(has(&lines, "Hint: the server accepts only keys"), "{lines:#?}");

    let mut sess = session(srv.port, false, json!([]));
    sess["id"] = json!("");
    mgr.open("p1".into(), json!({ "session": sess, "secret": { "passphrase": "not-the-passphrase" } }));
    until("p1 connected", || rec.status("p1").as_deref() == Some("connected") || rec.closed("p1").is_some()).await;
    let lines = notes(&rec.text("p1"));
    assert!(has(&lines, "The saved passphrase does not open the private key"), "{lines:#?}");
    assert!(has(&lines, &format!("Authenticated as {} with public key", user())), "{lines:#?}");
    mgr.close("p1");
    assert!(!events_log(&mgr).contains("not-the-passphrase"));
    let _ = std::fs::remove_dir_all(dir);
    drop(srv);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn openssh_legacy_algorithms() {
    let Some(sshd) = sshd_path() else {
        eprintln!("VYTTY_TEST_SSHD not set - skipped");
        return;
    };
    // What an older Cisco IOS offers: SHA-1 key exchange, CBC, HMAC-SHA1, an ssh-rsa host key.
    let srv = start_sshd(&sshd, "KexAlgorithms diffie-hellman-group14-sha1\nCiphers aes128-cbc\nMACs hmac-sha1\nHostKeyAlgorithms ssh-rsa");
    let (mgr, rec, dir) = manager();
    mgr.open("old".into(), json!({ "session": session(srv.port, false, json!([])) }));
    until("refused", || rec.closed("old").is_some()).await;
    let reason = rec.closed("old").unwrap();
    assert!(reason.starts_with("Error") && reason.contains("Legacy algorithms"), "{reason}");
    // Both sides' lists, and the server's identification.
    let lines = notes(&rec.text("old"));
    eprintln!("{}", lines.join("\n"));
    assert!(has(&lines, "The server offers ") && has(&lines, "Vytty offers "), "{lines:#?}");
    assert!(reason.contains("(SSH-2.0-OpenSSH_"), "{reason}");
    mgr.open("legacy".into(), json!({ "session": session(srv.port, true, json!([])) }));
    until("connected", || rec.status("legacy").as_deref() == Some("connected") || rec.closed("legacy").is_some()).await;
    assert_eq!(rec.status("legacy").as_deref(), Some("connected"), "{:?}", rec.closed("legacy"));
    mgr.write("legacy", "echo legacy-ok\n");
    until("legacy shell", || rec.text("legacy").contains("legacy-ok")).await;
    mgr.close("legacy");
    until("closed", || rec.closed("legacy").is_some()).await;
    let _ = std::fs::remove_dir_all(dir);
    drop(srv);
}

/// "Use SSH agent": no agent, an agent without keys (both explained in the
/// terminal), then the agent with the key logs in. SSH_AUTH_SOCK is process
/// wide; the other tests here do not use an agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn openssh_agent_login_and_diagnostics() {
    let Some(sshd) = sshd_path() else {
        eprintln!("VYTTY_TEST_SSHD not set - skipped");
        return;
    };
    let srv = start_sshd(&sshd, "");
    let (mgr, rec, dir) = manager();
    let mut sess = session(srv.port, false, json!([]));
    sess["keyPath"] = json!("");
    sess["id"] = json!("");
    sess["useAgent"] = json!(true);
    let open = |id: &str| mgr.open(id.into(), json!({ "session": sess.clone(), "cols": 80, "rows": 24 }));

    let sock = dir.join("agent.sock");
    std::env::set_var("SSH_AUTH_SOCK", &sock);
    open("a1");
    until("a1 closed", || rec.closed("a1").is_some()).await;
    assert!(rec.text("a1").contains("SSH agent - SSH agent at") && rec.text("a1").contains("not running"), "{}", rec.text("a1"));

    let mut agent = Command::new("ssh-agent").arg("-D").arg("-a").arg(&sock).stdout(std::process::Stdio::null()).spawn().unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while !sock.exists() {
        assert!(Instant::now() < end, "ssh-agent did not start");
        std::thread::sleep(Duration::from_millis(50));
    }
    open("a2");
    until("a2 closed", || rec.closed("a2").is_some()).await;
    assert!(rec.text("a2").contains("holds no keys"), "{}", rec.text("a2"));

    let key = dir.join("agent_key");
    std::fs::copy(data("user_ed25519_encrypted"), &key).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    assert!(Command::new("ssh-keygen").args(["-q", "-p", "-P", "key-pass", "-N", "", "-f"]).arg(&key).status().unwrap().success());
    assert!(Command::new("ssh-add").arg("-q").arg(&key).env("SSH_AUTH_SOCK", &sock).status().unwrap().success());
    open("a3");
    until("a3 connected", || rec.status("a3").as_deref() == Some("connected") || rec.closed("a3").is_some()).await;
    assert_eq!(rec.status("a3").as_deref(), Some("connected"), "closed: {:?} text: {}", rec.closed("a3"), rec.text("a3"));
    assert!(!rec.text("a3").contains("SSH agent -"), "no agent notes after a good login: {}", rec.text("a3"));
    assert!(has(&notes(&rec.text("a3")), &format!("Authenticated as {} with the agent key ssh-ed25519 SHA256:", user())), "{:#?}", notes(&rec.text("a3")));
    mgr.close("a3");
    let _ = agent.kill();
    let _ = agent.wait();
}

/// A private key kept in the vault (imported from Tabby's vault), no key file.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn openssh_key_from_the_vault() {
    let Some(sshd) = sshd_path() else {
        eprintln!("VYTTY_TEST_SSHD not set - skipped");
        return;
    };
    let srv = start_sshd(&sshd, "");
    let (mgr, rec, _dir) = manager();
    let key = std::fs::read_to_string(data("user_ed25519_encrypted")).unwrap();
    let mut sess = session(srv.port, false, json!([]));
    sess["keyPath"] = json!("");
    sess["id"] = json!("");
    mgr.open("v1".into(), json!({ "session": sess, "secret": { "privateKey": key, "passphrase": "key-pass" }, "cols": 80, "rows": 24 }));
    until("connected", || rec.status("v1").as_deref() == Some("connected") || rec.closed("v1").is_some()).await;
    assert_eq!(rec.status("v1").as_deref(), Some("connected"), "closed: {:?} text: {}", rec.closed("v1"), rec.text("v1"));
    mgr.close("v1");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn openssh_folder_sync() {
    let Some(sshd) = sshd_path() else {
        eprintln!("VYTTY_TEST_SSHD not set - skipped");
        return;
    };
    let srv = start_sshd(&sshd, "");
    let (mgr, rec, dir) = manager();
    // The "server" folder (sshd runs here as the same user) and the local one.
    let remote = dir.join("server-out");
    let local = dir.join("local-copy");
    std::fs::create_dir_all(remote.join("sub")).unwrap();
    std::fs::write(remote.join("report.md"), "# first").unwrap();
    std::fs::write(remote.join("sub/data.csv"), "a,b\n1,2\n").unwrap();
    std::fs::create_dir_all(remote.join("node_modules")).unwrap();
    std::fs::write(remote.join("node_modules/skip.js"), "x").unwrap();
    let job = json!({ "id": "j1", "spec": { "session": session(srv.port, false, json!([])) }, "remote": remote, "local": local,
                      "exclude": "node_modules; *.tmp", "mirrorDeletes": true });
    mgr.sync_start(&job).unwrap();
    let read = |p: &str| std::fs::read_to_string(local.join(p)).ok();
    let wait_for = |what: &'static str, f: Box<dyn Fn() -> bool + Send>| async move {
        let end = Instant::now() + Duration::from_secs(20);
        while !f() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    let l = local.clone();
    wait_for("the first copy", Box::new(move || std::fs::read_to_string(l.join("sub/data.csv")).is_ok() && l.join("report.md").exists())).await;
    assert_eq!(read("report.md").as_deref(), Some("# first"));
    assert!(!local.join("node_modules").exists(), "excluded folder");
    let mode = rec.events.lock().unwrap().iter().rev().find_map(|e| match e {
        vytty_core::events::Event::SyncStatus { id, s } if id == "j1" => Some(s["message"].as_str().unwrap_or("").to_string()),
        _ => None,
    });
    eprintln!("sync mode: {mode:?}");

    // New and changed files arrive on their own.
    std::fs::write(remote.join("summary.txt"), "done").unwrap();
    std::fs::write(remote.join("report.md"), "# second version").unwrap();
    std::fs::write(remote.join("scratch.tmp"), "skip").unwrap();
    let l = local.clone();
    wait_for("the changes", Box::new(move || {
        std::fs::read_to_string(l.join("summary.txt")).ok().as_deref() == Some("done") && std::fs::read_to_string(l.join("report.md")).ok().as_deref() == Some("# second version")
    }))
    .await;
    assert!(!local.join("scratch.tmp").exists());

    // A local edit is kept as a copy when the server version changes again.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    std::fs::write(local.join("summary.txt"), "edited here").unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;
    std::fs::write(remote.join("summary.txt"), "server again").unwrap();
    let l = local.clone();
    wait_for("the server version", Box::new(move || std::fs::read_to_string(l.join("summary.txt")).ok().as_deref() == Some("server again"))).await;
    let kept: Vec<String> = std::fs::read_dir(&local).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.starts_with("summary (local ")).collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(std::fs::read_to_string(local.join(&kept[0])).unwrap(), "edited here");

    // Deleted on the server -> deleted here (it was not changed here).
    std::fs::remove_dir_all(remote.join("sub")).unwrap();
    let l = local.clone();
    wait_for("the deletion", Box::new(move || !l.join("sub").exists())).await;
    assert!(local.join("report.md").exists());

    mgr.sync_stop("j1");
    assert!(std::fs::read_dir(&local).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".vytty-part")));
    // The background connection has no terminal, but its events are logged.
    let log = events_log(&mgr);
    let tag = format!("[sync openssh (ssh {}@127.0.0.1:{}) #", user(), srv.port);
    assert!(log.lines().any(|l| l.contains(&tag) && l.contains(&format!("Authenticated as {} with public key", user()))), "{log}");
    assert!(log.lines().any(|l| l.contains(&tag) && l.contains("SFTP subsystem started")), "{log}");
    let _ = std::fs::remove_dir_all(dir);
    drop(srv);
}

/// Nothing is replaced without a question, whatever the server can do: with
/// the rename that replaces, without it, and without any rename.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn openssh_sftp_asks_before_replacing() {
    use std::os::unix::fs::PermissionsExt;
    let Some(sshd) = sshd_path() else {
        eprintln!("VYTTY_TEST_SSHD not set - skipped");
        return;
    };
    for denied in ["", " -P posix-rename", " -P posix-rename,rename"] {
        let srv = start_sshd(&sshd, &format!("Subsystem sftp internal-sftp{denied}"));
        let (mgr, rec, dir) = manager();
        let (remote, local) = (dir.join("server"), dir.join("here"));
        std::fs::create_dir_all(remote.join("d")).unwrap();
        std::fs::create_dir_all(local.join("d")).unwrap();
        let write = |p: PathBuf, t: &str| std::fs::write(p, t).unwrap();
        let read = |p: PathBuf| std::fs::read_to_string(p).unwrap();
        write(remote.join("a.txt"), "old");
        std::fs::set_permissions(remote.join("a.txt"), std::fs::Permissions::from_mode(0o640)).unwrap();
        write(remote.join("d/x.txt"), "old x");
        std::os::unix::fs::symlink("a.txt", remote.join("link.txt")).unwrap();
        for (f, t) in [("a.txt", "new"), ("d/x.txt", "new x"), ("d/y.txt", "new y"), ("link.txt", "through the link")] {
            write(local.join(f), t);
        }
        mgr.open("c1".into(), json!({ "session": session(srv.port, false, json!([])), "cols": 80, "rows": 24 }));
        until("connected", || rec.status("c1").as_deref() == Some("connected") || rec.closed("c1").is_some()).await;
        let asked = || rec.events.lock().unwrap().iter().filter(|e| matches!(e, Event::Prompt { kind, .. } if kind == "exists")).count();
        let answer = |a: Value| rec.exists.lock().unwrap().push_back(a);
        let up = |names: &[&str]| {
            let args = json!({ "locals": names.iter().map(|n| local.join(n)).collect::<Vec<_>>(), "remoteDir": remote });
            let mgr = mgr.clone();
            async move { mgr.sftp_op("c1", "uploadPaths", &args).await }
        };

        // No answer: nothing is sent.
        assert_eq!(up(&["a.txt"]).await.unwrap_err().to_string(), "Cancelled");
        answer(json!({ "choice": "skip" }));
        let r = up(&["a.txt"]).await.unwrap();
        assert_eq!((&r["files"], &r["kept"]), (&json!(0), &json!(1)), "{r}");
        assert_eq!(read(remote.join("a.txt")), "old");
        answer(json!({ "choice": "both" }));
        up(&["a.txt"]).await.unwrap();
        assert_eq!((read(remote.join("a.txt")), read(remote.join("a (1).txt"))), ("old".into(), "new".into()));

        // For all of them: asked once, new files are not asked about.
        let before = asked();
        answer(json!({ "choice": "replace", "all": true }));
        let r = up(&["a.txt", "d"]).await.unwrap();
        assert_eq!((&r["files"], asked() - before), (&json!(3), 1), "{denied}: {r}");
        assert_eq!((read(remote.join("a.txt")), read(remote.join("d/x.txt")), read(remote.join("d/y.txt"))), ("new".into(), "new x".into(), "new y".into()));
        assert_eq!(std::fs::metadata(remote.join("a.txt")).unwrap().permissions().mode() & 0o777, 0o640, "{denied}: the mode stays");
        answer(json!({ "choice": "replace" }));
        up(&["link.txt"]).await.unwrap();
        assert!(std::fs::symlink_metadata(remote.join("link.txt")).unwrap().file_type().is_symlink());
        assert_eq!(read(remote.join("a.txt")), "through the link");

        // A folder that takes no new files, but the file in it can be written.
        std::fs::set_permissions(remote.join("d"), std::fs::Permissions::from_mode(0o555)).unwrap();
        write(local.join("d/x.txt"), "in place");
        answer(json!({ "choice": "replace" }));
        let args = json!({ "locals": [local.join("d/x.txt")], "remoteDir": remote.join("d") });
        mgr.sftp_op("c1", "uploadPaths", &args).await.unwrap();
        assert_eq!(read(remote.join("d/x.txt")), "in place");
        std::fs::set_permissions(remote.join("d"), std::fs::Permissions::from_mode(0o755)).unwrap();

        // The same on the way here.
        let args_down = json!({ "items": [{ "path": remote.join("a.txt"), "isDir": false }], "localDir": local });
        answer(json!({ "choice": "skip" }));
        assert_eq!(mgr.sftp_op("c1", "downloadPaths", &args_down).await.unwrap()["kept"], json!(1));
        assert_eq!(read(local.join("a.txt")), "new");
        answer(json!({ "choice": "both" }));
        mgr.sftp_op("c1", "downloadPaths", &args_down).await.unwrap();
        assert_eq!((read(local.join("a.txt")), read(local.join("a (1).txt"))), ("new".into(), "through the link".into()));

        // An empty file of a drag to the desktop is filled without a question.
        write(local.join("a.txt"), "");
        let mut args = args_down.clone();
        args["placeholders"] = json!(true);
        assert_eq!(mgr.sftp_op("c1", "downloadPaths", &args).await.unwrap()["files"], json!(1));
        assert_eq!(read(local.join("a.txt")), "through the link");

        let left: Vec<_> = std::fs::read_dir(&remote).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).filter(|n| n.contains(".vytty-part")).collect();
        assert!(left.is_empty(), "{denied}: {left:?}");
        mgr.close("c1");
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// Folders with everything a server may have in them: nothing leaves the
/// chosen folder, nothing is lost without a word, and the rest still arrives.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn openssh_sftp_difficult_folders() {
    use std::os::unix::ffi::OsStrExt;
    let Some(sshd) = sshd_path() else {
        eprintln!("VYTTY_TEST_SSHD not set - skipped");
        return;
    };
    let srv = start_sshd(&sshd, "");
    let (mgr, rec, dir) = manager();
    let remote = dir.join("server");
    std::fs::create_dir_all(remote.join("tree/sub")).unwrap();
    let raw = std::ffi::OsStr::from_bytes(b"za\xbf\xf3\xb3\xe6.txt");
    std::fs::write(remote.join("tree").join(raw), "latin 2").unwrap();
    std::fs::write(remote.join("tree/sub/ok.txt"), "ok").unwrap();
    std::fs::write(remote.join("tree/zz last.txt"), "last").unwrap();
    std::os::unix::fs::symlink(remote.join("tree"), remote.join("tree/loop")).unwrap();
    std::os::unix::fs::symlink("nowhere", remote.join("tree/broken")).unwrap();
    std::os::unix::fs::symlink("sub/ok.txt", remote.join("tree/link.txt")).unwrap();
    assert!(Command::new("mkfifo").arg(remote.join("tree/pipe")).status().unwrap().success());
    mgr.open("c1".into(), json!({ "session": session(srv.port, false, json!([])), "cols": 80, "rows": 24 }));
    until("connected", || rec.status("c1").as_deref() == Some("connected") || rec.closed("c1").is_some()).await;

    let list = mgr.sftp_op("c1", "list", &json!({ "path": remote.join("tree") })).await.unwrap();
    let name = list.as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).find(|n| n.starts_with("za")).unwrap().to_string();
    assert_eq!(vytty_core::names::to_bytes(&name), raw.as_bytes());

    let back = dir.join("back");
    let r = mgr.sftp_op("c1", "downloadPaths", &json!({ "items": [{ "path": remote.join("tree"), "isDir": true }], "localDir": back })).await.unwrap();
    eprintln!("{r:#}");
    assert_eq!(r["files"], json!(4));
    let skipped: Vec<&str> = r["skipped"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
    assert_eq!(skipped.len(), 3, "{skipped:?}");
    assert!(skipped[0].contains("tree/broken: No such file") && skipped[1].contains("tree/loop: a link to a folder") && skipped[2].contains("tree/pipe: not a regular file"), "{skipped:?}");
    assert_eq!(std::fs::read_to_string(back.join("tree/za____.txt")).unwrap(), "latin 2");
    assert_eq!(std::fs::read_to_string(back.join("tree/link.txt")).unwrap(), "ok");
    assert_eq!(std::fs::read_to_string(back.join("tree/zz last.txt")).unwrap(), "last");

    // The name in its own bytes: it can be renamed.
    let of = |n: &str| format!("{}/{n}", remote.join("tree").display());
    mgr.sftp_op("c1", "rename", &json!({ "from": of(&name), "to": of("now utf-8.txt") })).await.unwrap();
    assert!(remote.join("tree/now utf-8.txt").exists());

    // A device never ends and a pipe never answers: neither is opened for a drag.
    let t = Instant::now();
    assert!(mgr.prepare_drag("c1", &[json!({ "path": "/dev/zero", "isDir": false })]).await.unwrap_err().to_string().contains("not a regular file"));
    assert!(t.elapsed() < Duration::from_secs(5));
    let big = remote.join("big.bin");
    std::fs::File::create(&big).unwrap().set_len(65 << 20).unwrap();
    assert!(mgr.prepare_drag("c1", &[json!({ "path": big, "isDir": false })]).await.unwrap_err().to_string().contains("Too large"));

    // A transfer can be stopped, and leaves nothing half done.
    std::fs::File::create(&big).unwrap().set_len(20 << 30).unwrap();
    let (m2, b2, args) = (mgr.clone(), back.clone(), json!({ "items": [{ "path": big, "isDir": false }], "localDir": back }));
    let running = tokio::spawn(async move { m2.sftp_op("c1", "downloadPaths", &args).await });
    until("the download", || b2.join("big.bin.vytty-part").metadata().is_ok_and(|m| m.len() > 0)).await;
    mgr.sftp_op("c1", "cancel", &json!({})).await.unwrap();
    assert_eq!(running.await.unwrap().unwrap_err().to_string(), "Cancelled");
    assert!(!back.join("big.bin").exists() && !back.join("big.bin.vytty-part").exists());

    // What cannot be deleted is named, with what is gone already.
    let _ = std::fs::remove_file(&big);
    let e = mgr.sftp_op("c1", "remove", &json!({ "items": [{ "path": remote.join("tree/sub/ok.txt"), "isDir": false }, { "path": remote.join("tree/none.txt"), "isDir": false }] })).await.unwrap_err().to_string();
    assert!(e.contains("tree/none.txt: No such file") && e.contains("1 file was already deleted"), "{e}");
    mgr.sftp_op("c1", "remove", &json!({ "items": [{ "path": remote.join("tree"), "isDir": true }] })).await.unwrap();
    assert!(!remote.join("tree").exists());
    mgr.close("c1");
    let _ = std::fs::remove_dir_all(dir);
    drop(srv);
}

/// The SFTP process on the server ends: the next operation starts another one.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn openssh_sftp_starts_again() {
    let server = "/usr/lib/openssh/sftp-server";
    let Some(sshd) = sshd_path().filter(|_| Path::new(server).exists()) else {
        eprintln!("VYTTY_TEST_SSHD not set or no sftp-server - skipped");
        return;
    };
    let own = std::env::temp_dir().join(format!("vytty-sftp-server-{}", vytty_core::util::uid()));
    std::fs::copy(server, &own).unwrap();
    let srv = start_sshd(&sshd, &format!("Subsystem sftp {}", own.display()));
    let (mgr, rec, dir) = manager();
    mgr.open("c1".into(), json!({ "session": session(srv.port, false, json!([])), "cols": 80, "rows": 24 }));
    until("connected", || rec.status("c1").as_deref() == Some("connected") || rec.closed("c1").is_some()).await;
    mgr.sftp_op("c1", "list", &json!({ "path": "/" })).await.unwrap();
    // Only the server this test started: its name is unique.
    assert!(Command::new("pkill").arg("-f").arg(&own).status().unwrap().success());
    tokio::time::sleep(Duration::from_millis(300)).await;
    mgr.sftp_op("c1", "list", &json!({ "path": "/" })).await.unwrap();
    mgr.close("c1");
    let _ = std::fs::remove_file(own);
    let _ = std::fs::remove_dir_all(dir);
    drop(srv);
}

/// Nothing here is lost because of a changed job, an empty server folder or a
/// file of the user's own; and a file that never rests still arrives.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn openssh_folder_sync_keeps_local_files() {
    let Some(sshd) = sshd_path() else {
        eprintln!("VYTTY_TEST_SSHD not set - skipped");
        return;
    };
    let srv = start_sshd(&sshd, "");
    let (mgr, rec, dir) = manager();
    let (remote, local) = (dir.join("server-out"), dir.join("local-copy"));
    std::fs::create_dir_all(remote.join("2025")).unwrap();
    std::fs::create_dir_all(remote.join("2026")).unwrap();
    std::fs::create_dir_all(&local).unwrap();
    for i in 0..12 {
        std::fs::write(remote.join(format!("2025/r{i}.md")), format!("report {i}")).unwrap();
    }
    std::fs::write(remote.join("2025/README.md"), "theirs").unwrap();
    std::fs::write(remote.join("2026/new.md"), "2026").unwrap();
    // The user's own file, older than the one on the server.
    std::fs::write(local.join("README.md"), "mine").unwrap();
    std::fs::File::options().write(true).open(local.join("README.md")).unwrap().set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_600_000_000)).unwrap();

    let job = |exclude: &str, folder: &str| json!({ "id": "j1", "spec": { "session": session(srv.port, false, json!([])) }, "remote": remote.join(folder), "local": local, "exclude": exclude, "mirrorDeletes": true });
    let names = || {
        let mut n: Vec<String> = std::fs::read_dir(&local).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).filter(|n| !n.ends_with(".vytty-part")).collect();
        n.sort();
        n
    };
    let message = || {
        rec.events.lock().unwrap().iter().rev().find_map(|e| match e {
            Event::SyncStatus { id, s } if id == "j1" => Some((s["state"].as_str().unwrap_or("").to_string(), s["message"].as_str().unwrap_or("").to_string())),
            _ => None,
        }).unwrap_or_default()
    };
    mgr.sync_start(&job("", "2025")).unwrap();
    until("the first copy", || message().0 == "watching").await;
    let kept: Vec<String> = names().into_iter().filter(|n| n.starts_with("README (local ")).collect();
    assert_eq!(kept.len(), 1, "{:?}", names());
    assert_eq!(std::fs::read_to_string(local.join(&kept[0])).unwrap(), "mine");

    // One more job in the same folder, or inside it.
    let mut other = job("", "2026");
    other["id"] = json!("j2");
    assert!(mgr.sync_start(&other).unwrap_err().to_string().contains("already uses"));
    other["local"] = json!(local.join("inside"));
    assert!(mgr.sync_start(&other).is_err());

    // Skipped from now on: still on the server, so it stays here.
    let restart = |j: Value| {
        rec.events.lock().unwrap().retain(|e| !matches!(e, Event::SyncStatus { .. }));
        mgr.sync_start(&j).unwrap();
    };
    restart(job("r1.md", "2025"));
    until("the job with a skipped file", || message().0 == "watching").await;
    assert!(local.join("r1.md").exists());

    // The server folder is suddenly empty: Vytty asks, and keeps the files when told so.
    std::fs::rename(remote.join("2025"), remote.join("away")).unwrap();
    std::fs::create_dir_all(remote.join("2025")).unwrap();
    restart(job("", "2025"));
    until("the question", || message().0 == "question").await;
    assert_eq!(message().1, "12 files are gone on the server");
    assert_eq!(names().iter().filter(|n| n.starts_with('r')).count(), 12);
    mgr.sync_answer("j1", false);
    until("the answer", || message().0 == "watching").await;
    assert_eq!(names().iter().filter(|n| n.starts_with('r')).count(), 12);

    // Another folder on the server: what came from the first one stays.
    std::fs::remove_dir_all(remote.join("2025")).unwrap();
    std::fs::rename(remote.join("away"), remote.join("2025")).unwrap();
    restart(job("", "2025"));
    until("the files again", || message().0 == "watching").await;
    restart(job("", "2026"));
    until("the other folder", || local.join("new.md").exists() && message().0 == "watching").await;
    assert_eq!(names().iter().filter(|n| n.starts_with('r')).count(), 12);

    // A log that is written all the time is still copied now and then.
    let log = remote.join("2026/app.log");
    let end = Instant::now() + Duration::from_secs(14);
    let mut lines = 0;
    let mut seen = 0;
    while Instant::now() < end {
        use std::io::Write;
        writeln!(std::fs::File::options().create(true).append(true).open(&log).unwrap(), "line").unwrap();
        lines += 1;
        tokio::time::sleep(Duration::from_millis(500)).await;
        seen = seen.max(std::fs::read_to_string(local.join("app.log")).unwrap_or_default().lines().count());
    }
    assert!(seen > lines / 2, "{seen} of {lines} lines");
    mgr.sync_stop("j1");
    let _ = std::fs::remove_dir_all(dir);
    drop(srv);
}
