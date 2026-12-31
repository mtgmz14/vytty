//! Sessions from a CSV file - from Excel, a CMDB / IPAM export, LibreNMS,
//! Zabbix, phpIPAM... The first row names the columns (any order, common
//! aliases accepted); the delimiter (comma, semicolon or tab) is detected.
//!   name, host, port, protocol, username, folder, notes, key, serial, baud, platform
use super::common::{decode_text, guess_highlight, split_user_host, TreeBuilder};
use crate::util::{jnum, Obj};
use anyhow::{bail, Result};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::LazyLock;

const ALIASES: &[(&str, &[&str])] = &[
    ("name", &["name", "session", "session name", "label", "device", "device name", "sysname", "display name"]),
    (
        "host",
        &["host", "hostname", "address", "ip", "ip address", "ip_address", "ipaddress", "primary ip", "mgmt ip", "management ip", "fqdn", "dns name"],
    ),
    ("port", &["port", "ssh port"]),
    ("protocol", &["protocol", "proto", "type", "connection type", "method"]),
    ("username", &["username", "user", "login", "user name"]),
    ("folder", &["folder", "group", "path", "site", "location", "category"]),
    ("notes", &["notes", "note", "description", "descr", "comment", "comments"]),
    ("keyPath", &["key", "keyfile", "keypath", "key file", "private key", "identityfile", "identity file"]),
    ("serialPath", &["serial", "serialpath", "serial port", "com", "com port", "comport", "line"]),
    ("baudRate", &["baud", "baudrate", "baud rate", "speed"]),
    ("platform", &["platform", "os", "device type", "vendor", "model", "highlight"]),
    ("color", &["color", "colour"]),
    ("shell", &["shell"]),
    ("shellArgs", &["shellargs", "shell arguments"]),
];

pub fn detect_delimiter(line: &str) -> char {
    let mut counts = [(',', 0usize), (';', 0), ('\t', 0)];
    let mut q = false;
    for c in line.chars() {
        if c == '"' {
            q = !q;
        } else if !q {
            if let Some(e) = counts.iter_mut().find(|(d, _)| *d == c) {
                e.1 += 1;
            }
        }
    }
    // Stable: on a tie the earlier delimiter wins, like Array.prototype.sort.
    let mut best = counts[0];
    for e in counts.iter().skip(1) {
        if e.1 > best.1 {
            best = *e;
        }
    }
    best.0
}

/// RFC 4180: quoted fields, doubled quotes, line breaks inside quotes. A quote
/// inside a field that does not start with one is just a character (19").
pub fn parse_rows(text: &str, delim: char) -> Vec<Vec<String>> {
    let chars: Vec<char> = text.chars().collect();
    let mut rows = vec![];
    let mut row: Vec<String> = vec![];
    let mut field = String::new();
    let mut q = false;
    let mut i = 0;
    let keep = |r: &Vec<String>| r.iter().any(|f| !f.trim().is_empty());
    while i < chars.len() {
        let c = chars[i];
        if q {
            if c == '"' {
                if chars.get(i + 1) == Some(&'"') {
                    field.push('"');
                    i += 1;
                } else {
                    q = false;
                }
            } else {
                field.push(c);
            }
        } else if c == '"' && field.trim().is_empty() {
            field.clear();
            q = true;
        } else if c == delim {
            row.push(std::mem::take(&mut field));
        } else if c == '\n' || c == '\r' {
            if c == '\r' && chars.get(i + 1) == Some(&'\n') {
                i += 1;
            }
            row.push(std::mem::take(&mut field));
            if keep(&row) {
                rows.push(std::mem::take(&mut row));
            } else {
                row.clear();
            }
        } else {
            field.push(c);
        }
        i += 1;
    }
    row.push(field);
    if keep(&row) {
        rows.push(row);
    }
    rows
}

fn protocol_of(value: &str, port: &str, serial: bool) -> &'static str {
    // Whole words: a "type" column may say "Communication switch".
    let v = value.to_lowercase();
    let is = |names: &[&str]| v.split(|c: char| !c.is_alphanumeric()).any(|w| names.contains(&w) || names.contains(&w.trim_end_matches(|c: char| c.is_ascii_digit())));
    if is(&["ssh", "sftp", "openssh"]) {
        "ssh"
    } else if is(&["telnet"]) {
        "telnet"
    } else if is(&["serial", "com", "rs"]) || (serial && is(&["console"])) {
        "serial"
    } else if is(&["local", "shell", "powershell", "cmd"]) {
        "local"
    } else if serial {
        "serial"
    } else if crate::util::parse_js_number(port) == 23.0 {
        "telnet"
    } else {
        "ssh"
    }
}

pub fn parse(input: &[u8]) -> Result<Obj> {
    static CIDR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/[0-9]+$").unwrap());
    static FOLDER_SPLIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*[\\/>]\s*").unwrap());
    static OWN_SPLIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*/\s*").unwrap());
    static COLOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^#[0-9a-f]{6}$").unwrap());
    let text = decode_text(input);
    let first_line = text.split('\n').next().unwrap_or("").trim_end_matches('\r');
    let rows = parse_rows(&text, detect_delimiter(first_line));
    if rows.len() < 2 {
        bail!("The CSV file needs a header row and at least one session");
    }
    let header: Vec<String> = rows[0].iter().map(|h| h.trim().to_lowercase().trim_start_matches('\u{feff}').to_string()).collect();
    let mut col: HashMap<&str, usize> = HashMap::new();
    for (key, names) in ALIASES {
        if let Some(i) = header.iter().position(|h| names.contains(&h.as_str())) {
            col.insert(key, i);
        }
    }
    if !col.contains_key("host") && !col.contains_key("serialPath") {
        bail!("No host (or serial port) column found. Name it \"host\", \"hostname\" or \"ip\".");
    }
    let own = header.starts_with(&["name", "folder", "protocol", "host", "port"].map(String::from));
    let mut tree = TreeBuilder::new(None);
    for r in rows.iter().skip(1) {
        let get = |k: &str| {
            let v = col.get(k).and_then(|&i| r.get(i)).map(|v| v.trim()).unwrap_or_default();
            // The apostrophe that keeps a spreadsheet from running "-edge" as a formula.
            let guarded = v.strip_prefix('\'').filter(|x| x.trim_start_matches('\'').starts_with(['=', '+', '-', '@']));
            guarded.unwrap_or(v).to_string()
        };
        let (user, host) = split_user_host(&get("host"));
        let host = CIDR.replace(&host, "").to_string(); // "10.0.0.1/24" from IPAM exports
        let serial_path = get("serialPath");
        let port = get("port");
        let protocol = protocol_of(&get("protocol"), &port, !serial_path.is_empty() && host.is_empty());
        let missing = if protocol == "serial" { serial_path.is_empty() } else { protocol != "local" && host.is_empty() };
        if missing {
            tree.skip(protocol);
            continue;
        }
        let folder = get("folder");
        let folder_id = if folder.is_empty() {
            None
        } else {
            // Our own export writes "/" between folders and "\/" for one in a name.
            let segs: Vec<String> = if own {
                OWN_SPLIT.split(&folder.replace("\\/", "\u{0}")).map(|x| x.replace('\u{0}', "/")).collect()
            } else {
                FOLDER_SPLIT.split(&folder).map(String::from).collect()
            };
            tree.folder(&segs)
        };
        let name = [get("name"), host.clone(), serial_path.clone()].into_iter().find(|v| !v.is_empty()).unwrap_or_default();
        let mut s = Obj::new();
        s.insert("name".into(), json!(name));
        s.insert("protocol".into(), json!(protocol));
        s.insert("folderId".into(), folder_id.map(Value::String).unwrap_or(Value::Null));
        s.insert("notes".into(), json!(get("notes")));
        s.insert("highlight".into(), json!(guess_highlight(&get("platform"))));
        match protocol {
            "serial" => {
                let baud = crate::util::parse_js_number(&get("baudRate"));
                s.insert("serialPath".into(), json!(serial_path));
                s.insert("baudRate".into(), jnum(if baud == 0.0 { 9600.0 } else { baud }));
                s.insert("dataBits".into(), json!(8));
                s.insert("parity".into(), json!("none"));
                s.insert("stopBits".into(), json!(1));
                s.insert("flowControl".into(), json!("none"));
            }
            "local" => {
                s.insert("shell".into(), json!(if get("shell").is_empty() { host } else { get("shell") }));
                s.insert("shellArgs".into(), json!(get("shellArgs")));
            }
            _ => {
                let p = crate::util::parse_js_number(&port);
                let username = if get("username").is_empty() { user.clone() } else { get("username") };
                s.insert("host".into(), json!(host));
                s.insert("port".into(), jnum(if p == 0.0 { if protocol == "ssh" { 22.0 } else { 23.0 } } else { p }));
                s.insert("username".into(), json!(username));
            }
        }
        if !get("keyPath").is_empty() && protocol == "ssh" {
            s.insert("keyPath".into(), json!(get("keyPath")));
        }
        if protocol == "telnet" {
            s.insert("autoLogin".into(), json!(true));
        }
        if COLOR.is_match(&get("color")) {
            s.insert("color".into(), json!(get("color")));
        }
        tree.add(s, &protocol.to_uppercase());
    }
    Ok(tree.result())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_inside_a_field_are_characters() {
        let rows = parse_rows("name,host\nrack 19\" A,10.0.0.1\nb,10.0.0.2\n \"c, d\",\"10.0.0.3\"\n\"say \"\"hi\"\"\",10.0.0.4\n", ',');
        assert_eq!(rows[1..], [["rack 19\" A", "10.0.0.1"], ["b", "10.0.0.2"], ["c, d", "10.0.0.3"], ["say \"hi\"", "10.0.0.4"]].map(|r| r.map(String::from).to_vec()));
    }

    #[test]
    fn protocols_by_whole_words() {
        for (v, port, serial, want) in [
            ("Communication switch", "", false, "ssh"), ("SSH2", "", false, "ssh"), ("ssh/telnet", "", false, "ssh"), ("Telnet", "", false, "telnet"), ("COM3", "", false, "serial"),
            ("Serial console", "", false, "serial"), ("Console server", "", false, "ssh"), ("Firewall", "23", false, "telnet"), ("", "", true, "serial"), ("local shell", "", false, "local"),
        ] {
            assert_eq!(protocol_of(v, port, serial), want, "{v}");
        }
    }
}
