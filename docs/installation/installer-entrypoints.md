# Installer Entry Points and Ownership

## Supported entry points

| Host | User-facing entry point | Role |
|---|---|---|
| Native Linux | `distribution/linux/install.sh` | Standalone signed-release installer for the Linux runtime. |
| Windows 11 | `distribution/windows/install.ps1` | WSL2 bootstrapper and launcher setup. |
| Windows implementation | `installer/windows/Install-Cuprum.ps1` | Canonical PowerShell implementation delegated to by the public wrapper in its standard path. |
| Linux provisioning | `installer/provision-linux.sh`, `installer/provision-debian13.sh` | Provisioning helpers, not independent signed-release installers. |

## Ownership rules

1. Keep one authoritative implementation for each host boundary.
2. Public entry points may delegate; they must not independently fork release verification, architecture selection, rollback or lifecycle policy.
3. The Cuprum runtime, daemon, databases, Podman and engineering toolchains execute inside Linux. Windows code is bootstrap/launcher code.
4. Do not remove provisioning helpers until all callers, workflows and supported use cases are checked.
5. Preserve projects and persistent user data by default.
6. Production release verification must fail closed. Development bundles must be explicitly identified.

## Required installer tests

Test help and invalid arguments, host detection, architecture selection, signature and checksum rejection, fresh install, repair/upgrade, rollback, uninstall and data preservation. Use disposable environments for destructive tests.

A shell syntax check is not proof of successful installation. Update this document whenever entry-point ownership or delegation changes.
