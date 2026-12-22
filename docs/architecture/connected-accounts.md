# Cuprum M5 — Connected Account & External Integration Architecture

## 1. Supported Providers & Auth Flows

| Provider | Category | Preferred Auth Flow | Least-Privilege Scopes Example |
|---|---|---|---|
| `github` | GitHub | `oauth_pkce` / `oauth_device` | `repo`, `public_repo`, `read:user` |
| `google_drive` | Cloud Drive | `oauth_pkce` | `https://www.googleapis.com/auth/drive.file` |
| `nextcloud` | Cloud Drive | `oauth_pkce` | `files:read`, `files:write` |
| `linear` | Collaboration | `scoped_token` | `issues:read`, `issues:write` |
| `slack` | Collaboration | `oauth_pkce` | `chat:write`, `channels:read` |

Unsupported providers fail closed with `AccountIntegrationError::UnsupportedProvider`.

## 2. Secret Isolation & Graph Boundaries

- Credentials are encrypted at rest via `security_manager::MasterKeyStore` (`AES-256-GCM` + actor/provider AAD).
- `connected_accounts` (schema v18) returns ONLY masked previews, statuses, scopes, expiry, and validation timestamps — never plaintext tokens.
- M2 graph synchronization (`sync_accounts_to_graph`) writes strictly non-secret account IDs, labels, statuses, and scope metadata into `graph_nodes`.

## 3. GitHub Publication Safety Gate

`execute_github_publish` enforces:
1. Connected, non-expired GitHub account verification + `repo` / `public_repo` scope check.
2. Verified target metadata (`owner`, `repo`, `visibility`, `branch`).
3. Explicit confirmation (`confirmed == true`) — omitting confirmation returns `ConfirmationRequired` without mutating remote state.
4. M1 policy evaluation (`evaluate_and_record_mutation`, `HighImpact`, single-use `approval_id`).
