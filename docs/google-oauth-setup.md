# Google OAuth 2.0 Setup (Developer vs. End-User Builder)

## Part 1: Cuprum Developer Configuration (Google Cloud Project)

Only the Cuprum maintainer performs this once:

1. **Create / Select Google Cloud Project** and enable **Google Drive API** (and **Google Picker API** if using Option A Picker).
2. **Configure OAuth Consent Screen:**
   - App name: `Cuprum Workstation`
   - Scopes: add **only** non-sensitive `https://www.googleapis.com/auth/drive.file` (never request Gmail scopes or unrestricted `drive` scope).
   - **Testing vs. Production Publishing:**
     - In *Testing* mode, only up to 100 explicitly listed test users can sign in, and refresh tokens expire after 7 days.
     - For public distribution across independent builders, submit the consent screen for **Production / Google OAuth verification** with homepage URL, privacy policy (`docs/google-drive-security.md` / privacy statement), and OAuth consent rationale showing `drive.file` only accesses files/folders explicitly selected or created by Cuprum.
3. **Create Desktop OAuth 2.0 Client ID:**
   - Type: **Desktop app**.
   - Distribute `CUPRUM_GOOGLE_CLIENT_ID` (and `CUPRUM_ENV=dev|prod` separated client configs). Never commit real credentials or secrets into Git. Note that Google's Desktop `token` endpoint requires the Desktop client's `client_secret` parameter alongside PKCE `S256` (`code_verifier`), which Google classifies as non-confidential for installed desktop apps.

## Part 2: Builder Onboarding (No Cloud Console or API Key Required)

Independent builders install Cuprum and never create a Google Cloud project, API key, or OAuth secret:

1. Ensure Cuprum has the application client config configured (`CUPRUM_GOOGLE_CLIENT_ID` or external `google-oauth-client.json` outside Git).
2. Authenticate via default system browser (PKCE `S256` + loopback `http://127.0.0.1:<port>`):
   ```powershell
   cuprum drive auth
   ```
3. Choose or connect a Drive folder:
   - **Option A (Google Picker):** `cuprum drive picker`
   - **Option B (Manual URL):** `cuprum drive connect https://drive.google.com/drive/folders/<FOLDER_ID>`
4. Inspect status (never displays tokens):
   ```powershell
   cuprum drive status
   ```
5. Disconnect or revoke at any time:
   ```powershell
   cuprum drive disconnect
   cuprum drive revoke
   ```
