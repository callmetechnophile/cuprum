# P2.1–P2.4 Implementation Notes

This branch consolidates user-facing installer guidance, documents the current Rust CLI command surface, establishes contributor workflows, and strengthens generated-registry consistency validation.

## P2.1 Installer consolidation
- Public Linux entry point: distribution/linux/install.sh.
- Public Windows bootstrap entry point: distribution/windows/install.ps1.
- Windows implementation: installer/windows/Install-Cuprum.ps1.
- Provisioning scripts remain subordinate utilities; do not treat them as independent release installers.
- Keep signed release verification and rollback behavior authoritative.

## P2.2 CLI experience
- Rust CLI is authoritative.
- cuprum --help is the runtime source of truth.
- Command reference documents current groups and global options.
- Keep non-interactive and machine-readable output free of banners and graphics.

## P2.3 Documentation and developer experience
- Add installer ownership, CLI command reference and contributor workflow documentation.
- Preserve Rust/Python and Linux/Windows boundaries.
- Document canonical registry source and regeneration workflow.

## P2.4 Registry/report consistency
- Validate generated catalog IDs against canonical source IDs.
- Validate verification-report total against canonical count.
- Reject extra verification records not present in canonical data.
- Check category index membership in both directions.
- Keep generated artifacts derived from canonical registry data.

## Validation status
The repository connector can create Git objects and pull requests, but does not execute the project's local test suite. Run the documented Python registry validation and Rust CI in GitHub Actions before merge. No runtime behavior change is claimed by this documentation/validation unit.
