//! Tabby (tabby.sh, formerly Terminus): config.yaml - profiles, groups and
//! the terminal settings.
//!
//! - Profiles: SSH (with jump host, forwards, key, legacy algorithms), Telnet,
//!   Serial and custom local shells; groups (nested with parentGroupId, or the
//!   plain group names of old configs) become folders. Profile defaults
//!   (profileDefaults, group defaults) are applied as Tabby does.
//! - Passwords: Tabby keeps them in its vault (AES-256-CBC, key from PBKDF2-
//!   SHA512 of the vault passphrase, stored in config.yaml) when the vault is
//!   on, otherwise in the system keychain through keytar (on Windows the
//!   Credential Manager, entries "ssh@host:port/user"). Both are read here;
//!   the vault needs its passphrase. A config that is encrypted as a whole
//!   ("encrypted: true") needs it to be read at all.
//! - Settings: the terminal options set in Tabby (font, size, cursor, colours,
//!   clipboard, bell, scrollback...) as a patch of Vytty's settings.
use super::common::{decode_text, TreeBuilder};
use crate::util::{jnum, num, s, truthy, Obj};
use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
use anyhow::{anyhow, bail, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde_json::{json, Map, Value};
use regex::Regex;
use sha2::{Digest, Sha512};
use std::collections::HashMap;
use std::sync::LazyLock;

const PBKDF_ITERATIONS: u32 = 100_000;

/// Where Tabby keeps its config.
pub fn default_path() -> Option<std::path::PathBuf> {
    if cfg!(windows) {
        std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join("tabby").join("config.yaml"))
    } else if cfg!(target_os = "macos") {
        dirs::home_dir().map(|h| h.join("Library/Application Support/tabby/config.yaml"))
    } else {
        dirs::config_dir().map(|c| c.join("tabby").join("config.yaml"))
    }
}

/// The decrypted vault: { config, secrets: [{ type, key, value }] }.
pub fn decrypt_vault(vault: &Value, passphrase: &str) -> Result<Value> {
    if num(vault.get("version")) != 1.0 {
        bail!("Unsupported Tabby vault version");
    }
    let salt = hex::decode(s(vault.get("keySalt"))).map_err(|_| anyhow!("Damaged Tabby vault"))?;
    let iv = hex::decode(s(vault.get("iv"))).map_err(|_| anyhow!("Damaged Tabby vault"))?;
    let mut data = B64.decode(s(vault.get("contents")).trim()).map_err(|_| anyhow!("Damaged Tabby vault"))?;
    if iv.len() != 16 {
        bail!("Damaged Tabby vault");
    }
    let mut key = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<Sha512>(passphrase.as_bytes(), &salt, PBKDF_ITERATIONS, &mut key);
    let plain = cbc::Decryptor::<aes::Aes256>::new_from_slices(&key, &iv)
        .map_err(|_| anyhow!("Damaged Tabby vault"))?
        .decrypt_padded_mut::<Pkcs7>(&mut data)
        .map_err(|_| anyhow!("Wrong Tabby vault passphrase"))?;
    serde_json::from_slice(plain).map_err(|_| anyhow!("Wrong Tabby vault passphrase"))
}

/// For tests: the vault as Tabby writes it.
pub fn encrypt_vault(content: &Value, passphrase: &str) -> Value {
    use aes::cipher::BlockEncryptMut;
    let salt: [u8; 8] = crate::util::random_bytes();
    let iv: [u8; 16] = crate::util::random_bytes();
    let mut key = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<Sha512>(passphrase.as_bytes(), &salt, PBKDF_ITERATIONS, &mut key);
    let enc = cbc::Encryptor::<aes::Aes256>::new_from_slices(&key, &iv).unwrap().encrypt_padded_vec_mut::<Pkcs7>(content.to_string().as_bytes());
    json!({ "version": 1, "contents": B64.encode(enc), "keySalt": hex::encode(salt), "iv": hex::encode(iv) })
}

/// Objects merged the way Tabby layers profile defaults (later wins).
fn merge(base: &Value, over: &Value) -> Value {
    match (base, over) {
        (Value::Object(b), Value::Object(o)) => {
            let mut out = b.clone();
            for (k, v) in o {
                let m = match b.get(k) {
                    Some(bv) => merge(bv, v),
                    None => v.clone(),
                };
                out.insert(k.clone(), m);
            }
            Value::Object(out)
        }
        (_, Value::Null) => base.clone(),
        _ => over.clone(),
    }
}

struct Group {
    name: String,
    parent: Option<String>,
    defaults: Value,
}

/// Folder names from the top group down to `id` (guarded against loops).
fn group_chain<'a>(groups: &'a HashMap<String, Group>, id: &str) -> Vec<&'a Group> {
    let mut out = vec![];
    let mut cur = Some(id.to_string());
    while let Some(c) = cur {
        let Some(g) = groups.get(&c) else { break };
        if out.len() > 32 {
            break;
        }
        out.push(g);
        cur = g.parent.clone();
    }
    out.reverse();
    out
}

/// Secrets Tabby keeps outside config.yaml (the system keychain).
pub trait Keychain {
    fn get(&self, service: &str, account: &str) -> Option<String>;
}

pub struct NoKeychain;
impl Keychain for NoKeychain {
    fn get(&self, _: &str, _: &str) -> Option<String> {
        None
    }
}

/// keytar on Windows: a generic credential named "service/account" holding UTF-8.
#[cfg(windows)]
pub struct SystemKeychain;
#[cfg(windows)]
impl Keychain for SystemKeychain {
    fn get(&self, service: &str, account: &str) -> Option<String> {
        use windows::core::PCWSTR;
        use windows::Win32::Security::Credentials::{CredFree, CredReadW, CREDENTIALW, CRED_TYPE_GENERIC};
        let target: Vec<u16> = format!("{service}/{account}").encode_utf16().chain(std::iter::once(0)).collect();
        let mut cred: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: the target is NUL-terminated; a returned credential is freed with CredFree.
        unsafe {
            CredReadW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None, &mut cred).ok()?;
            let c = &*cred;
            let v = if c.CredentialBlob.is_null() { vec![] } else { std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec() };
            CredFree(cred as *const core::ffi::c_void);
            String::from_utf8(v).ok().filter(|p| !p.is_empty())
        }
    }
}
#[cfg(not(windows))]
pub use NoKeychain as SystemKeychain;

/// Local path of a Tabby private key reference ("file://C:\..." or "file:///home/...").
fn key_file(r: &str) -> Option<String> {
    let p = r.strip_prefix("file://")?;
    let p = if p.len() > 3 && p.starts_with('/') && p.as_bytes()[2] == b':' { &p[1..] } else { p };
    Some(percent_encoding::percent_decode_str(p).decode_utf8_lossy().to_string())
}

fn is_legacy(algorithms: Option<&Value>) -> bool {
    let Some(Value::Object(a)) = algorithms else { return false };
    a.values().filter_map(|v| v.as_array()).flatten().filter_map(|x| x.as_str()).any(|x| {
        let x = x.to_lowercase();
        x.contains("sha1") || x.contains("group1-") || x.ends_with("-cbc") || x.contains("3des") || x == "ssh-dss"
    })
}

fn shell_join(args: &[Value]) -> String {
    args.iter()
        .filter_map(|a| a.as_str())
        .map(|a| if a.is_empty() || a.contains([' ', '"', '\'']) { format!("\"{}\"", a.replace('"', "\\\"")) } else { a.to_string() })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The terminal settings Tabby has set, as a patch of Vytty's settings, and
/// a readable list of what it changes.
fn settings_patch(cfg: &Value) -> (Map<String, Value>, Vec<String>) {
    let mut p = Map::new();
    let mut list = vec![];
    let t = cfg.get("terminal").cloned().unwrap_or(Value::Null);
    let font = s(t.get("font"));
    if !font.is_empty() {
        let fallback = s(t.get("fallbackFont"));
        let q = |f: &str| if f.contains(',') || f.contains('\'') { f.to_string() } else { format!("'{f}'") };
        let family = if fallback.is_empty() { format!("{}, monospace", q(&font)) } else { format!("{}, {}, monospace", q(&font), q(&fallback)) };
        p.insert("fontFamily".into(), json!(family));
        list.push(format!("Font: {font}"));
    }
    if let Some(n) = t.get("fontSize").and_then(|v| v.as_f64()).filter(|n| (6.0..=48.0).contains(n)) {
        p.insert("fontSize".into(), jnum(n));
        list.push(format!("Font size: {n}"));
    }
    if let Some(c) = t.get("cursor").and_then(|v| v.as_str()) {
        let v = match c {
            "beam" => "bar",
            "underline" => "underline",
            _ => "block",
        };
        p.insert("cursorStyle".into(), json!(v));
        list.push(format!("Cursor: {v}"));
    }
    if let Some(b) = t.get("cursorBlink").and_then(|v| v.as_bool()) {
        p.insert("cursorBlink".into(), json!(b));
        list.push(format!("Cursor blink: {}", if b { "on" } else { "off" }));
    }
    if let Some(b) = t.get("copyOnSelect").and_then(|v| v.as_bool()) {
        p.insert("copyOnSelect".into(), json!(b));
        list.push(format!("Copy on select: {}", if b { "on" } else { "off" }));
    }
    if let Some(r) = t.get("rightClick").and_then(|v| v.as_str()) {
        let v = match r {
            "menu" => "menu",
            "off" => "none",
            "clipboard" => "smart", // copy a selection, else paste
            _ => "paste",
        };
        p.insert("rightClick".into(), json!(v));
        list.push(format!("Right click: {v}"));
    }
    if let Some(b) = t.get("pasteOnMiddleClick").and_then(|v| v.as_bool()) {
        p.insert("middleClick".into(), json!(if b { "paste" } else { "none" }));
        list.push(format!("Middle click paste: {}", if b { "on" } else { "off" }));
    }
    if let Some(b) = t.get("bell").and_then(|v| v.as_str()) {
        let v = match b {
            "visual" => "visual",
            "audible" => "sound",
            _ => "none",
        };
        p.insert("bell".into(), json!(v));
        list.push(format!("Bell: {v}"));
    }
    if let Some(n) = t.get("scrollbackLines").and_then(|v| v.as_f64()).filter(|n| *n >= 100.0) {
        p.insert("scrollback".into(), jnum(n.min(200_000.0)));
        list.push(format!("Scrollback: {n} lines"));
    }
    if let Some(b) = t.get("warnOnMultilinePaste").and_then(|v| v.as_bool()) {
        p.insert("confirmMultilinePaste".into(), json!(b));
        list.push(format!("Confirm multi-line paste: {}", if b { "on" } else { "off" }));
    }
    if let Some(w) = t.get("wordSeparator").and_then(|v| v.as_str()).filter(|w| !w.is_empty()) {
        p.insert("wordSeparator".into(), json!(w));
        list.push("Word separators".into());
    }
    if let Some(theme) = t.get("colorScheme").and_then(color_theme) {
        list.push(format!("Colours: {}", s(theme.get("name"))));
        p.insert("customTheme".into(), theme);
        p.insert("theme".into(), json!("custom"));
    }
    (p, list)
}

fn hex_rgb(c: &str) -> Option<(f64, f64, f64)> {
    let h = c.trim().trim_start_matches('#');
    let h = if h.len() == 3 { h.chars().flat_map(|c| [c, c]).collect::<String>() } else { h.chars().take(6).collect() };
    if h.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(&h, 16).ok()?;
    Some((((v >> 16) & 255) as f64, ((v >> 8) & 255) as f64, (v & 255) as f64))
}

/// A colour and nothing else: it ends up in the styles of the window.
fn color(v: &Value) -> Option<String> {
    static COLOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(#([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})|rgba?\([0-9.,% ]+\))$").unwrap());
    v.as_str().map(str::trim).filter(|c| COLOR.is_match(c)).map(String::from)
}

/// `a` moved towards `b` by `t` (0..1), as #rrggbb.
fn mix(a: &str, b: &str, t: f64) -> String {
    let (Some(x), Some(y)) = (hex_rgb(a), hex_rgb(b)) else { return a.to_string() };
    let m = |p: f64, q: f64| (p + (q - p) * t).round().clamp(0.0, 255.0) as u8;
    format!("#{:02x}{:02x}{:02x}", m(x.0, y.0), m(x.1, y.1), m(x.2, y.2))
}

/// A Tabby colour scheme ({ name, foreground, background, cursor, colors[16] })
/// as a Vytty theme: the terminal palette as it is, the window colours derived from it.
fn color_theme(cs: &Value) -> Option<Value> {
    let colors: Vec<String> = cs.get("colors")?.as_array()?.iter().map_while(color).collect();
    if colors.len() < 16 {
        return None;
    }
    let of = |k: &str| cs.get(k).and_then(color);
    let bg = of("background")?;
    let fg = of("foreground")?;
    let (r, g, b) = hex_rgb(&bg)?;
    hex_rgb(&fg)?;
    let dark = 0.2126 * r + 0.7152 * g + 0.0722 * b < 128.0;
    let cursor = of("cursor").unwrap_or_else(|| fg.clone());
    let selection = of("selection").unwrap_or_else(|| format!("{}55", mix(&bg, &fg, 0.35)));
    let names = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white", "brightBlack", "brightRed", "brightGreen", "brightYellow", "brightBlue", "brightMagenta", "brightCyan", "brightWhite"];
    let mut term = Map::new();
    term.insert("background".into(), json!(bg));
    term.insert("foreground".into(), json!(fg));
    term.insert("cursor".into(), json!(cursor));
    term.insert("cursorAccent".into(), json!(bg));
    term.insert("selectionBackground".into(), json!(selection));
    for (n, c) in names.iter().zip(&colors) {
        term.insert((*n).into(), json!(c));
    }
    let ui = json!({
        "bg": bg, "panel": mix(&bg, &fg, 0.04), "surface": mix(&bg, &fg, 0.08), "border": mix(&bg, &fg, 0.16),
        "text": fg, "muted": mix(&fg, &bg, 0.45), "accent": colors[if dark { 12 } else { 4 }], "accentText": bg,
        "danger": colors[1], "ok": colors[2], "warn": colors[3],
    });
    let name = Some(s(cs.get("name"))).filter(|n| !n.is_empty()).unwrap_or_else(|| "Tabby".into());
    Some(json!({ "name": name, "dark": dark, "ui": ui, "term": Value::Object(term) }))
}

pub fn parse(data: &[u8], password: Option<&str>) -> Result<Obj> {
    parse_with(data, password, &SystemKeychain)
}

pub fn parse_with(data: &[u8], password: Option<&str>, keychain: &dyn Keychain) -> Result<Obj> {
    let text = decode_text(data);
    let mut cfg: Value = serde_yaml_ng::from_str(&text).map_err(|e| anyhow!("Not a Tabby config.yaml ({e})"))?;
    if !cfg.is_object() || !["profiles", "groups", "terminal", "version", "vault", "encrypted", "ssh"].iter().any(|k| cfg.get(*k).is_some()) {
        bail!("Not a Tabby config.yaml");
    }
    let given = password.filter(|p| !p.is_empty());
    let vault_store = cfg.get("vault").filter(|v| v.is_object()).cloned();
    let encrypted = truthy(cfg.get("encrypted"));
    let mut secrets: Vec<Value> = vec![];
    let mut vault_open = false;
    if let Some(v) = &vault_store {
        match given {
            Some(pw) => {
                let opened = decrypt_vault(v, pw)?;
                secrets = opened.get("secrets").and_then(|x| x.as_array()).cloned().unwrap_or_default();
                if encrypted {
                    cfg = opened.get("config").cloned().filter(|c| c.is_object()).unwrap_or(json!({}));
                }
                vault_open = true;
            }
            None if encrypted => {
                // Nothing readable without the passphrase.
                let mut res = TreeBuilder::new(Some("Tabby")).result();
                res.insert("protected".into(), json!(true));
                res.insert("encrypted".into(), json!(true));
                return Ok(res);
            }
            None => {}
        }
    }
    let secret_of = |kind: &str, pred: &dyn Fn(&Value) -> bool| -> Option<String> {
        secrets.iter().find(|x| s(x.get("type")) == kind && x.get("key").is_some_and(pred)).map(|x| s(x.get("value"))).filter(|v| !v.is_empty())
    };

    let mut groups: HashMap<String, Group> = HashMap::new();
    for g in cfg.get("groups").and_then(|g| g.as_array()).into_iter().flatten() {
        let id = s(g.get("id"));
        if !id.is_empty() {
            groups.insert(id, Group { name: s(g.get("name")), parent: Some(s(g.get("parentGroupId"))).filter(|p| !p.is_empty()), defaults: g.get("defaults").cloned().unwrap_or(Value::Null) });
        }
    }
    let defaults = cfg.get("profileDefaults").cloned().unwrap_or(Value::Null);
    // Before config version 5 a profile's group was its name, later the id of
    // a group (a profile whose group was deleted shows up without one).
    let group_names = num(cfg.get("version")) < 5.0;

    // Profiles of very old configs (before profiles existed) are read too.
    let mut profiles: Vec<Value> = cfg.get("profiles").and_then(|p| p.as_array()).cloned().unwrap_or_default();
    for (kind, list) in [("ssh", "ssh"), ("serial", "serial")] {
        for c in cfg.get(list).and_then(|x| x.get("connections")).and_then(|x| x.as_array()).into_iter().flatten() {
            profiles.push(json!({ "id": format!("{kind}:legacy:{}", s(c.get("name"))), "type": kind, "name": s(c.get("name")), "group": s(c.get("group")), "options": c }));
        }
    }

    let mut tree = TreeBuilder::new(Some("Tabby"));
    let mut ids: HashMap<String, String> = HashMap::new(); // Tabby profile id -> session id
    let mut jumps: Vec<(String, String)> = vec![]; // session id -> Tabby jump profile id
    let mut passwords = 0u64;
    let mut notes_out: Vec<String> = vec![];
    for p in &profiles {
        if truthy(p.get("isBuiltin")) || truthy(p.get("isTemplate")) {
            continue;
        }
        let kind = s(p.get("type"));
        let gid = s(p.get("group"));
        let chain = if groups.contains_key(&gid) { group_chain(&groups, &gid) } else { vec![] };
        let mut segments: Vec<String> = chain.iter().map(|g| g.name.clone()).collect();
        if chain.is_empty() && group_names && !gid.trim().is_empty() {
            segments.push(gid.trim().to_string());
        }
        // Tabby's own defaults (it saves only what differs from them),
        // profileDefaults[type], then each group's defaults[type], then the profile.
        let builtin = match kind.as_str() {
            "ssh" => json!({ "port": 22, "user": "root" }),
            "telnet" => json!({ "port": 23 }),
            _ => json!({}),
        };
        let mut opts = merge(&builtin, defaults.get(&kind).and_then(|d| d.get("options")).unwrap_or(&Value::Null));
        for g in &chain {
            if let Some(o) = g.defaults.get(&kind).and_then(|d| d.get("options")) {
                opts = merge(&opts, o);
            }
        }
        opts = merge(&opts, p.get("options").unwrap_or(&Value::Null));
        let o = |k: &str| s(opts.get(k));
        let name = s(p.get("name"));
        let folder = tree.folder(&segments);
        let mut sess = Obj::new();
        sess.insert("folderId".into(), folder.map(Value::String).unwrap_or(Value::Null));
        let label;
        match kind.as_str() {
            "ssh" => {
                let host = o("host").trim().to_string();
                if host.is_empty() {
                    tree.skip("SSH (no host)");
                    continue;
                }
                let port = num(opts.get("port"));
                let user = o("user");
                label = "SSH";
                sess.insert("protocol".into(), json!("ssh"));
                sess.insert("name".into(), json!(if name.is_empty() { host.clone() } else { name.clone() }));
                sess.insert("host".into(), json!(host));
                sess.insert("port".into(), jnum(if port > 0.0 { port } else { 22.0 }));
                sess.insert("username".into(), json!(user));
                if is_legacy(opts.get("algorithms")) {
                    sess.insert("legacyAlgorithms".into(), json!(true));
                }
                if o("auth") == "agent" {
                    sess.insert("useAgent".into(), json!(true));
                }
                let keys: Vec<String> = opts.get("privateKeys").and_then(|k| k.as_array()).into_iter().flatten().filter_map(|k| k.as_str().map(String::from)).collect();
                let mut key_text: Option<String> = None;
                let mut key_in_vault = false;
                if let Some(k) = keys.first() {
                    if let Some(path) = key_file(k) {
                        key_text = std::fs::read_to_string(&path).ok();
                        sess.insert("keyPath".into(), json!(path));
                    } else if let Some(id) = k.strip_prefix("vault://") {
                        match secret_of("file", &|key| s(key.get("id")) == id) {
                            // Kept encrypted in Vytty's vault, as in Tabby's.
                            Some(b64) => {
                                key_text = B64.decode(b64.trim()).ok().and_then(|b| String::from_utf8(b).ok());
                                key_in_vault = key_text.is_some();
                            }
                            None => notes_out.push(format!("{name}: the private key is in Tabby's vault")),
                        }
                    }
                }
                let mut fw = vec![];
                for f in opts.get("forwardedPorts").and_then(|f| f.as_array()).into_iter().flatten() {
                    let t = match s(f.get("type")).as_str() {
                        "Local" => "L",
                        "Dynamic" => "D",
                        _ => {
                            notes_out.push(format!("{name}: remote port forwards are not supported"));
                            continue;
                        }
                    };
                    fw.push(json!({ "type": t, "listenHost": s(f.get("host")), "listenPort": jnum(num(f.get("port"))), "destHost": s(f.get("targetAddress")), "destPort": jnum(num(f.get("targetPort"))) }));
                }
                if !fw.is_empty() {
                    sess.insert("forwards".into(), Value::Array(fw));
                }
                let scripts: Vec<String> = opts.get("scripts").and_then(|x| x.as_array()).into_iter().flatten().map(|sc| format!("expect \"{}\" → send \"{}\"", s(sc.get("expect")), s(sc.get("send")))).collect();
                if !scripts.is_empty() {
                    sess.insert("notes".into(), json!(format!("Tabby login scripts:\n{}", scripts.join("\n"))));
                }
                let jump = o("jumpHost");
                let id = tree.add(sess, label);
                if !jump.is_empty() {
                    jumps.push((id.clone(), jump));
                }
                ids.insert(s(p.get("id")), id.clone());
                // The password: in the profile, in the vault, or in the system keychain.
                let host_s = o("host");
                // Tabby fills in port 22 when the profile has none.
                let port_eff = if port > 0.0 { port } else { 22.0 };
                let port_of = |v: Option<&Value>| match v.map(|x| num(Some(x))) { Some(n) if n > 0.0 => n, _ => 22.0 };
                let mut secret = Map::new();
                let pw = Some(o("password")).filter(|p| !p.is_empty())
                    .or_else(|| secret_of("ssh:password", &|key| s(key.get("user")) == user && s(key.get("host")) == host_s && port_of(key.get("port")) == port_eff))
                    .or_else(|| {
                        if vault_store.is_some() || user.is_empty() {
                            return None;
                        }
                        keychain.get(&format!("ssh@{host_s}:{port_eff}"), &user).or_else(|| keychain.get(&format!("ssh@{host_s}"), &user))
                    });
                if let Some(pw) = pw {
                    secret.insert("password".into(), json!(pw));
                }
                if let Some(text) = key_text {
                    if key_in_vault {
                        secret.insert("privateKey".into(), json!(text));
                    }
                    let hash = hex::encode(Sha512::digest(text.as_bytes()));
                    let pass = secret_of("ssh:key-passphrase", &|key| s(key.get("hash")) == hash)
                        .or_else(|| if vault_store.is_none() { keychain.get(&format!("ssh-private-key:{hash}"), "user") } else { None });
                    if let Some(pp) = pass {
                        secret.insert("passphrase".into(), json!(pp));
                    }
                }
                if !secret.is_empty() {
                    passwords += 1;
                    tree.secrets.insert(id, Value::Object(secret));
                }
                continue;
            }
            "telnet" => {
                let host = o("host").trim().to_string();
                if host.is_empty() {
                    tree.skip("Telnet (no host)");
                    continue;
                }
                let port = num(opts.get("port"));
                label = "Telnet";
                sess.insert("protocol".into(), json!("telnet"));
                sess.insert("name".into(), json!(if name.is_empty() { host.clone() } else { name.clone() }));
                sess.insert("host".into(), json!(host));
                sess.insert("port".into(), jnum(if port > 0.0 { port } else { 23.0 }));
                sess.insert("autoLogin".into(), json!(true));
            }
            "serial" => {
                let port = o("port");
                if port.is_empty() {
                    tree.skip("Serial (no port)");
                    continue;
                }
                let baud = num(opts.get("baudrate"));
                let data_bits = num(opts.get("databits"));
                let stop = num(opts.get("stopbits"));
                let parity = o("parity").to_lowercase();
                label = "Serial";
                sess.insert("protocol".into(), json!("serial"));
                sess.insert("name".into(), json!(if name.is_empty() { port.clone() } else { name.clone() }));
                sess.insert("serialPath".into(), json!(port));
                sess.insert("baudRate".into(), jnum(if baud > 0.0 { baud } else { 9600.0 }));
                sess.insert("dataBits".into(), jnum(if (5.0..=8.0).contains(&data_bits) { data_bits } else { 8.0 }));
                sess.insert("stopBits".into(), jnum(if stop == 1.5 || stop == 2.0 { stop } else { 1.0 }));
                sess.insert("parity".into(), json!(if ["even", "odd", "mark", "space"].contains(&parity.as_str()) { parity } else { "none".into() }));
                sess.insert(
                    "flowControl".into(),
                    json!(if truthy(opts.get("rtscts")) { "hardware" } else if truthy(opts.get("xon")) || truthy(opts.get("xoff")) { "software" } else { "none" }),
                );
            }
            "local" => {
                let cmd = o("command");
                if cmd.is_empty() {
                    tree.skip("Local shell");
                    continue;
                }
                label = "Local shell";
                sess.insert("protocol".into(), json!("local"));
                sess.insert("name".into(), json!(if name.is_empty() { cmd.clone() } else { name.clone() }));
                sess.insert("shell".into(), json!(cmd));
                sess.insert("shellArgs".into(), json!(shell_join(opts.get("args").and_then(|a| a.as_array()).map(|v| v.as_slice()).unwrap_or(&[]))));
            }
            other => {
                tree.skip(match other {
                    "split-layout" => "Saved layout",
                    "" => "unknown",
                    o => o,
                });
                continue;
            }
        }
        let id = tree.add(sess, label);
        ids.insert(s(p.get("id")), id);
    }
    for (sid, jump) in jumps {
        if let Some(j) = ids.get(&jump).cloned() {
            if let Some(sess) = tree.session_mut(&sid) {
                sess.insert("jumpId".into(), json!(j));
            }
        }
    }
    let (patch, list) = settings_patch(&cfg);
    let mut res = tree.result();
    if let Some(Value::Object(stats)) = res.get_mut("stats") {
        stats.insert("passwords".into(), json!(passwords));
    }
    res.insert("protected".into(), json!(vault_store.is_some() && !vault_open));
    res.insert("settings".into(), Value::Object(patch));
    res.insert("settingsList".into(), json!(list));
    if let Some(Value::Array(w)) = res.get_mut("warnings") {
        w.extend(notes_out.iter().map(|n| json!(n)));
    }
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = r#"
version: 8
groups:
  - id: g1
    name: Core
  - id: g2
    name: WAW
    parentGroupId: g1
    defaults:
      ssh:
        options:
          user: netops
profileDefaults:
  ssh:
    options:
      port: 22
profiles:
  - id: ssh:jump
    type: ssh
    name: jump
    group: g1
    options:
      host: 10.0.0.1
      user: admin
      auth: agent
  - id: ssh:sw1
    type: ssh
    name: sw1
    group: g2
    options:
      host: 10.1.0.1
      port: 2222
      jumpHost: ssh:jump
      privateKeys: ['file:///home/x/.ssh/id_ed25519']
      algorithms:
        kex: [diffie-hellman-group14-sha1]
      forwardedPorts:
        - { type: Local, host: 127.0.0.1, port: 8080, targetAddress: 10.1.0.10, targetPort: 80, description: web }
        - { type: Remote, host: 0.0.0.0, port: 9000, targetAddress: localhost, targetPort: 9000, description: r }
  - id: telnet:r1
    type: telnet
    name: old-router
    group: deleted-group-id
    options: { host: 10.2.0.1 }
  - id: serial:c1
    type: serial
    name: console
    options: { port: COM3, baudrate: 115200, parity: none, rtscts: true }
  - id: local:custom:1
    type: local
    name: wsl
    options: { command: wsl.exe, args: [-d, Ubuntu 24.04] }
  - type: split-layout
    name: layout
    id: split-layout:x
terminal:
  font: Cascadia Code
  fontSize: 13
  cursor: beam
  copyOnSelect: true
  rightClick: clipboard
  bell: audible
  colorScheme:
    name: Night
    foreground: '#cacaca'
    background: '#171717'
    cursor: '#bbbbbb'
    colors: ['#000000','#ff615a','#b1e969','#ebd99c','#5da9f6','#e86aff','#82fff7','#dedacf','#313131','#f58c80','#ddf88f','#eee5b2','#a5c7ff','#ddaaff','#b7fff9','#ffffff']
"#;

    struct FakeKeychain;
    impl Keychain for FakeKeychain {
        fn get(&self, service: &str, account: &str) -> Option<String> {
            (service == "ssh@10.0.0.1:22" && account == "admin").then(|| "from-keychain".into())
        }
    }

    fn f2(r: &Obj, id: &Value) -> String {
        r["folders"].as_array().unwrap().iter().find(|x| &x["id"] == id).map(|x| s(x.get("name"))).unwrap_or_default()
    }

    fn by_name<'a>(r: &'a Obj, n: &str) -> &'a Value {
        r["sessions"].as_array().unwrap().iter().find(|s| s["name"] == n).unwrap()
    }

    #[test]
    fn profiles_groups_settings() {
        let r = parse_with(CONFIG.as_bytes(), None, &FakeKeychain).unwrap();
        assert_eq!(r["sessions"].as_array().unwrap().len(), 5);
        let sw1 = by_name(&r, "sw1");
        assert_eq!(sw1["username"], json!("netops"), "group defaults");
        assert_eq!(sw1["port"], json!(2222));
        assert_eq!(sw1["legacyAlgorithms"], json!(true));
        assert_eq!(sw1["keyPath"], json!("/home/x/.ssh/id_ed25519"));
        assert_eq!(sw1["forwards"], json!([{ "type": "L", "listenHost": "127.0.0.1", "listenPort": 8080, "destHost": "10.1.0.10", "destPort": 80 }]));
        let jump = by_name(&r, "jump");
        assert_eq!(sw1["jumpId"], jump["id"]);
        assert_eq!(jump["port"], json!(22), "profile defaults");
        assert_eq!((jump["useAgent"].clone(), sw1.get("useAgent").cloned()), (json!(true), None), "auth: agent");
        // Folders: Tabby / Core / WAW
        let folders = r["folders"].as_array().unwrap();
        let f = |id: &Value| folders.iter().find(|x| &x["id"] == id).unwrap().clone();
        let waw = f(&sw1["folderId"]);
        assert_eq!(waw["name"], json!("WAW"));
        assert_eq!(f(&waw["parentId"])["name"], json!("Core"));
        assert_eq!(f(&by_name(&r, "old-router")["folderId"])["name"], json!("Tabby"), "group that no longer exists");
        let old = parse_with(b"ssh:\n  connections:\n    - { name: old, host: 10.3.0.1, user: root, group: Lab }\n", None, &NoKeychain).unwrap();
        assert_eq!(f2(&old, &by_name(&old, "old")["folderId"]), "Lab", "group names of old configs");
        let bare = parse_with(b"version: 8\nprofiles:\n  - { id: a, type: ssh, name: n, options: { host: h } }\n", None, &NoKeychain).unwrap();
        assert_eq!((by_name(&bare, "n")["username"].clone(), by_name(&bare, "n")["port"].clone()), (json!("root"), json!(22)), "Tabby's defaults");
        let console = by_name(&r, "console");
        assert_eq!((console["serialPath"].clone(), console["baudRate"].clone(), console["flowControl"].clone()), (json!("COM3"), json!(115200), json!("hardware")));
        assert_eq!(by_name(&r, "wsl")["shellArgs"], json!("-d \"Ubuntu 24.04\""));
        assert_eq!(r["stats"]["skipped"]["Saved layout"], json!(1));
        // Keychain password (Windows Credential Manager in real life).
        assert_eq!(r["secrets"][jump["id"].as_str().unwrap()]["password"], json!("from-keychain"));
        assert_eq!(r["protected"], json!(false));
        let st = &r["settings"];
        assert_eq!(st["fontFamily"], json!("'Cascadia Code', monospace"));
        assert_eq!(st["fontSize"], json!(13));
        assert_eq!(st["cursorStyle"], json!("bar"));
        assert_eq!(st["rightClick"], json!("smart"), "Tabby's clipboard: copy a selection, else paste");
        assert_eq!(st["bell"], json!("sound"));
        assert_eq!(st["theme"], json!("custom"));
        assert_eq!(st["customTheme"]["term"]["brightBlue"], json!("#a5c7ff"));
        assert_eq!(st["customTheme"]["dark"], json!(true));
        assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("remote port forwards")));
    }

    #[test]
    fn vault_passwords_and_encrypted_config() {
        let inner: Value = serde_yaml_ng::from_str(CONFIG).unwrap();
        let secrets = json!([
            { "type": "ssh:password", "key": { "user": "admin", "host": "10.0.0.1", "port": 22 }, "value": "vault-pw" },
            { "type": "ssh:password", "key": { "user": "netops", "host": "10.1.0.1", "port": 2222 }, "value": "sw-pw" },
        ]);
        let vault = encrypt_vault(&json!({ "config": inner, "secrets": secrets }), "tabby-pass");
        // Vault on, config in clear text: sessions without the passphrase, passwords with it.
        let mut plain = inner.clone();
        plain["vault"] = vault.clone();
        let yaml = serde_yaml_ng::to_string(&plain).unwrap();
        let r = parse_with(yaml.as_bytes(), None, &FakeKeychain).unwrap();
        assert_eq!(r["protected"], json!(true));
        assert!(r["secrets"].as_object().map(|m| m.is_empty()).unwrap_or(true), "no keychain lookups while the vault is on");
        let r = parse_with(yaml.as_bytes(), Some("tabby-pass"), &NoKeychain).unwrap();
        assert_eq!(r["protected"], json!(false));
        assert_eq!(r["secrets"][by_name(&r, "sw1")["id"].as_str().unwrap()]["password"], json!("sw-pw"));
        assert!(parse_with(yaml.as_bytes(), Some("nope"), &NoKeychain).unwrap_err().to_string().contains("Wrong Tabby vault passphrase"));
        // Whole config encrypted.
        let enc = serde_yaml_ng::to_string(&json!({ "encrypted": true, "vault": vault })).unwrap();
        let r = parse_with(enc.as_bytes(), None, &NoKeychain).unwrap();
        assert_eq!((r["encrypted"].clone(), r["sessions"].as_array().unwrap().len()), (json!(true), 0));
        let r = parse_with(enc.as_bytes(), Some("tabby-pass"), &NoKeychain).unwrap();
        assert_eq!(r["sessions"].as_array().unwrap().len(), 5);
        assert_eq!(r["secrets"][by_name(&r, "jump")["id"].as_str().unwrap()]["password"], json!("vault-pw"));
        assert!(parse_with(b"just: text", None, &NoKeychain).is_err());
    }
}
