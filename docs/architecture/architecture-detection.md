# Cuprum Multi-Layer Architecture Detection

Cuprum enforces **Stage 0 hardware and execution architecture preflight** across all three architectural layers before any tool discovery, container image reuse, Buildah image build, artifact download, upgrade, backup restore, or execution proceeds.

Authoritative implementation:
- `core/rust/crates/environment-engine/src/architecture.rs` (`CanonicalArch`, `ArchitectureReport`, `ArchitecturePreflightGate`, ELF binary header validator)
- `core/rust/crates/container-manager/src/lib.rs` (Podman/Buildah/Skopeo platform probing and `--platform`/`--arch`/`--iidfile` enforcement)

See also [tool-library architecture detection reference](../tool-library/architecture-detection.md) for the complete 10-point call graph.

## Canonical Identifier Table

| Canonical ID | Kernel Machine (`uname -m`) | OCI Platform | GNU / musl Target Triple (`default_target_triple_for_abi`) | Pointer Width |
|---|---|---|---|---|
| `amd64` | `x86_64` | `linux/amd64` | `x86_64-unknown-linux-gnu` / `-musl` | 64-bit |
| `arm64` | `aarch64` | `linux/arm64` | `aarch64-unknown-linux-gnu` / `-musl` | 64-bit |
| `386` | `i386`, `i686` | `linux/386` | `i686-unknown-linux-gnu` / `-musl` | 32-bit |
| `armhf` | `armv7l` | `linux/arm/v7` | `armv7-unknown-linux-gnueabihf` / `-musleabihf` | 32-bit |
| `armv6` | `armv6l` | `linux/arm/v6` | `arm-unknown-linux-gnueabihf` / `-musleabihf` | 32-bit |
| `armel` | `armv5tel`, `armv5l` | `linux/arm/v5` | `arm-unknown-linux-gnueabi` / `-musleabi` | 32-bit |
| `noarch` | Any | Host-compatible | Data/source assets only | N/A |

## Core Invariants

1. **No Emulated Env Inference**: Windows hosts inspect `IsWow64Process2` and record native machine architecture separately from process ABI (treating `process_machine == 0` accurately as native process architecture).
2. **Linux Guest Accuracy**: If Windows hosts have no active WSL2 distro, `execution.os` is reported explicitly as `linux-unavailable` with empty architectures rather than fabricating a guest report.
3. **ARM Variant & x86 Width Separation**: `arm64`, `armhf`, `armv6`, and `armel` are never treated as interchangeable; `386` and `amd64` are never conflated.
4. **No Emulation By Default**: Cross-architecture `qemu-user` / `binfmt_misc` execution is blocked unless `allow_emulation` is explicitly enabled and labeled `emulated`.
