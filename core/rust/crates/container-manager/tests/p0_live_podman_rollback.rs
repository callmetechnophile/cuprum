//! Live rootless Podman & Buildah P0 verification, failure-injection, rollback,
//! and cross-architecture guard test suite.
//!
//! Marked `#[ignore]` so non-container hosts (e.g. Windows CI) can run `cargo test --workspace`
//! cleanly while Linux / WSL2 Debian verification executes:
//! `cargo test --locked -p container-manager --test p0_live_podman_rollback -- --ignored`

#![cfg(unix)]

use container_manager::{ContainerError, ContainerManager};
use environment_engine::CanonicalArch;
use std::path::PathBuf;
use std::time::Duration;

struct TempContainerCleanup {
    tags: Vec<String>,
    dir: PathBuf,
}

impl Drop for TempContainerCleanup {
    fn drop(&mut self) {
        for tag in &self.tags {
            ContainerManager::remove_image_tag(tag);
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
#[ignore = "Requires live rootless Podman and Buildah with cached alpine:3.20 base image"]
fn p0_live_staged_buildah_verification_rollback_and_backup_preservation() {
    let pid = std::process::id();
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let tmp = std::env::temp_dir().join(format!("cuprum-p0-podman-{pid}-{suffix}"));
    std::fs::create_dir_all(&tmp).expect("create temp dir");

    let target_ref = format!("localhost/cuprum-p0-test-{pid}:latest");
    let staged_v1 = format!("localhost/cuprum-p0-test-{pid}:staging-v1");
    let staged_v2 = format!("localhost/cuprum-p0-test-{pid}:staging-v2");
    let backup_ref = format!("localhost/cuprum-p0-test-{pid}:pre-update");

    let _cleanup = TempContainerCleanup {
        tags: vec![
            staged_v1.clone(),
            staged_v2.clone(),
            backup_ref.clone(),
            target_ref.clone(),
        ],
        dir: tmp.clone(),
    };

    // Pinned locally cached base digest verified present on WSL2 Debian host
    let pinned_base =
        "docker.io/library/alpine:3.20@sha256:d9e853e87e55526f6b2917df91a2115c36dd7c696a35be12163d44e6e2a4b6bc";

    let cf1 = tmp.join("Containerfile.v1");
    std::fs::write(
        &cf1,
        format!(
            "FROM {pinned_base}\n\
             ARG TARGETARCH=amd64\n\
             RUN case \"${{TARGETARCH}}\" in amd64|arm64) ;; *) echo unsupported; exit 1;; esac && \\\n\
                 printf '#!/bin/sh\\necho \"cuprum-probe 2.4.1 (alpine)\"\\n' > /usr/local/bin/cuprum-probe && \\\n\
                 chmod +x /usr/local/bin/cuprum-probe\n"
        ),
    )
    .expect("write Containerfile.v1");

    let cf2 = tmp.join("Containerfile.v2");
    std::fs::write(
        &cf2,
        format!(
            "FROM {pinned_base}\n\
             ARG TARGETARCH=amd64\n\
             RUN printf '#!/bin/sh\\necho \"broken verification probe\" >&2\\nexit 42\\n' > /usr/local/bin/cuprum-probe && \\\n\
                 chmod +x /usr/local/bin/cuprum-probe\n"
        ),
    )
    .expect("write Containerfile.v2");

    let host_arch = CanonicalArch::parse(std::env::consts::ARCH);
    let mgr = ContainerManager::new();

    // (a) Staged buildah bud --iidfile produces a real sha256: image ID (never "local-built")
    let (_warnings, res1, built_iid_opt) = mgr
        .build_image_for_arch_staged(
            &staged_v1,
            &cf1,
            &tmp,
            &[],
            Some(&host_arch),
            Duration::from_secs(180),
        )
        .expect("staged build v1");
    assert_eq!(res1.exit_code, 0, "v1 build failed: {}", res1.stderr);
    let built_iid = built_iid_opt.expect("iidfile must capture real sha256 image ID");
    assert!(
        built_iid.starts_with("sha256:") && built_iid.len() == 71,
        "Expected canonical sha256 ID, got `{built_iid}`"
    );

    // (b) Functional command + real stdout verification inside staged container BEFORE promote
    let v1_out = ContainerManager::verify_tool_in_image_full(&staged_v1, "cuprum-probe --version")
        .expect("verify staged v1");
    assert!(
        v1_out.contains("2.4.1"),
        "Expected version 2.4.1 in probe output, got `{v1_out}`"
    );

    ContainerManager::promote_staged_image(&staged_v1, &target_ref).expect("promote v1 -> latest");
    let promoted = mgr
        .inspect_image_identity(&target_ref)
        .expect("inspect promoted latest");
    assert_eq!(promoted.image_id.as_deref(), Some(built_iid.as_str()));
    assert_eq!(promoted.os.as_deref(), Some("linux"));
    assert_eq!(
        promoted.architecture.as_deref(),
        Some(host_arch.canonical_id())
    );

    // (c) Snapshot + broken v2 build -> fail verification -> rollback preserves v1 :latest AND fails cross-arch restore
    let snap_id = mgr
        .snapshot_image_immutable(&target_ref, &backup_ref)
        .expect("snapshot latest -> pre-update")
        .expect("latest image existed before snapshot");
    assert_eq!(snap_id, built_iid);

    let (_w2, res2, _iid2) = mgr
        .build_image_for_arch_staged(
            &staged_v2,
            &cf2,
            &tmp,
            &[],
            Some(&host_arch),
            Duration::from_secs(180),
        )
        .expect("staged build broken v2");
    assert_eq!(res2.exit_code, 0);

    // Broken probe in staged_v2 MUST fail verification BEFORE ever touching :latest
    let v2_verify =
        ContainerManager::verify_tool_in_image_full(&staged_v2, "cuprum-probe --version");
    assert!(
        v2_verify.is_err(),
        "Broken probe in staged v2 must fail verification"
    );

    // Cross-architecture rollback guard must reject wrong arch
    let wrong_arch = if host_arch == CanonicalArch::Amd64 {
        CanonicalArch::Arm64
    } else {
        CanonicalArch::Amd64
    };
    let wrong_restore =
        ContainerManager::restore_image_tag_for_arch(&backup_ref, &target_ref, &wrong_arch);
    assert!(
        matches!(
            wrong_restore,
            Err(ContainerError::ArchitectureMismatch { .. })
        ),
        "Cross-arch restore should be blocked, got: {wrong_restore:?}"
    );

    // Restore matching arch preserves v1 intact and removes backup tag once tag succeeds
    ContainerManager::restore_image_tag_for_arch(&backup_ref, &target_ref, &host_arch)
        .expect("restore v1 backup onto target_ref");
    let restored = mgr
        .inspect_image_identity(&target_ref)
        .expect("inspect restored target");
    assert_eq!(restored.image_id.as_deref(), Some(built_iid.as_str()));
    let post_restore_probe =
        ContainerManager::verify_tool_in_image_full(&target_ref, "cuprum-probe --version")
            .expect("verify restored v1");
    assert!(post_restore_probe.contains("2.4.1"));

    // Failed podman tag during restore MUST keep backup_ref intact (non-destructive rollback)
    let snap_id_2 = mgr
        .snapshot_image_immutable(&target_ref, &backup_ref)
        .expect("re-snapshot target_ref")
        .expect("snapshot id");
    assert_eq!(snap_id_2, built_iid);
    let failed_tag =
        ContainerManager::restore_image_tag(&backup_ref, "INVALID_UPPERCASE_REPO::BROKEN_TAG");
    assert!(
        failed_tag.is_err(),
        "Invalid destination ref must fail podman tag"
    );
    let preserved_backup = mgr
        .inspect_image_identity(&backup_ref)
        .expect("backup_ref MUST remain intact after failed podman tag");
    assert_eq!(
        preserved_backup.image_id.as_deref(),
        Some(built_iid.as_str())
    );
}
