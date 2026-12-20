use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    println!("cargo:rerun-if-env-changed=CUPRUM_BUILD_COMMIT");
    println!("cargo:rerun-if-env-changed=CUPRUM_BUILD_CHANNEL");

    let target = std::env::var("TARGET").unwrap_or_else(|_| "unknown".to_string());
    println!("cargo:rustc-env=CUPRUM_TARGET_TRIPLE={target}");

    let source_date_epoch = std::env::var("SOURCE_DATE_EPOCH").unwrap_or_else(|_| "0".to_string());
    println!("cargo:rustc-env=CUPRUM_BUILD_SOURCE_DATE_EPOCH={source_date_epoch}");

    let channel = std::env::var("CUPRUM_BUILD_CHANNEL").unwrap_or_else(|_| "dev".to_string());
    println!("cargo:rustc-env=CUPRUM_BUILD_CHANNEL={channel}");

    let commit = std::env::var("CUPRUM_BUILD_COMMIT")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            Command::new("git")
                .args(["rev-parse", "HEAD"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| String::from_utf8(o.stdout).ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "unknown".to_string());
    println!("cargo:rustc-env=CUPRUM_BUILD_COMMIT={commit}");

    let rustc_bin = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_string());
    let rustc_ver = Command::new(rustc_bin)
        .arg("--version")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_string());
    println!("cargo:rustc-env=CUPRUM_RUSTC_VERSION={rustc_ver}");
}
