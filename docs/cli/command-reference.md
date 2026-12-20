# Cuprum CLI Command Reference

The Rust CLI is authoritative. Run `cuprum --help` against the installed binary for the exact command surface.

## Global options

| Option | Purpose |
|---|---|
| `--socket <path>` | Select an explicit daemon IPC socket. |
| `--help`, `-h` | Display command usage. |
| `--version`, `-V`, `version` | Display application version and update policy. |
| `--activate` | Initialize and activate Cuprum. |
| `--no-graphics` | Disable terminal image graphics during activation. |
| `--json` | Emit machine-readable activation output. |

## Commands

| Command | Purpose |
|---|---|
| `status`, `health`, `doctor` | Inspect daemon, workspace, runtime and schema health. |
| `architecture`, `platform`, `env` | Inspect hardware, Linux distribution and execution environment. |
| `preflight [<pod|tool>]` | Check readiness and conflicts. |
| `uninstall` | Show or guide data-preserving uninstallation. |
| `storage`, `diagnostics` | Inspect cache and export redacted diagnostics. |
| `category`, `library`, `query`, `tool` | Browse and inspect the engineering tool registry. |
| `resolve`, `resolve-pod` | Resolve tool and pod dependencies. |
| `update`, `notifications` | Discover upstream versions and manage authorized updates. |
| `analyze`, `route`, `cancel` | Analyze, route and cancel workloads. |
| `config`, `projects` | Manage workspace configuration and engineering projects. |
| `containers`, `provision` | Inspect/build container images and host prerequisites. |
| `session`, `backup`, `restore`, `shutdown` | Manage persistent sessions and recovery. |
| `auth`, `drive`, `colab` | Manage optional user-authorized external integrations. |

## Examples

```bash
cuprum --help
cuprum --version
cuprum --activate
cuprum status
cuprum doctor
cuprum architecture
cuprum library search yosys
cuprum tool yosys
cuprum resolve yosys verilator
cuprum diagnostics --out ./cuprum-diagnostics.zip
```

The installed binary's help output is authoritative if this reference and the executable differ. Check command help before destructive operations.

## Automation rules

- Prefer structured output over parsing human-readable output.
- Treat non-zero exit status as failure.
- Do not put credentials in command-line arguments or shell history.
- Non-interactive and piped output must not contain banners or terminal graphics.
