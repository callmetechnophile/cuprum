//! Security policy validation, path sanitization, AES-256-GCM credential protection,
//! OS-backed key management, and credential redaction.

pub mod crypto;
pub mod keystore;

pub use crypto::{
    build_credential_aad, decrypt_secret_with_key, encrypt_secret_with_key, open_recovery_bundle,
    seal_recovery_bundle, CryptoError, EncryptedCredential, MasterKey, MasterKeyRecoveryBundle,
    ProtectedSecret, ENCRYPTION_ALGORITHM, ENCRYPTION_SCHEMA_VERSION,
};
pub use keystore::{
    current_os_user_id, default_key_store_dir, KeyRecordMetadata, KeystoreBackendKind,
    KeystorePolicy, MasterKeyStore,
};

use serde::{Deserialize, Serialize};
use std::path::{Component, Path};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SecurityError {
    #[error("path traversal or forbidden path component in `{0}`")]
    UnsafePath(String),
    #[error("command `{0}` violates policy: {1}")]
    UnsafeCommand(String, String),
    #[error("privileged container execution denied for `{0}` without explicit authorization")]
    PrivilegedDenied(String),
    #[error(transparent)]
    Crypto(#[from] CryptoError),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecurityAssessment {
    pub allowed: bool,
    pub reasons: Vec<String>,
}

/// Validates that a user-supplied relative path does not escape its workspace root.
pub fn validate_relative_path(path: &Path) -> Result<(), SecurityError> {
    if path.is_absolute() {
        return Err(SecurityError::UnsafePath(path.display().to_string()));
    }
    for comp in path.components() {
        match comp {
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(SecurityError::UnsafePath(path.display().to_string()));
            }
            Component::Normal(_) | Component::CurDir => {}
        }
    }
    Ok(())
}

/// Redacts OAuth bearer tokens, refresh tokens, auth codes, client secrets, API keys,
/// third-party tokens, master key material, recovery passphrases, and raw secret prefixes.
pub fn redact_secrets(input: &str) -> String {
    const PREFIX_MARKERS: [&str; 9] = [
        "ya29.", "1//", "GOCSPX-", "AIza", "sk-proj-", "sk-", "ghp_", "gho_", "xoxb-",
    ];

    let mut output = String::with_capacity(input.len());
    for line in input.lines() {
        let lower = line.to_ascii_lowercase();
        let is_non_secret_ref = lower.contains("key_reference")
            && !lower.contains("api_key")
            && !lower.contains("google_api_key")
            && !lower.contains("picker_api_key")
            && !lower.contains("master_key")
            && !lower.contains("key_b64")
            && !lower.contains("client_secret");

        let has_sensitive_key = !is_non_secret_ref
            && (lower.contains("access_token")
                || lower.contains("refresh_token")
                || lower.contains("id_token")
                || lower.contains("client_secret")
                || lower.contains("code_verifier")
                || lower.contains("authorization_code")
                || lower.contains("picker_api_key")
                || lower.contains("google_api_key")
                || lower.contains("third_party_api_key")
                || lower.contains("api_key")
                || lower.contains("master_key")
                || lower.contains("key_b64")
                || lower.contains("recovery_passphrase")
                || lower.contains("passphrase")
                || lower.contains("password")
                || lower.contains("private_key")
                || lower.contains("authorization: bearer")
                || lower.contains("bearer ")
                || lower.contains("oauth_token")
                || lower.contains("code=")
                || lower.contains("token=")
                || lower.contains("\"code\"")
                || lower.contains("'code'")
                || PREFIX_MARKERS.iter().any(|m| line.contains(m)));

        if has_sensitive_key {
            let mut scrubbed = line.to_string();
            for marker in PREFIX_MARKERS {
                while let Some(pos) = scrubbed.find(marker) {
                    let end = scrubbed[pos..]
                        .find(|c: char| {
                            !(c.is_ascii_alphanumeric()
                                || c == '-'
                                || c == '_'
                                || c == '.'
                                || c == '/')
                        })
                        .map(|o| pos + o)
                        .unwrap_or(scrubbed.len());
                    scrubbed.replace_range(pos..end, "[REDACTED]");
                }
            }
            if let Some((prefix, _)) = scrubbed.split_once("code=") {
                scrubbed = format!("{prefix}code=[REDACTED]");
            } else if let Some((prefix, _)) = scrubbed.split_once("token=") {
                scrubbed = format!("{prefix}token=[REDACTED]");
            } else if let Some((prefix, _)) = scrubbed.split_once(':') {
                scrubbed = format!("{prefix}: [REDACTED]");
            } else if let Some((prefix, _)) = scrubbed.split_once('=') {
                scrubbed = format!("{prefix}=[REDACTED]");
            } else {
                scrubbed = "[REDACTED]".to_string();
            }
            output.push_str(&scrubbed);
        } else {
            output.push_str(line);
        }
        output.push('\n');
    }
    if !input.ends_with('\n') && output.ends_with('\n') {
        output.pop();
    }
    output
}

/// Rejects unapproved privileged container requests unless explicitly authorized.
pub fn check_container_privilege(
    tool_id: &str,
    privileged: bool,
    explicit_privilege_grant: bool,
) -> Result<(), SecurityError> {
    if privileged && !explicit_privilege_grant {
        return Err(SecurityError::PrivilegedDenied(tool_id.to_string()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::STANDARD as BASE64;
    use base64::Engine;

    #[test]
    fn rejects_parent_traversal() {
        assert!(validate_relative_path(Path::new("../secrets.json")).is_err());
        assert!(validate_relative_path(Path::new("projects/sim1/netlist.sp")).is_ok());
    }

    #[test]
    fn redacts_oauth_tokens_and_api_keys_without_hiding_key_reference() {
        let log = "INFO sync start\nAuthorization: Bearer ya29.secret-token\nclient_secret=supersecret\nkey_reference: cuprum-mk-1234\nDONE";
        let clean = redact_secrets(log);
        assert!(!clean.contains("ya29.secret-token"));
        assert!(!clean.contains("supersecret"));
        assert!(clean.contains("[REDACTED]"));
        assert!(clean.contains("key_reference: cuprum-mk-1234"));
        assert!(clean.contains("INFO sync start"));

        let raw = "ya29.unlabeled-access\nGOCSPX-fake-secret\nAIzaFakeApiKeyValue\nsk-proj-ThirdPartyKey999\n{'code_verifier': 'abc'}\nmaster_key=deadbeef";
        let clean_raw = redact_secrets(raw);
        assert!(!clean_raw.contains("unlabeled-access"));
        assert!(!clean_raw.contains("GOCSPX-"));
        assert!(!clean_raw.contains("AIzaFake"));
        assert!(!clean_raw.contains("ThirdPartyKey999"));
        assert!(!clean_raw.contains("abc"));
        assert!(!clean_raw.contains("deadbeef"));
    }

    #[test]
    fn denies_unauthorized_privileged_container() {
        assert!(check_container_privilege("openocd", true, false).is_err());
        assert!(check_container_privilege("openocd", true, true).is_ok());
    }

    #[test]
    fn aes_256_gcm_encrypt_decrypt_and_tampering_checks() {
        let mk = MasterKey::generate_random().unwrap();
        let wrong_mk = MasterKey::generate_random().unwrap();
        let key_ref = "cuprum-mk-test-1";
        let user = "win:WORKSTATION\\alice";
        let secret = b"AIzaSyPickerKeyForUnitTestOnly123";

        let enc = encrypt_secret_with_key(&mk, key_ref, user, "picker_api_key", secret).unwrap();
        assert_eq!(enc.encryption_schema_version, "1.0.0");
        assert_eq!(enc.algorithm, "AES-256-GCM");
        assert_eq!(BASE64.decode(&enc.nonce).unwrap().len(), 12);
        assert_eq!(BASE64.decode(&enc.tag).unwrap().len(), 16);
        assert_ne!(enc.ciphertext, String::from_utf8_lossy(secret));

        let dec = decrypt_secret_with_key(&mk, user, "picker_api_key", &enc).unwrap();
        assert_eq!(dec.as_bytes(), secret);
        assert_eq!(format!("{mk:?}"), "MasterKey([REDACTED])");
        assert_eq!(format!("{dec:?}"), "ProtectedSecret([REDACTED])");

        // Fresh nonce per encryption
        let enc2 = encrypt_secret_with_key(&mk, key_ref, user, "picker_api_key", secret).unwrap();
        assert_ne!(enc.nonce, enc2.nonce);

        // Modified ciphertext rejected
        let mut ct_bytes = BASE64.decode(&enc.ciphertext).unwrap();
        ct_bytes[0] ^= 0xFF;
        let mut bad_ct = enc.clone();
        bad_ct.ciphertext = BASE64.encode(ct_bytes);
        assert!(decrypt_secret_with_key(&mk, user, "picker_api_key", &bad_ct).is_err());

        // Modified nonce rejected
        let mut nonce_bytes = BASE64.decode(&enc.nonce).unwrap();
        nonce_bytes[0] ^= 0x01;
        let mut bad_nonce = enc.clone();
        bad_nonce.nonce = BASE64.encode(nonce_bytes);
        assert!(decrypt_secret_with_key(&mk, user, "picker_api_key", &bad_nonce).is_err());

        // Modified authentication tag rejected
        let mut tag_bytes = BASE64.decode(&enc.tag).unwrap();
        tag_bytes[15] ^= 0x80;
        let mut bad_tag = enc.clone();
        bad_tag.tag = BASE64.encode(tag_bytes);
        assert!(decrypt_secret_with_key(&mk, user, "picker_api_key", &bad_tag).is_err());

        // Wrong master key & wrong field/user context rejected
        assert!(decrypt_secret_with_key(&wrong_mk, user, "picker_api_key", &enc).is_err());
        assert!(decrypt_secret_with_key(&mk, user, "google_api_key", &enc).is_err());
        assert!(
            decrypt_secret_with_key(&mk, "win:WORKSTATION\\bob", "picker_api_key", &enc).is_err()
        );
    }

    #[test]
    fn master_key_store_rotation_cross_user_recovery_and_unavailability() {
        let tmp = std::env::temp_dir().join(format!("cuprum-keystore-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();

        let alice_store = MasterKeyStore::open(&tmp, "uid:1001", KeystorePolicy::InMemoryTest);
        let bob_store = MasterKeyStore::open(&tmp, "uid:1002", KeystorePolicy::InMemoryTest);

        let enc_v1 = alice_store
            .encrypt_field("picker_api_key", b"AIzaSyAliceSecretKeyV1")
            .unwrap();
        assert_eq!(
            alice_store
                .decrypt_field("picker_api_key", &enc_v1)
                .unwrap()
                .as_bytes(),
            b"AIzaSyAliceSecretKeyV1"
        );

        // Cross-user decryption denied (missing key / wrong AAD)
        assert!(bob_store.decrypt_field("picker_api_key", &enc_v1).is_err());

        // Key rotation keeps old key readable and re-encrypts with new active key
        let (rot_ref, _) = alice_store.rotate_master_key().unwrap();
        assert_ne!(rot_ref, enc_v1.key_reference);
        assert_eq!(
            alice_store
                .decrypt_field("picker_api_key", &enc_v1)
                .unwrap()
                .as_bytes(),
            b"AIzaSyAliceSecretKeyV1"
        );
        let enc_v2 = alice_store
            .reencrypt_field("picker_api_key", &enc_v1)
            .unwrap();
        assert_eq!(enc_v2.key_reference, rot_ref);
        assert_eq!(
            alice_store
                .decrypt_field("picker_api_key", &enc_v2)
                .unwrap()
                .as_bytes(),
            b"AIzaSyAliceSecretKeyV1"
        );

        // Simulated Drive restore onto another device fails until explicit recovery bundle import
        let device2_dir = tmp.join("device2");
        let device2_store =
            MasterKeyStore::open(&device2_dir, "uid:1001", KeystorePolicy::InMemoryTest);
        assert!(matches!(
            device2_store.decrypt_field("picker_api_key", &enc_v2),
            Err(CryptoError::MasterKeyNotFound(_))
        ));

        let bundle = alice_store
            .export_recovery_bundle(&enc_v2.key_reference, "cuprum-strong-recovery-pass")
            .unwrap();
        // Wrong passphrase fails recovery
        assert!(device2_store
            .import_recovery_bundle(&bundle, "wrong-passphrase", true)
            .is_err());
        // Valid recovery authorizes second device
        device2_store
            .import_recovery_bundle(&bundle, "cuprum-strong-recovery-pass", true)
            .unwrap();
        assert_eq!(
            device2_store
                .decrypt_field("picker_api_key", &enc_v2)
                .unwrap()
                .as_bytes(),
            b"AIzaSyAliceSecretKeyV1"
        );

        // Unavailable credential store fails explicitly without plaintext fallback
        let unavail = MasterKeyStore::open(&tmp, "uid:1001", KeystorePolicy::ForceUnavailable);
        assert!(matches!(
            unavail.encrypt_field("picker_api_key", b"AIzaSyFailClosed"),
            Err(CryptoError::CredentialStoreUnavailable(_))
        ));

        // Master key is never derived from profile inputs (random generation differs per user/call)
        let k_a = MasterKey::generate_random().unwrap();
        let k_b = MasterKey::generate_random().unwrap();
        assert_ne!(k_a.as_bytes(), k_b.as_bytes());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn platform_dpapi_or_fallback_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("cuprum-platks-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let store = MasterKeyStore::open(
            &tmp,
            current_os_user_id(),
            KeystorePolicy::Auto {
                allow_explicit_file_fallback: !cfg!(windows)
                    && !std::path::Path::new(
                        "/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe",
                    )
                    .exists(),
            },
        );
        let enc = store
            .encrypt_field("google_api_key", b"AIzaSyPlatformDpapiOrAesGcmTest")
            .unwrap();
        let dec = store.decrypt_field("google_api_key", &enc).unwrap();
        assert_eq!(dec.as_bytes(), b"AIzaSyPlatformDpapiOrAesGcmTest");
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
