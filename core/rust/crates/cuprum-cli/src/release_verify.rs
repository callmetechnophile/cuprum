//! Release integrity, signature, identity, version, architecture, and provenance verifier.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use thiserror::Error;

pub const DEFAULT_EXPECTED_OIDC_ISSUER: &str = "https://token.actions.githubusercontent.com";
pub const DEFAULT_EXPECTED_IDENTITY_REGEX: &str =
    r"^https://github\.com/callmetechnophile/cuprum/\.github/workflows/release\.yml@refs/tags/v.*$";

#[derive(Debug, Clone)]
pub struct ReleaseVerifyOptions {
    pub manifest_path: PathBuf,
    pub signature_path: Option<PathBuf>,
    pub artifact_path: PathBuf,
    pub target_arch: String,
    pub cert_path: Option<PathBuf>,
    pub expected_version: Option<String>,
    pub expected_identity_regex: String,
    pub expected_oidc_issuer: String,
    pub cosign_bundle_path: Option<PathBuf>,
    pub require_provenance: bool,
    pub allow_unsigned_dev: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseVerifyResult {
    pub verified: bool,
    pub build_classification: String,
    pub version: String,
    pub commit: String,
    pub architecture: String,
    pub target_triple: String,
    pub filename: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub signature_verified: bool,
    pub cosign_verified: bool,
    pub signing_identity_verified: bool,
    pub provenance_listed: bool,
}

#[derive(Debug, Error)]
pub enum ReleaseVerifyError {
    #[error("missing mandatory integrity trust material: {0}")]
    MissingTrustMaterial(String),
    #[error("invalid manifest or missing required fields: {0}")]
    InvalidManifest(String),
    #[error("cryptographic signature verification failed: {0}")]
    InvalidSignature(String),
    #[error("unexpected signing identity or issuer: {0}")]
    UnexpectedSigningIdentity(String),
    #[error("release version mismatch: expected `{expected}`, got `{actual}`")]
    VersionMismatch { expected: String, actual: String },
    #[error("architecture mismatch for `{target}`: {reason}")]
    ArchitectureMismatch { target: String, reason: String },
    #[error("artifact checksum or size mismatch: {0}")]
    ChecksumMismatch(String),
    #[error("provenance attestation missing from manifest: {0}")]
    MissingProvenance(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

pub fn normalize_release_arch(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "x86_64" | "amd64" => "amd64".to_string(),
        "aarch64" | "arm64" => "arm64".to_string(),
        other => other.to_string(),
    }
}

pub fn compute_sha256_and_len(path: &Path) -> Result<(String, u64), ReleaseVerifyError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    Ok((hex, total))
}

fn verify_x509_rsa_signature(
    cert_path: &Path,
    signature_path: &Path,
    payload_path: &Path,
) -> Result<(), ReleaseVerifyError> {
    if !cert_path.is_file() {
        return Err(ReleaseVerifyError::MissingTrustMaterial(format!(
            "certificate file `{}` not found",
            cert_path.display()
        )));
    }
    if !signature_path.is_file() {
        return Err(ReleaseVerifyError::MissingTrustMaterial(format!(
            "signature file `{}` not found",
            signature_path.display()
        )));
    }
    let cert_raw = std::fs::read_to_string(cert_path)?;
    let tmp_dir = std::env::temp_dir().join(format!(
        "cuprum-verify-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&tmp_dir)?;
    let pubkey_path = tmp_dir.join("pubkey.pem");
    let cleanup = || {
        let _ = std::fs::remove_dir_all(&tmp_dir);
    };

    if cert_raw.contains("BEGIN PUBLIC KEY") {
        std::fs::write(&pubkey_path, cert_raw.as_bytes())?;
    } else {
        let extract = Command::new("openssl")
            .args(["x509", "-in"])
            .arg(cert_path)
            .args(["-pubkey", "-noout"])
            .output();
        match extract {
            Ok(out) if out.status.success() && !out.stdout.is_empty() => {
                std::fs::write(&pubkey_path, &out.stdout)?;
            }
            Ok(out) => {
                cleanup();
                return Err(ReleaseVerifyError::InvalidSignature(format!(
                    "failed to extract public key from `{}`: {}",
                    cert_path.display(),
                    String::from_utf8_lossy(&out.stderr).trim()
                )));
            }
            Err(e) => {
                cleanup();
                return Err(ReleaseVerifyError::MissingTrustMaterial(format!(
                    "failed to execute openssl: {e}"
                )));
            }
        }
    }

    let verify = Command::new("openssl")
        .args(["dgst", "-sha256", "-verify"])
        .arg(&pubkey_path)
        .arg("-signature")
        .arg(signature_path)
        .arg(payload_path)
        .output();
    cleanup();
    match verify {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => Err(ReleaseVerifyError::InvalidSignature(format!(
            "openssl RSA-SHA256 verification failed for `{}`: {}",
            payload_path.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ))),
        Err(e) => Err(ReleaseVerifyError::MissingTrustMaterial(format!(
            "failed to execute openssl: {e}"
        ))),
    }
}

fn verify_cosign_bundle(
    bundle_path: &Path,
    artifact_path: &Path,
    identity_regex: &str,
    oidc_issuer: &str,
) -> Result<(), ReleaseVerifyError> {
    if !bundle_path.is_file() {
        return Err(ReleaseVerifyError::MissingTrustMaterial(format!(
            "cosign bundle `{}` not found",
            bundle_path.display()
        )));
    }
    let out = Command::new("cosign")
        .arg("verify-blob")
        .arg("--bundle")
        .arg(bundle_path)
        .arg("--certificate-identity-regexp")
        .arg(identity_regex)
        .arg("--certificate-oidc-issuer")
        .arg(oidc_issuer)
        .arg(artifact_path)
        .output()
        .map_err(|e| {
            ReleaseVerifyError::MissingTrustMaterial(format!("failed to invoke cosign: {e}"))
        })?;
    if !out.status.success() {
        return Err(ReleaseVerifyError::UnexpectedSigningIdentity(format!(
            "cosign bundle verification failed for `{}`: {}",
            artifact_path.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(())
}

pub fn verify_release(
    opts: &ReleaseVerifyOptions,
) -> Result<ReleaseVerifyResult, ReleaseVerifyError> {
    if !opts.manifest_path.is_file() {
        return Err(ReleaseVerifyError::InvalidManifest(format!(
            "manifest `{}` does not exist",
            opts.manifest_path.display()
        )));
    }
    if !opts.artifact_path.is_file() {
        return Err(ReleaseVerifyError::ChecksumMismatch(format!(
            "artifact `{}` does not exist",
            opts.artifact_path.display()
        )));
    }

    let mut signature_verified = false;
    let mut cosign_verified = false;

    if !opts.allow_unsigned_dev {
        let cert = opts.cert_path.as_deref().ok_or_else(|| {
            ReleaseVerifyError::MissingTrustMaterial(
                "trusted X.509 certificate (--cert) is required in production verification mode"
                    .to_string(),
            )
        })?;
        let sig = opts.signature_path.as_deref().ok_or_else(|| {
            ReleaseVerifyError::MissingTrustMaterial(
                "manifest detached signature (--signature) is required".to_string(),
            )
        })?;
        verify_x509_rsa_signature(cert, sig, &opts.manifest_path)?;
        signature_verified = true;

        if let Some(bundle) = &opts.cosign_bundle_path {
            verify_cosign_bundle(
                bundle,
                &opts.artifact_path,
                &opts.expected_identity_regex,
                &opts.expected_oidc_issuer,
            )?;
            cosign_verified = true;
        }
    }

    let raw_manifest = std::fs::read_to_string(&opts.manifest_path)?;
    let manifest: serde_json::Value = serde_json::from_str(&raw_manifest)
        .map_err(|e| ReleaseVerifyError::InvalidManifest(format!("invalid JSON: {e}")))?;

    let version = manifest
        .get("version")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ReleaseVerifyError::InvalidManifest("missing `version`".to_string()))?
        .to_string();

    if let Some(exp) = &opts.expected_version {
        let exp_norm = exp.trim().trim_start_matches('v');
        let act_norm = version.trim_start_matches('v');
        if !exp_norm.is_empty() && exp_norm != act_norm {
            return Err(ReleaseVerifyError::VersionMismatch {
                expected: exp_norm.to_string(),
                actual: act_norm.to_string(),
            });
        }
    }

    let mut signing_identity_verified = false;
    if !opts.allow_unsigned_dev {
        if let Some(signing) = manifest.get("signing") {
            let issuer = signing
                .get("oidc_issuer")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let id_pat = signing
                .get("certificate_identity_pattern")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if issuer != opts.expected_oidc_issuer {
                return Err(ReleaseVerifyError::UnexpectedSigningIdentity(format!(
                    "manifest signing.oidc_issuer `{issuer}` != expected `{}`",
                    opts.expected_oidc_issuer
                )));
            }
            if !id_pat.contains("callmetechnophile/cuprum")
                && id_pat != opts.expected_identity_regex
            {
                return Err(ReleaseVerifyError::UnexpectedSigningIdentity(format!(
                    "manifest signing.certificate_identity_pattern `{id_pat}` does not match expected Cuprum repository identity"
                )));
            }
            signing_identity_verified = true;
        }
    }

    let target_arch = normalize_release_arch(&opts.target_arch);
    let art = manifest
        .get("artifacts")
        .and_then(|a| a.get(&target_arch))
        .ok_or_else(|| ReleaseVerifyError::ArchitectureMismatch {
            target: target_arch.clone(),
            reason: format!("manifest does not declare an artifact for `{target_arch}`"),
        })?;

    let art_arch = art
        .get("architecture")
        .and_then(|v| v.as_str())
        .map(normalize_release_arch)
        .unwrap_or_default();
    if art_arch != target_arch {
        return Err(ReleaseVerifyError::ArchitectureMismatch {
            target: target_arch,
            reason: format!(
                "manifest artifact architecture `{art_arch}` mismatches requested target"
            ),
        });
    }

    let expected_filename = art
        .get("filename")
        .and_then(|v| v.as_str())
        .ok_or_else(|| ReleaseVerifyError::InvalidManifest("artifact missing `filename`".into()))?;
    let expected_sha = art
        .get("sha256")
        .and_then(|v| v.as_str())
        .ok_or_else(|| ReleaseVerifyError::InvalidManifest("artifact missing `sha256`".into()))?;
    let expected_size = art
        .get("size_bytes")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| {
            ReleaseVerifyError::InvalidManifest("artifact missing `size_bytes`".into())
        })?;

    let actual_filename = opts
        .artifact_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    if actual_filename != expected_filename {
        return Err(ReleaseVerifyError::ChecksumMismatch(format!(
            "artifact filename `{actual_filename}` != manifest `{expected_filename}`"
        )));
    }

    let (actual_sha, actual_size) = compute_sha256_and_len(&opts.artifact_path)?;
    if actual_size != expected_size {
        return Err(ReleaseVerifyError::ChecksumMismatch(format!(
            "size mismatch for `{actual_filename}`: expected {expected_size} bytes, got {actual_size}"
        )));
    }
    if !actual_sha.eq_ignore_ascii_case(expected_sha) {
        return Err(ReleaseVerifyError::ChecksumMismatch(format!(
            "SHA-256 mismatch for `{actual_filename}`: expected `{expected_sha}`, got `{actual_sha}`"
        )));
    }

    let provenance_listed = manifest
        .get("provenance")
        .and_then(|p| p.get("attestation_subjects"))
        .and_then(|s| s.as_array())
        .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some(expected_filename)));

    if opts.require_provenance && !provenance_listed {
        return Err(ReleaseVerifyError::MissingProvenance(format!(
            "`{expected_filename}` is not declared in manifest.provenance.attestation_subjects"
        )));
    }

    Ok(ReleaseVerifyResult {
        verified: true,
        build_classification: if opts.allow_unsigned_dev {
            "DEVELOPMENT-ONLY-UNSIGNED".to_string()
        } else {
            "PRODUCTION-SIGNED".to_string()
        },
        version,
        commit: manifest
            .get("commit")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string(),
        architecture: target_arch,
        target_triple: art
            .get("target_triple")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string(),
        filename: expected_filename.to_string(),
        size_bytes: actual_size,
        sha256: actual_sha,
        signature_verified,
        cosign_verified,
        signing_identity_verified,
        provenance_listed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn generate_test_keypair(dir: &Path) -> Option<(PathBuf, PathBuf)> {
        let priv_path = dir.join("test-signing.key");
        let cert_path = dir.join("test-release-cert.pem");
        let out = Command::new("openssl")
            .args(["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout"])
            .arg(&priv_path)
            .arg("-out")
            .arg(&cert_path)
            .args(["-days", "1", "-subj", "/CN=Cuprum Release Test"])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        Some((priv_path, cert_path))
    }

    fn sign_file(priv_key: &Path, target: &Path, sig_out: &Path) {
        let out = Command::new("openssl")
            .args(["dgst", "-sha256", "-sign"])
            .arg(priv_key)
            .arg("-out")
            .arg(sig_out)
            .arg(target)
            .output()
            .expect("openssl sign");
        assert!(out.status.success(), "openssl sign failed");
    }

    fn write_sample_bundle(dir: &Path, issuer: &str, id_pat: &str) -> (PathBuf, PathBuf) {
        let artifact = dir.join("cuprum-linux-amd64.tar.gz");
        std::fs::write(&artifact, b"reproducible-release-archive-bytes").unwrap();
        let (sha, size) = compute_sha256_and_len(&artifact).unwrap();
        let manifest = dir.join("manifest.json");
        let doc = serde_json::json!({
            "schema_version": "1.0",
            "version": "0.1.0",
            "commit": "abcdef1234567",
            "signing": {
                "mechanism": "rsa-sha256-x509",
                "trust_root": "release-cert.pem",
                "oidc_issuer": issuer,
                "certificate_identity_pattern": id_pat,
            },
            "provenance": {
                "slsa_version": "1.0",
                "builder_id": "https://github.com/callmetechnophile/cuprum/.github/workflows/release.yml",
                "attestation_subjects": ["cuprum-linux-amd64.tar.gz"]
            },
            "artifacts": {
                "amd64": {
                    "filename": "cuprum-linux-amd64.tar.gz",
                    "architecture": "amd64",
                    "target_triple": "x86_64-unknown-linux-gnu",
                    "size_bytes": size,
                    "sha256": sha,
                }
            }
        });
        std::fs::write(&manifest, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
        (manifest, artifact)
    }

    #[test]
    fn release_verify_validates_signed_bundle_and_blocks_adversarial_failures() {
        let root = std::env::temp_dir().join(format!("cuprum-rel-verify-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let Some((priv_key, cert_path)) = generate_test_keypair(&root) else {
            let _ = std::fs::remove_dir_all(&root);
            return;
        };

        let (manifest, artifact) = write_sample_bundle(
            &root,
            DEFAULT_EXPECTED_OIDC_ISSUER,
            DEFAULT_EXPECTED_IDENTITY_REGEX,
        );
        let sig = root.join("manifest.json.sig");
        sign_file(&priv_key, &manifest, &sig);

        let base_opts = ReleaseVerifyOptions {
            manifest_path: manifest.clone(),
            signature_path: Some(sig.clone()),
            artifact_path: artifact.clone(),
            target_arch: "amd64".to_string(),
            cert_path: Some(cert_path.clone()),
            expected_version: Some("0.1.0".to_string()),
            expected_identity_regex: DEFAULT_EXPECTED_IDENTITY_REGEX.to_string(),
            expected_oidc_issuer: DEFAULT_EXPECTED_OIDC_ISSUER.to_string(),
            cosign_bundle_path: None,
            require_provenance: true,
            allow_unsigned_dev: false,
        };

        let ok = verify_release(&base_opts).expect("valid release must verify");
        assert!(ok.verified);
        assert_eq!(ok.build_classification, "PRODUCTION-SIGNED");
        assert!(ok.signature_verified);
        assert!(ok.signing_identity_verified);
        assert!(ok.provenance_listed);

        // 1. Missing cert fails closed
        let mut no_cert = base_opts.clone();
        no_cert.cert_path = None;
        assert!(matches!(
            verify_release(&no_cert),
            Err(ReleaseVerifyError::MissingTrustMaterial(_))
        ));

        // 2. Corrupted signature rejected
        let bad_sig = root.join("bad.sig");
        std::fs::write(&bad_sig, b"not-a-valid-rsa-signature").unwrap();
        let mut wrong_sig = base_opts.clone();
        wrong_sig.signature_path = Some(bad_sig);
        assert!(matches!(
            verify_release(&wrong_sig),
            Err(ReleaseVerifyError::InvalidSignature(_))
        ));

        // 3. Version mismatch rejected
        let mut wrong_ver = base_opts.clone();
        wrong_ver.expected_version = Some("9.9.9".to_string());
        assert!(matches!(
            verify_release(&wrong_ver),
            Err(ReleaseVerifyError::VersionMismatch { .. })
        ));

        // 4. Architecture mismatch rejected
        let mut wrong_arch = base_opts.clone();
        wrong_arch.target_arch = "arm64".to_string();
        assert!(matches!(
            verify_release(&wrong_arch),
            Err(ReleaseVerifyError::ArchitectureMismatch { .. })
        ));

        // 5. Tampered artifact rejected
        std::fs::write(&artifact, b"tampered-release-archive-bytes-modified!").unwrap();
        assert!(matches!(
            verify_release(&base_opts),
            Err(ReleaseVerifyError::ChecksumMismatch(_))
        ));

        // 6. Unexpected signing identity rejected
        let (evil_manifest, evil_artifact) = write_sample_bundle(
            &root,
            "https://evil-issuer.invalid",
            "https://github.com/attacker/fork",
        );
        let evil_sig = root.join("evil.sig");
        sign_file(&priv_key, &evil_manifest, &evil_sig);
        let mut evil_opts = base_opts.clone();
        evil_opts.manifest_path = evil_manifest.clone();
        evil_opts.signature_path = Some(evil_sig);
        evil_opts.artifact_path = evil_artifact.clone();
        assert!(matches!(
            verify_release(&evil_opts),
            Err(ReleaseVerifyError::UnexpectedSigningIdentity(_))
        ));

        // 7. Development-only unsigned mode labels clearly while still enforcing SHA-256
        let dev_opts = ReleaseVerifyOptions {
            manifest_path: evil_manifest,
            signature_path: None,
            artifact_path: evil_artifact,
            target_arch: "amd64".to_string(),
            cert_path: None,
            expected_version: Some("0.1.0".to_string()),
            expected_identity_regex: DEFAULT_EXPECTED_IDENTITY_REGEX.to_string(),
            expected_oidc_issuer: DEFAULT_EXPECTED_OIDC_ISSUER.to_string(),
            cosign_bundle_path: None,
            require_provenance: false,
            allow_unsigned_dev: true,
        };
        let dev_res = verify_release(&dev_opts).expect("dev mode checks sha256");
        assert_eq!(dev_res.build_classification, "DEVELOPMENT-ONLY-UNSIGNED");
        assert!(!dev_res.signature_verified);

        let _ = std::fs::remove_dir_all(&root);
    }
}
