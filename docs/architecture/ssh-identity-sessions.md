# Cuprum M6 — SSH Identity, User Mapping & Remote Sessions Architecture

## 1. Identity & Credential Principles

- Every user gets an immutable `cuprum_user_id` (`cuid_...`) bound to a unique `username` and verified local `os_actor_id` in [ssh_identity.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/ssh_identity.rs).
- Selecting `--user <username>` selects an authorized identity mapping only — it is **never** accepted as a password/key or without matching `os_actor_id`.
- User mappings forbid direct `root` targets, reject username-derived credentials, prevent cross-user sharing of a single remote OS account/key, and reject SSH option injection (`-oProxyCommand=`, metacharacters).

## 2. Host-Key Verification & Remote Protocol Separation

- Registered profiles enforce `strict_pinned` SHA-256 fingerprint verification; silent host-key acceptance (TOFU) is forbidden.
- Host-key mismatches fail closed (`HostKeyMismatch`) and write immutable-user audit rows into `ssh_audit_events`.
- Local daemon communication remains strictly on Unix Domain Sockets (`/run/cuprum/cuprum.sock`); remote sessions carry a separate versioned marker (`cuprum-ssh-v1`) and `connectivity_mode = "ssh_interactive_session"`, explicitly separated from OpenPBS resource allocations (M7).
