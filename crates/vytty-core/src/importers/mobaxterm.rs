//! MobaXterm session files (.mxtsessions, .mobaxterm, MobaXterm.ini or a
//! single .moba). These are INI files in the code page of the system whose [Bookmarks*] sections hold
//! folders (SubRep) and one session per line; a .moba has only such a line.
//!
//! A session line is:  Name= [reconnect]#icon#type%p1%p2%...#terminal%...#0#comment#-1
//! The '%' group after the icon carries the connection parameters; params[0] is
//! the session type (0 SSH, 1 Telnet, 7 SFTP, 8 Serial, 10 Shell...), and what
//! the others mean depends on it:
//!   SSH:    1 host, 2 port, 3 user, 8/9/10/15 gateway hosts, ports, users and
//!           keys (several are separated by __PIPE__), 14 key
//!   SFTP:   1 host, 2 port, 3 user, 9 key, 10-14 proxy (14 its plain password)
//!   Serial: 1 number in the port list, 2 speed + 1000000, 3 data bits - 5,
//!           4 stop bits - 1, 5 parity, 6 flow control, 8 port "COM3  (name)"
//!
//! These files never contain passwords - MobaXterm keeps those encrypted in the
//! Windows registry, tied to the Windows user.
use super::common::{decode_ansi, decode_text};
use crate::util::{jnum, uid, Obj};
use anyhow::Result;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

/// MobaXterm escapes a few characters inside its fields.
fn unescape(s: &str) -> String {
    s.replace("__PTVIRG__", ";")
        .replace("__PIPE__", "|")
        .replace("__PERCENT__", "%")
        .replace("__APOS__", "'")
        .replace("__DQUOTE__", "\"")
        .replace("__DBLQUO__", "\"")
        .replace("__DIEZE__", "#")
}

/// "a__PIPE__b": the gateways of a chain, in the order they are connected.
fn chain(s: &str) -> Vec<String> {
    unescape(s).split('|').map(|x| x.trim().to_string()).collect()
}

/// Key paths may be relative to MobaXterm placeholders: "_CurrentDrive_:",
/// "_ProfileDir_" (the user's profile) and "_MyDocuments_".
fn fix_path(s: &str) -> String {
    static DRIVE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"_CurrentDrive_:?").unwrap());
    let home = dirs::home_dir().unwrap_or_default();
    let docs = home.join("Documents");
    let u = unescape(s);
    DRIVE
        .replace_all(&u, "C:")
        .replace("_ProfileDir_", &home.to_string_lossy())
        .replace("_MyDocuments_", &docs.to_string_lossy())
}

fn type_proto(t: i64) -> Option<&'static str> {
    match t {
        0 | 7 => Some("ssh"),
        1 => Some("telnet"),
        8 => Some("serial"),
        10 => Some("local"),
        _ => None,
    }
}

fn type_label(t: i64, raw: &str) -> String {
    match t {
        0 => "SSH", 1 => "Telnet", 2 => "RSH", 3 => "XDMCP", 4 => "RDP", 5 => "VNC", 6 => "FTP", 7 => "SFTP", 8 => "Serial",
        9 => "File", 10 => "Shell", 11 => "Browser", 12 => "Mosh", 13 => "AWS S3", 16 => "WSL",
        _ => return format!("type {raw}"),
    }
    .to_string()
}

#[derive(Clone)]
struct Gateway {
    host: String,
    port: i64,
    username: String,
    key: String,
}

struct Parser {
    folders: Vec<Obj>,
    by_path: HashMap<String, String>,
    skipped: Obj,
}

impl Parser {
    /// Nested folders for a SubRep path; returns the leaf folder id.
    fn folder_for(&mut self, path: &str) -> Option<String> {
        static SLASHES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/+").unwrap());
        let clean = SLASHES.replace_all(path, "\\").trim_matches('\\').to_string();
        if clean.is_empty() {
            return None;
        }
        if let Some(id) = self.by_path.get(&clean) {
            return Some(id.clone());
        }
        let mut parent: Option<String> = None;
        let mut acc = String::new();
        for name in clean.split('\\').map(|s| unescape(s.trim())).filter(|s| !s.is_empty()) {
            acc = if acc.is_empty() { name.clone() } else { format!("{acc}\\{name}") };
            let id = match self.by_path.get(&acc) {
                Some(id) => id.clone(),
                None => {
                    let id = uid();
                    let mut f = Map::new();
                    f.insert("id".into(), json!(id));
                    f.insert("name".into(), json!(name));
                    f.insert("parentId".into(), parent.clone().map(Value::String).unwrap_or(Value::Null));
                    self.folders.push(f);
                    self.by_path.insert(acc.clone(), id.clone());
                    id
                }
            };
            parent = Some(id);
        }
        parent
    }

    fn skip(&mut self, label: &str) {
        let n = self.skipped.get(label).and_then(|v| v.as_u64()).unwrap_or(0);
        self.skipped.insert(label.to_string(), json!(n + 1));
    }

    fn parse_session(&mut self, name: &str, value: &str, folder_id: Option<&String>) -> Option<(Obj, String, Vec<Gateway>)> {
        static GROUP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9]+%").unwrap());
        static USER_HOST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([^@\s/]+)@(.+)$").unwrap());
        static USER_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([^@\s/]+)@\S+$").unwrap());
        static BRACKETS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\[\s*(.*?)\s*\]$").unwrap());
        let fields: Vec<&str> = value.split('#').collect();
        let gi = fields.iter().position(|f| GROUP.is_match(f)).or_else(|| fields.iter().position(|f| f.contains('%')))?;
        let params: Vec<&str> = fields[gi].split('%').collect();
        let p = |i: usize| params.get(i).copied().unwrap_or("");
        let type_id: i64 = {
            let digits: String = p(0).trim_start().chars().take_while(|c| c.is_ascii_digit()).collect();
            digits.parse().unwrap_or(-1)
        };
        let label = type_label(type_id, p(0));
        let Some(proto) = type_proto(type_id) else {
            self.skip(&label);
            return None;
        };
        let comment = fields.get(gi + 3).map(|s| s.trim()).unwrap_or("");
        let sname = unescape(name).trim().to_string();
        let mut base = Map::new();
        base.insert("id".into(), json!(uid()));
        base.insert("name".into(), json!(if sname.is_empty() { "session".to_string() } else { sname.clone() }));
        base.insert("folderId".into(), folder_id.cloned().map(Value::String).unwrap_or(Value::Null));
        base.insert("highlight".into(), json!("auto"));
        base.insert("logging".into(), json!(true));
        let notes = if !comment.is_empty() && comment != "-1" && comment != "0" { unescape(comment) } else { String::new() };
        base.insert("notes".into(), json!(notes));

        let mut host = unescape(p(1)).trim().to_string();
        let user = p(3).trim();
        let mut username = if !user.is_empty() && user != "<default>" { unescape(user) } else { String::new() };
        // The login is sometimes kept in the host or the session name ("user@host").
        if username.is_empty() {
            if let Some(c) = USER_HOST.captures(&host.clone()) {
                username = c[1].to_string();
                host = c[2].trim().to_string();
            }
        }
        if username.is_empty() {
            if let Some(c) = USER_NAME.captures(base["name"].as_str().unwrap_or("")) {
                username = c[1].to_string();
            }
        }
        // "[root]@host": the brackets are only decoration.
        username = BRACKETS.replace(username.trim(), "$1").to_string();
        let num = |i: usize, d: f64| {
            let n = crate::util::parse_js_number(p(i));
            if n == 0.0 {
                d
            } else {
                n
            }
        };

        let mut s = base;
        match proto {
            "ssh" => {
                if host.is_empty() {
                    self.skip(&label);
                    return None;
                }
                s.insert("protocol".into(), json!("ssh"));
                s.insert("host".into(), json!(host));
                s.insert("port".into(), jnum(num(2, 22.0)));
                s.insert("username".into(), json!(username));
                let sftp = type_id == 7;
                let key = fix_path(p(if sftp { 9 } else { 14 })).trim().to_string();
                if !key.is_empty() {
                    s.insert("keyPath".into(), json!(key));
                }
                let mut gateways = vec![];
                let mut notes = notes.clone();
                if sftp {
                    notes = if notes.is_empty() { "(MobaXterm SFTP session)".into() } else { format!("{notes}\n(MobaXterm SFTP session)") };
                    if !p(11).trim().is_empty() && !matches!(p(10).trim(), "" | "0") {
                        notes.push_str(&format!("\nProxy in MobaXterm: {}:{}", unescape(p(11)).trim(), p(12).trim()));
                    }
                } else {
                    let (ports, users, keys) = (chain(p(9)), chain(p(10)), chain(p(15)));
                    let of = |v: &[String], i: usize| v.get(i).cloned().unwrap_or_default();
                    for (i, gw) in chain(p(8)).into_iter().enumerate().filter(|(_, h)| !h.is_empty()) {
                        let port = crate::util::parse_js_number(&of(&ports, i));
                        gateways.push(Gateway { host: gw, port: if port == 0.0 { 22 } else { port as i64 }, username: of(&users, i), key: fix_path(&of(&keys, i)).trim().to_string() });
                    }
                }
                s.insert("notes".into(), json!(notes));
                Some((s, label, gateways))
            }
            "telnet" => {
                if host.is_empty() {
                    self.skip(&label);
                    return None;
                }
                s.insert("protocol".into(), json!("telnet"));
                s.insert("host".into(), json!(host));
                s.insert("port".into(), jnum(num(2, 23.0)));
                s.insert("username".into(), json!(username));
                s.insert("autoLogin".into(), json!(true));
                Some((s, label, vec![]))
            }
            "serial" => {
                static PORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^\s*(COM[0-9]+|/dev/\S+)").unwrap());
                let port = |i: usize| PORT.captures(&unescape(p(i))).map(|c| c[1].to_string());
                let Some(serial) = port(8).or_else(|| port(1)) else {
                    self.skip(&label);
                    return None;
                };
                let baud = num(2, 9600.0);
                let small = |i: usize| p(i).trim().parse::<usize>().ok();
                s.insert("protocol".into(), json!("serial"));
                s.insert("serialPath".into(), json!(serial));
                s.insert("baudRate".into(), jnum(if baud > 1_000_000.0 && port(8).is_some() { baud - 1_000_000.0 } else { baud }));
                s.insert("dataBits".into(), json!(small(3).filter(|n| *n <= 3).map_or(8, |n| n + 5)));
                s.insert("parity".into(), json!(small(5).and_then(|n| ["none", "odd", "even"].get(n).copied()).unwrap_or("none")));
                s.insert("stopBits".into(), json!(if small(4) == Some(1) { 2 } else { 1 }));
                s.insert("flowControl".into(), json!(small(6).and_then(|n| ["none", "software", "hardware"].get(n).copied()).unwrap_or("none")));
                Some((s, label, vec![]))
            }
            _ => {
                s.insert("protocol".into(), json!("local"));
                s.insert("shell".into(), json!(""));
                s.insert("shellArgs".into(), json!(""));
                Some((s, label, vec![]))
            }
        }
    }
}

pub fn parse(buf: &[u8]) -> Result<Obj> {
    static HEADER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*\[([^\]]+)\]\s*$").unwrap());
    static BOOKMARKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^Bookmarks(_[0-9]+)*$").unwrap());
    // Written in the code page of the system; an editor may have saved the file as something else.
    let marked = buf.starts_with(&[0xff, 0xfe]) || buf.starts_with(&[0xfe, 0xff]) || buf.starts_with(&[0xef, 0xbb, 0xbf]);
    let text = if marked { decode_text(buf) } else { decode_ansi(buf) };
    let mut p = Parser { folders: vec![], by_path: HashMap::new(), skipped: Map::new() };
    let mut sessions: Vec<(Obj, Vec<Gateway>)> = vec![];
    let (mut total, mut imported) = (0u64, 0u64);
    let mut by_type: Obj = Map::new();
    // A .moba file is one session line without a section.
    let mut in_bookmarks = !text.lines().any(|l| HEADER.is_match(l));
    let mut current: Option<String> = None;
    let bump = |m: &mut Obj, k: &str| {
        let n = m.get(k).and_then(|v| v.as_u64()).unwrap_or(0);
        m.insert(k.to_string(), json!(n + 1));
    };
    for line in text.split("\r\n").flat_map(|l| l.split(['\r', '\n'])) {
        if let Some(h) = HEADER.captures(line) {
            in_bookmarks = BOOKMARKS.is_match(h[1].trim());
            current = None;
            continue;
        }
        if !in_bookmarks || line.trim().is_empty() {
            continue;
        }
        let Some(eq) = line.find('=') else { continue };
        let key = line[..eq].trim();
        let value = &line[eq + 1..];
        if key.eq_ignore_ascii_case("SubRep") {
            current = p.folder_for(value.trim());
            continue;
        }
        if key.eq_ignore_ascii_case("ImgNum") || !value.contains('#') {
            continue;
        }
        total += 1;
        if let Some((s, label, gw)) = p.parse_session(key, value, current.as_ref()) {
            imported += 1;
            bump(&mut by_type, &label);
            sessions.push((s, gw));
        }
    }

    // One jump session per distinct gateway (and way to it), in a "Jump hosts"
    // folder. In a chain, each gateway is reached through the one before it.
    let mut jumps: HashMap<String, String> = HashMap::new();
    let mut extra: Vec<Obj> = vec![];
    for (s, gateways) in sessions.iter_mut() {
        let mut key = String::new();
        let mut before: Option<String> = None;
        for gw in std::mem::take(gateways) {
            key = format!("{key}>{}@{}:{}", gw.username, gw.host, gw.port).to_lowercase();
            let id = match jumps.get(&key) {
                Some(id) => id.clone(),
                None => {
                    let id = uid();
                    let folder = p.folder_for("Jump hosts");
                    let name = format!(
                        "jump {}{}{}",
                        if gw.username.is_empty() { String::new() } else { format!("{}@", gw.username) },
                        gw.host,
                        if gw.port != 22 { format!(":{}", gw.port) } else { String::new() }
                    );
                    let mut j = Map::new();
                    j.insert("id".into(), json!(id));
                    j.insert("name".into(), json!(name));
                    j.insert("folderId".into(), folder.map(Value::String).unwrap_or(Value::Null));
                    j.insert("protocol".into(), json!("ssh"));
                    j.insert("host".into(), json!(gw.host));
                    j.insert("port".into(), json!(gw.port));
                    j.insert("username".into(), json!(gw.username));
                    if !gw.key.is_empty() {
                        j.insert("keyPath".into(), json!(gw.key));
                    }
                    if let Some(b) = &before {
                        j.insert("jumpId".into(), json!(b));
                    }
                    j.insert("highlight".into(), json!("auto"));
                    j.insert("logging".into(), json!(true));
                    j.insert("notes".into(), json!("SSH gateway imported from MobaXterm"));
                    extra.push(j);
                    jumps.insert(key.clone(), id.clone());
                    bump(&mut by_type, "SSH gateway");
                    id
                }
            };
            before = Some(id);
        }
        if let Some(id) = before {
            s.insert("jumpId".into(), json!(id));
        }
    }
    let mut all: Vec<Obj> = sessions.into_iter().map(|(s, _)| s).collect();
    all.extend(extra);

    // Drop folders left empty because their only sessions were of a skipped type.
    let parent_of: HashMap<String, Option<String>> =
        p.folders.iter().map(|f| (crate::util::s(f.get("id")), f.get("parentId").and_then(|v| v.as_str()).map(String::from))).collect();
    let mut used: HashSet<String> = HashSet::new();
    for s in &all {
        let mut id = s.get("folderId").and_then(|v| v.as_str()).map(String::from);
        while let Some(cur) = id {
            if !used.insert(cur.clone()) {
                break;
            }
            id = parent_of.get(&cur).cloned().flatten();
        }
    }
    let folders: Vec<Value> = p.folders.into_iter().filter(|f| used.contains(&crate::util::s(f.get("id")))).map(Value::Object).collect();
    let mut out = Map::new();
    out.insert("folders".into(), Value::Array(folders));
    out.insert("sessions".into(), Value::Array(all.into_iter().map(Value::Object).collect()));
    out.insert("stats".into(), json!({ "total": total, "imported": imported, "byType": by_type, "skipped": p.skipped }));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Lines as MobaXterm writes them (names and addresses changed).
    const TAIL: &str = "#MobaFont%10%0%0%-1%15%236,236,236%30,30,30%180,180,192%0%-1%0%%xterm%-1%0%_Std_Colors_0_%80%24%0%1%-1%<none>%%0%1%-1%-1#0# #-1";

    fn import(text: &[u8]) -> Vec<Value> {
        parse(text).unwrap()["sessions"].as_array().unwrap().clone()
    }

    #[test]
    fn sftp_has_its_own_columns() {
        let text = format!("[Bookmarks]\r\nSubRep=\r\nfiles=#140#7%files.example.com%2222%[ops]%-1%0%%0%0%C:\\keys\\id_rsa%3%proxy.example.com%1080%me%proxy-secret%C:\\Users%-1{TAIL}\r\n");
        let all = import(text.as_bytes());
        assert_eq!(all.len(), 1, "no jump host is made up: {all:#?}");
        let s = &all[0];
        assert_eq!((&s["host"], &s["port"], &s["username"], &s["keyPath"]), (&json!("files.example.com"), &json!(2222), &json!("ops"), &json!("C:\\keys\\id_rsa")));
        assert!(s.get("jumpId").is_none());
        assert!(!text.is_empty() && !format!("{all:?}").contains("proxy-secret"), "the proxy password is left out");
    }

    #[test]
    fn serial_speed_and_port() {
        let text = format!("[Bookmarks]\nSubRep=\nusb=#131#8%-2%1009600%3%0%0%1%2%COM3  (USB Serial Port (COM3)){TAIL}\nodd=#131#8%0%1115200%2%1%1%2%2%/dev/ttyUSB0{TAIL}\n");
        let all = import(text.as_bytes());
        let of = |s: &Value| ["serialPath", "baudRate", "dataBits", "stopBits", "parity", "flowControl"].map(|k| s[k].clone());
        assert_eq!(of(&all[0]), [json!("COM3"), json!(9600), json!(8), json!(1), json!("none"), json!("software")]);
        assert_eq!(of(&all[1]), [json!("/dev/ttyUSB0"), json!(115200), json!(7), json!(2), json!("odd"), json!("hardware")]);
    }

    #[test]
    fn a_chain_of_gateways_and_escapes() {
        let text = format!("[Bookmarks]\nSubRep=\nrack __DIEZE__4__PTVIRG__ b=#109#0%10.0.0.9%22%admin%%-1%-1%%gw1.example.com__PIPE__gw2.example.com%2222__PIPE__22%ann__PIPE__bob%0%0%0%%__PIPE__%-1{}\n", TAIL.replace("#0# #-1", "#0#row __DIEZE__2#-1"));
        let all = import(text.as_bytes());
        let by = |host: &str| all.iter().find(|s| s["host"] == json!(host)).unwrap();
        let (target, g1, g2) = (by("10.0.0.9"), by("gw1.example.com"), by("gw2.example.com"));
        assert_eq!((&target["name"], &target["notes"]), (&json!("rack #4; b"), &json!("row #2")));
        assert_eq!((&target["jumpId"], &g2["jumpId"]), (&g2["id"], &g1["id"]), "the target through gw2, gw2 through gw1");
        assert_eq!((&g1["port"], &g1["username"], &g2["port"], &g2["username"]), (&json!(2222), &json!("ann"), &json!(22), &json!("bob")));
    }

    #[test]
    fn other_encodings_and_a_single_session() {
        let line = format!("źródło=#109#0%10.0.0.1%22%admin{TAIL}");
        let ini = format!("[Bookmarks]\r\nSubRep=\r\n{line}\r\n");
        let utf8: Vec<u8> = [&[0xef, 0xbb, 0xbf], ini.as_bytes()].concat();
        let utf16: Vec<u8> = [0xff, 0xfe].into_iter().chain(ini.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        for bytes in [utf8, utf16] {
            assert_eq!(import(&bytes)[0]["name"], json!("źródło"));
        }
        assert_eq!(import(line.replace("źródło", "one").as_bytes()).len(), 1, "a .moba file");
    }
}
