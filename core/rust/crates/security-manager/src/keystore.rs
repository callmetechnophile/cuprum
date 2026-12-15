//! Per-OS-user master key management backed by Windows DPAPI, WSL2 DPAPI bridge,
//! Linux D-Bus Secret Service, or explicit opt-in AES-256-GCM test/file fallback.
//!
//! Master keys are never derived from user metadata (name, email, DOB, or API keys) and are
//! never stored inside `admin.json` or synchronized to Google Drive.

use crate::crypto::{
    decrypt_secret_with_key, encrypt_secret_with_key, open_recovery_bundle, seal_recovery_bundle,
    CryptoError, EncryptedCredential, MasterKey, MasterKeyRecoveryBundle, ProtectedSecret,
    MASTER_KEY_LEN,
};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use jiff::Timestamp;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
use ring::pbkdf2;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Write;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeystoreBackendKind {
    WindowsDpapi,
    Wsl2WindowsDpapiBridge,
    LinuxSecretService,
    ExplicitEncryptedFallback,
    InMemoryIsolatedTest,
    Unavailable,
}

#[derive(Debug, Clone)]
pub enum KeystorePolicy {
    /// Production default: Windows DPAPI on Windows, PowerShell DPAPI bridge in WSL2,
    /// D-Bus Secret Service on native Linux; fails closed if unavailable unless `allow_explicit_file_fallback`.
    Auto { allow_explicit_file_fallback: bool },
    /// Explicitly fails closed on every call (verifies credential-store unavailability handling).
    ForceUnavailable,
    /// Isolated per-(key_dir, os_user_id) memory keystore for cross-platform unit tests.
    InMemoryTest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyRecordMetadata {
    pub key_reference: String,
    pub created_at: String,
    pub retired_at: Option<String>,
    pub backend: KeystoreBackendKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct KeyIndexFile {
    pub os_user_id: String,
    pub active_key_reference: Option<String>,
    pub keys: Vec<KeyRecordMetadata>,
}

#[derive(Serialize, Deserialize)]
struct StoredMasterKeyEnvelope {
    version: String,
    key_reference: String,
    os_user_id: String,
    created_at: String,
    key_b64: String,
}

#[derive(Serialize, Deserialize)]
struct FileFallbackEnvelope {
    v: u32,
    alg: String,
    os_user_id: String,
    key_reference: String,
    salt_b64: String,
    nonce_b64: String,
    ct_b64: String,
}

type MemKeyStoreMap = Mutex<HashMap<(PathBuf, String, String), Zeroizing<[u8; MASTER_KEY_LEN]>>>;

static MEM_KEYS: OnceLock<MemKeyStoreMap> = OnceLock::new();

fn mem_key_map() -> &'static MemKeyStoreMap {
    MEM_KEYS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn current_os_user_id() -> String {
    #[cfg(unix)]
    {
        if let Ok(uid_raw) = std::fs::read_to_string("/proc/self/status") {
            for line in uid_raw.lines() {
                if let Some(rest) = line.strip_prefix("Uid:") {
                    if let Some(real_uid) = rest.split_whitespace().next() {
                        return format!("uid:{real_uid}");
                    }
                }
            }
        }
        let user = std::env::var("USER").unwrap_or_else(|_| "unknown".to_string());
        format!("unix:{user}")
    }
    #[cfg(windows)]
    {
        let dom = std::env::var("USERDOMAIN").unwrap_or_default();
        let usr = std::env::var("USERNAME").unwrap_or_else(|_| "unknown".to_string());
        if dom.is_empty() {
            format!("win:{usr}")
        } else {
            format!("win:{dom}\\{usr}")
        }
    }
}

pub fn default_key_store_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            if !local_app.trim().is_empty() {
                return PathBuf::from(local_app).join("Cuprum").join("keys");
            }
        }
        std::env::temp_dir().join("Cuprum").join("keys")
    }
    #[cfg(unix)]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            if !xdg.trim().is_empty() {
                return PathBuf::from(xdg).join("cuprum").join("keys");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            if !home.trim().is_empty() {
                return PathBuf::from(home)
                    .join(".config")
                    .join("cuprum")
                    .join("keys");
            }
        }
        PathBuf::from("/tmp/cuprum-keys")
    }
}

fn os_user_hash(os_user_id: &str) -> String {
    let mut h = Sha256::new();
    h.update(os_user_id.as_bytes());
    format!("{:x}", h.finalize())[..16].to_string()
}

fn dpapi_entropy(os_user_id: &str, key_reference: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(format!("cuprum-mk-dpapi-v1|{os_user_id}|{key_reference}").as_bytes());
    h.finalize().into()
}

fn ensure_restricted_dir(dir: &Path) -> Result<(), CryptoError> {
    std::fs::create_dir_all(dir).map_err(|e| {
        CryptoError::CredentialStoreUnavailable(format!("mkdir `{}` failed: {e}", dir.display()))
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn atomic_write_restricted(path: &Path, bytes: &[u8]) -> Result<(), CryptoError> {
    let parent = path.parent().ok_or_else(|| {
        CryptoError::CredentialStoreUnavailable("missing parent directory".into())
    })?;
    ensure_restricted_dir(parent)?;
    let tmp = parent.join(format!(
        ".{}.tmp.{}",
        path.file_name().and_then(|s| s.to_str()).unwrap_or("key"),
        Uuid::new_v4()
    ));
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|e| {
                CryptoError::CredentialStoreUnavailable(format!("create `{}`: {e}", tmp.display()))
            })?;
        f.write_all(bytes).and_then(|_| f.sync_all()).map_err(|e| {
            CryptoError::CredentialStoreUnavailable(format!("write `{}`: {e}", tmp.display()))
        })?;
    }
    #[cfg(not(unix))]
    {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|e| {
                CryptoError::CredentialStoreUnavailable(format!("create `{}`: {e}", tmp.display()))
            })?;
        f.write_all(bytes).and_then(|_| f.sync_all()).map_err(|e| {
            CryptoError::CredentialStoreUnavailable(format!("write `{}`: {e}", tmp.display()))
        })?;
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        CryptoError::CredentialStoreUnavailable(format!("rename `{}`: {e}", path.display()))
    })
}

fn wsl_powershell_path() -> Option<PathBuf> {
    let fixed = PathBuf::from("/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe");
    if fixed.exists() {
        return Some(fixed);
    }
    None
}

fn secret_tool_available() -> bool {
    if cfg!(windows) {
        return false;
    }
    let has_dbus = std::env::var("DBUS_SESSION_BUS_ADDRESS")
        .ok()
        .is_some_and(|v| !v.trim().is_empty());
    if !has_dbus {
        return false;
    }
    Command::new("which")
        .arg("secret-tool")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(windows)]
fn dpapi_protect(raw: &[u8], entropy: &[u8]) -> Result<Vec<u8>, CryptoError> {
    use std::ffi::c_void;
    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }
    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            data_in: *mut DataBlob,
            data_descr: *const u16,
            optional_entropy: *mut DataBlob,
            reserved: *mut c_void,
            prompt_struct: *mut c_void,
            flags: u32,
            data_out: *mut DataBlob,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(h_mem: *mut c_void) -> *mut c_void;
    }

    let mut in_buf = raw.to_vec();
    let mut in_blob = DataBlob {
        cb_data: in_buf.len() as u32,
        pb_data: in_buf.as_mut_ptr(),
    };
    let mut ent_buf = entropy.to_vec();
    let mut ent_blob = DataBlob {
        cb_data: ent_buf.len() as u32,
        pb_data: ent_buf.as_mut_ptr(),
    };
    let mut out_blob = DataBlob {
        cb_data: 0,
        pb_data: std::ptr::null_mut(),
    };
    // UTF-16 "cuprum\0"
    let descr: [u16; 7] = [0x63, 0x75, 0x70, 0x72, 0x75, 0x6d, 0];
    let ok = unsafe {
        CryptProtectData(
            &mut in_blob,
            descr.as_ptr(),
            &mut ent_blob,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 || out_blob.pb_data.is_null() {
        return Err(CryptoError::CredentialStoreUnavailable(
            "Windows DPAPI CryptProtectData failed".into(),
        ));
    }
    let slice = unsafe { std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) };
    let protected = slice.to_vec();
    unsafe {
        LocalFree(out_blob.pb_data.cast::<c_void>());
    }
    Ok(protected)
}

#[cfg(windows)]
fn dpapi_unprotect(cipher: &[u8], entropy: &[u8]) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    use std::ffi::c_void;
    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }
    #[link(name = "crypt32")]
    extern "system" {
        fn CryptUnprotectData(
            data_in: *mut DataBlob,
            data_descr_out: *mut *mut u16,
            optional_entropy: *mut DataBlob,
            reserved: *mut c_void,
            prompt_struct: *mut c_void,
            flags: u32,
            data_out: *mut DataBlob,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(h_mem: *mut c_void) -> *mut c_void;
    }

    let mut in_buf = cipher.to_vec();
    let mut in_blob = DataBlob {
        cb_data: in_buf.len() as u32,
        pb_data: in_buf.as_mut_ptr(),
    };
    let mut ent_buf = entropy.to_vec();
    let mut ent_blob = DataBlob {
        cb_data: ent_buf.len() as u32,
        pb_data: ent_buf.as_mut_ptr(),
    };
    let mut out_blob = DataBlob {
        cb_data: 0,
        pb_data: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &mut in_blob,
            std::ptr::null_mut(),
            &mut ent_blob,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 || out_blob.pb_data.is_null() {
        return Err(CryptoError::DecryptionFailed(
            "Windows DPAPI CryptUnprotectData failed (wrong OS user, wrong machine, or corrupted key)".into(),
        ));
    }
    let slice = unsafe { std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) };
    let plain = Zeroizing::new(slice.to_vec());
    unsafe {
        LocalFree(out_blob.pb_data.cast::<c_void>());
    }
    Ok(plain)
}

#[cfg(unix)]
fn dpapi_protect_wsl(ps_bin: &Path, raw: &[u8], entropy: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let script = concat!(
        "Add-Type -AssemblyName System.Security; ",
        "$payload = ([Console]::In.ReadToEnd().Trim() | ConvertFrom-Json); ",
        "$raw = [Convert]::FromBase64String($payload.data); ",
        "$ent = [Convert]::FromBase64String($payload.entropy); ",
        "$enc = [System.Security.Cryptography.ProtectedData]::Protect($raw, $ent, [System.Security.Cryptography.DataProtectionScope]::CurrentUser); ",
        "[Console]::Out.Write([Convert]::ToBase64String($enc))"
    );
    let stdin_json = serde_json::json!({
        "data": BASE64.encode(raw),
        "entropy": BASE64.encode(entropy),
    })
    .to_string();
    let mut child = Command::new(ps_bin)
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            CryptoError::CredentialStoreUnavailable(format!("WSL DPAPI spawn failed: {e}"))
        })?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(stdin_json.as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| {
        CryptoError::CredentialStoreUnavailable(format!("WSL DPAPI wait failed: {e}"))
    })?;
    if !out.status.success() {
        return Err(CryptoError::CredentialStoreUnavailable(
            "WSL2 Windows DPAPI bridge protection failed".into(),
        ));
    }
    BASE64
        .decode(String::from_utf8_lossy(&out.stdout).trim())
        .map_err(|e| CryptoError::CredentialStoreUnavailable(format!("invalid DPAPI output: {e}")))
}

#[cfg(unix)]
fn dpapi_unprotect_wsl(
    ps_bin: &Path,
    cipher: &[u8],
    entropy: &[u8],
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    let script = concat!(
        "Add-Type -AssemblyName System.Security; ",
        "$payload = ([Console]::In.ReadToEnd().Trim() | ConvertFrom-Json); ",
        "$enc = [Convert]::FromBase64String($payload.data); ",
        "$ent = [Convert]::FromBase64String($payload.entropy); ",
        "$raw = [System.Security.Cryptography.ProtectedData]::Unprotect($enc, $ent, [System.Security.Cryptography.DataProtectionScope]::CurrentUser); ",
        "[Console]::Out.Write([Convert]::ToBase64String($raw))"
    );
    let stdin_json = serde_json::json!({
        "data": BASE64.encode(cipher),
        "entropy": BASE64.encode(entropy),
    })
    .to_string();
    let mut child = Command::new(ps_bin)
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            CryptoError::CredentialStoreUnavailable(format!("WSL DPAPI spawn failed: {e}"))
        })?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(stdin_json.as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| {
        CryptoError::CredentialStoreUnavailable(format!("WSL DPAPI wait failed: {e}"))
    })?;
    if !out.status.success() {
        return Err(CryptoError::DecryptionFailed(
            "WSL2 Windows DPAPI bridge unprotect failed".into(),
        ));
    }
    let decoded = BASE64
        .decode(String::from_utf8_lossy(&out.stdout).trim())
        .map_err(|e| CryptoError::DecryptionFailed(format!("invalid DPAPI output: {e}")))?;
    Ok(Zeroizing::new(decoded))
}

/// Per-OS-user master key store managing generation, retrieval, rotation, and recovery.
#[derive(Debug, Clone)]
pub struct MasterKeyStore {
    key_dir: PathBuf,
    os_user_id: String,
    policy: KeystorePolicy,
}

impl MasterKeyStore {
    pub fn open(
        key_dir: impl Into<PathBuf>,
        os_user_id: impl Into<String>,
        policy: KeystorePolicy,
    ) -> Self {
        Self {
            key_dir: key_dir.into(),
            os_user_id: os_user_id.into(),
            policy,
        }
    }

    pub fn open_default() -> Self {
        let allow_fallback = std::env::var("CUPRUM_ALLOW_FILE_KEYSTORE").as_deref() == Ok("1");
        Self::open(
            default_key_store_dir(),
            current_os_user_id(),
            KeystorePolicy::Auto {
                allow_explicit_file_fallback: allow_fallback,
            },
        )
    }

    pub fn os_user_id(&self) -> &str {
        &self.os_user_id
    }

    pub fn backend_kind(&self) -> KeystoreBackendKind {
        match &self.policy {
            KeystorePolicy::ForceUnavailable => KeystoreBackendKind::Unavailable,
            KeystorePolicy::InMemoryTest => KeystoreBackendKind::InMemoryIsolatedTest,
            KeystorePolicy::Auto {
                allow_explicit_file_fallback,
            } => {
                if cfg!(windows) {
                    KeystoreBackendKind::WindowsDpapi
                } else if wsl_powershell_path().is_some() {
                    KeystoreBackendKind::Wsl2WindowsDpapiBridge
                } else if secret_tool_available() {
                    KeystoreBackendKind::LinuxSecretService
                } else if *allow_explicit_file_fallback {
                    KeystoreBackendKind::ExplicitEncryptedFallback
                } else {
                    KeystoreBackendKind::Unavailable
                }
            }
        }
    }

    fn user_dir(&self) -> PathBuf {
        self.key_dir.join(os_user_hash(&self.os_user_id))
    }

    fn index_path(&self) -> PathBuf {
        self.user_dir().join("index.json")
    }

    fn key_file_path(&self, key_reference: &str, ext: &str) -> PathBuf {
        self.user_dir().join(format!("{key_reference}.{ext}"))
    }

    fn load_index(&self) -> Result<KeyIndexFile, CryptoError> {
        let path = self.index_path();
        if !path.exists() {
            return Ok(KeyIndexFile {
                os_user_id: self.os_user_id.clone(),
                active_key_reference: None,
                keys: Vec::new(),
            });
        }
        let raw = std::fs::read_to_string(&path).map_err(|e| {
            CryptoError::CredentialStoreUnavailable(format!("read `{}`: {e}", path.display()))
        })?;
        let idx: KeyIndexFile = serde_json::from_str(&raw)
            .map_err(|e| CryptoError::InvalidEnvelope(format!("corrupt key index: {e}")))?;
        if idx.os_user_id != self.os_user_id {
            return Err(CryptoError::CrossUserDenied {
                expected: self.os_user_id.clone(),
                actual: idx.os_user_id,
            });
        }
        Ok(idx)
    }

    fn save_index(&self, idx: &KeyIndexFile) -> Result<(), CryptoError> {
        let json = serde_json::to_vec_pretty(idx).map_err(|e| {
            CryptoError::CredentialStoreUnavailable(format!("serialize key index: {e}"))
        })?;
        atomic_write_restricted(&self.index_path(), &json)
    }

    fn file_fallback_derive(&self, salt: &[u8]) -> Zeroizing<[u8; MASTER_KEY_LEN]> {
        let machine_id = ["/etc/machine-id", "/var/lib/dbus/machine-id"]
            .iter()
            .find_map(|p| std::fs::read_to_string(p).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                std::env::var("CUPRUM_KEYSTORE_PASSPHRASE")
                    .ok()
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_else(|| "cuprum-local-host".to_string());
        let ikm = Zeroizing::new(format!(
            "{machine_id}|{}|{}",
            self.os_user_id,
            self.key_dir.display()
        ));
        let mut derived = Zeroizing::new([0u8; MASTER_KEY_LEN]);
        pbkdf2::derive(
            pbkdf2::PBKDF2_HMAC_SHA256,
            NonZeroU32::new(100_000).expect("non-zero"),
            salt,
            ikm.as_bytes(),
            &mut *derived,
        );
        derived
    }

    fn persist_key_material(
        &self,
        key_reference: &str,
        key: &MasterKey,
    ) -> Result<KeystoreBackendKind, CryptoError> {
        let backend = self.backend_kind();
        if backend == KeystoreBackendKind::Unavailable {
            return Err(CryptoError::CredentialStoreUnavailable(
                "No OS-backed credential store available (Windows DPAPI or Linux Secret Service required).".into(),
            ));
        }
        let env = StoredMasterKeyEnvelope {
            version: crate::crypto::ENCRYPTION_SCHEMA_VERSION.to_string(),
            key_reference: key_reference.to_string(),
            os_user_id: self.os_user_id.clone(),
            created_at: Timestamp::now().to_string(),
            key_b64: BASE64.encode(key.as_bytes()),
        };
        let payload_bytes =
            Zeroizing::new(serde_json::to_vec(&env).map_err(|e| {
                CryptoError::EncryptionFailed(format!("serialize key envelope: {e}"))
            })?);

        match backend {
            KeystoreBackendKind::InMemoryIsolatedTest => {
                mem_key_map()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(
                        (
                            self.key_dir.clone(),
                            self.os_user_id.clone(),
                            key_reference.to_string(),
                        ),
                        Zeroizing::new(*key.as_bytes()),
                    );
                Ok(backend)
            }
            KeystoreBackendKind::WindowsDpapi => {
                #[cfg(windows)]
                {
                    let ent = dpapi_entropy(&self.os_user_id, key_reference);
                    let wrapped = dpapi_protect(&payload_bytes, &ent)?;
                    atomic_write_restricted(
                        &self.key_file_path(key_reference, "dpapi.bin"),
                        &wrapped,
                    )?;
                    Ok(backend)
                }
                #[cfg(not(windows))]
                {
                    Err(CryptoError::CredentialStoreUnavailable(
                        "not Windows".into(),
                    ))
                }
            }
            KeystoreBackendKind::Wsl2WindowsDpapiBridge => {
                #[cfg(unix)]
                {
                    let ps = wsl_powershell_path().ok_or_else(|| {
                        CryptoError::CredentialStoreUnavailable("powershell.exe missing".into())
                    })?;
                    let ent = dpapi_entropy(&self.os_user_id, key_reference);
                    let wrapped = dpapi_protect_wsl(&ps, &payload_bytes, &ent)?;
                    atomic_write_restricted(
                        &self.key_file_path(key_reference, "dpapi.bin"),
                        &wrapped,
                    )?;
                    Ok(backend)
                }
                #[cfg(not(unix))]
                {
                    Err(CryptoError::CredentialStoreUnavailable("not unix".into()))
                }
            }
            KeystoreBackendKind::LinuxSecretService => {
                let mut child = Command::new("secret-tool")
                    .args([
                        "store",
                        "--label",
                        &format!("Cuprum Master Key ({key_reference})"),
                        "application",
                        "cuprum",
                        "purpose",
                        "admin_master_key",
                        "os_user_id",
                        &self.os_user_id,
                        "key_reference",
                        key_reference,
                    ])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped())
                    .spawn()
                    .map_err(|e| {
                        CryptoError::CredentialStoreUnavailable(format!(
                            "secret-tool spawn failed: {e}"
                        ))
                    })?;
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(&payload_bytes);
                }
                let out = child.wait_with_output().map_err(|e| {
                    CryptoError::CredentialStoreUnavailable(format!("secret-tool failed: {e}"))
                })?;
                if !out.status.success() {
                    return Err(CryptoError::CredentialStoreUnavailable(
                        "Linux Secret Service store failed".into(),
                    ));
                }
                Ok(backend)
            }
            KeystoreBackendKind::ExplicitEncryptedFallback => {
                if self.user_dir().to_string_lossy().starts_with("/mnt/") && cfg!(unix) {
                    return Err(CryptoError::CredentialStoreUnavailable(
                        "Refusing fallback master key storage on Windows DrvFs /mnt/ mount".into(),
                    ));
                }
                let rng = SystemRandom::new();
                let mut salt = [0u8; 16];
                let mut nonce = [0u8; NONCE_LEN];
                rng.fill(&mut salt)
                    .map_err(|_| CryptoError::EncryptionFailed("salt RNG failed".into()))?;
                rng.fill(&mut nonce)
                    .map_err(|_| CryptoError::EncryptionFailed("nonce RNG failed".into()))?;
                let wrapping_key = self.file_fallback_derive(&salt);
                let unbound = UnboundKey::new(&AES_256_GCM, &*wrapping_key)
                    .map_err(|_| CryptoError::EncryptionFailed("wrapping key failed".into()))?;
                let aead = LessSafeKey::new(unbound);
                let aad = format!("cuprum-keystore-v1|{}|{key_reference}", self.os_user_id);
                let mut work = Zeroizing::new(payload_bytes.to_vec());
                aead.seal_in_place_append_tag(
                    Nonce::assume_unique_for_key(nonce),
                    Aad::from(aad.as_bytes()),
                    &mut *work,
                )
                .map_err(|_| CryptoError::EncryptionFailed("fallback wrap failed".into()))?;
                let wrap_env = FileFallbackEnvelope {
                    v: 1,
                    alg: "AES-256-GCM".to_string(),
                    os_user_id: self.os_user_id.clone(),
                    key_reference: key_reference.to_string(),
                    salt_b64: BASE64.encode(salt),
                    nonce_b64: BASE64.encode(nonce),
                    ct_b64: BASE64.encode(&*work),
                };
                let raw_json = serde_json::to_vec_pretty(&wrap_env)
                    .map_err(|e| CryptoError::EncryptionFailed(e.to_string()))?;
                atomic_write_restricted(&self.key_file_path(key_reference, "enc.json"), &raw_json)?;
                Ok(backend)
            }
            KeystoreBackendKind::Unavailable => unreachable!(),
        }
    }

    pub fn load_key(&self, key_reference: &str) -> Result<MasterKey, CryptoError> {
        let backend = self.backend_kind();
        if backend == KeystoreBackendKind::Unavailable {
            return Err(CryptoError::CredentialStoreUnavailable(
                "No OS-backed credential store available (Windows DPAPI or Linux Secret Service required).".into(),
            ));
        }
        if backend == KeystoreBackendKind::InMemoryIsolatedTest {
            let guard = mem_key_map().lock().unwrap_or_else(|e| e.into_inner());
            let raw = guard
                .get(&(
                    self.key_dir.clone(),
                    self.os_user_id.clone(),
                    key_reference.to_string(),
                ))
                .ok_or_else(|| CryptoError::MasterKeyNotFound(key_reference.to_string()))?;
            return Ok(MasterKey::from_bytes(**raw));
        }

        let plain_bytes: Zeroizing<Vec<u8>> = match backend {
            KeystoreBackendKind::WindowsDpapi => {
                #[cfg(windows)]
                {
                    let p = self.key_file_path(key_reference, "dpapi.bin");
                    if !p.exists() {
                        return Err(CryptoError::MasterKeyNotFound(key_reference.to_string()));
                    }
                    let cipher = std::fs::read(&p).map_err(|e| {
                        CryptoError::MasterKeyNotFound(format!("{key_reference}: {e}"))
                    })?;
                    let ent = dpapi_entropy(&self.os_user_id, key_reference);
                    dpapi_unprotect(&cipher, &ent)?
                }
                #[cfg(not(windows))]
                {
                    return Err(CryptoError::CredentialStoreUnavailable(
                        "not Windows".into(),
                    ));
                }
            }
            KeystoreBackendKind::Wsl2WindowsDpapiBridge => {
                #[cfg(unix)]
                {
                    let p = self.key_file_path(key_reference, "dpapi.bin");
                    if !p.exists() {
                        return Err(CryptoError::MasterKeyNotFound(key_reference.to_string()));
                    }
                    let cipher = std::fs::read(&p).map_err(|e| {
                        CryptoError::MasterKeyNotFound(format!("{key_reference}: {e}"))
                    })?;
                    let ps = wsl_powershell_path().ok_or_else(|| {
                        CryptoError::CredentialStoreUnavailable("powershell.exe missing".into())
                    })?;
                    let ent = dpapi_entropy(&self.os_user_id, key_reference);
                    dpapi_unprotect_wsl(&ps, &cipher, &ent)?
                }
                #[cfg(not(unix))]
                {
                    return Err(CryptoError::CredentialStoreUnavailable("not unix".into()));
                }
            }
            KeystoreBackendKind::LinuxSecretService => {
                let out = Command::new("secret-tool")
                    .args([
                        "lookup",
                        "application",
                        "cuprum",
                        "purpose",
                        "admin_master_key",
                        "os_user_id",
                        &self.os_user_id,
                        "key_reference",
                        key_reference,
                    ])
                    .stdin(Stdio::null())
                    .output()
                    .map_err(|e| {
                        CryptoError::CredentialStoreUnavailable(format!("secret-tool lookup: {e}"))
                    })?;
                if !out.status.success() || out.stdout.is_empty() {
                    return Err(CryptoError::MasterKeyNotFound(key_reference.to_string()));
                }
                Zeroizing::new(out.stdout)
            }
            KeystoreBackendKind::ExplicitEncryptedFallback => {
                let p = self.key_file_path(key_reference, "enc.json");
                if !p.exists() {
                    return Err(CryptoError::MasterKeyNotFound(key_reference.to_string()));
                }
                let raw = std::fs::read_to_string(&p)
                    .map_err(|e| CryptoError::MasterKeyNotFound(format!("{key_reference}: {e}")))?;
                let wrap: FileFallbackEnvelope = serde_json::from_str(&raw)
                    .map_err(|e| CryptoError::InvalidEnvelope(format!("corrupt key file: {e}")))?;
                if wrap.os_user_id != self.os_user_id {
                    return Err(CryptoError::CrossUserDenied {
                        expected: self.os_user_id.clone(),
                        actual: wrap.os_user_id,
                    });
                }
                let salt = BASE64
                    .decode(wrap.salt_b64.trim())
                    .map_err(|e| CryptoError::InvalidEnvelope(e.to_string()))?;
                let nonce_vec = BASE64
                    .decode(wrap.nonce_b64.trim())
                    .map_err(|e| CryptoError::InvalidEnvelope(e.to_string()))?;
                let nonce_arr: [u8; NONCE_LEN] = nonce_vec
                    .try_into()
                    .map_err(|_| CryptoError::InvalidEnvelope("invalid fallback nonce".into()))?;
                let ct = BASE64
                    .decode(wrap.ct_b64.trim())
                    .map_err(|e| CryptoError::InvalidEnvelope(e.to_string()))?;
                let wrapping_key = self.file_fallback_derive(&salt);
                let unbound = UnboundKey::new(&AES_256_GCM, &*wrapping_key)
                    .map_err(|_| CryptoError::DecryptionFailed("wrapping key failed".into()))?;
                let aead = LessSafeKey::new(unbound);
                let aad = format!("cuprum-keystore-v1|{}|{key_reference}", self.os_user_id);
                let mut work = Zeroizing::new(ct);
                let plain_len = aead
                    .open_in_place(
                        Nonce::assume_unique_for_key(nonce_arr),
                        Aad::from(aad.as_bytes()),
                        &mut work,
                    )
                    .map_err(|_| {
                        CryptoError::DecryptionFailed("key file authentication failed".into())
                    })?
                    .len();
                work.truncate(plain_len);
                work
            }
            KeystoreBackendKind::InMemoryIsolatedTest | KeystoreBackendKind::Unavailable => {
                unreachable!()
            }
        };

        let env: StoredMasterKeyEnvelope = serde_json::from_slice(&plain_bytes).map_err(|e| {
            CryptoError::InvalidEnvelope(format!("corrupt unwrapped key payload: {e}"))
        })?;
        if env.os_user_id != self.os_user_id {
            return Err(CryptoError::CrossUserDenied {
                expected: self.os_user_id.clone(),
                actual: env.os_user_id,
            });
        }
        let raw_key = Zeroizing::new(
            BASE64
                .decode(env.key_b64.trim())
                .map_err(|e| CryptoError::InvalidEnvelope(format!("invalid key base64: {e}")))?,
        );
        MasterKey::try_from_slice(&raw_key)
    }

    pub fn active_key_reference(&self) -> Result<Option<String>, CryptoError> {
        Ok(self.load_index()?.active_key_reference)
    }

    pub fn list_key_metadata(&self) -> Result<Vec<KeyRecordMetadata>, CryptoError> {
        Ok(self.load_index()?.keys)
    }

    pub fn get_or_create_active_key(&self) -> Result<(String, MasterKey), CryptoError> {
        if self.backend_kind() == KeystoreBackendKind::Unavailable {
            return Err(CryptoError::CredentialStoreUnavailable(
                "No OS-backed credential store available (Windows DPAPI or Linux Secret Service required).".into(),
            ));
        }
        let idx = self.load_index()?;
        if let Some(ref active_ref) = idx.active_key_reference {
            let key = self.load_key(active_ref)?;
            return Ok((active_ref.clone(), key));
        }
        self.rotate_master_key()
    }

    pub fn rotate_master_key(&self) -> Result<(String, MasterKey), CryptoError> {
        let mut idx = self.load_index()?;
        let new_ref = format!(
            "cuprum-mk-{}-{}",
            &os_user_hash(&self.os_user_id)[..8],
            Uuid::new_v4().simple()
        );
        let new_key = MasterKey::generate_random()?;
        let backend = self.persist_key_material(&new_ref, &new_key)?;
        let now = Timestamp::now().to_string();
        for existing in &mut idx.keys {
            if existing.retired_at.is_none() {
                existing.retired_at = Some(now.clone());
            }
        }
        idx.keys.push(KeyRecordMetadata {
            key_reference: new_ref.clone(),
            created_at: now,
            retired_at: None,
            backend,
        });
        idx.active_key_reference = Some(new_ref.clone());
        self.save_index(&idx)?;
        Ok((new_ref, new_key))
    }

    pub fn encrypt_field(
        &self,
        field_name: &str,
        plaintext: &[u8],
    ) -> Result<EncryptedCredential, CryptoError> {
        let (key_ref, master_key) = self.get_or_create_active_key()?;
        encrypt_secret_with_key(
            &master_key,
            &key_ref,
            &self.os_user_id,
            field_name,
            plaintext,
        )
    }

    pub fn decrypt_field(
        &self,
        field_name: &str,
        encrypted: &EncryptedCredential,
    ) -> Result<ProtectedSecret, CryptoError> {
        let master_key = self.load_key(&encrypted.key_reference)?;
        decrypt_secret_with_key(&master_key, &self.os_user_id, field_name, encrypted)
    }

    pub fn reencrypt_field(
        &self,
        field_name: &str,
        encrypted: &EncryptedCredential,
    ) -> Result<EncryptedCredential, CryptoError> {
        let plain = self.decrypt_field(field_name, encrypted)?;
        self.encrypt_field(field_name, plain.as_bytes())
    }

    pub fn export_recovery_bundle(
        &self,
        key_reference: &str,
        passphrase: &str,
    ) -> Result<MasterKeyRecoveryBundle, CryptoError> {
        let key = self.load_key(key_reference)?;
        seal_recovery_bundle(key_reference, &self.os_user_id, &key, passphrase)
    }

    pub fn import_recovery_bundle(
        &self,
        bundle: &MasterKeyRecoveryBundle,
        passphrase: &str,
        set_active: bool,
    ) -> Result<String, CryptoError> {
        let key = open_recovery_bundle(bundle, passphrase)?;
        let backend = self.persist_key_material(&bundle.key_reference, &key)?;
        let mut idx = self.load_index()?;
        let now = Timestamp::now().to_string();
        if !idx
            .keys
            .iter()
            .any(|k| k.key_reference == bundle.key_reference)
        {
            idx.keys.push(KeyRecordMetadata {
                key_reference: bundle.key_reference.clone(),
                created_at: now,
                retired_at: if set_active {
                    None
                } else {
                    Some(Timestamp::now().to_string())
                },
                backend,
            });
        }
        if set_active || idx.active_key_reference.is_none() {
            idx.active_key_reference = Some(bundle.key_reference.clone());
        }
        self.save_index(&idx)?;
        Ok(bundle.key_reference.clone())
    }
}
