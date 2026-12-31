//! Local shells in a pseudo terminal (ConPTY on Windows).
use super::{describe, split_args, Cmd, Conn, Diag, Manager, Out};
use crate::util::s;
use anyhow::{anyhow, Result};
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;

pub fn default_shell() -> String {
    if cfg!(windows) {
        "powershell.exe".into()
    } else {
        std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/bash".into())
    }
}

pub async fn run(_mgr: Arc<Manager>, conn: Arc<Conn>, mut cmds: UnboundedReceiver<Cmd>) -> Result<()> {
    let sess = &conn.session;
    let shell = Some(s(sess.get("shell"))).filter(|x| !x.is_empty()).unwrap_or_else(default_shell);
    let (cols, rows) = conn.size();
    let pty = native_pty_system();
    let pair = pty.openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 }).map_err(|e| anyhow!("{e}"))?;
    let mut cmd = CommandBuilder::new(&shell);
    let args = s(sess.get("shellArgs"));
    for a in split_args(&args) {
        cmd.arg(a);
    }
    let cwd = s(sess.get("cwd"));
    let cwd = if cwd.is_empty() { dirs::home_dir().unwrap_or_default() } else { cwd.into() };
    cmd.cwd(&cwd);
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    let line = if args.trim().is_empty() { shell.clone() } else { format!("{shell} {}", args.trim()) };
    let mut child = pair.slave.spawn_command(cmd).map_err(|e| {
        let hint = format!("check the shell, its arguments and the start folder ({}) in the session", cwd.display());
        anyhow::Error::new(Diag { text: format!("Cannot start {line}: {e}"), detail: None, hint: Some(hint) })
    })?;
    drop(pair.slave);
    let pid = child.process_id().map(|p| format!(" (pid {p})")).unwrap_or_default();
    conn.ev.info(format!("Started {line}{pid} in {}", cwd.display()));
    let mut killer = child.clone_killer();
    conn.on_close(Box::new(move || {
        let _ = killer.kill();
    }));
    let mut reader = pair.master.try_clone_reader().map_err(|e| anyhow!("{e}"))?;
    let mut writer = pair.master.take_writer().map_err(|e| anyhow!("{e}"))?;
    let master = Arc::new(Mutex::new(pair.master));

    let from = conn.clone();
    let (read_done_tx, read_done) = std::sync::mpsc::channel::<()>();
    std::thread::Builder::new().name("vytty-pty-read".into()).spawn(move || {
        let mut buf = vec![0u8; 32 * 1024];
        while !from.is_closed() {
            from.flow.ready_blocking();
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => from.output(buf[..n].to_vec()),
            }
        }
        let _ = read_done_tx.send(());
    })?;

    let ended = conn.clone();
    std::thread::Builder::new().name("vytty-pty-wait".into()).spawn(move || {
        let reason = match child.wait() {
            Ok(st) => match st.signal() {
                Some(sig) => format!("Process ended by signal: {sig}"),
                None => format!("Process exited with code {}", st.exit_code()),
            },
            Err(e) => format!("Process exited with code -1 ({e})"),
        };
        // Let the last output arrive before the tab says the process ended
        // (Windows never reports the end of the output, only silence).
        let mut seen = ended.flow.total();
        while read_done.recv_timeout(Duration::from_millis(500)) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) && !ended.is_closed() {
            let now = ended.flow.total();
            if now == seen && !ended.flow.is_full() {
                break;
            }
            seen = now;
        }
        let _ = ended.out.send(Out::End(reason));
    })?;

    let _ = conn.out.send(Out::Status("connected", describe(sess)));
    let _ = conn.out.send(Out::Connected { auto_login: false });
    tokio::task::spawn_blocking(move || {
        while let Some(c) = cmds.blocking_recv() {
            match c {
                Cmd::Write(b) => {
                    if writer.write_all(&b).and_then(|_| writer.flush()).is_err() {
                        break;
                    }
                }
                Cmd::Resize(c, r) => {
                    let _ = master.lock().unwrap().resize(PtySize { rows: r, cols: c, pixel_width: 0, pixel_height: 0 });
                }
            }
        }
    })
    .await?;
    Ok(())
}
