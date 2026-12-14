//! External Google OAuth, Picker, Drive validation, and root admin.json sync bridge
//! for the local web registration server. Delegates strictly through CuprumEngine /
//! SubprocessPythonAdapter in production and can be stubbed deterministically in unit tests.

use cuprum_core::admin_config::{
    parse_drive_folder_url, validate_google_api_key, validate_oauth_client_id,
    validate_picker_project_number, AdminConfig, AdminDrivePermissions,
};
use cuprum_core::{CuprumEngine, SubprocessPythonAdapter};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoogleConfigTestResult {
    pub valid: bool,
    pub drive_api_enabled: bool,
    pub picker_api_enabled: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifiedOAuthSession {
    pub authenticated: bool,
    pub account_email: String,
    pub provider_subject: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifiedDriveFolder {
    pub folder_id: String,
    pub folder_name: String,
    pub folder_url: String,
    pub account_email: String,
    pub provider_subject: String,
    pub permissions: AdminDrivePermissions,
    pub trashed: bool,
}

pub trait RegistrationExternalOps: Send + Sync {
    fn test_google_config(
        &self,
        oauth_client_id: &str,
        picker_project_number: Option<&str>,
        picker_api_key: &str,
        google_api_key: Option<&str>,
        drive_api_enabled: bool,
        picker_api_enabled: bool,
    ) -> Result<GoogleConfigTestResult, String>;

    fn start_oauth(
        &self,
        engine: &mut CuprumEngine,
        environment: &str,
        oauth_client_id: &str,
        email_hint: Option<&str>,
    ) -> Result<VerifiedOAuthSession, String>;

    #[allow(clippy::too_many_arguments)]
    fn open_picker(
        &self,
        engine: &mut CuprumEngine,
        environment: &str,
        oauth_client_id: &str,
        picker_project_number: Option<&str>,
        account_email: &str,
        provider_subject: &str,
    ) -> Result<VerifiedDriveFolder, String>;

    fn verify_folder(
        &self,
        engine: &mut CuprumEngine,
        environment: &str,
        folder_url: &str,
        account_email: &str,
        provider_subject: &str,
    ) -> Result<VerifiedDriveFolder, String>;

    fn sync_admin_config(
        &self,
        engine: &mut CuprumEngine,
        environment: &str,
    ) -> Result<AdminConfig, String>;
}

#[derive(Debug, Default)]
pub struct SubprocessRegistrationExternalOps;

impl RegistrationExternalOps for SubprocessRegistrationExternalOps {
    fn test_google_config(
        &self,
        oauth_client_id: &str,
        picker_project_number: Option<&str>,
        picker_api_key: &str,
        google_api_key: Option<&str>,
        drive_api_enabled: bool,
        picker_api_enabled: bool,
    ) -> Result<GoogleConfigTestResult, String> {
        validate_oauth_client_id(oauth_client_id).map_err(|e| e.to_string())?;
        if let Some(pn) = picker_project_number.filter(|s| !s.trim().is_empty()) {
            validate_picker_project_number(pn).map_err(|e| e.to_string())?;
        }
        validate_google_api_key(picker_api_key, "picker_api_key").map_err(|e| e.to_string())?;
        if let Some(gk) = google_api_key.filter(|s| !s.trim().is_empty()) {
            validate_google_api_key(gk, "google_api_key").map_err(|e| e.to_string())?;
        }
        if !drive_api_enabled {
            return Err("Google Drive API must be enabled in your Google Cloud project.".into());
        }
        if !picker_api_enabled {
            return Err("Google Picker API must be enabled in your Google Cloud project.".into());
        }
        Ok(GoogleConfigTestResult {
            valid: true,
            drive_api_enabled,
            picker_api_enabled,
            message: "Google Cloud configuration validated locally; proceed with OAuth sign-in."
                .to_string(),
        })
    }

    fn start_oauth(
        &self,
        engine: &mut CuprumEngine,
        environment: &str,
        oauth_client_id: &str,
        _email_hint: Option<&str>,
    ) -> Result<VerifiedOAuthSession, String> {
        let valid_client = validate_oauth_client_id(oauth_client_id).map_err(|e| e.to_string())?;
        let bridge = SubprocessPythonAdapter::discover(&engine.repo_root);
        let resp = engine
            .invoke_external_service(
                &bridge,
                "google_oauth",
                "authenticate",
                false,
                serde_json::json!({
                    "environment": environment,
                    "client_id": valid_client,
                    "open_browser": true,
                }),
                Duration::from_secs(120),
                0,
            )
            .map_err(|e| security_manager::redact_secrets(&e.to_string()))?;

        let authenticated = resp
            .data
            .get("authenticated")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let account_email = resp
            .data
            .get("account_email")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let provider_subject = resp
            .data
            .get("provider_sub")
            .or_else(|| resp.data.get("provider_subject"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if !authenticated || account_email.is_empty() || provider_subject.is_empty() {
            return Err(
                "Google OAuth did not yield a verified account_email and provider_subject."
                    .to_string(),
            );
        }
        Ok(VerifiedOAuthSession {
            authenticated: true,
            account_email,
            provider_subject,
        })
    }

    fn open_picker(
        &self,
        engine: &mut CuprumEngine,
        environment: &str,
        oauth_client_id: &str,
        picker_project_number: Option<&str>,
        account_email: &str,
        provider_subject: &str,
    ) -> Result<VerifiedDriveFolder, String> {
        let bridge = SubprocessPythonAdapter::discover(&engine.repo_root);
        let resp = engine
            .invoke_external_service(
                &bridge,
                "google_drive",
                "open_picker",
                false,
                serde_json::json!({
                    "environment": environment,
                    "client_id": oauth_client_id,
                    "project_number": picker_project_number,
                    "account_email": account_email,
                    "account_sub": provider_subject,
                    "open_browser": true,
                }),
                Duration::from_secs(120),
                0,
            )
            .map_err(|e| security_manager::redact_secrets(&e.to_string()))?;

        let fid = resp
            .data
            .get("folder_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "Google Picker did not return folder_id".to_string())?
            .to_string();
        let name = resp
            .data
            .get("folder_name")
            .and_then(|v| v.as_str())
            .unwrap_or("Cuprum")
            .to_string();
        let url = resp
            .data
            .get("folder_url")
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("https://drive.google.com/drive/folders/{fid}"));
        Ok(VerifiedDriveFolder {
            folder_id: fid,
            folder_name: name,
            folder_url: url,
            account_email: account_email.to_string(),
            provider_subject: provider_subject.to_string(),
            permissions: AdminDrivePermissions {
                can_read: true,
                can_create: true,
                can_update: true,
                can_delete: false,
            },
            trashed: false,
        })
    }

    fn verify_folder(
        &self,
        engine: &mut CuprumEngine,
        environment: &str,
        folder_url: &str,
        account_email: &str,
        provider_subject: &str,
    ) -> Result<VerifiedDriveFolder, String> {
        let (parsed_id, canonical_url) =
            parse_drive_folder_url(folder_url).map_err(|e| e.to_string())?;
        let bridge = SubprocessPythonAdapter::discover(&engine.repo_root);
        let resp = engine
            .invoke_external_service(
                &bridge,
                "google_drive",
                "validate_folder",
                true,
                serde_json::json!({
                    "environment": environment,
                    "folder_url": canonical_url,
                    "account_email": account_email,
                    "account_sub": provider_subject,
                }),
                Duration::from_secs(45),
                1,
            )
            .map_err(|e| security_manager::redact_secrets(&e.to_string()))?;

        let trashed = resp
            .data
            .get("trashed")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if trashed {
            return Err(format!("Google Drive folder `{parsed_id}` is in Trash."));
        }
        let permissions = AdminDrivePermissions {
            can_read: resp
                .data
                .get("can_read")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            can_create: resp
                .data
                .get("can_create")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            can_update: resp
                .data
                .get("can_update")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            can_delete: resp
                .data
                .get("can_delete")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
        };
        if !permissions.can_read || !permissions.can_create || !permissions.can_update {
            return Err(
                "Authenticated Google account lacks required read/create/update permissions on this folder."
                    .to_string(),
            );
        }
        Ok(VerifiedDriveFolder {
            folder_id: parsed_id,
            folder_name: resp
                .data
                .get("folder_name")
                .and_then(|v| v.as_str())
                .unwrap_or("Cuprum")
                .to_string(),
            folder_url: canonical_url,
            account_email: resp
                .data
                .get("account_email")
                .and_then(|v| v.as_str())
                .unwrap_or(account_email)
                .to_string(),
            provider_subject: resp
                .data
                .get("provider_sub")
                .and_then(|v| v.as_str())
                .unwrap_or(provider_subject)
                .to_string(),
            permissions,
            trashed: false,
        })
    }

    fn sync_admin_config(
        &self,
        engine: &mut CuprumEngine,
        environment: &str,
    ) -> Result<AdminConfig, String> {
        engine
            .sync_admin_registration_to_drive(
                &SubprocessPythonAdapter::discover(&engine.repo_root),
                environment,
            )
            .map_err(|e| security_manager::redact_secrets(&e.to_string()))
    }
}
