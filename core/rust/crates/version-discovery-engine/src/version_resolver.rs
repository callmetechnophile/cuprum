use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionScheme {
    SemVer,
    CalVer,
    Vendor,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionComparison {
    Newer,
    Same,
    Older,
    Inconclusive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedVersion {
    pub raw: String,
    pub normalized: String,
    pub scheme: VersionScheme,
    pub components: Vec<u64>,
    pub prerelease: Option<String>,
}

const PRERELEASE_MARKERS: &[&str] = &[
    "-alpha", ".alpha", "-beta", ".beta", "-rc", ".rc", "~rc", "-pre", ".pre", "-dev", ".dev",
    "nightly", "snapshot",
];

pub fn is_prerelease(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    if PRERELEASE_MARKERS.iter().any(|marker| lower.contains(marker)) {
        return true;
    }
    // PEP-440 style `1.2.3a1`, `1.2.3b2`, `1.2.3rc1`
    let bytes = lower.as_bytes();
    for i in 1..bytes.len() {
        if bytes[i - 1].is_ascii_digit() {
            if bytes[i] == b'a' || bytes[i] == b'b' {
                if bytes.get(i + 1).is_some_and(|c| c.is_ascii_digit()) {
                    return true;
                }
            } else if lower[i..].starts_with("rc") {
                if bytes.get(i + 2).is_some_and(|c| c.is_ascii_digit()) {
                    return true;
                }
            }
        }
    }
    false
}

pub fn normalize_tag(raw: &str) -> String {
    let trimmed = raw.trim();
    let without_ref = trimmed
        .strip_prefix("refs/tags/")
        .unwrap_or(trimmed);

    // Strip common project/tag prefixes before version numbers, e.g. `v5.036`, `KiCad-9.1.0`, `rel-1.2.3`, `yosys-0.53`
    let candidate = without_ref
        .strip_prefix('v')
        .or_else(|| without_ref.strip_prefix('V'))
        .unwrap_or(without_ref);

    if candidate.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        return candidate.to_string();
    }

    if let Some(pos) = without_ref.find(|c: char| c.is_ascii_digit()) {
        // Ensure prefix ends with `-`, `_`, `/` or `v` so `gmsh_4_13_1` or `release-1.2` normalizes cleanly
        if pos > 0 {
            let prefix = &without_ref[..pos];
            if prefix.ends_with('-')
                || prefix.ends_with('_')
                || prefix.ends_with('/')
                || prefix.ends_with('v')
                || prefix.ends_with('V')
            {
                return without_ref[pos..].to_string();
            }
        }
    }

    without_ref.to_string()
}

pub fn parse_version(raw: &str) -> Option<ParsedVersion> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let normalized = normalize_tag(trimmed);
    let prerelease = if is_prerelease(&normalized) {
        Some(normalized.clone())
    } else {
        None
    };

    // Split build metadata (`+...`) or prerelease (`-...` / `~...`)
    let core_part = normalized
        .split(['+', '~'])
        .next()
        .unwrap_or(&normalized);

    let main_numeric = if let Some((head, tail)) = core_part.split_once('-') {
        let lower_tail = tail.to_ascii_lowercase();
        if PRERELEASE_MARKERS
            .iter()
            .any(|m| lower_tail.starts_with(m.trim_start_matches('-')))
            || lower_tail.starts_with("rc")
            || lower_tail.starts_with("alpha")
            || lower_tail.starts_with("beta")
            || lower_tail.starts_with("dev")
        {
            head
        } else {
            core_part
        }
    } else {
        core_part
    };

    // Strip PEP-440 trailing a/b/rc suffix on last numeric token
    let cleaned = main_numeric.replace(['_', '-'], ".");
    let mut components = Vec::new();
    for segment in cleaned.split('.') {
        if segment.is_empty() {
            continue;
        }
        let digits: String = segment
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if digits.is_empty() {
            return Some(ParsedVersion {
                raw: trimmed.to_string(),
                normalized,
                scheme: VersionScheme::Unknown,
                components: Vec::new(),
                prerelease,
            });
        }
        if let Ok(num) = digits.parse::<u64>() {
            components.push(num);
        }
    }

    if components.len() == 1 && (19900101..=21001231).contains(&components[0]) {
        let y = components[0] / 10000;
        let m = (components[0] / 100) % 100;
        let d = components[0] % 100;
        if (1..=12).contains(&m) && (1..=31).contains(&d) {
            components = vec![y, m, d];
        }
    }

    if components.is_empty() {
        return None;
    }

    let scheme = classify_scheme(&normalized, &components);

    Some(ParsedVersion {
        raw: trimmed.to_string(),
        normalized,
        scheme,
        components,
        prerelease,
    })
}

fn classify_scheme(normalized: &str, components: &[u64]) -> VersionScheme {
    if components.is_empty() {
        return VersionScheme::Unknown;
    }
    // Single 8-digit YYYYMMDD date or 4-digit year prefix (e.g. 2025.09.10 or 20250910 or 20250910-beta)
    if (components[0] >= 19900101 && components[0] <= 21001231)
        || (components[0] >= 1995 && components[0] <= 2100 && components.len() >= 2)
    {
        return VersionScheme::CalVer;
    }
    if components.len() >= 2 && components.len() <= 3 && !normalized.contains('_') {
        VersionScheme::SemVer
    } else {
        VersionScheme::Vendor
    }
}

pub fn compare_versions(current: &str, candidate: &str) -> VersionComparison {
    let Some(a) = parse_version(current) else {
        return VersionComparison::Inconclusive;
    };
    let Some(b) = parse_version(candidate) else {
        return VersionComparison::Inconclusive;
    };

    if a.components.is_empty() || b.components.is_empty() {
        if a.normalized == b.normalized {
            return VersionComparison::Same;
        }
        return VersionComparison::Inconclusive;
    }

    // Reject cross-scheme comparison if one is YYYYMMDD and another is small SemVer unless identical
    if (a.scheme == VersionScheme::CalVer) != (b.scheme == VersionScheme::CalVer) {
        return VersionComparison::Inconclusive;
    }

    let max_len = a.components.len().max(b.components.len());
    for idx in 0..max_len {
        let av = *a.components.get(idx).unwrap_or(&0);
        let bv = *b.components.get(idx).unwrap_or(&0);
        match bv.cmp(&av) {
            Ordering::Greater => return VersionComparison::Newer,
            Ordering::Less => return VersionComparison::Older,
            Ordering::Equal => {}
        }
    }

    // Equal numeric components: stable beats prerelease
    match (a.prerelease.is_some(), b.prerelease.is_some()) {
        (true, false) => VersionComparison::Newer,
        (false, true) => VersionComparison::Older,
        (true, true) => {
            match b.prerelease.cmp(&a.prerelease) {
                Ordering::Greater => VersionComparison::Newer,
                Ordering::Less => VersionComparison::Older,
                Ordering::Equal => VersionComparison::Same,
            }
        }
        (false, false) => VersionComparison::Same,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_and_tagged_versions() {
        assert_eq!(compare_versions("0.52", "v0.53"), VersionComparison::Newer);
        assert_eq!(compare_versions("5.034", "5.036"), VersionComparison::Newer);
        assert_eq!(compare_versions("9.0.1", "9.0.1"), VersionComparison::Same);
        assert_eq!(compare_versions("9.1.0", "9.0.9"), VersionComparison::Older);
        assert_eq!(compare_versions("20250910", "2025.09.10"), VersionComparison::Same);
        assert_eq!(compare_versions("2025.09.10", "20250911"), VersionComparison::Newer);
    }

    #[test]
    fn compares_calver_and_non_semver_vendor_versions() {
        assert_eq!(
            compare_versions("20250910", "20260115"),
            VersionComparison::Newer
        );
        assert_eq!(
            compare_versions("2025.09.10", "2025.12.01"),
            VersionComparison::Newer
        );
        assert_eq!(
            compare_versions("release-4_13_0", "release-4_13_1"),
            VersionComparison::Newer
        );
        assert_eq!(
            compare_versions("1.2.3-rc1", "1.2.3"),
            VersionComparison::Newer
        );
    }

    #[test]
    fn detects_prereleases_reliably() {
        assert!(is_prerelease("v1.2.0-rc1"));
        assert!(is_prerelease("2.0.0b1"));
        assert!(is_prerelease("nightly-20261213"));
        assert!(!is_prerelease("v0.53"));
        assert!(!is_prerelease("5.036"));
    }

    #[test]
    fn flags_cross_scheme_as_inconclusive() {
        assert_eq!(
            compare_versions("1.2.3", "20260101"),
            VersionComparison::Inconclusive
        );
        assert_eq!(
            compare_versions("rolling", "1.0.0"),
            VersionComparison::Inconclusive
        );
    }
}
