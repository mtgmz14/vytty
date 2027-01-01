//! Encrypted credential vault (vault.json, compatible with every 0.x version).
//! Every secret is sealed with AES-256-GCM using a key derived with scrypt
//! (N=2^15, r=8, p=1) from the master password. The master password itself is
//! never stored: a known plaintext ("check") sealed with the key verifies it.
//! Entries have "v": 2 and are bound to their id, so one cannot stand in for
//! another; entries of versions before 0.20 (no "v") are sealed again when the
//! vault is unlocked.
//!
//! The data folder may be shared (a USB stick, a synced folder), so two things
//! live outside it, per user and computer (`Marks`): that the vault has a
//! master password, and that its entries are bound. A vault that has lost
//! either was not changed by Vytty on this computer, and the user is told.
//! The folder may also be in use on another computer: every change is made to
//! what is in the file at that moment.
//! "none" mode derives the key from a built-in constant so the vault stays
//! portable without a master password - that is obfuscation, not security,
//! and the UI says so.
use crate::util::{load_json, random_bytes, read_json, write_json, Loaded};
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{anyhow, bail, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use crate::remember;
use std::path::PathBuf;
use std::sync::Mutex;
use zeroize::Zeroizing;

const NO_MASTER_SECRET: &str = "vytty:portable:no-master-password";
const CHECK_PLAINTEXT: &str = "vytty-vault-ok";

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Sealed {
    pub iv: String,
    pub tag: String,
    pub data: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct VaultFile {
    pub version: u32,
    pub kdf: String,
    pub mode: String,
    pub salt: String,
    pub check: Sealed,
    pub entries: Map<String, Value>,
}

type Key = Zeroizing<[u8; 32]>;

/// What this computer knows about the vault of a data folder.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
struct Mark {
    /// It has a master password.
    #[serde(default)]
    master: bool,
    /// The salt of the vault whose entries are all bound to their ids.
    #[serde(default)]
    bound: String,
}

pub fn derive_key(password: &str, salt_b64: &str) -> Result<Key> {
    let salt = B64.decode(salt_b64)?;
    let params = scrypt::Params::new(15, 8, 1, 32).map_err(|e| anyhow!("{e}"))?;
    let mut key = Zeroizing::new([0u8; 32]);
    scrypt::scrypt(password.as_bytes(), &salt, &params, key.as_mut()).map_err(|e| anyhow!("{e}"))?;
    Ok(key)
}

pub fn seal(key: &[u8; 32], plaintext: &str) -> Sealed {
    seal_as(key, plaintext, "")
}

/// `about` is authenticated too: `open_as` needs the same text.
fn seal_as(key: &[u8; 32], plaintext: &str, about: &str) -> Sealed {
    let iv: [u8; 12] = random_bytes();
    let cipher = Aes256Gcm::new_from_slice(key).expect("key length");
    let mut out = cipher.encrypt(Nonce::from_slice(&iv), Payload { msg: plaintext.as_bytes(), aad: about.as_bytes() }).expect("encryption");
    let tag = out.split_off(out.len() - 16);
    Sealed { iv: B64.encode(iv), tag: B64.encode(tag), data: B64.encode(out) }
}

pub fn open(key: &[u8; 32], b: &Sealed) -> Result<String> {
    open_as(key, b, "")
}

fn open_as(key: &[u8; 32], b: &Sealed, about: &str) -> Result<String> {
    let iv = B64.decode(&b.iv)?;
    if iv.len() != 12 {
        bail!("bad iv");
    }
    let mut data = B64.decode(&b.data)?;
    data.extend(B64.decode(&b.tag)?);
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| anyhow!("key"))?;
    let plain = cipher.decrypt(Nonce::from_slice(&iv), Payload { msg: data.as_ref(), aad: about.as_bytes() }).map_err(|_| anyhow!("decryption failed"))?;
    Ok(String::from_utf8(plain)?)
}

fn sealed_of(v: &Value) -> Option<Sealed> {
    serde_json::from_value(v.clone()).ok()
}

/// What an entry is bound to.
fn entry_label(id: &str) -> String {
    format!("vytty-vault-entry:{id}")
}

fn seal_entry(key: &[u8; 32], id: &str, plaintext: &str) -> Result<Value> {
    let mut v = serde_json::to_value(seal_as(key, plaintext, &entry_label(id)))?;
    v["v"] = json!(2);
    Ok(v)
}

fn is_bound(entry: &Value) -> bool {
    entry.get("v").and_then(|v| v.as_u64()).unwrap_or(1) >= 2
}

/// `unbound`: entries from before 0.20 are fine as well.
fn open_entry(key: &[u8; 32], id: &str, entry: &Value, unbound: bool) -> Result<String> {
    let b = sealed_of(entry).ok_or_else(|| anyhow!("not a vault entry"))?;
    if is_bound(entry) {
        open_as(key, &b, &entry_label(id))
    } else if unbound {
        open(key, &b)
    } else {
        bail!("the entry was not written by this version of the vault")
    }
}

pub fn is_vault(v: &Value) -> bool {
    serde_json::from_value::<VaultFile>(v.clone()).is_ok()
}

struct Inner {
    key: Option<Key>,
    data: Option<VaultFile>,
    loaded: bool,
    /// Locked by the user: the remembered key does not open it again until the
    /// password was entered, or Vytty starts again.
    locked_by_user: bool,
}

pub struct Vault {
    file: PathBuf,
    /// Where versions before 0.20 kept the remembered key, for one computer only.
    old_remember_file: PathBuf,
    remember_file: PathBuf,
    marks_file: Option<PathBuf>,
    inner: Mutex<Inner>,
}

/// Names this user on this computer in a data folder used on several.
fn computer_id() -> String {
    use sha2::Digest;
    let user = std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_default();
    let text = format!("{}\0{user}", gethostname::gethostname().to_string_lossy()).to_lowercase();
    hex::encode(&sha2::Sha256::digest(text.as_bytes())[..6])
}

fn new_salt() -> String {
    B64.encode(random_bytes::<16>())
}

impl Vault {
    pub fn new(file: PathBuf) -> Self {
        Self::with_marks(file, None)
    }

    /// `marks_file`: outside the data folder, for this user only.
    pub fn with_marks(file: PathBuf, marks_file: Option<PathBuf>) -> Self {
        let old_remember_file = file.with_file_name("vault.remember.json");
        let remember_file = file.with_file_name(format!("vault.remember.{}.json", computer_id()));
        Vault { file, old_remember_file, remember_file, marks_file, inner: Mutex::new(Inner { key: None, data: None, loaded: false, locked_by_user: false }) }
    }

    fn mark_key(&self) -> String {
        let dir = self.file.parent().unwrap_or(&self.file);
        let text = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf()).to_string_lossy().to_string();
        if cfg!(windows) { text.to_lowercase() } else { text }
    }

    fn mark(&self) -> Mark {
        let Some(all) = self.marks_file.as_ref().and_then(|f| read_json(f)) else { return Mark::default() };
        all.get(self.mark_key()).and_then(|m| serde_json::from_value(m.clone()).ok()).unwrap_or_default()
    }

    /// Notes the state of our own vault; None: there is none any more.
    fn set_mark(&self, mark: Option<Mark>) {
        let Some(f) = &self.marks_file else { return };
        let mut all = match read_json(f) {
            Some(Value::Object(m)) => m,
            _ => Map::new(),
        };
        let key = self.mark_key();
        let new = mark.and_then(|m| serde_json::to_value(m).ok());
        if all.get(&key) == new.as_ref() {
            return;
        }
        match new {
            Some(v) => all.insert(key, v),
            None => all.remove(&key),
        };
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = write_json(f, &Value::Object(all)) {
            eprintln!("[vytty] vault mark: {e}");
        }
    }

    fn mark_vault(&self, d: &VaultFile) {
        self.set_mark(Some(Mark { master: d.mode == "master", bound: d.salt.clone() }));
    }

    /// This computer knows the vault with a master password, and now it has none.
    fn lost_master(&self, g: &Inner) -> bool {
        g.data.as_ref().is_some_and(|d| d.mode != "master") && self.mark().master
    }

    /// The remembered key for this vault, and the file it is in.
    fn remembered(&self, g: &Inner) -> Option<(remember::Stored, &PathBuf)> {
        let d = g.data.as_ref().filter(|d| d.mode == "master")?;
        [&self.remember_file, &self.old_remember_file].into_iter().find_map(|f| {
            let st: remember::Stored = read_json(f).and_then(|v| serde_json::from_value(v).ok())?;
            (st.salt == d.salt).then_some((st, f))
        })
    }

    fn forget_inner(&self) {
        for f in [&self.remember_file, &self.old_remember_file] {
            if let Some(st) = read_json(f).and_then(|v| serde_json::from_value::<remember::Stored>(v).ok()) {
                remember::forget(&st);
            }
            let _ = std::fs::remove_file(f);
        }
    }

    fn remember_inner(&self, g: &Inner) -> Result<()> {
        let (Some(d), Some(key)) = (g.data.as_ref(), g.key.as_ref()) else { bail!("Unlock the vault first") };
        if d.mode != "master" {
            bail!("The vault has no master password");
        }
        // The old entry goes only once the new one is in place.
        let old: Option<remember::Stored> = read_json(&self.remember_file).and_then(|v| serde_json::from_value(v).ok());
        let st = remember::protect(&d.salt, key)?;
        if let Err(e) = write_json(&self.remember_file, &serde_json::to_value(&st)?) {
            remember::forget(&st);
            return Err(e.into());
        }
        if let Some(old) = old.filter(|o| o.id != st.id || o.blob != st.blob) {
            remember::forget(&old);
        }
        Ok(())
    }

    /// Keeps the unlocked key protected by the OS for this user, so the next
    /// start unlocks without asking.
    pub fn remember(&self) -> Result<Value> {
        let g = self.inner.lock().unwrap();
        self.remember_inner(&g)?;
        Ok(self.status_of(&g))
    }

    pub fn forget(&self) -> Value {
        let g = self.inner.lock().unwrap();
        self.forget_inner();
        self.status_of(&g)
    }

    /// Unlocks with the remembered key. An entry this computer cannot read
    /// stays: the keyring may only be locked right now, or another computer
    /// that uses the folder wrote it.
    pub fn unlock_remembered(&self) -> Result<Value> {
        let mut g = self.inner.lock().unwrap();
        self.load(&mut g);
        if g.locked_by_user {
            bail!("The vault was locked - enter the master password");
        }
        let (st, from) = self.remembered(&g).ok_or_else(|| anyhow!("Nothing remembered"))?;
        let key = remember::unprotect(&st)?;
        if !matches!(open(&key, &g.data.as_ref().unwrap().check), Ok(t) if t == CHECK_PLAINTEXT) {
            bail!("The remembered key does not match");
        }
        self.unlocked(&mut g, key);
        // Written by an older version: from now on in this computer's own file.
        if *from == self.old_remember_file && serde_json::to_value(&st).is_ok_and(|v| write_json(&self.remember_file, &v).is_ok()) {
            let _ = std::fs::remove_file(&self.old_remember_file);
        }
        Ok(self.status_of(&g))
    }

    /// The key fits: from now on entries are bound to their ids.
    fn unlocked(&self, g: &mut Inner, key: Key) {
        g.locked_by_user = false;
        if let Some(d) = g.data.as_mut() {
            let mark = self.mark();
            if mark.bound != d.salt {
                let old: Vec<String> = d.entries.iter().filter(|(_, e)| !is_bound(e)).map(|(id, _)| id.clone()).collect();
                let mut next = d.clone();
                next.version = 2;
                for id in &old {
                    // A damaged entry stays as it is.
                    if let Some(e) = open_entry(&key, id, &d.entries[id], true).ok().and_then(|text| seal_entry(&key, id, &text).ok()) {
                        next.entries.insert(id.clone(), e);
                    }
                }
                // A folder that cannot be written: as before, and again next time.
                if old.is_empty() || self.persist(&next).is_ok() {
                    *d = next;
                    self.mark_vault(d);
                }
            } else if d.mode == "master" && !mark.master {
                self.mark_vault(d);
            }
        }
        g.key = Some(key);
    }

    fn load(&self, g: &mut Inner) {
        if !g.loaded || g.data.is_none() {
            g.data = read_json(&self.file).and_then(|v| serde_json::from_value(v).ok());
            g.loaded = true;
        }
    }

    /// What is in the file now: another computer may have changed it.
    fn refresh(&self, g: &mut Inner) -> Result<()> {
        self.load(g);
        // Not readable now: what another computer wrote would be lost.
        let now = load_json(&self.file).map_err(|e| anyhow!("{} cannot be read: {e}", self.file.display()))?;
        let Loaded::Json(now) = now else { return Ok(()) };
        let Ok(now) = serde_json::from_value::<VaultFile>(now) else { return Ok(()) };
        let same = g.data.as_ref().is_some_and(|d| d.salt == now.salt);
        let had_key = g.key.is_some();
        g.data = Some(now);
        if !same && had_key {
            g.key = None;
            bail!("The master password was changed on another computer - unlock the vault again");
        }
        Ok(())
    }

    /// Entries from before 0.20 count until this computer has bound them all.
    fn takes_unbound(&self, d: &VaultFile) -> bool {
        self.mark().bound != d.salt
    }

    fn persist(&self, data: &VaultFile) -> Result<()> {
        let v = serde_json::to_value(data)?;
        write_json(&self.file, &v)?;
        // The copy of the last start must not open with a password that is not
        // used any more, or without one.
        let bak = crate::store::backup_of(&self.file);
        if bak.exists() && read_json(&bak).is_none_or(|b| b.get("salt") != v.get("salt")) {
            write_json(&bak, &v)?;
        }
        Ok(())
    }

    fn status_of(&self, g: &Inner) -> Value {
        json!({
            "remembered": self.remembered(g).is_some(),
            "canRemember": remember::supported(),
            "exists": g.data.is_some(),
            "mode": g.data.as_ref().map(|d| json!(d.mode)).unwrap_or(Value::Null),
            "unlocked": g.key.is_some(),
            "lockedByUser": g.locked_by_user,
            "lostMaster": self.lost_master(g),
            "count": g.data.as_ref().map(|d| d.entries.len()).unwrap_or(0),
        })
    }

    pub fn status(&self) -> Value {
        let mut g = self.inner.lock().unwrap();
        self.load(&mut g);
        self.status_of(&g)
    }

    pub fn is_unlocked(&self) -> bool {
        self.inner.lock().unwrap().key.is_some()
    }

    fn fresh(password: &str, entries: Map<String, Value>) -> Result<(VaultFile, Key)> {
        let mode = if password.is_empty() { "none" } else { "master" };
        let salt = new_salt();
        let key = derive_key(if password.is_empty() { NO_MASTER_SECRET } else { password }, &salt)?;
        let check = seal(&key, CHECK_PLAINTEXT);
        Ok((VaultFile { version: 2, kdf: "scrypt".into(), mode: mode.into(), salt, check, entries }, key))
    }

    pub fn create(&self, password: &str) -> Result<Value> {
        let mut g = self.inner.lock().unwrap();
        let (data, key) = Self::fresh(password, Map::new())?;
        self.persist(&data)?;
        self.forget_inner();
        self.mark_vault(&data);
        g.data = Some(data);
        g.loaded = true;
        g.locked_by_user = false;
        g.key = Some(key);
        Ok(self.status_of(&g))
    }

    /// The user goes on with a vault that has lost its master password.
    pub fn accept_no_master(&self) -> Result<Value> {
        let mut g = self.inner.lock().unwrap();
        self.load(&mut g);
        if g.data.as_ref().is_none_or(|d| d.mode == "master") {
            bail!("The vault has a master password");
        }
        self.set_mark(None);
        self.unlock_inner(&mut g, "")?;
        Ok(self.status_of(&g))
    }

    fn unlock_inner(&self, g: &mut Inner, password: &str) -> Result<()> {
        self.load(g);
        if g.key.is_none() {
            // The latest state, e.g. with the master password another computer set.
            let _ = self.refresh(g);
        }
        if self.lost_master(g) {
            bail!("The vault in this folder has no master password any more");
        }
        let d = g.data.as_ref().ok_or_else(|| anyhow!("Vault does not exist"))?;
        let key = derive_key(if d.mode == "none" { NO_MASTER_SECRET } else { password }, &d.salt)?;
        match open(&key, &d.check) {
            Ok(t) if t == CHECK_PLAINTEXT => {
                self.unlocked(g, key);
                Ok(())
            }
            _ => bail!("Wrong master password"),
        }
    }

    pub fn unlock(&self, password: &str) -> Result<Value> {
        let mut g = self.inner.lock().unwrap();
        self.unlock_inner(&mut g, password)?;
        Ok(self.status_of(&g))
    }

    pub fn lock(&self) -> Value {
        let mut g = self.inner.lock().unwrap();
        g.key = None;
        g.locked_by_user = true;
        self.status_of(&g)
    }

    /// The secret stored for `id` ({} when there is none). Fails while locked.
    pub fn get(&self, id: &str) -> Result<Map<String, Value>> {
        let mut g = self.inner.lock().unwrap();
        self.load(&mut g);
        let key = g.key.clone().ok_or_else(|| anyhow!("Vault is locked"))?;
        let Some((entry, unbound)) = g.data.as_ref().and_then(|d| d.entries.get(id).map(|e| (e.clone(), self.takes_unbound(d)))) else {
            return Ok(Map::new());
        };
        match serde_json::from_str::<Value>(&open_entry(&key, id, &entry, unbound)?)? {
            Value::Object(m) => Ok(m),
            _ => Ok(Map::new()),
        }
    }

    /// Stores `secret` for `id`; empty values are dropped, an empty secret removes the entry.
    pub fn set(&self, id: &str, secret: &Map<String, Value>) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        self.refresh(&mut g)?;
        let key = g.key.clone().ok_or_else(|| anyhow!("Vault is locked"))?;
        let mut clean = Map::new();
        for (k, v) in secret {
            if crate::util::truthy(Some(v)) {
                clean.insert(k.clone(), v.clone());
            }
        }
        let mut next = g.data.clone().ok_or_else(|| anyhow!("Vault does not exist"))?;
        if clean.is_empty() {
            next.entries.remove(id);
        } else {
            next.entries.insert(id.to_string(), seal_entry(&key, id, &Value::Object(clean).to_string())?);
        }
        self.persist(&next)?;
        g.data = Some(next);
        Ok(())
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        // The entry goes also when the vault is locked.
        let _ = self.refresh(&mut g);
        let Some(mut next) = g.data.clone() else { return Ok(()) };
        if next.entries.remove(id).is_some() {
            self.persist(&next)?;
            g.data = Some(next);
        }
        Ok(())
    }

    /// Re-encrypts every entry under a new key. An empty new password switches
    /// to "none" mode. Damaged entries cannot be kept: their ids are in "lost".
    pub fn change_master(&self, old_password: &str, new_password: &str) -> Result<Value> {
        {
            let mut g = self.inner.lock().unwrap();
            self.load(&mut g);
            if g.data.is_none() {
                drop(g);
                return self.create(new_password);
            }
        }
        let mut g = self.inner.lock().unwrap();
        self.refresh(&mut g)?;
        self.unlock_inner(&mut g, old_password)?;
        let key = g.key.clone().unwrap();
        let old = g.data.clone().unwrap();
        let unbound = self.takes_unbound(&old);
        let mut lost = vec![];
        let (mut data, new_key) = Self::fresh(new_password, Map::new())?;
        for (id, e) in &old.entries {
            match open_entry(&key, id, e, unbound) {
                Ok(text) => {
                    data.entries.insert(id.clone(), seal_entry(&new_key, id, &text)?);
                }
                Err(_) => lost.push(id.clone()),
            }
        }
        let was_remembered = self.remembered(&g).is_some();
        self.persist(&data)?;
        self.mark_vault(&data);
        g.data = Some(data);
        g.key = Some(new_key);
        self.forget_inner();
        if was_remembered && !new_password.is_empty() {
            let _ = self.remember_inner(&g);
        }
        let mut st = self.status_of(&g);
        st["lost"] = json!(lost);
        Ok(st)
    }

    /// Drops the vault entirely (forgotten master password).
    pub fn reset(&self) -> Value {
        let mut g = self.inner.lock().unwrap();
        self.forget_inner();
        self.set_mark(None);
        let _ = std::fs::remove_file(&self.file);
        let _ = std::fs::remove_file(crate::store::backup_of(&self.file));
        g.data = None;
        g.key = None;
        g.locked_by_user = false;
        g.loaded = true;
        self.status_of(&g)
    }

    /// Secrets of `ids`, encrypted with an export password: { salt, box }.
    pub fn export_secrets(&self, ids: &[String], export_password: &str) -> Result<Value> {
        let mut out = Map::new();
        for id in ids {
            let s = self.get(id)?;
            if !s.is_empty() {
                out.insert(id.clone(), Value::Object(s));
            }
        }
        let salt = new_salt();
        let key = derive_key(export_password, &salt)?;
        Ok(json!({ "salt": salt, "box": seal(&key, &Value::Object(out).to_string()) }))
    }

    /// Imports an export blob; `id_map` maps the exported ids to the new ones.
    /// The secrets in an export file; an error when the password is not the right one.
    pub fn open_export(blob: &Value, export_password: &str) -> Result<Map<String, Value>> {
        let salt = blob.get("salt").and_then(|v| v.as_str()).ok_or_else(|| anyhow!("Wrong export password"))?;
        let key = derive_key(export_password, salt)?;
        let b = blob.get("box").and_then(sealed_of).ok_or_else(|| anyhow!("Wrong export password"))?;
        open(&key, &b).ok().and_then(|t| serde_json::from_str(&t).ok()).ok_or_else(|| anyhow!("Wrong export password"))
    }

    pub fn import_secrets(&self, blob: &Value, export_password: &str, id_map: &Map<String, Value>) -> Result<()> {
        if !self.is_unlocked() {
            bail!("Vault is locked");
        }
        for (old_id, secret) in Self::open_export(blob, export_password)? {
            if let (Some(new_id), Value::Object(sec)) = (id_map.get(&old_id).and_then(|v| v.as_str()), secret) {
                self.set(new_id, &sec)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_vault() -> (Vault, PathBuf) {
        let dir = std::env::temp_dir().join(format!("vytty-vault-{}", crate::util::uid()));
        std::fs::create_dir_all(&dir).unwrap();
        (Vault::new(dir.join("vault.json")), dir)
    }

    fn sec(pairs: &[(&str, &str)]) -> Map<String, Value> {
        pairs.iter().map(|(k, v)| (k.to_string(), json!(v))).collect()
    }

    #[test]
    fn lifecycle_change_master_export_import() {
        let (v, dir) = tmp_vault();
        assert_eq!(v.status()["exists"], json!(false));
        v.create("correct horse").unwrap();
        // "-" and " " never occur in base64, so these cannot show up by chance in the ciphertext.
        v.set("s1", &sec(&[("password", "pw-1"), ("passphrase", "")])).unwrap();
        assert_eq!(v.get("s1").unwrap(), sec(&[("password", "pw-1")]), "empty values are not stored");
        let raw = std::fs::read_to_string(dir.join("vault.json")).unwrap();
        assert!(!raw.contains("pw-1") && !raw.contains("correct horse"));
        v.lock();
        assert!(v.get("s1").unwrap_err().to_string().contains("locked"));
        assert!(v.unlock("nope").unwrap_err().to_string().contains("Wrong master password"));
        v.unlock("correct horse").unwrap();
        v.change_master("correct horse", "battery staple").unwrap();
        v.lock();
        v.unlock("battery staple").unwrap();
        assert_eq!(v.get("s1").unwrap()["password"], json!("pw-1"));
        let blob = v.export_secrets(&["s1".into(), "missing".into()], "export-pw").unwrap();
        v.remove("s1").unwrap();
        assert!(v.get("s1").unwrap().is_empty());
        let map: Map<String, Value> = [("s1".to_string(), json!("s2"))].into_iter().collect();
        assert!(v.import_secrets(&blob, "bad", &map).unwrap_err().to_string().contains("Wrong export password"));
        v.import_secrets(&blob, "export-pw", &map).unwrap();
        assert_eq!(v.get("s2").unwrap()["password"], json!("pw-1"));
        v.change_master("battery staple", "").unwrap();
        assert_eq!(v.status()["mode"], json!("none"));
        // A fresh instance (next start) opens the file written above.
        let again = Vault::new(dir.join("vault.json"));
        again.unlock("").unwrap();
        assert_eq!(again.get("s2").unwrap()["password"], json!("pw-1"));
        v.reset();
        assert_eq!(v.status()["exists"], json!(false));
        assert!(!v.remember_file.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn entries_are_bound_to_their_ids() {
        let (_, dir) = tmp_vault();
        let file = dir.join("vault.json");
        let marks = Some(dir.join("config/vault-marks.json"));
        let v = Vault::with_marks(file.clone(), marks.clone());
        v.create("master-pw").unwrap();
        v.set("a", &sec(&[("password", "pw-a")])).unwrap();
        v.set("b", &sec(&[("password", "pw-b")])).unwrap();
        let swap = |f: &dyn Fn(&mut Value)| {
            let mut raw = read_json(&file).unwrap();
            f(&mut raw);
            write_json(&file, &raw).unwrap();
        };
        // The secret of b put in the place of a.
        swap(&|raw| raw["entries"]["a"] = raw["entries"]["b"].clone());
        let next = Vault::with_marks(file.clone(), marks.clone());
        next.unlock("master-pw").unwrap();
        assert!(next.get("a").is_err());
        assert_eq!(next.get("b").unwrap()["password"], json!("pw-b"));
        // The other passwords survive a new master password, the damaged one is named.
        let st = next.change_master("master-pw", "other-pw").unwrap();
        assert_eq!(st["lost"], json!(["a"]));
        assert_eq!(next.get("b").unwrap()["password"], json!("pw-b"));

        // A vault written by an older version: read, and bound when it is unlocked.
        let key = derive_key("other-pw", next.inner.lock().unwrap().data.as_ref().unwrap().salt.as_str()).unwrap();
        let old = serde_json::to_value(seal(&key, r#"{"password":"pw-old"}"#)).unwrap();
        swap(&|raw| raw["entries"]["old"] = old.clone());
        let third = Vault::with_marks(file.clone(), Some(dir.join("other-computer.json")));
        third.unlock("other-pw").unwrap();
        assert_eq!(third.get("old").unwrap()["password"], json!("pw-old"));
        assert_eq!(read_json(&file).unwrap()["entries"]["old"]["v"], json!(2));
        // Once that is done, an unbound entry is not taken any more.
        swap(&|raw| raw["entries"]["late"] = old.clone());
        let fourth = Vault::with_marks(file.clone(), Some(dir.join("other-computer.json")));
        fourth.unlock("other-pw").unwrap();
        assert!(fourth.get("late").is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_vault_that_lost_its_master_password_is_not_opened_silently() {
        let (_, dir) = tmp_vault();
        let file = dir.join("vault.json");
        let marks = Some(dir.join("config/vault-marks.json"));
        let v = Vault::with_marks(file.clone(), marks.clone());
        v.create("master-pw").unwrap();
        // Someone else puts a vault without a master password there.
        let other = Vault::new(file.clone());
        other.create("").unwrap();
        let next = Vault::with_marks(file.clone(), marks.clone());
        assert_eq!(next.status()["lostMaster"], json!(true));
        assert!(next.unlock("").is_err());
        assert_eq!(next.status()["unlocked"], json!(false));
        next.accept_no_master().unwrap();
        assert_eq!((next.status()["unlocked"].clone(), next.status()["lostMaster"].clone()), (json!(true), json!(false)));
        // Removing it here is no surprise later.
        let (own, own_dir) = (Vault::with_marks(dir.join("x/vault.json"), marks.clone()), dir.join("x"));
        std::fs::create_dir_all(&own_dir).unwrap();
        own.create("master-pw").unwrap();
        own.change_master("master-pw", "").unwrap();
        let again = Vault::with_marks(dir.join("x/vault.json"), marks);
        assert_eq!(again.status()["lostMaster"], json!(false));
        again.unlock("").unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn two_computers_share_a_vault() {
        let (a, dir) = tmp_vault();
        a.create("master-pw").unwrap();
        a.set("s1", &sec(&[("password", "one")])).unwrap();
        let b = Vault::new(dir.join("vault.json"));
        b.unlock("master-pw").unwrap();
        // Both add an entry: neither loses the other's.
        a.set("s2", &sec(&[("password", "two")])).unwrap();
        b.set("s3", &sec(&[("password", "three")])).unwrap();
        a.set("s4", &sec(&[("password", "four")])).unwrap();
        let c = Vault::new(dir.join("vault.json"));
        c.unlock("master-pw").unwrap();
        assert_eq!(c.status()["count"], json!(4));
        // The master password changes there: here the vault has to be unlocked again.
        b.change_master("master-pw", "other-pw").unwrap();
        assert!(a.set("s5", &sec(&[("password", "five")])).unwrap_err().to_string().contains("another computer"));
        assert_eq!(a.status()["unlocked"], json!(false));
        a.unlock("other-pw").unwrap();
        a.set("s5", &sec(&[("password", "five")])).unwrap();
        assert_eq!(a.get("s3").unwrap()["password"], json!("three"));
        // A failed save does not pretend to have worked.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::write(&dir, "in the way").unwrap();
        assert!(a.set("s6", &sec(&[("password", "six")])).is_err());
        assert!(a.get("s6").unwrap().is_empty());
        let _ = std::fs::remove_file(dir);
    }

    #[test]
    fn a_vault_locked_by_the_user_stays_locked() {
        let (v, dir) = tmp_vault();
        v.create("master-pw").unwrap();
        assert_eq!(v.status()["lockedByUser"], json!(false));
        v.lock();
        assert_eq!(v.status()["lockedByUser"], json!(true));
        assert!(v.unlock_remembered().unwrap_err().to_string().contains("was locked"));
        v.unlock("master-pw").unwrap();
        assert_eq!(v.status()["lockedByUser"], json!(false));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Runs where the OS store works (Windows CI, a Linux desktop with a
    /// keyring); elsewhere `remember` must fail cleanly and change nothing.
    #[test]
    fn remember_on_this_computer() {
        let (v, dir) = tmp_vault();
        v.create("master-pw").unwrap();
        v.set("s1", &sec(&[("password", "pw-1")])).unwrap();
        let master = match v.remember() {
            Ok(st) => {
                assert_eq!(st["remembered"], json!(true));
                let raw = std::fs::read_to_string(&v.remember_file).unwrap();
                assert!(!raw.contains("master-pw"));
                // As an older version left it: taken over at the next unlock.
                std::fs::rename(&v.remember_file, &v.old_remember_file).unwrap();
                // Next start: a new instance unlocks without the password.
                let again = Vault::new(dir.join("vault.json"));
                assert_eq!(again.status()["remembered"], json!(true));
                assert_eq!(again.status()["unlocked"], json!(false));
                again.unlock_remembered().unwrap();
                assert_eq!(again.get("s1").unwrap()["password"], json!("pw-1"));
                assert!(v.remember_file.exists() && !v.old_remember_file.exists());
                // A new master password keeps it remembered (with the new key).
                again.change_master("master-pw", "other-pw").unwrap();
                let third = Vault::new(dir.join("vault.json"));
                third.unlock_remembered().unwrap();
                assert_eq!(third.get("s1").unwrap()["password"], json!("pw-1"));
                third.forget();
                assert_eq!(third.status()["remembered"], json!(false));
                assert!(Vault::new(dir.join("vault.json")).unlock_remembered().is_err());
                // The first one still has the old key: it does not write over
                // the changed vault, and goes on with the new password.
                assert!(v.change_master("master-pw", "").unwrap_err().to_string().contains("changed on another computer"));
                v.unlock("other-pw").unwrap();
                assert_eq!(v.get("s1").unwrap()["password"], json!("pw-1"));
                "other-pw"
            }
            Err(e) => {
                assert!(std::env::var_os("VYTTY_EXPECT_OS_KEYSTORE").is_none(), "OS key store failed: {e}");
                eprintln!("no OS key store here: {e}");
                assert_eq!(v.status()["remembered"], json!(false));
                assert!(!v.remember_file.exists());
                "master-pw"
            }
        };
        // A vault without master password has nothing to remember.
        v.change_master(master, "").unwrap();
        assert!(v.remember().is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
