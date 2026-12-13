# Startup Update Notification Behavior

When Cuprum starts, Rust immediately inspects SQLite (`tool_installations`, `tool_version_state`, `version_discovery_runs`) without blocking startup on upstream network latency.

## Report States

1. **Updates Available (`updates_available > 0`)**: Renders the structured `CUPRUM UPDATE REPORT` listing installed version, available version, compatibility status (`Available`, `Available (Major Upgrade)`, or `Incompatible`), summary counters (`Total installed tools`, `Updates available`, `Up-to-date`, `Unknown status`), interactive choice menu (Update all eligible tools / Inspect individual updates / Update selected tools / Remind me later / Ignore these versions), and explicit confirmation `No tools have been modified.`
2. **All Up to Date**: Displays `Cuprum: All installed tools are up to date.`
3. **Never Checked**: Displays `Cuprum: Initial version discovery is required. Start metadata check now?`
4. **Upstream Failures Retained**: Displays `Cuprum: Unable to verify some upstream versions. Previously verified version information has been preserved.` and increments `unknown_status` when no prior verified upstream version is cached.

## User Notification Controls

- **Remind me later (`cuprum update defer <tool> --until <iso>`)**: Suppresses notifications for that tool until the chosen timestamp.
- **Ignore these versions (`cuprum update ignore <tool> --version <ver>`)**: Suppresses notifications for the ignored version while automatically re-alerting if an even newer release appears upstream.
- Interactive terminal invocations display the banner on `stderr`, keeping `stdout` machine-parseable JSON; explicit `cuprum notifications [--banner]` outputs the full report on demand.
