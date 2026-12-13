# Automatic Upstream Version Discovery & 14-Day Cadence

The `version-discovery-engine` crate handles periodic metadata-only version discovery.

## Schedule & Locking

- **Default interval**: `14 days` (`336 hours`, `DEFAULT_DISCOVERY_INTERVAL_HOURS`).
- **Systemd timer**: `installer/systemd/cuprum-version-check.timer` invokes `cuprum-version-check.service` (`OnBootSec=5min`, `OnUnitActiveSec=14d`, `Persistent=true`, `RandomizedDelaySec=30min`).
- **Catch-up on resume**: When Debian starts after an offline period exceeding 14 days, `Persistent=true` and `evaluate_schedule()` trigger a catch-up metadata pass without racing multiple processes.
- **Single-flight lock**: `acquire_discovery_lock()` creates `version-discovery.lock` inside the workspace metadata directory so concurrent manual/timer runs never race.

## Upstream Adapters & Version Comparison

Adapters resolve upstream versions in precedence order (`github_releases`, `gitlab_releases`, `package_metadata` for PyPI/crates.io, `vendor_metadata`, `git_tags` via `git ls-remote --tags --refs`).

- Prereleases (`alpha`, `beta`, `rc`, `dev`, `nightly`) are skipped unless `prerelease_allowed = true`.
- `version_resolver` compares `SemVer`, `CalVer` (`YYYY.MM.DD` / `YYYYMMDD`), and normalized vendor tags cleanly, returning `VersionInconclusive` rather than guessing across incompatible version schemes.

## Resilience & Failure Preservation

- Uses bounded timeouts (`timeout_secs`), exponential backoff on transient 5xx/network errors, `If-None-Match` (`ETag`), `If-Modified-Since`, and HTTP 429 / `X-RateLimit-Remaining: 0` rate-limit detection.
- Temporary network failures or rate limits update `check_status` to `source_unavailable` or `rate_limited` while **preserving previously verified `latest_available_version` and `last_successful_check_at`** (never overwritten with `null`).
