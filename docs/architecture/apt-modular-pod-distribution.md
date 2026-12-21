# Cuprum APT Distribution: Lite, Server and On-Demand Pods

**Status:** Proposed packaging and product contract. This document defines the intended behavior; it does not claim that the packages or installer are implemented.

## 1. Product model

Cuprum is distributed through APT as a small control plane plus separately installable engineering workload pods.

The APT package installs Cuprum itself. It must not automatically install the entire engineering catalog or pull every tool image. Engineering tools are installed on demand as pods through the Cuprum CLI.

### Supported package names

Use real Debian binary package names:

| Package | Purpose | Installs |
|---|---|---|
| `cuprum-lite` | Minimal workstation/control-plane installation | Cuprum CLI, daemon/control-plane components, pod catalog metadata, common configuration and verified mandatory runtime dependencies |
| `cuprum-server` | Complete server-oriented environment | The same Cuprum base plus the explicitly defined server profile dependencies, service integration and server pod metadata |

The package names are the supported selection interface:

```bash
sudo apt install cuprum-lite
sudo apt install cuprum-server
```

Do not document `sudo apt install cuprum -lite` or `sudo apt install cuprum -server`: APT parses those as package name plus command-line options, not as package variants.

### Optional compatibility package

A metapackage named `cuprum` may depend on `cuprum-lite` as the default installation. It must not silently select the server edition. If the generic name is provided, document the exact default and ensure it does not conflict with the two explicit package choices.

## 2. Lite installation contract

`cuprum-lite` installs only:
- `cuprum` CLI and `cuprumd` daemon.
- Core configuration, schemas and pod catalog metadata.
- The minimum runtime libraries required by the binaries.
- A setup/first-run flow and diagnostics.
- Integration hooks for Podman and supported native package managers, without bundling complete toolchains.

It must not:
- Pull engineering-tool OCI images.
- Install every pod's dependencies.
- Install GPU drivers or proprietary engineering tools.
- Start long-running tool workloads.
- Require rootful Podman.

After installation, the user can inspect the available pods:

```bash
cuprum pod list
cuprum pod inspect <pod-name>
```

The catalog must clearly distinguish metadata-only availability from installed/runnable pods.

## 3. Server installation contract

`cuprum-server` is a curated server profile, not a synonym for “install every tool in the catalog”.

It installs:
- The same Cuprum base as Lite.
- Server-mode configuration and required daemon/service integration.
- Only the server profile's mandatory infrastructure dependencies.
- A curated server pod catalog/profile.

It must not automatically install all engineering tools or download every OCI image. The exact server profile contents must be versioned and documented. Large optional components remain user-selected pods.

The package must not make the daemon rootful just because the package is named server. Workload containers remain rootless unless a separate, narrowly scoped and explicitly reviewed capability says otherwise.

## 4. Pod lifecycle

A pod is a Cuprum-managed engineering workload unit. It is not an APT package by default.

The primary workflow is:

```bash
# Show catalog
cuprum pod list

# Inspect requirements and installation options
cuprum pod inspect <pod-name>

# Install selected pod
cuprum install <pod-name>

# List installed pods
cuprum pod installed

# Run / manage pod using its documented lifecycle commands
cuprum pod status <pod-name>
cuprum pod remove <pod-name>
```

The exact command surface must be reconciled with the current CLI parser before implementation. If `cuprum pod list`, `inspect`, `installed` or `status` do not exist today, implement them or use the existing authoritative command names; do not publish help text for unimplemented commands.

### Installation mode prompt

For each pod, Cuprum must inspect the pod's supported deployment modes and ask the user to choose only among modes that are actually qualified:

1. **Container (recommended/default):** build or pull the OCI image, verify its digest, configure rootless runtime and explicit resource/device/network grants.
2. **Native host installation:** available only when the pod manifest declares a supported native installer for the detected distribution and architecture. Show packages, repository changes, disk use and privilege requirements before execution.

The prompt must not imply every tool supports both modes. Some tools must be container-only; some may be native-only; some may be unavailable on a given OS/architecture.

Example:

```text
Pod: <pod-name>
Available installation modes:
  1. Rootless container (recommended)
  2. Native host packages (supported on this host)
Choose an installation mode [1/2]:
```

For unattended or AI-agent workflows, provide explicit flags such as `--mode container` or `--mode native`. Do not hang on an interactive prompt when stdin is not a TTY; fail with a clear instruction if mode selection is required.

## 5. Pod manifest and catalog contract

Each pod catalog entry must include:
- Stable pod ID and display name.
- Version and catalog schema version.
- Supported host distributions and versions.
- Supported CPU architectures.
- Supported installation modes.
- Container image reference and immutable digest policy, if containerized.
- Native package list and trusted repository requirements, if native.
- Mandatory and optional dependencies.
- Disk/download estimates.
- Required CPU, RAM, GPU, storage and device capabilities.
- Network requirements and destination policy.
- License and redistribution constraints.
- Verification/health-check command.
- Upgrade, rollback and removal behavior.
- Maintainer/source provenance.

Remote metadata may describe capabilities but must not grant execution permissions. Network, GPU, USB, GUI and privileged capabilities require separate runtime authorization.

## 6. APT package dependency boundaries

### Build for real
- `cuprum-lite` as the minimal base package.
- `cuprum-server` as a curated profile package depending on the base.
- A generic `cuprum` metapackage only if the default-to-lite behavior is unambiguous.
- Package metadata, maintainer scripts, systemd integration, lintian checks, architecture-specific build outputs and signed repository metadata.

### Mock/Integrate
- Podman, Buildah, Skopeo and optional host runtimes: depend on distribution packages or provide clear guided setup. Do not vendor them into Cuprum.
- Native engineering tools: invoke trusted distribution/vendor package sources only when a pod explicitly supports native mode.
- GPU drivers, proprietary licenses and vendor toolchains: detect and guide; do not silently install or redistribute.

### Cut entirely
- One enormous `cuprum-server` dependency closure containing all catalog tools.
- APT package per every engineering tool unless there is a concrete Debian-native distribution reason.
- Implicit rootful container fallback.
- Automatic downloads of all pod images on Lite or Server installation.
- Unreviewed shell scripts from pod metadata running as root.

## 7. User experience and first-run behavior

On first run:
1. Detect OS release, architecture, kernel, systemd, rootless user namespaces and available container runtime.
2. Display installed edition (Lite or Server).
3. Display a pod catalog with install state and host compatibility.
4. Ask whether the user wants to install a pod only when the user explicitly starts a pod installation flow.
5. For each requested pod, display size, mode, dependencies, license prompts, hardware/network requirements and privilege boundary before changes.
6. Request authorization before any native package installation requiring root or any sensitive runtime capability.
7. Run post-install health checks and record pod version, image digest/native package versions and provenance.

Do not trigger a bulk “install all tools” prompt at base package installation. APT should remain predictable and non-interactive in automation. First-run setup may offer a catalog walkthrough, but it must not install tools without an explicit selection.

## 8. Package lifecycle and data safety

- APT package upgrades update Cuprum binaries and catalog metadata; they do not automatically upgrade every installed pod unless the user opts into a separate policy.
- Package removal preserves user projects, pod data, databases, caches, credentials and configuration by default.
- Purging user data requires an explicit destructive action outside ordinary package removal.
- Pod removal is separate from package removal.
- Package maintainer scripts must be idempotent, non-interactive when invoked by APT, and safe after interruption.
- System-wide server services must run with the minimum required identity and must not break per-user rootless Podman ownership.
- Preserve the existing local Unix-domain-socket IPC boundary.

## 9. Release and acceptance gates

Before publication:
- Verify Lite package installs without downloading tool images or installing optional engineering tools.
- Verify Server package installs only the documented server-profile dependencies.
- Verify both variants on Ubuntu 24.04 and Debian 13, amd64 and arm64.
- Verify package conflict/co-install behavior. Lite and Server must not install conflicting copies of the same files; Server should depend on Lite or share a common package cleanly.
- Verify first-run detection and catalog display on clean hosts.
- Verify pod container install, native install (where declared), failure recovery, upgrade, rollback and removal.
- Verify unsupported mode/OS/architecture combinations fail before host changes.
- Verify all native package actions are previewed and explicitly authorized.
- Verify no images are pulled during Lite installation and no unselected pods are pulled during Server installation.
- Verify data preservation across package upgrade/removal.
- Run lintian and clean APT repository signature verification.
- Publish only the tested architecture/OS combinations.

## 10. Open design decisions to resolve during implementation

- Exact server profile contents and whether it includes only orchestration/runtime services or selected infrastructure pods.
- Whether generic `cuprum` is a metapackage depending on Lite or omitted to avoid ambiguity.
- Exact systemd service model for per-user rootless Podman. A system daemon must not attempt to own user containers.
- Whether pod images are pulled from a Cuprum registry or built locally from verified recipes.
- Which pods support native installation on each supported distribution.
- Whether pod data is stored under the user's workspace or a separately configured data root.

**Release rule:** Lite and Server are APT packaging profiles. Pods are separately selected workloads. APT package installation must never be treated as consent to install or execute every engineering tool.


## 11. Initial engineering pod: mech-sim-tools

The first expanded engineering pod is mech-sim-tools, covering the official Ansys/PyAnsys Python ecosystem for mechanical, fluids, electronics, optics, multiphysics, meshing, post-processing, optimization, materials, and digital-engineering workflows.

The detailed catalog, profile breakdown, external product/license boundaries, security requirements, and acceptance criteria are maintained in [docs/pods/mech-sim-tools.md](../pods/mech-sim-tools.md).

This pod is installed independently. Lite and Server must include only its catalog metadata, not its Python environments or Ansys dependencies. The pod must use profile-specific, version-pinned package locks rather than installing the entire PyAnsys metapackage by default.

Ansys solver binaries and license entitlements are external dependencies. Installing PyAnsys clients does not install or license the corresponding solver. Unsupported platform/product combinations must be reported as unavailable rather than implied to work in a Linux container.

**Status:** Catalog and architecture specification only. No pod image, package lock, installer integration, solver connectivity, or licensed simulation test is implemented by this documentation change.
