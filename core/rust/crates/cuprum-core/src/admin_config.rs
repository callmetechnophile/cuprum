//! Authoritative local `admin.json` schema, field/image/calendar validators,
//! AES-256-GCM API credential encryption bindings, atomic storage, backup recovery,
//! and configuration lifecycle management.

use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use security_manager::{
    current_os_user_id, redact_secrets, CryptoError, EncryptedCredential, MasterKeyStore,
    ProtectedSecret, SecurityError,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use thiserror::Error;
use uuid::Uuid;

pub const ADMIN_SCHEMA_VERSION: &str = "1.0.0";
pub const MAX_LOGO_UPLOAD_BYTES: usize = 2 * 1024 * 1024; // 2 MiB
pub const DOB_PRIVACY_EXPLANATION: &str =
    "Optional workstation personalization metadata stored strictly locally; excluded from Google Drive synchronization unless explicitly opted in. Never used to infer age or eligibility.";

#[derive(Debug, Error)]
pub enum AdminConfigError {
    #[error("validation failed on `{field}`: {message}")]
    Validation { field: String, message: String },
    #[error("username `{0}` is already registered for the current operating-system user")]
    UsernameCollision(String),
    #[error("registration configuration has not been completed")]
    NotRegistered,
    #[error("corrupted admin configuration: {0}")]
    CorruptedConfig(String),
    #[error("no valid backup found at `{0}` to repair admin configuration")]
    BackupUnavailable(String),
    #[error("secret policy violation: {0}")]
    SecretPolicyViolation(String),
    #[error("I/O error in admin configuration store: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON error in admin configuration store: {0}")]
    Json(#[from] serde_json::Error),
    #[error("SQLite error in admin configuration store: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Security(#[from] SecurityError),
    #[error(transparent)]
    Crypto(#[from] CryptoError),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminStoragePaths {
    pub base_dir: PathBuf,
    pub config_path: PathBuf,
    pub backup_path: PathBuf,
    pub profile_assets_dir: PathBuf,
}

impl AdminStoragePaths {
    pub fn from_base_dir(base_dir: impl AsRef<Path>) -> Self {
        let base = base_dir.as_ref().to_path_buf();
        Self {
            config_path: base.join("config").join("admin.json"),
            backup_path: base.join("config").join("admin.json.bak"),
            profile_assets_dir: base.join("assets").join("profile"),
            base_dir: base,
        }
    }

    pub fn discover_default() -> Self {
        if let Ok(explicit) = std::env::var("CUPRUM_ADMIN_HOME") {
            let trimmed = explicit.trim();
            if !trimmed.is_empty() {
                return Self::from_base_dir(PathBuf::from(trimmed));
            }
        }
        #[cfg(windows)]
        {
            if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
                if !local_app.trim().is_empty() {
                    return Self::from_base_dir(PathBuf::from(local_app).join("Cuprum"));
                }
            }
            Self::from_base_dir(std::env::temp_dir().join("Cuprum"))
        }
        #[cfg(unix)]
        {
            if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
                if !xdg.trim().is_empty() {
                    return Self::from_base_dir(PathBuf::from(xdg).join("cuprum"));
                }
            }
            if let Ok(home) = std::env::var("HOME") {
                if !home.trim().is_empty() {
                    return Self::from_base_dir(PathBuf::from(home).join(".config").join("cuprum"));
                }
            }
            Self::from_base_dir(PathBuf::from("/tmp/cuprum-config"))
        }
    }

    pub fn ensure_directories(&self) -> Result<(), AdminConfigError> {
        let config_dir = self.config_path.parent().unwrap_or_else(|| Path::new("."));
        for d in [&self.base_dir, config_dir, &self.profile_assets_dir] {
            std::fs::create_dir_all(d)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdminApplicationMeta {
    pub name: String,
    pub configuration_type: String,
}

impl Default for AdminApplicationMeta {
    fn default() -> Self {
        Self {
            name: "Cuprum".to_string(),
            configuration_type: "user_profile".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdminProfile {
    pub user_id: String,
    pub full_name: String,
    pub username: String,
    pub email: String,
    pub date_of_birth: Option<String>,
    pub profile_logo: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdminAppearance {
    pub theme: String,
    pub accent: String,
}

impl Default for AdminAppearance {
    fn default() -> Self {
        Self {
            theme: "dark-technical".to_string(),
            accent: "copper".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdminAuthentication {
    pub provider: String,
    pub provider_subject: String,
    pub account_email: String,
    pub authentication_status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdminDrivePermissions {
    pub can_read: bool,
    pub can_create: bool,
    pub can_update: bool,
    pub can_delete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdminDriveFolder {
    pub folder_id: String,
    pub folder_name: String,
    pub folder_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permissions: Option<AdminDrivePermissions>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdminGoogleConfig {
    pub oauth_client_id: String,
    pub drive_api_enabled: bool,
    pub picker_api_enabled: bool,
    #[serde(default)]
    pub picker_project_number: Option<String>,
    pub picker_api_key_reference: String,
    #[serde(default)]
    pub encrypted_picker_api_key: Option<EncryptedCredential>,
    #[serde(default)]
    pub encrypted_google_api_key: Option<EncryptedCredential>,
    pub drive_folder: AdminDriveFolder,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdminStorageSection {
    pub local_configuration: bool,
    #[serde(default)]
    pub local_config_path: Option<String>,
    pub drive_synchronization: bool,
    pub synchronize_date_of_birth: bool,
    pub synchronize_profile_logo: bool,
    #[serde(default = "default_sync_status")]
    pub sync_status: String,
    #[serde(default)]
    pub last_sync_at: Option<String>,
    #[serde(default)]
    pub drive_file_id: Option<String>,
    #[serde(default)]
    pub drive_file_sha256: Option<String>,
    #[serde(default)]
    pub last_sync_error: Option<String>,
}

fn default_sync_status() -> String {
    "pending".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdminRegistrationMeta {
    pub completed: bool,
    pub created_at: String,
    pub last_updated: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdminConfig {
    pub schema_version: String,
    pub application: AdminApplicationMeta,
    pub profile: AdminProfile,
    #[serde(default)]
    pub appearance: Option<AdminAppearance>,
    pub authentication: AdminAuthentication,
    pub google: AdminGoogleConfig,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub third_party_credentials: BTreeMap<String, EncryptedCredential>,
    pub storage: AdminStorageSection,
    pub registration: AdminRegistrationMeta,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogoImageFormat {
    Png,
    Jpeg,
    Webp,
}

impl LogoImageFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
        }
    }

    pub fn mime_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredLogoResult {
    pub relative_path: String,
    pub absolute_path: PathBuf,
    pub format: LogoImageFormat,
    pub size_bytes: usize,
    pub sha256: String,
}

pub fn validate_full_name(name: &str) -> Result<String, AdminConfigError> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > 120 {
        return Err(AdminConfigError::Validation {
            field: "full_name".to_string(),
            message: "Full name must be between 1 and 120 characters.".to_string(),
        });
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(AdminConfigError::Validation {
            field: "full_name".to_string(),
            message: "Full name must not contain control characters.".to_string(),
        });
    }
    Ok(trimmed.to_string())
}

pub fn validate_username(username: &str) -> Result<String, AdminConfigError> {
    let trimmed = username.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() < 3 || bytes.len() > 32 {
        return Err(AdminConfigError::Validation {
            field: "username".to_string(),
            message: "Username must be 3 to 32 characters (letters, digits, '_', '-').".to_string(),
        });
    }
    if !bytes[0].is_ascii_alphabetic()
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(AdminConfigError::Validation {
            field: "username".to_string(),
            message: "Username must start with an ASCII letter and contain only [a-zA-Z0-9_-]."
                .to_string(),
        });
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "root" | "admin" | "administrator" | "system" | "default" | "null" | "undefined"
    ) {
        return Err(AdminConfigError::Validation {
            field: "username".to_string(),
            message: format!("Username `{trimmed}` is reserved; choose a distinct username."),
        });
    }
    Ok(trimmed.to_string())
}

pub fn validate_email(email: &str) -> Result<String, AdminConfigError> {
    let trimmed = email.trim();
    if trimmed.is_empty()
        || trimmed.len() > 254
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(AdminConfigError::Validation {
            field: "email".to_string(),
            message: "Enter a valid email address without spaces.".to_string(),
        });
    }
    let Some((local, domain)) = trimmed.split_once('@') else {
        return Err(AdminConfigError::Validation {
            field: "email".to_string(),
            message: "Email address must include '@' and a domain.".to_string(),
        });
    };
    if local.is_empty()
        || domain.len() < 3
        || !domain.contains('.')
        || domain.starts_with('.')
        || domain.ends_with('.')
        || domain.contains("..")
        || domain.contains('@')
    {
        return Err(AdminConfigError::Validation {
            field: "email".to_string(),
            message: "Email domain format is invalid.".to_string(),
        });
    }
    Ok(trimmed.to_string())
}

pub fn validate_date_of_birth(raw: &str) -> Result<String, AdminConfigError> {
    let trimmed = raw.trim();
    let parsed = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d").map_err(|_| {
        AdminConfigError::Validation {
            field: "date_of_birth".to_string(),
            message: "Date of birth must be a valid calendar date in YYYY-MM-DD format."
                .to_string(),
        }
    })?;
    if parsed.format("%Y-%m-%d").to_string() != trimmed {
        return Err(AdminConfigError::Validation {
            field: "date_of_birth".to_string(),
            message: "Date of birth must strictly match YYYY-MM-DD.".to_string(),
        });
    }
    if parsed < NaiveDate::from_ymd_opt(1900, 1, 1).expect("valid date") {
        return Err(AdminConfigError::Validation {
            field: "date_of_birth".to_string(),
            message: "Date of birth cannot precede 1900-01-01.".to_string(),
        });
    }
    let today = Utc::now().date_naive();
    if parsed > today {
        return Err(AdminConfigError::Validation {
            field: "date_of_birth".to_string(),
            message: "Date of birth cannot be in the future.".to_string(),
        });
    }
    Ok(trimmed.to_string())
}

pub fn detect_verified_logo_format(bytes: &[u8]) -> Result<LogoImageFormat, AdminConfigError> {
    if bytes.is_empty() {
        return Err(AdminConfigError::Validation {
            field: "profile_logo".to_string(),
            message: "Uploaded logo file is empty.".to_string(),
        });
    }
    if bytes.len() > MAX_LOGO_UPLOAD_BYTES {
        return Err(AdminConfigError::Validation {
            field: "profile_logo".to_string(),
            message: format!(
                "Profile logo exceeds the maximum size of {} bytes (got {}).",
                MAX_LOGO_UPLOAD_BYTES,
                bytes.len()
            ),
        });
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(256)]).to_ascii_lowercase();
    if head.contains("<svg")
        || head.contains("<html")
        || head.contains("<!doctype")
        || head.contains("<script")
    {
        return Err(AdminConfigError::Validation {
            field: "profile_logo".to_string(),
            message: "SVG, HTML, and script payloads are rejected; upload PNG, JPEG, or WebP."
                .to_string(),
        });
    }
    // PNG magic: 89 50 4E 47 0D 0A 1A 0A + IHDR chunk header
    if bytes.len() >= 24
        && bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
        && &bytes[12..16] == b"IHDR"
    {
        return Ok(LogoImageFormat::Png);
    }
    // JPEG magic: FF D8 FF ... FF D9 (or >= 12 bytes with JFIF/Exif marker)
    if bytes.len() >= 12
        && bytes.starts_with(&[0xFF, 0xD8, 0xFF])
        && (bytes.ends_with(&[0xFF, 0xD9])
            || bytes.windows(4).any(|w| w == b"JFIF" || w == b"Exif"))
    {
        return Ok(LogoImageFormat::Jpeg);
    }
    // WebP magic: RIFF <4 bytes> WEBP
    if bytes.len() >= 16 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Ok(LogoImageFormat::Webp);
    }
    Err(AdminConfigError::Validation {
        field: "profile_logo".to_string(),
        message: "Unsupported or invalid image signature; upload a valid PNG, JPEG, or WebP file."
            .to_string(),
    })
}

pub fn save_sanitized_profile_logo(
    paths: &AdminStoragePaths,
    bytes: &[u8],
) -> Result<StoredLogoResult, AdminConfigError> {
    let format = detect_verified_logo_format(bytes)?;
    paths.ensure_directories()?;
    let ext = format.extension();
    for old_ext in ["png", "jpg", "jpeg", "webp"] {
        let candidate = paths.profile_assets_dir.join(format!("logo.{old_ext}"));
        if old_ext != ext && candidate.exists() {
            let _ = std::fs::remove_file(candidate);
        }
    }
    let rel_path = format!("assets/profile/logo.{ext}");
    let dest = paths.profile_assets_dir.join(format!("logo.{ext}"));
    atomic_write_bytes(&dest, bytes)?;
    let sha = format!("{:x}", Sha256::digest(bytes));
    Ok(StoredLogoResult {
        relative_path: rel_path,
        absolute_path: dest,
        format,
        size_bytes: bytes.len(),
        sha256: sha,
    })
}

pub fn validate_oauth_client_id(raw: &str) -> Result<String, AdminConfigError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
        || !trimmed.ends_with(".apps.googleusercontent.com")
        || trimmed.len() <= ".apps.googleusercontent.com".len()
    {
        return Err(AdminConfigError::Validation {
            field: "oauth_client_id".to_string(),
            message: "Google OAuth Client ID must match `<id>.apps.googleusercontent.com`."
                .to_string(),
        });
    }
    Ok(trimmed.to_string())
}

pub fn validate_picker_project_number(raw: &str) -> Result<String, AdminConfigError> {
    let trimmed = raw.trim();
    if trimmed.len() < 6 || trimmed.len() > 24 || !trimmed.chars().all(|c| c.is_ascii_digit()) {
        return Err(AdminConfigError::Validation {
            field: "picker_project_number".to_string(),
            message: "Google Picker Project Number must be a 6-24 digit numeric Google Cloud project number."
                .to_string(),
        });
    }
    Ok(trimmed.to_string())
}

pub fn validate_google_api_key(raw: &str, field_name: &str) -> Result<String, AdminConfigError> {
    let trimmed = raw.trim();
    if trimmed.len() < 20
        || !trimmed.starts_with("AIza")
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(AdminConfigError::Validation {
            field: field_name.to_string(),
            message: format!("{field_name} must be a valid Google API key starting with `AIza`."),
        });
    }
    Ok(trimmed.to_string())
}

pub fn parse_drive_folder_url(url: &str) -> Result<(String, String), AdminConfigError> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://drive.google.com/") {
        return Err(AdminConfigError::Validation {
            field: "drive_folder_url".to_string(),
            message: "Google Drive folder link must use https://drive.google.com/...".to_string(),
        });
    }
    let candidate = if let Some(idx) = trimmed.find("/folders/") {
        let after = &trimmed[idx + "/folders/".len()..];
        after.split(['?', '#', '/']).next().unwrap_or("")
    } else if let Some(idx) = trimmed.find("id=") {
        let after = &trimmed[idx + 3..];
        after.split(['&', '#', '/']).next().unwrap_or("")
    } else {
        ""
    };
    if candidate.len() < 10
        || candidate.len() > 128
        || !candidate
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(AdminConfigError::Validation {
            field: "drive_folder_url".to_string(),
            message: "Could not extract a valid Google Drive folder ID from the supplied URL."
                .to_string(),
        });
    }
    Ok((
        candidate.to_string(),
        format!("https://drive.google.com/drive/folders/{candidate}"),
    ))
}

fn contains_forbidden_secret_material_inner(
    val: &serde_json::Value,
    in_encrypted_b64_field: bool,
) -> Option<String> {
    const FORBIDDEN_KEYS: [&str; 12] = [
        "access_token",
        "refresh_token",
        "id_token",
        "client_secret",
        "master_key",
        "key_b64",
        "private_key",
        "password",
        "passphrase",
        "oauth_token",
        "plaintext_api_key",
        "picker_api_key",
    ];
    match val {
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                let kl = k.to_ascii_lowercase();
                if FORBIDDEN_KEYS.contains(&kl.as_str()) {
                    return Some(format!("forbidden secret field `{k}` in admin.json"));
                }
                let next_encrypted = in_encrypted_b64_field
                    || kl == "ciphertext_b64"
                    || kl == "nonce_b64"
                    || kl == "wrapped_key_b64";
                if let Some(reason) = contains_forbidden_secret_material_inner(v, next_encrypted) {
                    return Some(reason);
                }
            }
            None
        }
        serde_json::Value::Array(arr) => {
            for item in arr {
                if let Some(reason) =
                    contains_forbidden_secret_material_inner(item, in_encrypted_b64_field)
                {
                    return Some(reason);
                }
            }
            None
        }
        serde_json::Value::String(s) => {
            if !in_encrypted_b64_field
                && (s.contains("ya29.")
                    || s.contains("1//")
                    || s.contains("GOCSPX-")
                    || s.contains("AIza")
                    || s.starts_with("data:image/"))
            {
                return Some(
                    "plaintext credential prefix or Base64 image URI forbidden inside admin.json"
                        .to_string(),
                );
            }
            None
        }
        _ => None,
    }
}

fn contains_forbidden_secret_material(val: &serde_json::Value) -> Option<String> {
    contains_forbidden_secret_material_inner(val, false)
}

pub fn validate_admin_config(cfg: &AdminConfig) -> Result<(), AdminConfigError> {
    if cfg.schema_version != ADMIN_SCHEMA_VERSION {
        return Err(AdminConfigError::Validation {
            field: "schema_version".to_string(),
            message: format!("Expected schema_version `{ADMIN_SCHEMA_VERSION}`"),
        });
    }
    if cfg.application.name != "Cuprum" || cfg.application.configuration_type != "user_profile" {
        return Err(AdminConfigError::Validation {
            field: "application".to_string(),
            message: "Invalid application descriptor in admin.json".to_string(),
        });
    }
    Uuid::parse_str(&cfg.profile.user_id).map_err(|_| AdminConfigError::Validation {
        field: "profile.user_id".to_string(),
        message: "profile.user_id must be a valid UUID".to_string(),
    })?;
    validate_full_name(&cfg.profile.full_name)?;
    validate_username(&cfg.profile.username)?;
    validate_email(&cfg.profile.email)?;
    if let Some(ref dob) = cfg.profile.date_of_birth {
        validate_date_of_birth(dob)?;
    }
    if let Some(ref logo) = cfg.profile.profile_logo {
        if !logo.starts_with("assets/profile/logo.")
            || logo.contains("..")
            || !matches!(
                logo.rsplit('.').next(),
                Some("png" | "jpg" | "jpeg" | "webp")
            )
        {
            return Err(AdminConfigError::Validation {
                field: "profile.profile_logo".to_string(),
                message: "profile_logo must be a sanitized relative path under assets/profile/"
                    .to_string(),
            });
        }
    }
    if let Some(ref app) = cfg.appearance {
        if !matches!(
            app.theme.as_str(),
            "dark-technical" | "dark-high-contrast" | "dark-slate"
        ) || !matches!(app.accent.as_str(), "copper" | "amber" | "cyan" | "emerald")
        {
            return Err(AdminConfigError::Validation {
                field: "appearance".to_string(),
                message: "Unsupported appearance theme or accent.".to_string(),
            });
        }
    }
    if cfg.authentication.provider != "google"
        || cfg.authentication.provider_subject.trim().is_empty()
    {
        return Err(AdminConfigError::Validation {
            field: "authentication".to_string(),
            message: "Verified Google authentication provider_subject is required.".to_string(),
        });
    }
    validate_email(&cfg.authentication.account_email)?;
    if !matches!(
        cfg.authentication.authentication_status.as_str(),
        "verified" | "reverification_required" | "disconnected"
    ) {
        return Err(AdminConfigError::Validation {
            field: "authentication.authentication_status".to_string(),
            message: "Invalid authentication_status".to_string(),
        });
    }
    validate_oauth_client_id(&cfg.google.oauth_client_id)?;
    if let Some(ref pn) = cfg.google.picker_project_number {
        validate_picker_project_number(pn)?;
    }
    if cfg.google.picker_api_key_reference.trim().is_empty() {
        return Err(AdminConfigError::Validation {
            field: "google.picker_api_key_reference".to_string(),
            message: "picker_api_key_reference must not be empty".to_string(),
        });
    }
    if let Some(ref enc_picker) = cfg.google.encrypted_picker_api_key {
        enc_picker.validate_structure()?;
    }
    if let Some(ref enc_gapi) = cfg.google.encrypted_google_api_key {
        enc_gapi.validate_structure()?;
    }
    for (service, cred) in &cfg.third_party_credentials {
        if service.trim().is_empty() {
            return Err(AdminConfigError::Validation {
                field: "third_party_credentials".to_string(),
                message: "third_party_credentials key must not be empty".to_string(),
            });
        }
        cred.validate_structure()?;
    }
    parse_drive_folder_url(&cfg.google.drive_folder.folder_url)?;
    if cfg.google.drive_folder.folder_name.trim().is_empty() {
        return Err(AdminConfigError::Validation {
            field: "google.drive_folder.folder_name".to_string(),
            message: "Drive folder_name must not be empty".to_string(),
        });
    }
    if !cfg.storage.local_configuration
        || !matches!(
            cfg.storage.sync_status.as_str(),
            "pending" | "synced" | "failed" | "local_only" | "conflict"
        )
    {
        return Err(AdminConfigError::Validation {
            field: "storage".to_string(),
            message: "Invalid storage configuration".to_string(),
        });
    }
    if DateTime::parse_from_rfc3339(&cfg.registration.created_at).is_err()
        || DateTime::parse_from_rfc3339(&cfg.registration.last_updated).is_err()
    {
        return Err(AdminConfigError::Validation {
            field: "registration".to_string(),
            message: "registration timestamps must be valid ISO-8601 RFC3339 strings".to_string(),
        });
    }

    let as_val = serde_json::to_value(cfg)?;
    if let Some(reason) = contains_forbidden_secret_material(&as_val) {
        return Err(AdminConfigError::SecretPolicyViolation(reason));
    }
    Ok(())
}

fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<(), AdminConfigError> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(
        ".{}.tmp.{}",
        path.file_name().and_then(|s| s.to_str()).unwrap_or("admin"),
        Uuid::new_v4()
    ));
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    #[cfg(not(unix))]
    {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(AdminConfigError::Io(err));
    }
    Ok(())
}

pub fn check_username_uniqueness(
    conn: &Connection,
    os_user_id: &str,
    username: &str,
    exclude_user_id: Option<&str>,
) -> Result<(), AdminConfigError> {
    let existing: Option<String> = conn
        .query_row(
            "SELECT user_id FROM admin_profiles WHERE os_user_id = ?1 AND LOWER(username) = LOWER(?2)",
            params![os_user_id, username.trim()],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(found_uid) = existing {
        if exclude_user_id != Some(found_uid.as_str()) {
            return Err(AdminConfigError::UsernameCollision(username.to_string()));
        }
    }
    Ok(())
}

pub fn save_admin_config(
    paths: &AdminStoragePaths,
    cfg: &AdminConfig,
    conn: Option<&Connection>,
    os_user_id_override: Option<&str>,
) -> Result<String, AdminConfigError> {
    validate_admin_config(cfg)?;
    let os_uid = os_user_id_override
        .map(ToString::to_string)
        .unwrap_or_else(current_os_user_id);
    if let Some(c) = conn {
        check_username_uniqueness(
            c,
            &os_uid,
            &cfg.profile.username,
            Some(&cfg.profile.user_id),
        )?;
    }

    paths.ensure_directories()?;

    let mut backup_sha: Option<String> = None;
    if paths.config_path.exists() {
        if let Ok(prev_bytes) = std::fs::read(&paths.config_path) {
            if let Ok(prev_cfg) = serde_json::from_slice::<AdminConfig>(&prev_bytes) {
                if validate_admin_config(&prev_cfg).is_ok() {
                    atomic_write_bytes(&paths.backup_path, &prev_bytes)?;
                    backup_sha = Some(format!("{:x}", Sha256::digest(&prev_bytes)));
                }
            }
        }
    }

    let serialized = serde_json::to_vec_pretty(cfg)?;
    let config_sha = format!("{:x}", Sha256::digest(&serialized));
    atomic_write_bytes(&paths.config_path, &serialized)?;
    if backup_sha.is_none() {
        atomic_write_bytes(&paths.backup_path, &serialized)?;
        backup_sha = Some(config_sha.clone());
    }

    if let Some(c) = conn {
        c.execute(
            "INSERT INTO admin_profiles
             (user_id, os_user_id, username, email, provider_sub, authentication_status, drive_folder_id, drive_file_id, sync_status, config_sha256, backup_sha256, last_sync_at, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
             ON CONFLICT(user_id) DO UPDATE SET
               os_user_id=excluded.os_user_id,
               username=excluded.username,
               email=excluded.email,
               provider_sub=excluded.provider_sub,
               authentication_status=excluded.authentication_status,
               drive_folder_id=excluded.drive_folder_id,
               drive_file_id=excluded.drive_file_id,
               sync_status=excluded.sync_status,
               config_sha256=excluded.config_sha256,
               backup_sha256=COALESCE(excluded.backup_sha256, admin_profiles.backup_sha256),
               last_sync_at=excluded.last_sync_at,
               updated_at=excluded.updated_at",
            params![
                cfg.profile.user_id,
                os_uid,
                cfg.profile.username,
                cfg.profile.email,
                cfg.authentication.provider_subject,
                cfg.authentication.authentication_status,
                cfg.google.drive_folder.folder_id,
                cfg.storage.drive_file_id,
                cfg.storage.sync_status,
                config_sha,
                backup_sha,
                cfg.storage.last_sync_at,
                cfg.registration.created_at,
                cfg.registration.last_updated,
            ],
        )?;
    }

    Ok(config_sha)
}

pub fn load_admin_config(paths: &AdminStoragePaths) -> Result<AdminConfig, AdminConfigError> {
    if !paths.config_path.exists() {
        return Err(AdminConfigError::NotRegistered);
    }
    let raw = std::fs::read(&paths.config_path)?;
    let cfg: AdminConfig = serde_json::from_slice(&raw).map_err(|e| {
        AdminConfigError::CorruptedConfig(format!(
            "Failed parsing `{}`: {e}",
            paths.config_path.display()
        ))
    })?;
    validate_admin_config(&cfg)?;
    Ok(cfg)
}

pub fn repair_admin_config_from_backup(
    paths: &AdminStoragePaths,
    conn: Option<&Connection>,
    os_user_id_override: Option<&str>,
) -> Result<AdminConfig, AdminConfigError> {
    if !paths.backup_path.exists() {
        return Err(AdminConfigError::BackupUnavailable(
            paths.backup_path.display().to_string(),
        ));
    }
    let raw = std::fs::read(&paths.backup_path)?;
    let backup_sha = format!("{:x}", Sha256::digest(&raw));
    let cfg: AdminConfig = serde_json::from_slice(&raw).map_err(|e| {
        AdminConfigError::CorruptedConfig(format!(
            "Backup `{}` is also corrupted: {e}",
            paths.backup_path.display()
        ))
    })?;
    validate_admin_config(&cfg)?;

    if let Some(c) = conn {
        let recorded_backup_sha: Option<String> = c
            .query_row(
                "SELECT backup_sha256 FROM admin_profiles WHERE user_id = ?1",
                params![cfg.profile.user_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        if let Some(expected_sha) = recorded_backup_sha {
            if expected_sha != backup_sha {
                return Err(AdminConfigError::CorruptedConfig(format!(
                    "Backup SHA-256 mismatch (expected {expected_sha}, got {backup_sha})"
                )));
            }
        }
    }

    save_admin_config(paths, &cfg, conn, os_user_id_override)?;
    Ok(cfg)
}

/// Applies user privacy toggles (`synchronize_date_of_birth`, `synchronize_profile_logo`)
/// and removes workstation-local filesystem paths before uploading `admin.json` to Google Drive.
pub fn build_drive_sync_payload(cfg: &AdminConfig) -> Result<AdminConfig, AdminConfigError> {
    validate_admin_config(cfg)?;
    let mut filtered = cfg.clone();
    if !filtered.storage.synchronize_date_of_birth {
        filtered.profile.date_of_birth = None;
    }
    if !filtered.storage.synchronize_profile_logo {
        filtered.profile.profile_logo = None;
    }
    filtered.storage.local_config_path = None;
    filtered.storage.last_sync_error = filtered
        .storage
        .last_sync_error
        .as_deref()
        .map(redact_secrets);

    let val = serde_json::to_value(&filtered)?;
    if let Some(reason) = contains_forbidden_secret_material(&val) {
        return Err(AdminConfigError::SecretPolicyViolation(reason));
    }
    Ok(filtered)
}

pub fn decrypt_admin_google_credentials(
    key_store: &MasterKeyStore,
    cfg: &AdminConfig,
) -> Result<(Option<ProtectedSecret>, Option<ProtectedSecret>), AdminConfigError> {
    let picker = match &cfg.google.encrypted_picker_api_key {
        Some(enc) => Some(key_store.decrypt_field("picker_api_key", enc)?),
        None => None,
    };
    let google_api = match &cfg.google.encrypted_google_api_key {
        Some(enc) => Some(key_store.decrypt_field("google_api_key", enc)?),
        None => None,
    };
    Ok((picker, google_api))
}

pub fn reencrypt_admin_credentials(
    key_store: &MasterKeyStore,
    cfg: &mut AdminConfig,
) -> Result<String, AdminConfigError> {
    let (new_ref, _) = key_store.rotate_master_key()?;
    if let Some(ref enc_picker) = cfg.google.encrypted_picker_api_key {
        cfg.google.encrypted_picker_api_key =
            Some(key_store.reencrypt_field("picker_api_key", enc_picker)?);
    }
    if let Some(ref enc_gapi) = cfg.google.encrypted_google_api_key {
        cfg.google.encrypted_google_api_key =
            Some(key_store.reencrypt_field("google_api_key", enc_gapi)?);
    }
    let mut updated_tp = BTreeMap::new();
    for (k, enc) in &cfg.third_party_credentials {
        updated_tp.insert(k.clone(), key_store.reencrypt_field(k, enc)?);
    }
    cfg.third_party_credentials = updated_tp;
    cfg.registration.last_updated = Utc::now().to_rfc3339();
    Ok(new_ref)
}

pub fn redact_admin_config_for_display(cfg: &AdminConfig) -> serde_json::Value {
    let summarize = |enc: &Option<EncryptedCredential>| -> serde_json::Value {
        match enc {
            Some(c) => serde_json::json!({
                "configured": true,
                "encryption_schema_version": c.encryption_schema_version,
                "algorithm": c.algorithm,
                "key_reference": c.key_reference,
                "ciphertext": "[ENCRYPTED_CIPHERTEXT]"
            }),
            None => serde_json::Value::Null,
        }
    };
    let mut third_party = HashMap::new();
    for (k, c) in &cfg.third_party_credentials {
        third_party.insert(
            k.clone(),
            serde_json::json!({
                "configured": true,
                "encryption_schema_version": c.encryption_schema_version,
                "algorithm": c.algorithm,
                "key_reference": c.key_reference,
                "ciphertext": "[ENCRYPTED_CIPHERTEXT]"
            }),
        );
    }
    serde_json::json!({
        "schema_version": cfg.schema_version,
        "application": cfg.application,
        "profile": cfg.profile,
        "appearance": cfg.appearance,
        "authentication": cfg.authentication,
        "google": {
            "oauth_client_id": cfg.google.oauth_client_id,
            "drive_api_enabled": cfg.google.drive_api_enabled,
            "picker_api_enabled": cfg.google.picker_api_enabled,
            "picker_project_number": cfg.google.picker_project_number,
            "picker_api_key_reference": cfg.google.picker_api_key_reference,
            "encrypted_picker_api_key": summarize(&cfg.google.encrypted_picker_api_key),
            "encrypted_google_api_key": summarize(&cfg.google.encrypted_google_api_key),
            "drive_folder": cfg.google.drive_folder,
        },
        "third_party_credentials": third_party,
        "storage": cfg.storage,
        "registration": cfg.registration,
    })
}

pub fn delete_admin_profile(
    paths: &AdminStoragePaths,
    conn: Option<&Connection>,
    user_id: Option<&str>,
) -> Result<(), AdminConfigError> {
    if paths.config_path.exists() {
        let _ = std::fs::remove_file(&paths.config_path);
    }
    if paths.backup_path.exists() {
        let _ = std::fs::remove_file(&paths.backup_path);
    }
    if paths.profile_assets_dir.exists() {
        for ext in ["png", "jpg", "jpeg", "webp"] {
            let p = paths.profile_assets_dir.join(format!("logo.{ext}"));
            if p.exists() {
                let _ = std::fs::remove_file(p);
            }
        }
    }
    if let (Some(c), Some(uid)) = (conn, user_id) {
        c.execute(
            "DELETE FROM admin_profiles WHERE user_id = ?1",
            params![uid],
        )?;
    }
    Ok(())
}
