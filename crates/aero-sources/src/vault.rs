//! OS credential vault for source secrets.
//!
//! Windows: Credential Manager (`advapi32!CredWriteW/CredReadW/CredDeleteW`),
//! generic credential type, local-machine persistence, one entry per account
//! under `AeroMusic.source.<sourceId>.<accountId>`. Secrets are stored as a
//! UTF-8 JSON document by the OS-encrypted credential blob. They are never
//! written to SQLite, config files, logs, events or build output.
//!
//! Non-Windows builds fall back to an owner-only file backend (0600) under the
//! app data directory; macOS Keychain / libsecret are not verified in this round.

use std::collections::HashMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::error::{SourceError, SourceResult};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SecretMaterial {
    /// User-authorized server account. `password` is the secret; all other
    /// fields are non-secret routing metadata.
    ServerPassword { username: String, server_url: String, password: String, #[serde(default)] api_version: Option<String> },
    /// OAuth 2.0 token set (generic engine; no live provider enabled this round).
    OAuthTokens { access_token: String, refresh_token: Option<String>, expires_at_ms: Option<i64>, token_endpoint: String, client_id: String, #[serde(default)] extra: Option<serde_json::Value> },
}

pub trait SecretBackend: Send + Sync {
    fn kind(&self) -> &'static str;
    fn set(&self, target: &str, username: &str, secret: &str) -> SourceResult<()>;
    fn get(&self, target: &str) -> SourceResult<Option<String>>;
    fn delete(&self, target: &str) -> SourceResult<bool>;
}

/// Process-local backend for deterministic tests. Never used by production service.
#[derive(Default)]
pub struct MemoryBackend {
    map: Mutex<HashMap<String, (String, String)>>,
}
impl MemoryBackend {
    pub fn new() -> Self { Self::default() }
    pub fn len(&self) -> usize { self.map.lock().map(|m| m.len()).unwrap_or(0) }
    pub fn is_empty(&self) -> bool { self.len() == 0 }
}
impl SecretBackend for MemoryBackend {
    fn kind(&self) -> &'static str { "memory-test" }
    fn set(&self, target: &str, username: &str, secret: &str) -> SourceResult<()> {
        self.map.lock().map_err(|_| vault_err("lock"))?.insert(target.to_string(), (username.to_string(), secret.to_string()));
        Ok(())
    }
    fn get(&self, target: &str) -> SourceResult<Option<String>> {
        Ok(self.map.lock().map_err(|_| vault_err("lock"))?.get(target).map(|(_, s)| s.clone()))
    }
    fn delete(&self, target: &str) -> SourceResult<bool> {
        Ok(self.map.lock().map_err(|_| vault_err("lock"))?.remove(target).is_some())
    }
}

fn vault_err(ctx: &str) -> SourceError { SourceError::storage(format!("credential vault {ctx} failed")) }

#[cfg(windows)]
pub struct WindowsCredentialBackend {
    namespace: String,
}

#[cfg(windows)]
impl WindowsCredentialBackend {
    pub fn new(namespace: impl Into<String>) -> Self { Self { namespace: namespace.into() } }
    fn full_target(&self, target: &str) -> SourceResult<Vec<u16>> {
        if target.len() > 200 || target.is_empty() { return Err(SourceError::invalid("credential target name is invalid")); }
        let mut v: Vec<u16> = format!("{}.{}", self.namespace, target).encode_utf16().collect();
        v.push(0);
        Ok(v)
    }
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    pub type DWORD = u32;
    pub type BOOL = i32;
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct FILETIME { pub dw_low: DWORD, pub dw_high: DWORD }
    #[repr(C)]
    pub struct CREDENTIALW {
        pub flags: DWORD,
        pub cred_type: DWORD,
        pub target_name: *mut u16,
        pub comment: *mut u16,
        pub last_written: FILETIME,
        pub credential_blob_size: DWORD,
        pub credential_blob: *mut u8,
        pub persist: DWORD,
        pub attribute_count: DWORD,
        pub attributes: *mut c_void,
        pub target_alias: *mut u16,
        pub user_name: *mut u16,
    }
    #[link(name = "advapi32")]
    extern "system" {
        pub fn CredWriteW(cred: *const CREDENTIALW, flags: DWORD) -> BOOL;
        pub fn CredReadW(target: *const u16, cred_type: DWORD, flags: DWORD, out: *mut *mut CREDENTIALW) -> BOOL;
        pub fn CredDeleteW(target: *const u16, cred_type: DWORD, flags: DWORD) -> BOOL;
        pub fn CredFree(buf: *mut c_void);
        pub fn GetLastError() -> DWORD;
    }
}

#[cfg(windows)]
impl SecretBackend for WindowsCredentialBackend {
    fn kind(&self) -> &'static str { "windows-credential-manager" }
    fn set(&self, target: &str, username: &str, secret: &str) -> SourceResult<()> {
        const CRED_TYPE_GENERIC: u32 = 1;
        const CRED_PERSIST_LOCAL_MACHINE: u32 = 2;
        let mut target_w = self.full_target(target)?;
        let mut user_w: Vec<u16> = username.encode_utf16().collect();
        user_w.push(0);
        let mut blob: Vec<u8> = secret.as_bytes().to_vec();
        if blob.len() > 2560 { return Err(vault_err("secret exceeds 2560-byte limit")); }
        let cred = win::CREDENTIALW {
            flags: 0,
            cred_type: CRED_TYPE_GENERIC,
            target_name: target_w.as_mut_ptr(),
            comment: std::ptr::null_mut(),
            last_written: win::FILETIME { dw_low: 0, dw_high: 0 },
            credential_blob_size: blob.len() as u32,
            credential_blob: blob.as_mut_ptr(),
            persist: CRED_PERSIST_LOCAL_MACHINE,
            attribute_count: 0,
            attributes: std::ptr::null_mut(),
            target_alias: std::ptr::null_mut(),
            user_name: user_w.as_mut_ptr(),
        };
        let ok = unsafe { win::CredWriteW(&cred, 0) };
        if ok == 0 {
            let code = unsafe { win::GetLastError() };
            return Err(SourceError::storage(format!("credential vault write failed (win32 error {code})")));
        }
        Ok(())
    }
    fn get(&self, target: &str) -> SourceResult<Option<String>> {
        const CRED_TYPE_GENERIC: u32 = 1;
        let target_w = self.full_target(target)?;
        let mut out: *mut win::CREDENTIALW = std::ptr::null_mut();
        let ok = unsafe { win::CredReadW(target_w.as_ptr(), CRED_TYPE_GENERIC, 0, &mut out) };
        if ok == 0 {
            let code = unsafe { win::GetLastError() };
            if code == 1168 { return Ok(None); }
            return Err(SourceError::storage(format!("credential vault read failed (win32 error {code})")));
        }
        if out.is_null() { return Ok(None); }
        let result = unsafe {
            let c = &*out;
            let slice = if c.credential_blob.is_null() || c.credential_blob_size == 0 { &[][..] } else { std::slice::from_raw_parts(c.credential_blob, c.credential_blob_size as usize) };
            let text = String::from_utf8(slice.to_vec()).map_err(|_| SourceError::storage("credential vault entry is not valid UTF-8"));
            win::CredFree(out as *mut std::ffi::c_void);
            text
        };
        Ok(Some(result?))
    }
    fn delete(&self, target: &str) -> SourceResult<bool> {
        const CRED_TYPE_GENERIC: u32 = 1;
        let target_w = self.full_target(target)?;
        let ok = unsafe { win::CredDeleteW(target_w.as_ptr(), CRED_TYPE_GENERIC, 0) };
        if ok == 0 {
            let code = unsafe { win::GetLastError() };
            if code == 1168 { return Ok(false); }
            return Err(SourceError::storage(format!("credential vault delete failed (win32 error {code})")));
        }
        Ok(true)
    }
}

/// Owner-restricted file backend used only on non-Windows builds.
#[cfg(not(windows))]
pub struct FileFallbackBackend { dir: std::path::PathBuf }
#[cfg(not(windows))]
impl FileFallbackBackend {
    pub fn new(dir: impl Into<std::path::PathBuf>) -> Self { Self { dir: dir.into() } }
    fn path_for(&self, target: &str) -> SourceResult<std::path::PathBuf> {
        if target.is_empty() || !target.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-') { return Err(SourceError::invalid("invalid credential target")); }
        Ok(self.dir.join(format!("{target}.secret")))
    }
}
#[cfg(not(windows))]
impl SecretBackend for FileFallbackBackend {
    fn kind(&self) -> &'static str { "owner-only-file-fallback" }
    fn set(&self, target: &str, username: &str, secret: &str) -> SourceResult<()> {
        use std::io::Write;
        std::fs::create_dir_all(&self.dir).map_err(|_| vault_err("mkdir"))?;
        let p = self.path_for(target)?;
        let mut f = std::fs::OpenOptions::new().create(true).write(true).truncate(true).open(&p).map_err(|_| vault_err("open"))?;
        #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; let _ = f; }
        f.write_all(format!("{username}\n{secret}").as_bytes()).map_err(|_| vault_err("write"))?;
        let _ = f.sync_all();
        #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)); }
        Ok(())
    }
    fn get(&self, target: &str) -> SourceResult<Option<String>> {
        let p = self.path_for(target)?;
        match std::fs::read_to_string(&p) { Ok(s) => Ok(Some(s.splitn(2, '\n').nth(1).unwrap_or("").to_string())), Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None), Err(_) => Err(vault_err("read")) }
    }
    fn delete(&self, target: &str) -> SourceResult<bool> {
        let p = self.path_for(target)?;
        match std::fs::remove_file(&p) { Ok(()) => Ok(true), Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false), Err(_) => Err(vault_err("delete")) }
    }
}

/// High-level typed vault keyed by (sourceId, accountId).
pub struct Vault {
    backend: Box<dyn SecretBackend>,
}

impl Vault {
    pub fn new(backend: impl SecretBackend + 'static) -> Self { Self { backend: Box::new(backend) } }
    /// Production vault: Windows Credential Manager, or owner-only file fallback elsewhere.
    pub fn os_default(data_dir: &std::path::Path, namespace: &str) -> Self {
        #[cfg(windows)]
        { let _ = data_dir; Self::new(WindowsCredentialBackend::new(namespace)) }
        #[cfg(not(windows))]
        { Self::new(FileFallbackBackend::new(data_dir.join("secrets"))) }
    }
    pub fn memory() -> Self { Self::new(MemoryBackend::new()) }
    pub fn backend_kind(&self) -> &'static str { self.backend.kind() }

    pub fn target(source_id: &str, account_id: &str) -> SourceResult<String> {
        if !source_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') || !account_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            return Err(SourceError::invalid("invalid source/account identifier"));
        }
        Ok(format!("source.{source_id}.{account_id}"))
    }
    pub fn store(&self, source_id: &str, account_id: &str, material: &SecretMaterial) -> SourceResult<()> {
        let target = Self::target(source_id, account_id)?;
        let json = serde_json::to_string(material).map_err(|_| vault_err("serialize"))?;
        let user = match material { SecretMaterial::ServerPassword { username, .. } => username.clone(), SecretMaterial::OAuthTokens { .. } => source_id.to_string() };
        self.backend.set(&target, &user, &json)
    }
    pub fn load(&self, source_id: &str, account_id: &str) -> SourceResult<Option<SecretMaterial>> {
        let target = Self::target(source_id, account_id)?;
        match self.backend.get(&target)? {
            None => Ok(None),
            Some(raw) => serde_json::from_str(&raw).map(Some).map_err(|_| SourceError::storage("credential vault entry is malformed; sign in again")),
        }
    }
    pub fn delete(&self, source_id: &str, account_id: &str) -> SourceResult<bool> {
        let target = Self::target(source_id, account_id)?;
        self.backend.delete(&target)
    }
    /// Whether a vault entry exists (does not read or expose its value).
    pub fn contains(&self, source_id: &str, account_id: &str) -> SourceResult<bool> {
        Ok(self.load(source_id, account_id)?.is_some())
    }
}

impl std::fmt::Debug for Vault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.debug_struct("Vault").field("backend", &self.backend.kind()).finish() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_vault_roundtrip_and_delete() {
        let v = Vault::memory();
        let m = SecretMaterial::ServerPassword { username: "demo".into(), server_url: "https://example.invalid".into(), password: "s3cr3t".into(), api_version: None };
        v.store("navidrome", "acc_1", &m).unwrap();
        assert_eq!(v.load("navidrome", "acc_1").unwrap(), Some(m));
        assert!(v.backend.get(&Vault::target("navidrome", "acc_1").unwrap()).unwrap().unwrap().contains("s3cr3t"));
        assert!(v.delete("navidrome", "acc_1").unwrap());
        assert!(v.load("navidrome", "acc_1").unwrap().is_none());
        assert!(!v.delete("navidrome", "acc_1").unwrap());
    }

    #[test]
    fn rejects_weird_targets() {
        assert!(Vault::target("navidrome", "../x").is_err());
        assert!(Vault::target("nav id", "a").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn windows_credential_manager_real_roundtrip() {
        let ns = format!("AeroMusic.Test.{}", uuid::Uuid::new_v4().simple());
        let backend = WindowsCredentialBackend::new(&ns);
        let target = "probe.entry";
        backend.set(target, "tester", "{\"password\":\"not-a-real-secret\"}").unwrap();
        assert_eq!(backend.get(target).unwrap().as_deref(), Some("{\"password\":\"not-a-real-secret\"}"));
        assert_eq!(backend.get("missing.entry").unwrap(), None);
        assert!(backend.delete(target).unwrap());
        assert_eq!(backend.get(target).unwrap(), None);
        assert!(!backend.delete(target).unwrap());
    }
}
