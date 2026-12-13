# Google OAuth 2.0 Setup (Developer vs. End-User Builder)

## Part 1: Cuprum Developer Configuration (Google Cloud Project)

Only the Cuprum maintainer performs this once:

1. **Create / Select Google Cloud Project** and enable **Google Drive API** and **Google Picker API**.
2. **Configure OAuth Consent Screen:**
   - App name: `Cuprum Workstation`
   - Scopes: request **only** `openid`, `https://www.googleapis.com/auth/userinfo.email`, `https://www.googleapis.com/auth/userinfo.profile`, and non-sensitive `https://www.googleapis.com/auth/drive.file` (never request Gmail scopes or unrestricted `drive` scope).
   - **Testing vs. Production Publishing:** Submit for Google OAuth Verification before wide distribution; document `drive.file` per-folder consent.
3. **Create Desktop OAuth 2.0 Client ID:**
   - Type: **Desktop app** (non-confidential client with mandatory PKCE `S256`).
   - Distribute `CUPRUM_GOOGLE_CLIENT_ID` (and `CUPRUM_ENV=dev|prod` separated configs via `cuprum auth configure` outside Git). Never hardcode user tokens or commit OAuth secrets into Git.

## Part 2: Independent Builder Multi-Account Workflow

Every builder authenticates independently with their own Google account and Drive folder:

1. Configure local OAuth client metadata (outside source control):
   ```powershell
   cuprum auth configure --client-id <CLIENT_ID>
   ```
2. Sign in via default system browser (OIDC + PKCE `S256` + encrypted pending state + loopback `http://127.0.0.1:<port>`):
   ```powershell
   cuprum auth login
   ```
   Cuprum validates the verified OIDC `sub` identifier and `email_verified=true`, isolating credentials per `(os_user_id, environment, provider_sub)`.
3. Manage multiple connected accounts safely:
   ```powershell
   cuprum auth status
   cuprum auth accounts
   cuprum auth switch <account_email_or_sub>
   ```
4. Select or connect a Drive folder for the active account:
   - **Option A (Google Picker, single-use nonce + CSRF gated):** `cuprum drive picker`
   - **Option B (Manual URL):** `cuprum drive connect https://drive.google.com/drive/folders/<FOLDER_ID>`
5. Initialize & synchronize without duplicates:
   ```powershell
   cuprum drive initialize
   cuprum drive sync
   cuprum drive conflicts
   ```
6. Disconnect or revoke tokens cleanly at any time:
   ```powershell
   cuprum auth logout <account>
   cuprum auth revoke <account>
   ```
