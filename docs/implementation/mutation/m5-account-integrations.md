# M5 — Connected account and integration manager

## Objective
Manage external identities and service connections without exposing credentials or conflating provider accounts.

## CLI contract
- `cuprum --connected --acc ls`: list connected accounts and providers.
- `cuprum --connected --acc edit`: enter an interactive account management flow for add, reauthenticate, replace credential, select default or disconnect.
- Initial provider categories: GitHub, collaboration services and cloud drives. Concrete providers must be explicitly supported and tested.

## Required behavior
- Prefer OAuth authorization-code/device flows with PKCE where supported; use provider API tokens only where required.
- Show provider, account label, scopes, status, expiry and last validation; never show secret material.
- Verify authentication and required scopes before publishing, collaboration or drive operations.
- Least-privilege scopes and explicit consent.
- Handle revoked/expired credentials and account switching.
- Secrets in encrypted secret store; graph stores only account references and relationships.
- All write operations pass through M1 policy and audit.
- GitHub publish flow must verify account connection, repository access, target owner/name, visibility and branch before push; show a confirmation before publication.

## Acceptance criteria
- Provider abstraction and at least one fully tested integration.
- Connection, expiry, reauth, scope insufficiency, account switch and disconnect tests.
- Secret redaction and policy/audit tests.
- Clear behavior when a provider is not configured or unsupported.

## Out of scope
Silent account linking, scraping browser sessions, storing OAuth tokens in graph properties and automatically publishing without confirmation.

## Dependencies
M0 project identity, M1 policy engine, M2 graph references; M3 is not required for account management.
