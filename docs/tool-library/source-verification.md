# Source Verification Policy

Initial upstream URLs collected for the 138-tool engineering inventory are treated as unverified candidates until checked against official upstream channels.

## Verification States

Every catalog record and report classifies source trustworthiness explicitly:

- `verified`: Official project identity, upstream release source, license, and container build/verification commands confirmed.
- `partially_verified`: Official website or repository URL recorded; release discovery or container verification pending full verification (`130` tools initially).
- `requires_validation`: Official source or distribution channel ambiguous or missing upstream release metadata (`8` tools initially, e.g. vendor blobs or meta-bundles).
- `unsupported`: Tool cannot run natively or containerized on Debian 13 target architecture.
- `deprecated`: Upstream project archived or superseded; excluded from automated updates.

## Non-Fabrication Guarantee

Cuprum never fabricates repository URLs, package names, or release numbers:
- Unknown metadata fields remain `null` in JSON schemas and reports (`registry/reports/source-verification.json`, `registry/reports/compatibility-report.json`).
- Proprietary tools (such as Saleae Logic software) remain explicitly marked with redistribution restrictions and are never bundled automatically into container images without authorized installers.
- Externally managed host applications (`ANSYS`, `COMSOL`) remain excluded from automated container installation.
