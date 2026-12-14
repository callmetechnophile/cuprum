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

## Part 3: Local Web Registration (`http://127.0.0.1:5204`)

First-run interactive setup opens `http://127.0.0.1:5204` (or run `cuprum register` manually; pass `--no-browser` for headless terminal URL output) to configure:

1. **Personal Profile & Privacy**: Local profile fields stored in `%LOCALAPPDATA%\Cuprum\config\admin.json` (Windows) or `$XDG_CONFIG_HOME/cuprum/config/admin.json` (Debian/Linux). Date of birth and profile logo metadata are kept local by default and excluded from Google Drive unless explicitly opted in.
2. **Separated Google Cloud Inputs**: OAuth Client ID (`*.apps.googleusercontent.com`), Google Picker Project Number, Google Picker API key (AES-256-GCM encrypted before writing to `admin.json`), optional Google Drive API key, and real desktop PKCE OAuth sign-in.
3. **Verified Drive Folder Sync**: Checks folder existence and permissions, requires confirmation, and uploads ONLY the privacy-filtered encrypted `admin.json` directly into `<USER_SELECTED_FOLDER_ID>/admin.json`. Failed Drive sync preserves the valid local `admin.json` as `pending` for retry.
4. **Management Commands**:
   ```powershell
   cuprum profile show
   cuprum profile edit --full-name "Your Name"
   cuprum config show
   cuprum config validate
   cuprum registration status
   cuprum registration repair
   cuprum credentials status
   cuprum credentials rotate-key
   ```
