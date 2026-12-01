//! "Remember the master password on this computer": the vault key (never the
//! password itself) protected by the operating system for the signed-in user.
//!
//! - Windows: DPAPI (CryptProtectData, current user). The protected blob sits
//!   next to vault.json, so a copied portable folder does not unlock on another
//!   computer or for another Windows account, and deleting the folder leaves
//!   nothing behind.
//! - Linux: the Secret Service (GNOME Keyring, KWallet), unlocked with the
//!   desktop login. Only a marker with the entry name is kept next to vault.json.
use anyhow::{anyhow, bail, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Stored {
    pub version: u32,
    /// Salt of the vault the key belongs to; a new vault or master password
    /// changes it, which makes an old entry invalid.
    pub salt: String,
    pub store: String,
    #[serde(default)]
    pub blob: String,
    #[serde(default)]
    pub id: String,
}

pub fn supported() -> bool {
    cfg!(any(windows, target_os = "linux"))
}

pub fn protect(salt: &str, key: &[u8; 32]) -> Result<Stored> {
    imp::protect(salt, key)
}

pub fn unprotect(s: &Stored) -> Result<Zeroizing<[u8; 32]>> {
    let raw = imp::unprotect(s)?;
    if raw.len() != 32 {
        bail!("The remembered key is damaged");
    }
    let mut k = Zeroizing::new([0u8; 32]);
    k.copy_from_slice(&raw);
    Ok(k)
}

pub fn forget(s: &Stored) {
    imp::forget(s)
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};

    const ENTROPY: &[u8] = b"vytty-vault-key";

    fn blob(b: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr() as *mut u8 }
    }

    fn take(out: CRYPT_INTEGER_BLOB) -> Zeroizing<Vec<u8>> {
        // SAFETY: DPAPI returned a LocalAlloc'ed buffer of cbData bytes.
        let v = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
        unsafe {
            std::ptr::write_bytes(out.pbData, 0, out.cbData as usize);
            let _ = LocalFree(Some(HLOCAL(out.pbData as *mut core::ffi::c_void)));
        }
        Zeroizing::new(v)
    }

    pub fn protect(salt: &str, key: &[u8; 32]) -> Result<Stored> {
        let input = blob(key);
        let entropy = blob(ENTROPY);
        let mut out = CRYPT_INTEGER_BLOB::default();
        unsafe { CryptProtectData(&input, PCWSTR::null(), Some(&entropy as *const _), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }.map_err(|e| anyhow!("Windows could not protect the key: {e}"))?;
        let data = take(out);
        Ok(Stored { version: 1, salt: salt.to_string(), store: "dpapi".into(), blob: B64.encode(&data[..]), id: String::new() })
    }

    pub fn unprotect(s: &Stored) -> Result<Zeroizing<Vec<u8>>> {
        if s.store != "dpapi" {
            bail!("Remembered on another system");
        }
        let raw = B64.decode(&s.blob)?;
        let input = blob(&raw);
        let entropy = blob(ENTROPY);
        let mut out = CRYPT_INTEGER_BLOB::default();
        unsafe { CryptUnprotectData(&input, None, Some(&entropy as *const _), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }
            .map_err(|_| anyhow!("The master password was remembered for another Windows user or computer"))?;
        Ok(take(out))
    }

    pub fn forget(_s: &Stored) {}
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;

    const SERVICE: &str = "Vytty vault";

    fn entry(id: &str) -> Result<keyring::Entry> {
        keyring::Entry::new(SERVICE, id).map_err(|e| anyhow!("{e}"))
    }

    pub fn protect(salt: &str, key: &[u8; 32]) -> Result<Stored> {
        let id = format!("vault-{}", crate::util::uid());
        let secret = Zeroizing::new(B64.encode(key));
        entry(&id)?.set_password(&secret).map_err(|e| anyhow!("The system keyring is not available ({e})"))?;
        Ok(Stored { version: 1, salt: salt.to_string(), store: "secret-service".into(), blob: String::new(), id })
    }

    pub fn unprotect(s: &Stored) -> Result<Zeroizing<Vec<u8>>> {
        if s.store != "secret-service" || s.id.is_empty() {
            bail!("Remembered on another system");
        }
        let secret = Zeroizing::new(entry(&s.id)?.get_password().map_err(|e| anyhow!("The system keyring did not return the key ({e})"))?);
        Ok(Zeroizing::new(B64.decode(secret.as_bytes())?))
    }

    pub fn forget(s: &Stored) {
        if s.store == "secret-service" && !s.id.is_empty() {
            if let Ok(e) = entry(&s.id) {
                let _ = e.delete_credential();
            }
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod imp {
    use super::*;
    pub fn protect(_salt: &str, _key: &[u8; 32]) -> Result<Stored> {
        bail!("Not supported on this system")
    }
    pub fn unprotect(_s: &Stored) -> Result<Zeroizing<Vec<u8>>> {
        bail!("Not supported on this system")
    }
    pub fn forget(_s: &Stored) {}
}
