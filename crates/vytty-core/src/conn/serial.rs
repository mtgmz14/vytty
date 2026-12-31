//! Serial consoles (COM ports, USB-serial adapters).
use super::{describe, diag, Cmd, Conn, Diag, Manager, Out};
use crate::util::{num, s};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;

pub fn list_ports() -> Value {
    let ports = serialport::available_ports().unwrap_or_default();
    Value::Array(
        ports
            .into_iter()
            .map(|p| {
                let extra = match &p.port_type {
                    serialport::SerialPortType::UsbPort(u) => u.product.clone().or_else(|| u.manufacturer.clone()),
                    _ => None,
                };
                let label = match extra {
                    Some(e) if !e.is_empty() => format!("{} - {e}", p.port_name),
                    _ => p.port_name.clone(),
                };
                json!({ "path": p.port_name, "label": label })
            })
            .collect(),
    )
}

/// What may help when a port does not open.
pub fn open_hint(kind: serialport::ErrorKind, windows: bool) -> Option<&'static str> {
    use serialport::ErrorKind as K;
    use std::io::ErrorKind as Io;
    match kind {
        // Windows says "access denied" for a port another program has open, and "not found" for a missing one - both NoDevice.
        K::NoDevice if windows => Some("the port does not exist, or another program (PuTTY, another tab) has it open - check the COM number in Device Manager"),
        K::NoDevice => Some("the port is busy - another program (screen, minicom, ModemManager, another tab) has it open"),
        K::Io(Io::PermissionDenied) if windows => Some("another program has the port open"),
        K::Io(Io::PermissionDenied) => Some("no permission for the port - add your user to the dialout group (sudo usermod -aG dialout $USER) and log in again"),
        K::Io(Io::NotFound) => Some("no such port - check that the adapter is plugged in and the port name is right"),
        K::InvalidInput => Some("the port does not support these settings (baud rate, data bits, parity, stop bits)"),
        _ => None,
    }
}

/// "9600 baud, 8 data bits, no parity, 1 stop bit, no flow control".
pub fn describe_settings(baud: u32, data: serialport::DataBits, parity: serialport::Parity, stop: serialport::StopBits, flow: serialport::FlowControl) -> String {
    let parity = match parity {
        serialport::Parity::None => "no parity",
        serialport::Parity::Odd => "odd parity",
        serialport::Parity::Even => "even parity",
    };
    let stop = match stop {
        serialport::StopBits::One => "1 stop bit",
        serialport::StopBits::Two => "2 stop bits",
    };
    let flow = match flow {
        serialport::FlowControl::None => "no flow control",
        serialport::FlowControl::Software => "software flow control (XON/XOFF)",
        serialport::FlowControl::Hardware => "hardware flow control (RTS/CTS)",
    };
    format!("{baud} baud, {} data bits, {parity}, {stop}, {flow}", u8::from(data))
}

pub async fn run(_mgr: Arc<Manager>, conn: Arc<Conn>, mut cmds: UnboundedReceiver<Cmd>) -> Result<()> {
    let sess = &conn.session;
    let path = s(sess.get("serialPath"));
    if path.is_empty() {
        return Err(diag("No serial port set in the session", None));
    }
    let n = |k: &str, d: f64| {
        let v = num(sess.get(k));
        if v == 0.0 {
            d
        } else {
            v
        }
    };
    let data_bits = match n("dataBits", 8.0) as u8 {
        5 => serialport::DataBits::Five,
        6 => serialport::DataBits::Six,
        7 => serialport::DataBits::Seven,
        _ => serialport::DataBits::Eight,
    };
    let parity = match s(sess.get("parity")).as_str() {
        "odd" => serialport::Parity::Odd,
        "even" => serialport::Parity::Even,
        _ => serialport::Parity::None,
    };
    let stop = if n("stopBits", 1.0) >= 1.5 { serialport::StopBits::Two } else { serialport::StopBits::One };
    let flow = match s(sess.get("flowControl")).as_str() {
        "hardware" => serialport::FlowControl::Hardware,
        "software" => serialport::FlowControl::Software,
        _ => serialport::FlowControl::None,
    };
    // Saved by an older version or imported: no driver-independent way to set them.
    let parity_name = s(sess.get("parity"));
    if matches!(parity_name.as_str(), "mark" | "space") {
        conn.ev.warn(format!("{} parity is not supported - opening the port without parity", if parity_name == "mark" { "Mark" } else { "Space" }));
    }
    let stop_bits = n("stopBits", 1.0);
    if stop_bits > 1.0 && stop_bits < 2.0 {
        conn.ev.warn("1.5 stop bits are not supported - opening the port with 2");
    }
    let baud = n("baudRate", 9600.0) as u32;
    conn.ev.info(format!("Opening {path}: {}", describe_settings(baud, data_bits, parity, stop, flow)));
    let open_path = path.clone();
    let port = tokio::task::spawn_blocking(move || {
        serialport::new(open_path, baud).data_bits(data_bits).parity(parity).stop_bits(stop).flow_control(flow).timeout(Duration::from_millis(100)).open()
    })
    .await?
    .map_err(|e| {
        let mut hint = open_hint(e.kind(), cfg!(windows)).map(String::from);
        if matches!(e.kind(), serialport::ErrorKind::NoDevice | serialport::ErrorKind::Io(std::io::ErrorKind::NotFound)) {
            let names: Vec<String> = serialport::available_ports().unwrap_or_default().into_iter().map(|p| p.port_name).collect();
            let list = format!("ports on this computer: {}", if names.is_empty() { "none found".to_string() } else { names.join(", ") });
            hint = Some(match hint {
                Some(h) => format!("{h}; {list}"),
                None => list,
            });
        }
        anyhow::Error::new(Diag { text: format!("Cannot open {path}: {e}"), detail: None, hint })
    })?;
    conn.ev.info(format!("{path} is open"));
    let mut reader = port.try_clone().map_err(|e| anyhow!("{path}: {e}"))?;
    let mut writer = port;
    let stop_flag = Arc::new(AtomicBool::new(false));
    let flag = stop_flag.clone();
    conn.on_close(Box::new(move || flag.store(true, Ordering::SeqCst)));

    let from = conn.clone();
    let ev = conn.ev.clone();
    let flag = stop_flag.clone();
    let read_path = path.clone();
    std::thread::Builder::new().name("vytty-serial-read".into()).spawn(move || {
        let mut buf = vec![0u8; 8192];
        while !flag.load(Ordering::SeqCst) {
            from.flow.ready_blocking();
            match reader.read(&mut buf) {
                Ok(0) => {}
                Ok(n) => from.output(buf[..n].to_vec()),
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {}
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => {
                    if !flag.load(Ordering::SeqCst) {
                        ev.warn(format!("Reading {read_path} failed: {e} - was the adapter unplugged?"));
                        let _ = from.out.send(Out::End(format!("Serial port closed ({e})")));
                    }
                    break;
                }
            }
        }
    })?;

    let _ = conn.out.send(Out::Status("connected", describe(sess)));
    let _ = conn.out.send(Out::Connected { auto_login: true });
    // Wake the console so the prompt shows up.
    let wake = conn.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        if !wake.is_closed() {
            let _ = wake.tx.send(Cmd::Write(b"\r".to_vec()));
        }
    });
    let flag = stop_flag.clone();
    let ev = conn.ev.clone();
    tokio::task::spawn_blocking(move || {
        let mut failing = false;
        while let Some(c) = cmds.blocking_recv() {
            if flag.load(Ordering::SeqCst) {
                break;
            }
            if let Cmd::Write(b) = c {
                let r = writer.write_all(&b).and_then(|_| writer.flush());
                match r {
                    // Once per outage, not once per key.
                    Err(e) if !std::mem::replace(&mut failing, true) => ev.warn(format!("Writing to {path} failed: {e}")),
                    Err(_) => {}
                    Ok(()) => failing = false,
                }
            }
        }
    })
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serialport::{DataBits, ErrorKind, FlowControl, Parity, StopBits};

    #[test]
    fn settings_and_hints_in_words() {
        assert_eq!(describe_settings(9600, DataBits::Eight, Parity::None, StopBits::One, FlowControl::None), "9600 baud, 8 data bits, no parity, 1 stop bit, no flow control");
        assert_eq!(
            describe_settings(115200, DataBits::Seven, Parity::Even, StopBits::Two, FlowControl::Hardware),
            "115200 baud, 7 data bits, even parity, 2 stop bits, hardware flow control (RTS/CTS)"
        );
        assert!(open_hint(ErrorKind::NoDevice, false).unwrap().contains("busy"));
        assert!(open_hint(ErrorKind::NoDevice, true).unwrap().contains("Device Manager"));
        assert!(open_hint(ErrorKind::Io(std::io::ErrorKind::PermissionDenied), false).unwrap().contains("dialout"));
        assert!(open_hint(ErrorKind::Io(std::io::ErrorKind::NotFound), false).unwrap().contains("plugged in"));
        assert_eq!(open_hint(ErrorKind::Unknown, false), None);
    }
}
