//! Security policy validation, path sanitization, and credential redaction.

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

/// Redacts OAuth bearer tokens, refresh tokens, auth codes, client secrets, API keys, and raw token patterns.
pub fn redact_secrets(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    for line in input.lines() {
        let lower = line.to_ascii_lowercase();
        let has_sensitive_key = lower.contains("access_token")
            || lower.contains("refresh_token")
            || lower.contains("id_token")
            || lower.contains("client_secret")
            || lower.contains("code_verifier")
            || lower.contains("authorization_code")
            || lower.contains("picker_api_key")
            || lower.contains("api_key")
            || lower.contains("authorization: bearer")
            || lower.contains("bearer ")
            || lower.contains("oauth_token")
            || lower.contains("code=")
            || lower.contains("token=")
            || lower.contains("\"code\"")
            || lower.contains("'code'")
            || line.contains("ya29.")
            || line.contains("1//")
            || line.contains("GOCSPX-")
            || line.contains("AIza");
        if has_sensitive_key {
            let mut scrubbed = line.to_string();
            for marker in ["ya29.", "1//", "GOCSPX-", "AIza"] {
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

    #[test]
    fn rejects_parent_traversal() {
        assert!(validate_relative_path(Path::new("../secrets.json")).is_err());
        assert!(validate_relative_path(Path::new("projects/sim1/netlist.sp")).is_ok());
    }

    #[test]
    fn redacts_oauth_tokens() {
        let log = "INFO sync start\nAuthorization: Bearer ya29.secret-token\nclient_secret=supersecret\nDONE";
        let clean = redact_secrets(log);
        assert!(!clean.contains("ya29.secret-token"));
        assert!(!clean.contains("supersecret"));
        assert!(clean.contains("[REDACTED]"));
        assert!(clean.contains("INFO sync start"));

        let raw = "ya29.unlabeled-access\nGOCSPX-fake-secret\nAIzaFakeApiKeyValue\n{'code_verifier': 'abc'}";
        let clean_raw = redact_secrets(raw);
        assert!(!clean_raw.contains("unlabeled-access"));
        assert!(!clean_raw.contains("GOCSPX-"));
        assert!(!clean_raw.contains("AIzaFake"));
        assert!(!clean_raw.contains("abc"));
    }

    #[test]
    fn denies_unauthorized_privileged_container() {
        assert!(check_container_privilege("openocd", true, false).is_err());
        assert!(check_container_privilege("openocd", true, true).is_ok());
    }
}
