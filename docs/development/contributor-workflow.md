# Cuprum Contributor Workflow

## Architecture boundaries

- Rust owns CLI, daemon, IPC, local state, registry, dependency resolution, provisioning, scheduling and workload execution.
- Python is restricted to external Google service adapters.
- Rootless Podman is the preferred container runtime. Do not add a Docker dependency.
- Windows is a WSL2 bootstrap/launcher host; the Cuprum runtime executes in Linux.
- Distributed KUBERNS work is out of scope.

See [component boundaries](../architecture/component-boundaries.md) and [architecture overview](../architecture/overview.md).

## Build and test

Use a supported Linux environment. Inspect installed toolchain and runtime versions:

```bash
cargo --version
rustc --version
podman --version
buildah --version
skopeo --version
```

The Rust workspace is under `core/rust`:

```bash
cargo build --locked --manifest-path core/rust/Cargo.toml --workspace
cargo test --locked --manifest-path core/rust/Cargo.toml --workspace
cargo fmt --manifest-path core/rust/Cargo.toml --all -- --check
cargo clippy --locked --manifest-path core/rust/Cargo.toml --workspace --all-targets --all-features
```

Run adapter tests when changing Python integration code. Do not move local orchestration or persistence into Python.

## Registry workflow

Canonical source data is under `registry/data/`; schemas are under `registry/schema/`; generated outputs are under `registry/catalog/` and `registry/reports/`.

After changing registry source data:

```bash
python3 registry/validation/validate_registry.py
python3 registry/validation/export_tool_catalog.py
python3 registry/validation/validate_registry.py
```

Review generated diffs. Do not hand-edit generated outputs to hide source inconsistencies.

## Installer workflow

Treat `distribution/linux/install.sh` and `distribution/windows/install.ps1` as public distribution entry points. Review [installer entry points](../installation/installer-entrypoints.md) before changing installer behavior.

Use disposable environments for destructive installation and uninstall tests. Preserve user data by default.

## CLI workflow

Run `cuprum --help` and `cuprum --version` against the actual binary. When changing commands, keep usage text, tests, README examples and [the command reference](../cli/command-reference.md) aligned. Preserve non-interactive behavior and clean machine-readable output.

## Review discipline

1. Inspect branch and working tree before editing.
2. Keep changes within one coherent unit.
3. Add regression tests for behavior changes.
4. Run formatting, linting and relevant tests.
5. Review generated artifacts and the complete diff.
6. Record actual evidence and blockers.
7. Open a PR; do not merge without review.
