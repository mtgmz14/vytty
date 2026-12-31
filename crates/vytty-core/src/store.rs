//! Settings, sessions and known host keys: JSON files in the data folder,
//! written atomically. The formats are the ones Vytty 0.x always used.
use crate::paths::Paths;
use crate::util::{load_json, read_json, rename_retry, write_json, Loaded};
use anyhow::{anyhow, Result};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

pub static DEFAULT_SETTINGS: LazyLock<Value> = LazyLock::new(|| {
    json!({
        "theme": "graphite",
        "uiStyle": "minimal",
        "fontFamily": "'Cascadia Mono', 'JetBrains Mono', Consolas, 'Courier New', monospace",
        "fontSize": 14,
        "lineHeight": 1.1,
        "cursorStyle": "block",
        "cursorBlink": true,
        "scrollback": 20000,
        "bell": "visual",
        "copyOnSelect": true,
        "remoteCopy": true,
        "sftpFollow": true,
        "trimSelection": true,
        "rightClick": "paste",
        "middleClick": "paste",
        "confirmMultilinePaste": true,
        "smartCopyPaste": false,
        "confirmPasteEnter": false,
        "keys": {},
        "wordSeparator": " ()[]{}'\"`,;<>|",
        "logging": { "enabled": true, "dir": "", "timestamps": true, "sessionTag": true },
        "highlight": { "enabled": true, "defaultProfile": "auto", "customRules": [] },
        "ssh": { "keepaliveInterval": 30, "legacyAlgorithms": false, "readyTimeout": 20000 },
        "telnet": { "autoLogin": true },
        "updates": { "autoCheck": true, "install": "ask", "skipVersion": "" },
        "integrations": {
            "urlHandler": false,
            "netbox": {
                "url": "", "deviceFilter": "status=active", "includeVMs": false, "vmFilter": "status=active",
                "hostFrom": "ip", "domain": "", "groupBy": "site/role", "protocol": "ssh", "username": "", "lastSync": ""
            }
        },
        "externalTools": [],
        "reconnectKey": true,
        "confirmCloseConnected": true,
        "sidebarWidth": 260,
        "sidebarVisible": true,
        "snippets": [],
        "folderSync": [],
        "customTheme": {}
    })
});

/// 0.1.0 shipped example snippets; they are dropped unless the user edited them.
const LEGACY_SNIPPETS: [(&str, &str); 4] = [
    ("sn1", "Cisco: show ip int brief|show ip interface brief\\n"),
    ("sn2", "Cisco: terminal length 0|terminal length 0\\n"),
    ("sn3", "Nexus: show int status|show interface status\\n"),
    ("sn4", "Linux: system info|uname -a && uptime && df -h\\n"),
];

fn same_kind(a: &Value, b: &Value) -> bool {
    matches!(
        (a, b),
        (Value::Bool(_), Value::Bool(_)) | (Value::Number(_), Value::Number(_)) | (Value::String(_), Value::String(_)) | (Value::Object(_), Value::Object(_))
    )
}

/// Saved values over the defaults. A saved value of the wrong type (a hand
/// edited or damaged file) falls back to the default instead of breaking the UI.
pub fn deep_merge(base: &Value, over: &Value) -> Value {
    match base {
        Value::Array(_) => {
            if over.is_array() {
                over.clone()
            } else {
                base.clone()
            }
        }
        Value::Object(b) => {
            let mut out = b.clone();
            if let Value::Object(o) = over {
                for (k, v) in o {
                    if k == "__proto__" || k == "constructor" || k == "prototype" {
                        continue;
                    }
                    let merged = match b.get(k) {
                        Some(bv) => deep_merge(bv, v),
                        None => v.clone(),
                    };
                    out.insert(k.clone(), merged);
                }
            }
            Value::Object(out)
        }
        _ => {
            if over.is_null() || !same_kind(base, over) {
                base.clone()
            } else {
                over.clone()
            }
        }
    }
}

fn is_tree(v: &Value) -> bool {
    v.get("sessions").is_some_and(|s| s.is_array())
}

/// "sessions.json.bak": the file as it was when Vytty last started well.
pub fn backup_of(file: &Path) -> PathBuf {
    let mut p = file.as_os_str().to_owned();
    p.push(".bak");
    p.into()
}

/// Before anything else reads the data folder. A damaged file is not taken for
/// a new one (and written over by the next save): it is set aside, and the last
/// good copy takes its place, if there is one; also when the file is gone.
/// Returns what happened: `[{ file, kept, restored }]` (`kept`: null when there
/// was no file). An error is a file that cannot be read now.
pub fn check_files(paths: &Paths) -> std::result::Result<Vec<Value>, String> {
    type Valid = fn(&Value) -> bool;
    let files: [(&Path, bool, Valid); 4] = [
        (&paths.settings, false, Value::is_object),
        (&paths.sessions, true, is_tree),
        (&paths.vault, true, crate::vault::is_vault),
        (&paths.known_hosts, false, Value::is_object),
    ];
    let mut damaged = vec![];
    for (file, backup, valid) in files {
        remove_unfinished(file);
        let cannot = |e: std::io::Error| format!("{} cannot be read: {e}", file.display());
        let bak = backup_of(file);
        let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().to_string();
        let restore = || backup && matches!(load_json(&bak), Ok(Loaded::Json(b)) if valid(&b) && write_json(file, &b).is_ok());
        match load_json(file).map_err(cannot)? {
            Loaded::Missing => {
                if restore() {
                    damaged.push(json!({ "file": name(file), "kept": null, "restored": true }));
                }
            }
            Loaded::Json(v) if valid(&v) => {
                if backup && !matches!(load_json(&bak), Ok(Loaded::Json(b)) if b == v) {
                    if let Err(e) = write_json(&bak, &v) {
                        eprintln!("[vytty] {}: {e}", bak.display());
                    }
                }
            }
            _ => {
                let mut kept = file.as_os_str().to_owned();
                kept.push(format!(".damaged-{}", chrono::Local::now().format("%Y-%m-%d-%H%M%S")));
                let kept = PathBuf::from(kept);
                rename_retry(file, &kept).map_err(cannot)?;
                damaged.push(json!({ "file": name(file), "kept": name(&kept), "restored": restore() }));
            }
        }
    }
    Ok(damaged)
}

/// Files a crash left half written (see `write_atomic`).
fn remove_unfinished(file: &Path) {
    let (Some(dir), Some(name)) = (file.parent(), file.file_name()) else { return };
    let start = format!("{}.", name.to_string_lossy());
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        let unfinished = n.strip_prefix(&start).and_then(|r| r.strip_suffix(crate::util::TMP)).is_some_and(|x| x.len() == 8 && x.bytes().all(|b| b.is_ascii_hexdigit()));
        // Another computer may be writing one right now.
        let old = e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|d| d.as_secs() > 3600));
        if unfinished && old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

pub struct Store {
    pub paths: Paths,
    known_hosts_lock: Mutex<()>,
    sessions_lock: Mutex<()>,
}

impl Store {
    pub fn new(paths: Paths) -> Self {
        Store { paths, known_hosts_lock: Mutex::new(()), sessions_lock: Mutex::new(()) }
    }

    pub fn get_settings(&self) -> Value {
        let saved = read_json(&self.paths.settings).unwrap_or_else(|| json!({}));
        let mut s = deep_merge(&DEFAULT_SETTINGS, &saved);
        if let Some(Value::Array(snippets)) = s.get_mut("snippets") {
            snippets.retain(|sn| {
                let id = sn.get("id").and_then(|v| v.as_str()).unwrap_or("");
                let joined = format!("{}|{}", crate::util::s(sn.get("name")), crate::util::s(sn.get("text")));
                !LEGACY_SNIPPETS.iter().any(|(lid, text)| *lid == id && *text == joined)
            });
        }
        s
    }

    pub fn save_settings(&self, settings: &Value) -> Result<Value> {
        write_json(&self.paths.settings, settings)?;
        Ok(self.get_settings())
    }

    /// { folders, sessions, credentials } - passwords live in the vault.
    /// An error when there are sessions that cannot be read: an empty tree
    /// would be saved over them.
    pub fn get_sessions(&self) -> Result<Value> {
        let _g = self.sessions_lock.lock().unwrap();
        let cannot = |why: &str| anyhow!("{} cannot be read: {why}", self.paths.sessions.display());
        match load_json(&self.paths.sessions).map_err(|e| cannot(&e.to_string()))? {
            Loaded::Json(v) if is_tree(&v) => Ok(json!({
                "folders": v.get("folders").filter(|f| f.is_array()).cloned().unwrap_or(json!([])),
                "sessions": v["sessions"].clone(),
                "credentials": v.get("credentials").filter(|f| f.is_array()).cloned().unwrap_or(json!([])),
            })),
            Loaded::Missing => Ok(json!({ "folders": [], "sessions": [], "credentials": [] })),
            _ => Err(cannot("the file is damaged")),
        }
    }

    pub fn save_sessions(&self, tree: &Value) -> Result<()> {
        let _g = self.sessions_lock.lock().unwrap();
        let pick = |k: &str| tree.get(k).filter(|v| v.is_array()).cloned().unwrap_or(json!([]));
        write_json(&self.paths.sessions, &json!({ "folders": pick("folders"), "sessions": pick("sessions"), "credentials": pick("credentials") }))?;
        Ok(())
    }

    /// The saved keys of a host. The file has "[host]:port": "SHA256:..." (all
    /// that versions before 0.20 know) and "[host]:port ssh-ed25519": "SHA256:..."
    /// for each key whose type is known.
    pub fn known_keys(&self, host_id: &str) -> Vec<KnownKey> {
        let Some(Value::Object(all)) = read_json(&self.paths.known_hosts) else { return vec![] };
        let mut keys: Vec<KnownKey> = vec![];
        let mut untyped = vec![];
        for (k, v) in &all {
            let Some(fp) = v.as_str() else { continue };
            match known_key_id(k, host_id) {
                Some(Some(alg)) => keys.push(KnownKey { alg: Some(alg), fingerprint: fp.to_string() }),
                Some(None) => untyped.push(fp.to_string()),
                None => {}
            }
        }
        for fingerprint in untyped {
            if !keys.iter().any(|k| k.fingerprint == fingerprint) {
                keys.push(KnownKey { alg: None, fingerprint });
            }
        }
        keys
    }

    /// `replace`: the user accepted a new key, the old ones are not trusted any more.
    pub fn save_known_key(&self, host_id: &str, alg: &str, fingerprint: &str, replace: bool) -> Result<()> {
        let _g = self.known_hosts_lock.lock().unwrap();
        let mut all = match load_json(&self.paths.known_hosts)? {
            Loaded::Json(Value::Object(m)) => m,
            _ => Map::new(),
        };
        if replace {
            all.retain(|k, _| known_key_id(k, host_id).is_none());
        }
        all.insert(host_id.to_string(), json!(fingerprint));
        all.insert(format!("{host_id} {alg}"), json!(fingerprint));
        write_json(&self.paths.known_hosts, &Value::Object(all))?;
        Ok(())
    }
}

/// A saved host key; `alg` is unknown for keys saved before 0.20.
#[derive(Debug, Clone, PartialEq)]
pub struct KnownKey {
    pub alg: Option<String>,
    pub fingerprint: String,
}

impl std::fmt::Display for KnownKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.alg {
            Some(a) => write!(f, "{a} {}", self.fingerprint),
            None => f.write_str(&self.fingerprint),
        }
    }
}

/// Is `key` an entry of this host? Some(type), if it has one. Older versions
/// saved the host as it was typed, so upper and lower case are the same.
fn known_key_id(key: &str, host_id: &str) -> Option<Option<String>> {
    let (host, alg) = match key.split_once(' ') {
        Some((h, a)) => (h, Some(a.to_string())),
        None => (key, None),
    };
    host.eq_ignore_ascii_case(host_id).then_some(alg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damaged_files_are_set_aside_and_the_last_good_ones_used() {
        let dir = std::env::temp_dir().join(format!("vytty-store-{}", crate::util::uid()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::new(Paths::new(dir.clone()));
        let p = &store.paths;
        assert_eq!(check_files(p), Ok(vec![]), "a new folder");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "nothing is written into it");

        let tree = json!({ "folders": [], "sessions": [{ "id": "a" }], "credentials": [] });
        store.save_sessions(&tree).unwrap();
        crate::vault::Vault::new(p.vault.clone()).create("master-1").unwrap();
        assert_eq!(check_files(p), Ok(vec![]));

        // Both cut off, and settings full of zeros.
        for f in [&p.sessions, &p.vault] {
            let all = std::fs::read(f).unwrap();
            std::fs::write(f, &all[..all.len() - 20]).unwrap();
        }
        std::fs::write(&p.settings, [0u8; 300]).unwrap();
        assert!(store.get_sessions().is_err(), "not an empty tree");
        let found = check_files(p).unwrap();
        assert_eq!(found.iter().map(|d| (d["file"].as_str().unwrap(), d["restored"].as_bool().unwrap())).collect::<Vec<_>>(), [("settings.json", false), ("sessions.json", true), ("vault.json", true)]);
        for d in &found {
            assert!(dir.join(d["kept"].as_str().unwrap()).metadata().unwrap().len() > 0, "kept: {d}");
        }
        assert_eq!(store.get_sessions().unwrap(), tree);
        assert_eq!(store.get_settings()["fontSize"], json!(14));
        crate::vault::Vault::new(p.vault.clone()).unlock("master-1").unwrap();
        assert_eq!(check_files(p), Ok(vec![]), "said once");

        std::fs::remove_file(&p.sessions).unwrap();
        assert_eq!(check_files(p).unwrap(), [json!({ "file": "sessions.json", "kept": null, "restored": true })]);
        assert_eq!(store.get_sessions().unwrap(), tree);
        // Valid JSON, but no sessions in it.
        std::fs::write(&p.sessions, "[]").unwrap();
        assert_eq!(check_files(p).unwrap().len(), 1);
        // There, but not readable: an error, and nothing is changed.
        std::fs::remove_file(&p.sessions).unwrap();
        std::fs::create_dir(&p.sessions).unwrap();
        assert!(check_files(p).unwrap_err().contains("sessions.json"));
        assert!(p.sessions.is_dir());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn settings_defaults_wrong_types_and_unsafe_keys() {
        let dir = std::env::temp_dir().join(format!("vytty-store-{}", crate::util::uid()));
        let store = Store::new(Paths::new(dir.clone()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            &store.paths.settings,
            r#"{"fontSize":"big","theme":"nord","ssh":{"keepaliveInterval":10,"legacyAlgorithms":"yes"},"__proto__":{"polluted":1},"extra":1,
               "snippets":[{"id":"sn1","name":"Cisco: show ip int brief","text":"show ip interface brief\\n"},{"id":"x","name":"mine","text":"ls"}]}"#,
        )
        .unwrap();
        let s = store.get_settings();
        assert_eq!(s["fontSize"], json!(14), "wrong type -> default");
        assert_eq!(s["theme"], json!("nord"));
        assert_eq!(s["ssh"]["keepaliveInterval"], json!(10));
        assert_eq!(s["ssh"]["legacyAlgorithms"], json!(false));
        assert_eq!(s["uiStyle"], json!("minimal"));
        assert_eq!(s["updates"]["install"], json!("ask"));
        assert_eq!(s["extra"], json!(1));
        assert!(s.get("__proto__").is_none());
        assert_eq!(s["snippets"].as_array().unwrap().len(), 1, "legacy example snippet dropped");
        assert_eq!(deep_merge(&json!({"a": [1]}), &json!({"a": [2, 3]})), json!({"a": [2, 3]}));

        assert_eq!(store.get_sessions().unwrap(), json!({"folders": [], "sessions": [], "credentials": []}));
        store.save_sessions(&json!({"sessions": [{"id": "a"}]})).unwrap();
        assert_eq!(store.get_sessions().unwrap()["sessions"][0]["id"], json!("a"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn known_keys_of_a_host() {
        let dir = std::env::temp_dir().join(format!("vytty-store-{}", crate::util::uid()));
        let store = Store::new(Paths::new(dir.clone()));
        std::fs::create_dir_all(&dir).unwrap();
        // Written by 0.19: no type, the host as it was typed.
        std::fs::write(&store.paths.known_hosts, r#"{"[SRV.lan]:22":"SHA256:old","[srv.lan]:2222":"SHA256:other"}"#).unwrap();
        let key = |alg: Option<&str>, fp: &str| KnownKey { alg: alg.map(String::from), fingerprint: fp.into() };
        assert_eq!(store.known_keys("[srv.lan]:22"), vec![key(None, "SHA256:old")]);
        store.save_known_key("[srv.lan]:22", "ssh-ed25519", "SHA256:old", false).unwrap();
        assert_eq!(store.known_keys("[srv.lan]:22"), vec![key(Some("ssh-ed25519"), "SHA256:old")]);
        store.save_known_key("[srv.lan]:22", "ssh-rsa", "SHA256:second", false).unwrap();
        assert_eq!(store.known_keys("[srv.lan]:22").len(), 2);
        // A changed key was accepted: only the new one counts.
        store.save_known_key("[srv.lan]:22", "ssh-ed25519", "SHA256:new", true).unwrap();
        assert_eq!(store.known_keys("[srv.lan]:22"), vec![key(Some("ssh-ed25519"), "SHA256:new")]);
        assert_eq!(store.known_keys("[srv.lan]:2222"), vec![key(None, "SHA256:other")], "another port is another server");
        assert!(store.known_keys("[srv]:22").is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
