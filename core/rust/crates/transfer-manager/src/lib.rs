//! Data transfer manifest preparation, authorization checks, and checksum validation.

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum TransferError {
    #[error("data transfer to `{destination}` blocked until user approves manifest of {total_bytes} bytes")]
    AuthorizationRequired {
        destination: String,
        total_bytes: u64,
    },
    #[error("checksum mismatch for `{file}`: expected `{expected}`, got `{actual}`")]
    ChecksumMismatch {
        file: String,
        expected: String,
        actual: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferItem {
    pub relative_path: String,
    pub size_bytes: u64,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferManifest {
    pub destination: String,
    pub items: Vec<TransferItem>,
    pub total_bytes: u64,
    pub user_authorized: bool,
}

impl TransferManifest {
    pub fn new(destination: impl Into<String>, items: Vec<TransferItem>) -> Self {
        let total_bytes = items.iter().map(|i| i.size_bytes).sum();
        Self {
            destination: destination.into(),
            items,
            total_bytes,
            user_authorized: false,
        }
    }

    pub fn authorize(&mut self) {
        self.user_authorized = true;
    }

    pub fn ensure_authorized(&self) -> Result<(), TransferError> {
        if !self.user_authorized {
            return Err(TransferError::AuthorizationRequired {
                destination: self.destination.clone(),
                total_bytes: self.total_bytes,
            });
        }
        Ok(())
    }
}

pub fn verify_checksum(file: &str, expected: &str, actual: &str) -> Result<(), TransferError> {
    if expected != actual {
        return Err(TransferError::ChecksumMismatch {
            file: file.to_string(),
            expected: expected.to_string(),
            actual: actual.to_string(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_authorization_before_transfer() {
        let mut manifest = TransferManifest::new(
            "google_colab",
            vec![TransferItem {
                relative_path: "mesh.msh".to_string(),
                size_bytes: 1024,
                sha256: Some("abc".to_string()),
            }],
        );
        assert!(manifest.ensure_authorized().is_err());
        manifest.authorize();
        assert!(manifest.ensure_authorized().is_ok());
    }
}
