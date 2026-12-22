//! M5 — Connected Account & External Integration Manager.
//!
//! Security & boundary guarantees (`docs/architecture/connected-accounts.md`):
//! - Supports explicit provider taxonomy (`github`, `google_drive`, `nextcloud`, `linear`, `slack`).
//! - Prefers OAuth2 PKCE (`S256`) / Device Flow and falls back to scoped API tokens only when needed.
//! - Encrypts all credentials at rest using `security_manager::MasterKeyStore` (AES-256-GCM + AAD)
//!   and NEVER exposes secrets in CLI output, IPC JSON, audit logs, or M2 graph nodes.
//! - Verifies connection, expiry, and least-privilege scopes before operations.
//! - Gates write/publish flows through M1 policy + explicit GitHub repository/visibility/branch confirmation.

use crate::graph_context::{
    FactKind, GraphContextBackend, GraphEntityKind, SqliteGraphContextStore, UpsertGraphEdgeInput,
    UpsertGraphNodeInput,
};
use crate::mutation_policy::{
    evaluate_and_record_mutation, ActionRiskLevel, EvaluateMutationInput,
};
use crate::projects::get_project_for_actor;
use jiff::Timestamp;
use rusqlite::{params, Connection, OptionalExtension};
use security_manager::{redact_secrets, EncryptedCredential, MasterKeyStore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum AccountIntegrationError {
    #[error("SQLite error in connected account manager: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("JSON error in connected account manager: {0}")]
    Json(#[from] serde_json::Error),
    #[error("credential store error: {0}")]
    Crypto(#[from] security_manager::CryptoError),
    #[error("unsupported or unconfigured provider `{0}`")]
    UnsupportedProvider(String),
    #[error("account unavailable, expired, or disconnected: {0}")]
    AccountUnavailable(String),
    #[error("insufficient scopes on `{account_id}`: missing `{missing:?}`")]
    InsufficientScope {
        account_id: String,
        missing: Vec<String>,
    },
    #[error("policy denied integration write: {0}")]
    PolicyDenied(String),
    #[error("explicit user confirmation required before publish: {0}")]
    ConfirmationRequired(String),
    #[error("invalid integration input: {0}")]
    InvalidInput(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntegrationCategory {
    #[serde(rename = "github")]
    GitHub,
    CloudDrive,
    Collaboration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntegrationProvider {
    #[serde(rename = "github")]
    GitHub,
    GoogleDrive,
    Nextcloud,
    Linear,
    Slack,
}

impl IntegrationProvider {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GitHub => "github",
            Self::GoogleDrive => "google_drive",
            Self::Nextcloud => "nextcloud",
            Self::Linear => "linear",
            Self::Slack => "slack",
        }
    }

    #[must_use]
    pub const fn category(self) -> IntegrationCategory {
        match self {
            Self::GitHub => IntegrationCategory::GitHub,
            Self::GoogleDrive | Self::Nextcloud => IntegrationCategory::CloudDrive,
            Self::Linear | Self::Slack => IntegrationCategory::Collaboration,
        }
    }

    #[must_use]
    pub const fn category_str(self) -> &'static str {
        match self.category() {
            IntegrationCategory::GitHub => "github",
            IntegrationCategory::CloudDrive => "cloud_drive",
            IntegrationCategory::Collaboration => "collaboration",
        }
    }

    #[must_use]
    pub const fn preferred_auth_flow(self) -> AuthFlowKind {
        match self {
            Self::GitHub | Self::GoogleDrive | Self::Nextcloud | Self::Slack => {
                AuthFlowKind::OAuthPkce
            }
            Self::Linear => AuthFlowKind::ScopedToken,
        }
    }

    pub fn parse(raw: &str) -> Result<Self, AccountIntegrationError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "github" => Ok(Self::GitHub),
            "google_drive" | "gdrive" | "drive" => Ok(Self::GoogleDrive),
            "nextcloud" => Ok(Self::Nextcloud),
            "linear" => Ok(Self::Linear),
            "slack" => Ok(Self::Slack),
            other => Err(AccountIntegrationError::UnsupportedProvider(
                other.to_string(),
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthFlowKind {
    OAuthPkce,
    OAuthDevice,
    ScopedToken,
}

impl AuthFlowKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OAuthPkce => "oauth_pkce",
            Self::OAuthDevice => "oauth_device",
            Self::ScopedToken => "scoped_token",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, AccountIntegrationError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "oauth_pkce" | "pkce" => Ok(Self::OAuthPkce),
            "oauth_device" | "device" => Ok(Self::OAuthDevice),
            "scoped_token" | "token" => Ok(Self::ScopedToken),
            other => Err(AccountIntegrationError::InvalidInput(format!(
                "unsupported auth_flow `{other}`"
            ))),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectedAccountRecord {
    pub account_id: String,
    pub owner_user_id: String,
    pub provider: IntegrationProvider,
    pub category: IntegrationCategory,
    pub account_label: String,
    pub external_subject: String,
    pub auth_flow: AuthFlowKind,
    pub scopes: Vec<String>,
    pub status: String,
    pub is_default: bool,
    pub masked_preview: String,
    pub expires_at: Option<String>,
    pub last_validated_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PkceChallengeBundle {
    pub method: String,
    pub code_challenge: String,
    pub code_verifier: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitHubPublishPreflight {
    pub account_id: String,
    pub account_label: String,
    pub owner: String,
    pub repo: String,
    pub visibility: String,
    pub branch: String,
    pub verified_scopes: Vec<String>,
    pub requires_confirmation: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitHubPublishOutcome {
    pub published: bool,
    pub preflight: GitHubPublishPreflight,
    pub policy_correlation_id: String,
    pub remote_ref: String,
}

fn base64url_nopad(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity((input.len() * 4).div_ceil(3));
    let mut i = 0;
    while i < input.len() {
        let b0 = input[i] as u32;
        let b1 = if i + 1 < input.len() {
            input[i + 1] as u32
        } else {
            0
        };
        let b2 = if i + 2 < input.len() {
            input[i + 2] as u32
        } else {
            0
        };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if i + 1 < input.len() {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        }
        if i + 2 < input.len() {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        }
        i += 3;
    }
    out
}

/// Generates an RFC 7636 PKCE verifier + S256 challenge without exposing credentials in logs.
#[must_use]
pub fn generate_pkce_challenge() -> PkceChallengeBundle {
    let raw_a = Uuid::new_v4();
    let raw_b = Uuid::new_v4();
    let mut verifier_bytes = [0u8; 32];
    verifier_bytes[..16].copy_from_slice(raw_a.as_bytes());
    verifier_bytes[16..].copy_from_slice(raw_b.as_bytes());
    let code_verifier = base64url_nopad(&verifier_bytes);
    let challenge_hash = Sha256::digest(code_verifier.as_bytes());
    let code_challenge = base64url_nopad(&challenge_hash);
    PkceChallengeBundle {
        method: "S256".into(),
        code_challenge,
        code_verifier,
    }
}

fn mask_token(raw: &str) -> String {
    let t = raw.trim();
    if t.len() <= 8 {
        return "****".into();
    }
    let pre: String = t.chars().take(4).collect();
    let suf: String = t
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{pre}...{suf}")
}

fn write_acc_audit(
    conn: &Connection,
    account_id: &str,
    actor: &str,
    provider: IntegrationProvider,
    event_kind: &str,
    detail: &str,
) -> Result<(), AccountIntegrationError> {
    let now = Timestamp::now().to_string();
    conn.execute(
        "INSERT INTO connected_account_audit (account_id, owner_user_id, provider, event_kind, detail, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            account_id,
            actor,
            provider.as_str(),
            event_kind,
            redact_secrets(detail),
            now,
        ],
    )?;
    Ok(())
}

fn row_to_account(r: &rusqlite::Row<'_>) -> rusqlite::Result<ConnectedAccountRecord> {
    let prov_s: String = r.get(2)?;
    let prov = IntegrationProvider::parse(&prov_s).unwrap_or(IntegrationProvider::GitHub);
    let flow_s: String = r.get(6)?;
    let scopes_s: String = r.get(7)?;
    let is_def: i64 = r.get(9)?;
    Ok(ConnectedAccountRecord {
        account_id: r.get(0)?,
        owner_user_id: r.get(1)?,
        provider: prov,
        category: prov.category(),
        account_label: r.get(4)?,
        external_subject: r.get(5)?,
        auth_flow: AuthFlowKind::parse(&flow_s).unwrap_or(AuthFlowKind::OAuthPkce),
        scopes: serde_json::from_str(&scopes_s).unwrap_or_default(),
        status: r.get(8)?,
        is_default: is_def != 0,
        masked_preview: r.get(10)?,
        expires_at: r.get(11)?,
        last_validated_at: r.get(12)?,
        created_at: r.get(13)?,
        updated_at: r.get(14)?,
    })
}

pub struct ConnectAccountInput<'a> {
    pub actor: &'a str,
    pub provider: IntegrationProvider,
    pub account_label: &'a str,
    pub external_subject: &'a str,
    pub auth_flow: AuthFlowKind,
    pub scopes: Vec<String>,
    pub raw_credential: &'a str,
    pub expires_at: Option<&'a str>,
    pub make_default: bool,
}

pub fn add_connected_account(
    conn: &Connection,
    key_store: &MasterKeyStore,
    input: &ConnectAccountInput<'_>,
) -> Result<ConnectedAccountRecord, AccountIntegrationError> {
    let secret = input.raw_credential.trim();
    if secret.len() < 8 {
        return Err(AccountIntegrationError::InvalidInput(
            "credential secret must be at least 8 characters".into(),
        ));
    }
    if input.account_label.trim().is_empty() {
        return Err(AccountIntegrationError::InvalidInput(
            "account_label cannot be empty".into(),
        ));
    }
    let field = format!("connected_acc:{}:{}", input.actor, input.provider.as_str());
    let enc = key_store.encrypt_field(&field, secret.as_bytes())?;
    let enc_json = serde_json::to_string(&enc)?;
    let secret_sha256 = hpc_contracts::encode_lower_hex(&Sha256::digest(secret.as_bytes()));
    let masked = mask_token(secret);
    let scopes_json = serde_json::to_string(&input.scopes)?;
    let acc_id = format!("acc_{}", Uuid::new_v4().simple());
    let now = Timestamp::now().to_string();

    let tx = conn.unchecked_transaction()?;
    if input.make_default {
        tx.execute(
            "UPDATE connected_accounts SET is_default = 0 WHERE owner_user_id = ?1 AND provider = ?2",
            params![input.actor, input.provider.as_str()],
        )?;
    }
    tx.execute(
        "INSERT INTO connected_accounts (
            account_id, owner_user_id, provider, category, account_label, external_subject,
            auth_flow, scopes_json, status, is_default, masked_preview, secret_sha256,
            encrypted_envelope_json, key_reference, expires_at, last_validated_at,
            created_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'connected', ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?15, ?15)",
        params![
            acc_id,
            input.actor,
            input.provider.as_str(),
            input.provider.category_str(),
            input.account_label,
            input.external_subject,
            input.auth_flow.as_str(),
            scopes_json,
            if input.make_default { 1i64 } else { 0i64 },
            masked,
            secret_sha256,
            enc_json,
            enc.key_reference,
            input.expires_at,
            now,
        ],
    )?;
    write_acc_audit(
        &tx,
        &acc_id,
        input.actor,
        input.provider,
        "account_connected",
        &format!(
            "connected `{}` using `{}` with {} scope(s)",
            input.account_label,
            input.auth_flow.as_str(),
            input.scopes.len()
        ),
    )?;
    tx.commit()?;

    get_connected_account(conn, input.actor, &acc_id)
}

pub fn get_connected_account(
    conn: &Connection,
    actor: &str,
    account_id: &str,
) -> Result<ConnectedAccountRecord, AccountIntegrationError> {
    conn.query_row(
        "SELECT account_id, owner_user_id, provider, category, account_label, external_subject,
                auth_flow, scopes_json, status, is_default, masked_preview, expires_at,
                last_validated_at, created_at, updated_at
         FROM connected_accounts WHERE account_id = ?1 AND owner_user_id = ?2",
        params![account_id, actor],
        row_to_account,
    )
    .optional()?
    .ok_or_else(|| {
        AccountIntegrationError::AccountUnavailable(format!(
            "account `{account_id}` not found for caller"
        ))
    })
}

pub fn list_connected_accounts(
    conn: &Connection,
    actor: &str,
    provider: Option<IntegrationProvider>,
) -> Result<Vec<ConnectedAccountRecord>, AccountIntegrationError> {
    let prov_f = provider.map(|p| p.as_str().to_string());
    let mut stmt = conn.prepare(
        "SELECT account_id, owner_user_id, provider, category, account_label, external_subject,
                auth_flow, scopes_json, status, is_default, masked_preview, expires_at,
                last_validated_at, created_at, updated_at
         FROM connected_accounts
         WHERE owner_user_id = ?1 AND (?2 IS NULL OR provider = ?2)
         ORDER BY provider ASC, is_default DESC, created_at DESC",
    )?;
    let rows = stmt
        .query_map(params![actor, prov_f], row_to_account)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn select_default_connected_account(
    conn: &Connection,
    actor: &str,
    account_id: &str,
) -> Result<ConnectedAccountRecord, AccountIntegrationError> {
    let rec = get_connected_account(conn, actor, account_id)?;
    if rec.status != "connected" {
        return Err(AccountIntegrationError::AccountUnavailable(format!(
            "cannot select disconnected account `{account_id}` as default"
        )));
    }
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "UPDATE connected_accounts SET is_default = 0 WHERE owner_user_id = ?1 AND provider = ?2",
        params![actor, rec.provider.as_str()],
    )?;
    tx.execute(
        "UPDATE connected_accounts SET is_default = 1, updated_at = ?2 WHERE account_id = ?1",
        params![account_id, Timestamp::now().to_string()],
    )?;
    write_acc_audit(
        &tx,
        account_id,
        actor,
        rec.provider,
        "default_account_switched",
        &format!("selected `{}` as default", rec.account_label),
    )?;
    tx.commit()?;
    get_connected_account(conn, actor, account_id)
}

pub fn validate_account_for_operation(
    conn: &Connection,
    key_store: &MasterKeyStore,
    actor: &str,
    account_id: &str,
    required_scopes: &[&str],
) -> Result<ConnectedAccountRecord, AccountIntegrationError> {
    let row: Option<(ConnectedAccountRecord, String)> = conn
        .query_row(
            "SELECT account_id, owner_user_id, provider, category, account_label, external_subject,
                    auth_flow, scopes_json, status, is_default, masked_preview, expires_at,
                    last_validated_at, created_at, updated_at, encrypted_envelope_json
             FROM connected_accounts WHERE account_id = ?1 AND owner_user_id = ?2",
            params![account_id, actor],
            |r| Ok((row_to_account(r)?, r.get(15)?)),
        )
        .optional()?;
    let Some((rec, enc_json)) = row else {
        return Err(AccountIntegrationError::AccountUnavailable(format!(
            "account `{account_id}` not found"
        )));
    };
    if rec.status != "connected" {
        return Err(AccountIntegrationError::AccountUnavailable(format!(
            "account `{account_id}` is `{}`",
            rec.status
        )));
    }
    let now = Timestamp::now().to_string();
    if let Some(ref exp) = rec.expires_at {
        if !exp.trim().is_empty() && exp.as_str() <= now.as_str() {
            return Err(AccountIntegrationError::AccountUnavailable(format!(
                "credential for `{account_id}` expired at {exp}"
            )));
        }
    }
    let enc: EncryptedCredential = serde_json::from_str(&enc_json)?;
    let field = format!("connected_acc:{actor}:{}", rec.provider.as_str());
    let _plain = key_store.decrypt_field(&field, &enc)?;

    let missing: Vec<String> = required_scopes
        .iter()
        .filter(|req| !rec.scopes.iter().any(|have| have == *req))
        .map(|s| (*s).to_string())
        .collect();
    if !missing.is_empty() {
        return Err(AccountIntegrationError::InsufficientScope {
            account_id: rec.account_id.clone(),
            missing,
        });
    }

    conn.execute(
        "UPDATE connected_accounts SET last_validated_at = ?2, updated_at = ?2 WHERE account_id = ?1",
        params![account_id, now],
    )?;
    get_connected_account(conn, actor, account_id)
}

pub fn reauthenticate_or_replace_credential(
    conn: &Connection,
    key_store: &MasterKeyStore,
    actor: &str,
    account_id: &str,
    new_raw_credential: &str,
    new_scopes: Option<Vec<String>>,
    new_expires_at: Option<&str>,
) -> Result<ConnectedAccountRecord, AccountIntegrationError> {
    let rec = get_connected_account(conn, actor, account_id)?;
    let secret = new_raw_credential.trim();
    if secret.len() < 8 {
        return Err(AccountIntegrationError::InvalidInput(
            "replacement credential too short".into(),
        ));
    }
    let field = format!("connected_acc:{actor}:{}", rec.provider.as_str());
    let enc = key_store.encrypt_field(&field, secret.as_bytes())?;
    let enc_json = serde_json::to_string(&enc)?;
    let sha = hpc_contracts::encode_lower_hex(&Sha256::digest(secret.as_bytes()));
    let masked = mask_token(secret);
    let scopes_json = serde_json::to_string(&new_scopes.unwrap_or(rec.scopes))?;
    let now = Timestamp::now().to_string();

    conn.execute(
        "UPDATE connected_accounts SET
            scopes_json = ?2, status = 'connected', masked_preview = ?3,
            secret_sha256 = ?4, encrypted_envelope_json = ?5, key_reference = ?6,
            expires_at = ?7, last_validated_at = ?8, updated_at = ?8
         WHERE account_id = ?1 AND owner_user_id = ?9",
        params![
            account_id,
            scopes_json,
            masked,
            sha,
            enc_json,
            enc.key_reference,
            new_expires_at,
            now,
            actor,
        ],
    )?;
    write_acc_audit(
        conn,
        account_id,
        actor,
        rec.provider,
        "credential_rotated_or_reauth",
        "reauthenticated credential cleanly",
    )?;
    get_connected_account(conn, actor, account_id)
}

pub fn disconnect_connected_account(
    conn: &Connection,
    actor: &str,
    account_id: &str,
) -> Result<(), AccountIntegrationError> {
    let rec = get_connected_account(conn, actor, account_id)?;
    let now = Timestamp::now().to_string();
    conn.execute(
        "UPDATE connected_accounts SET
            status = 'disconnected', is_default = 0, encrypted_envelope_json = '{}',
            masked_preview = '****', updated_at = ?3
         WHERE account_id = ?1 AND owner_user_id = ?2",
        params![account_id, actor, now],
    )?;
    write_acc_audit(
        conn,
        account_id,
        actor,
        rec.provider,
        "account_disconnected",
        "account disconnected and encrypted envelope cleared",
    )?;
    Ok(())
}

pub struct GitHubPublishRequest<'a> {
    pub actor: &'a str,
    pub auth_verified: bool,
    pub project_name_or_id: &'a str,
    pub account_id: Option<&'a str>,
    pub owner: &'a str,
    pub repo: &'a str,
    pub visibility: &'a str,
    pub branch: &'a str,
    pub approval_id: Option<&'a str>,
    pub idempotency_key: Option<&'a str>,
    pub confirmed: bool,
}

pub fn execute_github_publish(
    conn: &Connection,
    key_store: &MasterKeyStore,
    req: &GitHubPublishRequest<'_>,
) -> Result<GitHubPublishOutcome, AccountIntegrationError> {
    if req.owner.trim().is_empty() || req.repo.trim().is_empty() || req.branch.trim().is_empty() {
        return Err(AccountIntegrationError::InvalidInput(
            "owner, repo, and branch are required".into(),
        ));
    }
    if req.visibility != "private" && req.visibility != "public" {
        return Err(AccountIntegrationError::InvalidInput(
            "visibility must be `private` or `public`".into(),
        ));
    }

    let acc_id = match req.account_id {
        Some(id) => id.to_string(),
        None => {
            let accs = list_connected_accounts(conn, req.actor, Some(IntegrationProvider::GitHub))?;
            accs.into_iter()
                .find(|a| a.is_default && a.status == "connected")
                .map(|a| a.account_id)
                .ok_or_else(|| {
                    AccountIntegrationError::AccountUnavailable(
                        "no default connected GitHub account found".into(),
                    )
                })?
        }
    };

    let required_scope = if req.visibility == "public" {
        "public_repo"
    } else {
        "repo"
    };
    let validated =
        validate_account_for_operation(conn, key_store, req.actor, &acc_id, &[required_scope])?;

    let preflight = GitHubPublishPreflight {
        account_id: validated.account_id.clone(),
        account_label: validated.account_label.clone(),
        owner: req.owner.to_string(),
        repo: req.repo.to_string(),
        visibility: req.visibility.to_string(),
        branch: req.branch.to_string(),
        verified_scopes: validated.scopes.clone(),
        requires_confirmation: !req.confirmed,
    };

    if !req.confirmed {
        return Err(AccountIntegrationError::ConfirmationRequired(format!(
            "Confirm GitHub publish via `{}` to {}/{} (visibility={}, branch={})",
            validated.account_label, req.owner, req.repo, req.visibility, req.branch
        )));
    }

    let target_res = format!("github:{}/{}:{}", req.owner, req.repo, req.branch);
    let m1_out = evaluate_and_record_mutation(
        conn,
        &EvaluateMutationInput {
            actor: req.actor,
            auth_verified: req.auth_verified,
            project_name_or_id: Some(req.project_name_or_id),
            action: "remote.github_publish",
            capability: "remote:publish",
            risk_level: ActionRiskLevel::HighImpact,
            target: &target_res,
            approval_id: req.approval_id,
            idempotency_key: req.idempotency_key,
            detail_for_audit: &format!(
                "github_publish account={} visibility={}",
                validated.account_label, req.visibility
            ),
        },
    )
    .map_err(|e| AccountIntegrationError::PolicyDenied(e.to_string()))?;

    write_acc_audit(
        conn,
        &validated.account_id,
        req.actor,
        IntegrationProvider::GitHub,
        "github_publish_authorized",
        &target_res,
    )?;

    Ok(GitHubPublishOutcome {
        published: m1_out.allowed,
        preflight,
        policy_correlation_id: m1_out.correlation_id,
        remote_ref: format!(
            "https://github.com/{}/{}#{}",
            req.owner, req.repo, req.branch
        ),
    })
}

/// Syncs ONLY non-secret connected-account references & relationships into M2 project context graph.
pub fn sync_accounts_to_graph(
    conn: &Connection,
    actor: &str,
    project_name_or_id: &str,
) -> Result<u64, AccountIntegrationError> {
    let proj = get_project_for_actor(conn, actor, project_name_or_id)
        .map_err(|e| AccountIntegrationError::PolicyDenied(e.to_string()))?
        .ok_or_else(|| {
            AccountIntegrationError::PolicyDenied(format!(
                "project `{project_name_or_id}` inaccessible"
            ))
        })?;
    let accounts = list_connected_accounts(conn, actor, None)?;
    let gstore = SqliteGraphContextStore::new(conn);
    let (pnode, _) = gstore
        .upsert_node(
            actor,
            &proj.project_id,
            &UpsertGraphNodeInput {
                entity_kind: GraphEntityKind::Project,
                external_key: &proj.project_id,
                label: &proj.name,
                fact_kind: FactKind::Observed,
                provenance_source: "sqlite:projects",
                provenance_record_id: &proj.project_id,
                confidence: 1.0,
                properties: serde_json::json!({}),
                expires_at: None,
            },
        )
        .map_err(|e| AccountIntegrationError::PolicyDenied(e.to_string()))?;

    let mut synced = 0u64;
    for acc in accounts {
        let (anode, _) = gstore
            .upsert_node(
                actor,
                &proj.project_id,
                &UpsertGraphNodeInput {
                    entity_kind: GraphEntityKind::User,
                    external_key: &acc.account_id,
                    label: &format!("{}: {}", acc.provider.as_str(), acc.account_label),
                    fact_kind: FactKind::Observed,
                    provenance_source: "sqlite:connected_accounts",
                    provenance_record_id: &acc.account_id,
                    confidence: 1.0,
                    // Never store tokens or envelopes in graph properties
                    properties: serde_json::json!({
                        "provider": acc.provider.as_str(),
                        "category": acc.category,
                        "status": acc.status,
                        "scopes": acc.scopes,
                    }),
                    expires_at: acc.expires_at.as_deref(),
                },
            )
            .map_err(|e| AccountIntegrationError::PolicyDenied(e.to_string()))?;
        let _ = gstore.upsert_edge(
            actor,
            &proj.project_id,
            &UpsertGraphEdgeInput {
                from_node_id: &pnode.node_id,
                to_node_id: &anode.node_id,
                rel_type: "uses_connected_account",
                edge_version: 1,
                fact_kind: FactKind::Observed,
                provenance_source: "connected_accounts",
                provenance_record_id: &acc.account_id,
                confidence: 1.0,
                properties: serde_json::json!({}),
                expires_at: acc.expires_at.as_deref(),
            },
        );
        synced += 1;
    }
    Ok(synced)
}
