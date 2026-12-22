//! AES-256-GCM authenticated credential encryption with detached 128-bit tags,
//! unique 96-bit nonces, AAD field/user binding, and zeroized key handling.

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use ring::aead::{Aad, LessSafeKey, Nonce, Tag, UnboundKey, AES_256_GCM, NONCE_LEN};
use ring::pbkdf2;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fmt;
use std::num::NonZeroU32;
use std::sync::{Mutex, OnceLock};
use thiserror::Error;
use zeroize::Zeroizing;

pub const ENCRYPTION_SCHEMA_VERSION: &str = "1.0.0";
pub const ENCRYPTION_ALGORITHM: &str = "AES-256-GCM";
pub const MASTER_KEY_LEN: usize = 32;
pub const CREDENTIAL_NONCE_LEN: usize = NONCE_LEN; // 12 bytes = 96 bits
pub const CREDENTIAL_TAG_LEN: usize = 16; // 16 bytes = 128 bits
pub const RECOVERY_PBKDF2_ITERATIONS: u32 = 200_000;

#[derive(Debug, Error)]
pub enum CryptoError {
    #[error("encryption operation failed: {0}")]
    EncryptionFailed(String),
    #[error("decryption or authentication tag verification failed: {0}")]
    DecryptionFailed(String),
    #[error("invalid encrypted credential envelope: {0}")]
    InvalidEnvelope(String),
    #[error("nonce reuse detected for key `{0}`")]
    NonceReuseDetected(String),
    #[error("master key `{0}` not found in credential store")]
    MasterKeyNotFound(String),
    #[error("OS-backed credential store unavailable: {0}")]
    CredentialStoreUnavailable(String),
    #[error("cross-user credential access denied: expected `{expected}`, found `{actual}`")]
    CrossUserDenied { expected: String, actual: String },
    #[error("invalid recovery passphrase or corrupted recovery bundle: {0}")]
    RecoveryFailed(String),
}

/// 256-bit AES-GCM master key wrapped in `Zeroizing` with redacted `Debug` formatting.
#[derive(Clone)]
pub struct MasterKey(Zeroizing<[u8; MASTER_KEY_LEN]>);

impl MasterKey {
    pub fn from_bytes(bytes: [u8; MASTER_KEY_LEN]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    pub fn try_from_slice(slice: &[u8]) -> Result<Self, CryptoError> {
        let arr: [u8; MASTER_KEY_LEN] = slice.try_into().map_err(|_| {
            CryptoError::InvalidEnvelope(format!(
                "master key must be {MASTER_KEY_LEN} bytes (got {})",
                slice.len()
            ))
        })?;
        Ok(Self(Zeroizing::new(arr)))
    }

    pub fn generate_random() -> Result<Self, CryptoError> {
        let rng = SystemRandom::new();
        let mut raw = Zeroizing::new([0u8; MASTER_KEY_LEN]);
        rng.fill(&mut raw[..]).map_err(|_| {
            CryptoError::EncryptionFailed("CSPRNG master key generation failed".into())
        })?;
        Ok(Self(raw))
    }

    pub fn as_bytes(&self) -> &[u8; MASTER_KEY_LEN] {
        &self.0
    }
}

impl fmt::Debug for MasterKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MasterKey([REDACTED])")
    }
}

/// Plaintext secret buffer wrapped in `Zeroizing` with redacted `Debug` formatting.
#[derive(Clone)]
pub struct ProtectedSecret(Zeroizing<Vec<u8>>);

impl ProtectedSecret {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(Zeroizing::new(bytes))
    }

    pub fn from_text(text: &str) -> Self {
        Self(Zeroizing::new(text.as_bytes().to_vec()))
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn as_utf8(&self) -> Result<Zeroizing<String>, CryptoError> {
        let s = std::str::from_utf8(&self.0)
            .map_err(|e| CryptoError::DecryptionFailed(format!("invalid UTF-8 secret: {e}")))?;
        Ok(Zeroizing::new(s.to_string()))
    }
}

impl fmt::Debug for ProtectedSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ProtectedSecret([REDACTED])")
    }
}

/// Versioned encrypted API credential block stored inside `admin.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EncryptedCredential {
    pub encryption_schema_version: String,
    pub algorithm: String,
    pub ciphertext: String,
    pub nonce: String,
    pub tag: String,
    pub key_reference: String,
}

impl EncryptedCredential {
    pub fn validate_structure(&self) -> Result<(), CryptoError> {
        if self.encryption_schema_version != ENCRYPTION_SCHEMA_VERSION {
            return Err(CryptoError::InvalidEnvelope(format!(
                "unsupported encryption_schema_version `{}` (expected `{ENCRYPTION_SCHEMA_VERSION}`)",
                self.encryption_schema_version
            )));
        }
        if self.algorithm != ENCRYPTION_ALGORITHM {
            return Err(CryptoError::InvalidEnvelope(format!(
                "unsupported encryption algorithm `{}` (expected `{ENCRYPTION_ALGORITHM}`)",
                self.algorithm
            )));
        }
        if self.key_reference.trim().is_empty()
            || !self
                .key_reference
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        {
            return Err(CryptoError::InvalidEnvelope(
                "invalid or empty key_reference".to_string(),
            ));
        }
        let nonce = BASE64
            .decode(self.nonce.trim())
            .map_err(|e| CryptoError::InvalidEnvelope(format!("invalid base64 nonce: {e}")))?;
        if nonce.len() != CREDENTIAL_NONCE_LEN {
            return Err(CryptoError::InvalidEnvelope(format!(
                "nonce must decode to {CREDENTIAL_NONCE_LEN} bytes (got {})",
                nonce.len()
            )));
        }
        let tag = BASE64
            .decode(self.tag.trim())
            .map_err(|e| CryptoError::InvalidEnvelope(format!("invalid base64 tag: {e}")))?;
        if tag.len() != CREDENTIAL_TAG_LEN {
            return Err(CryptoError::InvalidEnvelope(format!(
                "authentication tag must decode to {CREDENTIAL_TAG_LEN} bytes (got {})",
                tag.len()
            )));
        }
        let ct = BASE64
            .decode(self.ciphertext.trim())
            .map_err(|e| CryptoError::InvalidEnvelope(format!("invalid base64 ciphertext: {e}")))?;
        if ct.is_empty() {
            return Err(CryptoError::InvalidEnvelope(
                "ciphertext must not be empty".to_string(),
            ));
        }
        Ok(())
    }
}

/// Offline recovery archive protecting an exported master key with PBKDF2-HMAC-SHA256 + AES-256-GCM.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MasterKeyRecoveryBundle {
    pub recovery_schema_version: String,
    pub kdf: String,
    pub pbkdf2_iterations: u32,
    pub algorithm: String,
    pub key_reference: String,
    pub source_os_user_id: String,
    pub salt_b64: String,
    pub nonce_b64: String,
    pub tag_b64: String,
    pub ciphertext_b64: String,
}

static SEEN_NONCES: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

fn seen_nonce_registry() -> &'static Mutex<HashSet<String>> {
    SEEN_NONCES.get_or_init(|| Mutex::new(HashSet::new()))
}

pub(crate) fn digest_lower_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn record_and_check_unique_nonce(
    key_reference: &str,
    nonce_bytes: &[u8; CREDENTIAL_NONCE_LEN],
) -> Result<(), CryptoError> {
    let mut hasher = Sha256::new();
    hasher.update(key_reference.as_bytes());
    hasher.update(b"|");
    hasher.update(nonce_bytes);
    let fp = digest_lower_hex(&hasher.finalize());
    let mut guard = seen_nonce_registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if guard.len() > 65_536 {
        guard.clear();
    }
    if !guard.insert(fp) {
        return Err(CryptoError::NonceReuseDetected(key_reference.to_string()));
    }
    Ok(())
}

pub fn build_credential_aad(os_user_id: &str, field_name: &str, key_reference: &str) -> Vec<u8> {
    format!("cuprum-admin-v1|{os_user_id}|{field_name}|{key_reference}").into_bytes()
}

pub fn encrypt_secret_with_key(
    master_key: &MasterKey,
    key_reference: &str,
    os_user_id: &str,
    field_name: &str,
    plaintext: &[u8],
) -> Result<EncryptedCredential, CryptoError> {
    if plaintext.is_empty() {
        return Err(CryptoError::EncryptionFailed(format!(
            "cannot encrypt empty secret for field `{field_name}`"
        )));
    }
    if key_reference.trim().is_empty() {
        return Err(CryptoError::EncryptionFailed(
            "key_reference must not be empty".to_string(),
        ));
    }

    let rng = SystemRandom::new();
    let mut nonce_bytes = [0u8; CREDENTIAL_NONCE_LEN];
    rng.fill(&mut nonce_bytes)
        .map_err(|_| CryptoError::EncryptionFailed("CSPRNG nonce generation failed".into()))?;
    record_and_check_unique_nonce(key_reference, &nonce_bytes)?;

    let unbound = UnboundKey::new(&AES_256_GCM, master_key.as_bytes())
        .map_err(|_| CryptoError::EncryptionFailed("invalid AES-256-GCM key length".into()))?;
    let aead_key = LessSafeKey::new(unbound);
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    let aad_bytes = build_credential_aad(os_user_id, field_name, key_reference);

    let mut buffer = Zeroizing::new(plaintext.to_vec());
    let tag = aead_key
        .seal_in_place_separate_tag(nonce, Aad::from(&aad_bytes), &mut buffer)
        .map_err(|_| CryptoError::EncryptionFailed("AES-256-GCM seal failed".into()))?;

    let envelope = EncryptedCredential {
        encryption_schema_version: ENCRYPTION_SCHEMA_VERSION.to_string(),
        algorithm: ENCRYPTION_ALGORITHM.to_string(),
        ciphertext: BASE64.encode(&*buffer),
        nonce: BASE64.encode(nonce_bytes),
        tag: BASE64.encode(tag.as_ref()),
        key_reference: key_reference.to_string(),
    };
    envelope.validate_structure()?;
    Ok(envelope)
}

pub fn decrypt_secret_with_key(
    master_key: &MasterKey,
    os_user_id: &str,
    field_name: &str,
    encrypted: &EncryptedCredential,
) -> Result<ProtectedSecret, CryptoError> {
    encrypted.validate_structure()?;
    let nonce_vec = BASE64
        .decode(encrypted.nonce.trim())
        .map_err(|e| CryptoError::InvalidEnvelope(format!("invalid nonce encoding: {e}")))?;
    let nonce_arr: [u8; CREDENTIAL_NONCE_LEN] = nonce_vec
        .try_into()
        .map_err(|_| CryptoError::InvalidEnvelope("nonce must be 12 bytes".into()))?;
    let tag_vec = BASE64
        .decode(encrypted.tag.trim())
        .map_err(|e| CryptoError::InvalidEnvelope(format!("invalid tag encoding: {e}")))?;
    let tag_arr: [u8; CREDENTIAL_TAG_LEN] = tag_vec
        .try_into()
        .map_err(|_| CryptoError::InvalidEnvelope("tag must be 16 bytes".into()))?;
    let ct_vec = BASE64
        .decode(encrypted.ciphertext.trim())
        .map_err(|e| CryptoError::InvalidEnvelope(format!("invalid ciphertext encoding: {e}")))?;

    let unbound = UnboundKey::new(&AES_256_GCM, master_key.as_bytes())
        .map_err(|_| CryptoError::DecryptionFailed("invalid AES-256-GCM key length".into()))?;
    let aead_key = LessSafeKey::new(unbound);
    let aad_bytes = build_credential_aad(os_user_id, field_name, &encrypted.key_reference);

    let mut work = Zeroizing::new(ct_vec);
    let plain_len = aead_key
        .open_in_place_separate_tag(
            Nonce::assume_unique_for_key(nonce_arr),
            Aad::from(&aad_bytes),
            Tag::from(tag_arr),
            &mut work,
            0..,
        )
        .map_err(|_| {
            CryptoError::DecryptionFailed(
                "AES-256-GCM authentication tag verification failed (tampered payload, wrong key, or cross-user context)"
                    .into(),
            )
        })?
        .len();
    work.truncate(plain_len);
    Ok(ProtectedSecret(work))
}

pub fn seal_recovery_bundle(
    key_reference: &str,
    os_user_id: &str,
    master_key: &MasterKey,
    passphrase: &str,
) -> Result<MasterKeyRecoveryBundle, CryptoError> {
    if passphrase.len() < 12 {
        return Err(CryptoError::RecoveryFailed(
            "recovery passphrase must be at least 12 characters".into(),
        ));
    }
    let rng = SystemRandom::new();
    let mut salt = [0u8; 16];
    let mut nonce_bytes = [0u8; CREDENTIAL_NONCE_LEN];
    rng.fill(&mut salt)
        .map_err(|_| CryptoError::RecoveryFailed("CSPRNG salt generation failed".into()))?;
    rng.fill(&mut nonce_bytes)
        .map_err(|_| CryptoError::RecoveryFailed("CSPRNG nonce generation failed".into()))?;

    let mut derived = Zeroizing::new([0u8; MASTER_KEY_LEN]);
    let iters = NonZeroU32::new(RECOVERY_PBKDF2_ITERATIONS).expect("non-zero iterations");
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        iters,
        &salt,
        passphrase.as_bytes(),
        &mut *derived,
    );

    let unbound = UnboundKey::new(&AES_256_GCM, &*derived)
        .map_err(|_| CryptoError::RecoveryFailed("failed constructing recovery AEAD key".into()))?;
    let aead_key = LessSafeKey::new(unbound);
    let aad = format!("cuprum-recovery-v1|{key_reference}");
    let mut buf = Zeroizing::new(master_key.as_bytes().to_vec());
    let tag = aead_key
        .seal_in_place_separate_tag(
            Nonce::assume_unique_for_key(nonce_bytes),
            Aad::from(aad.as_bytes()),
            &mut buf,
        )
        .map_err(|_| CryptoError::RecoveryFailed("recovery bundle encryption failed".into()))?;

    Ok(MasterKeyRecoveryBundle {
        recovery_schema_version: ENCRYPTION_SCHEMA_VERSION.to_string(),
        kdf: "PBKDF2-HMAC-SHA256".to_string(),
        pbkdf2_iterations: RECOVERY_PBKDF2_ITERATIONS,
        algorithm: ENCRYPTION_ALGORITHM.to_string(),
        key_reference: key_reference.to_string(),
        source_os_user_id: os_user_id.to_string(),
        salt_b64: BASE64.encode(salt),
        nonce_b64: BASE64.encode(nonce_bytes),
        tag_b64: BASE64.encode(tag.as_ref()),
        ciphertext_b64: BASE64.encode(&*buf),
    })
}

pub fn open_recovery_bundle(
    bundle: &MasterKeyRecoveryBundle,
    passphrase: &str,
) -> Result<MasterKey, CryptoError> {
    if bundle.recovery_schema_version != ENCRYPTION_SCHEMA_VERSION
        || bundle.algorithm != ENCRYPTION_ALGORITHM
        || bundle.kdf != "PBKDF2-HMAC-SHA256"
    {
        return Err(CryptoError::RecoveryFailed(
            "unsupported recovery bundle format or algorithm".into(),
        ));
    }
    let iters = NonZeroU32::new(bundle.pbkdf2_iterations).ok_or_else(|| {
        CryptoError::RecoveryFailed("invalid PBKDF2 iteration count in bundle".into())
    })?;
    let salt = BASE64
        .decode(bundle.salt_b64.trim())
        .map_err(|e| CryptoError::RecoveryFailed(format!("invalid salt encoding: {e}")))?;
    let nonce_vec = BASE64
        .decode(bundle.nonce_b64.trim())
        .map_err(|e| CryptoError::RecoveryFailed(format!("invalid nonce encoding: {e}")))?;
    let nonce_arr: [u8; CREDENTIAL_NONCE_LEN] = nonce_vec
        .try_into()
        .map_err(|_| CryptoError::RecoveryFailed("nonce must be 12 bytes".into()))?;
    let tag_vec = BASE64
        .decode(bundle.tag_b64.trim())
        .map_err(|e| CryptoError::RecoveryFailed(format!("invalid tag encoding: {e}")))?;
    let tag_arr: [u8; CREDENTIAL_TAG_LEN] = tag_vec
        .try_into()
        .map_err(|_| CryptoError::RecoveryFailed("tag must be 16 bytes".into()))?;
    let ct_vec = BASE64
        .decode(bundle.ciphertext_b64.trim())
        .map_err(|e| CryptoError::RecoveryFailed(format!("invalid ciphertext encoding: {e}")))?;

    let mut derived = Zeroizing::new([0u8; MASTER_KEY_LEN]);
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        iters,
        &salt,
        passphrase.as_bytes(),
        &mut *derived,
    );

    let unbound = UnboundKey::new(&AES_256_GCM, &*derived)
        .map_err(|_| CryptoError::RecoveryFailed("invalid derived key".into()))?;
    let aead_key = LessSafeKey::new(unbound);
    let aad = format!("cuprum-recovery-v1|{}", bundle.key_reference);
    let mut work = Zeroizing::new(ct_vec);
    let plain = aead_key
        .open_in_place_separate_tag(
            Nonce::assume_unique_for_key(nonce_arr),
            Aad::from(aad.as_bytes()),
            Tag::from(tag_arr),
            &mut work,
            0..,
        )
        .map_err(|_| {
            CryptoError::RecoveryFailed("recovery passphrase incorrect or bundle tampered".into())
        })?;
    MasterKey::try_from_slice(plain)
}
