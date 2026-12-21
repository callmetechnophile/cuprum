# M4 — Hardware inventory and connected-device registry

## Objective
Expose reliable local and authorized remote device inventory through stable structured data.

## CLI contract
- `cuprum --device ls`: list devices/hosts visible to the current user and project scope.
- `cuprum --config`: show local system configuration and field-level discovery status.

## Required inventory
- Storage: device/model, capacity, available space, media type when detectable, filesystem and mount.
- RAM: total/available, memory technology and speed when exposed by firmware/OS.
- GPU: vendor, complete model, total/available VRAM where the driver exposes it.
- CPU: full model string, architecture, physical/logical cores and topology where available.
- OS: distribution/product name, version/build, kernel and architecture.
- Runtime: container runtime/version and supported capabilities.
- Network: interfaces, link state, addresses and relevant capabilities.

## Data quality rules
- Never substitute zero for unavailable values; use typed unknown/not-exposed/permission-denied states.
- Include source, timestamp, confidence and freshness.
- Separate physical capacity from currently available resources.
- Distinguish local device discovery from authenticated remote inventory.
- Avoid collecting secrets, unnecessary identifiers or sensitive network data.
- Apply project/user ACLs before exposing remote devices.

## Acceptance criteria
- Platform-specific probes behind stable interfaces.
- JSON and human-readable output with schema/version.
- Tests using fixtures for missing permissions, missing drivers, partial data and architecture variants.
- Device identity deduplication and stale-device expiry.
- No unsupported claim of GPU VRAM availability when driver telemetry is absent.

## Dependencies
M0 project identity and M1 access policy; M2 ingestion adapter for graph synchronization.
