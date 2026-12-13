# Engineering Workflow: Cuprum

## Protocol

1. **Spec & Plan First**: Define or update `spec.md` and `plan.md` and obtain explicit user confirmation before writing application code.
2. **Live Documentation Lookup**: Verify third-party library docs, crate APIs, and upstream tool URLs/versions via live lookup before coding or populating registry entries.
3. **Phased Delivery & Gate Verification**:
   - **Phase 1**: Electronics Engineering Tool Registry + JSON Schema Draft 2020-12 + Validation.
   - **Phase 2**: Rust Core Workspace Foundation (15 crates) + Registry Engine + IPC + Storage Manager + Environment Discovery + Podman interface.
   - **Phase 3**: Python API + Unix Domain Socket IPC Client + Google Drive Adapter.
   - **Phase 4**: Simulation Footprint Analyzer.
   - **Phase 5**: Compute Routing Engine + Google Colab Integration + Hybrid Staged Workflows.
   - **Phase 6**: End-to-End Integration, Installer Scripts (`D:\Electronics`), Security & Compatibility Verification.
4. **After Each Phase**:
   - Compile (`cargo check` / `cargo build` / `cargo test`).
   - Run automated tests and schema validation.
   - Report actual executed tool output and unresolved issues.
   - Do not proceed past a blocking failure.
