use crate::repository_client::{
    fetch_git_tag_release, fetch_github_release, fetch_gitlab_release, fetch_package_release,
    DiscoveredRelease, DiscoveryAdapterKind, HttpRequestHeaders, RepositoryError, ToolSourceSpec,
    UpstreamTransport,
};
use crate::version_resolver::{compare_versions, VersionComparison};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseCheckStatus {
    NewVersionFound,
    NoNewVersion,
    NotModified,
    SourceUnavailable,
    RateLimited,
    VersionInconclusive,
    ToolDeprecated,
    ToolUnsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriorVersionState {
    pub installed_version: Option<String>,
    pub latest_available_version: Option<String>,
    pub last_verified_upstream_version: Option<String>,
    pub last_checked_at: Option<String>,
    pub last_successful_check_at: Option<String>,
    pub release_url: Option<String>,
    pub release_date: Option<String>,
    pub checksum_sha256: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseCheckOutcome {
    pub tool_id: String,
    pub status: ReleaseCheckStatus,
    pub installed_version: Option<String>,
    pub latest_available_version: Option<String>,
    pub last_verified_upstream_version: Option<String>,
    pub release_url: Option<String>,
    pub release_date: Option<String>,
    pub checksum_sha256: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub update_available: bool,
    pub installation_changed: bool,
    pub checked_at: String,
    pub last_successful_check_at: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckOptions {
    pub timeout_secs: u64,
    pub max_retries: u32,
}

impl Default for CheckOptions {
    fn default() -> Self {
        Self {
            timeout_secs: 15,
            max_retries: 2,
        }
    }
}

pub fn check_tool_release<T: UpstreamTransport>(
    transport: &T,
    spec: &ToolSourceSpec,
    prior: &PriorVersionState,
    opts: CheckOptions,
) -> ReleaseCheckOutcome {
    let checked_at = Timestamp::now().to_string();

    if spec.deprecated {
        return preserved_outcome(
            &spec.tool_id,
            ReleaseCheckStatus::ToolDeprecated,
            prior,
            checked_at,
            Some("Tool is marked deprecated; automatic update discovery skipped.".into()),
        );
    }

    if matches!(spec.adapter, DiscoveryAdapterKind::None) {
        return preserved_outcome(
            &spec.tool_id,
            ReleaseCheckStatus::ToolUnsupported,
            prior,
            checked_at,
            Some("No verifiable upstream release adapter configured.".into()),
        );
    }

    let headers = HttpRequestHeaders {
        etag: prior.etag.clone(),
        last_modified: prior.last_modified.clone(),
        timeout_secs: opts.timeout_secs,
    };

    let fetch_result = dispatch_adapter(transport, spec, &headers, opts);

    match fetch_result {
        Ok(Some(discovered)) if discovered.not_modified => {
            let baseline = prior
                .latest_available_version
                .as_deref()
                .or(prior.last_verified_upstream_version.as_deref());
            let (update_available, status) = match (prior.installed_version.as_deref(), baseline) {
                (Some(inst), Some(avail)) => match compare_versions(inst, avail) {
                    VersionComparison::Newer => (true, ReleaseCheckStatus::NewVersionFound),
                    VersionComparison::Inconclusive => {
                        (false, ReleaseCheckStatus::VersionInconclusive)
                    }
                    VersionComparison::Same | VersionComparison::Older => {
                        (false, ReleaseCheckStatus::NotModified)
                    }
                },
                _ => (false, ReleaseCheckStatus::NotModified),
            };
            ReleaseCheckOutcome {
                tool_id: spec.tool_id.clone(),
                status,
                installed_version: prior.installed_version.clone(),
                latest_available_version: prior.latest_available_version.clone(),
                last_verified_upstream_version: prior.last_verified_upstream_version.clone(),
                release_url: discovered.release_url.or_else(|| prior.release_url.clone()),
                release_date: prior.release_date.clone(),
                checksum_sha256: prior.checksum_sha256.clone(),
                etag: discovered.etag.or_else(|| prior.etag.clone()),
                last_modified: discovered
                    .last_modified
                    .or_else(|| prior.last_modified.clone()),
                update_available,
                installation_changed: false,
                checked_at: checked_at.clone(),
                last_successful_check_at: Some(checked_at),
                message: Some(
                    "Upstream returned 304 Not Modified; cached version retained.".into(),
                ),
            }
        }
        Ok(Some(discovered)) => {
            evaluate_discovered_release(&spec.tool_id, prior, discovered, checked_at)
        }
        Ok(None) => preserved_outcome(
            &spec.tool_id,
            ReleaseCheckStatus::SourceUnavailable,
            prior,
            checked_at,
            Some("Upstream source returned no matching stable release.".into()),
        ),
        Err(RepositoryError::RateLimited {
            retry_after_secs, ..
        }) => preserved_outcome(
            &spec.tool_id,
            ReleaseCheckStatus::RateLimited,
            prior,
            checked_at,
            Some(match retry_after_secs {
                Some(sec) => format!("Upstream rate limited (retry after {sec}s)."),
                None => "Upstream rate limited.".into(),
            }),
        ),
        Err(RepositoryError::UnsupportedSource(msg)) => preserved_outcome(
            &spec.tool_id,
            ReleaseCheckStatus::ToolUnsupported,
            prior,
            checked_at,
            Some(msg),
        ),
        Err(err) => preserved_outcome(
            &spec.tool_id,
            ReleaseCheckStatus::SourceUnavailable,
            prior,
            checked_at,
            Some(err.to_string()),
        ),
    }
}

fn dispatch_adapter<T: UpstreamTransport>(
    transport: &T,
    spec: &ToolSourceSpec,
    headers: &HttpRequestHeaders,
    opts: CheckOptions,
) -> Result<Option<DiscoveredRelease>, RepositoryError> {
    match spec.adapter {
        DiscoveryAdapterKind::GithubReleases => {
            match fetch_github_release(transport, spec, headers, opts.max_retries)? {
                Some(rel) => Ok(Some(rel)),
                None if spec.repository_url.is_some() => {
                    fetch_git_tag_release(transport, spec, opts.timeout_secs)
                }
                None => Ok(None),
            }
        }
        DiscoveryAdapterKind::GitlabReleases => {
            match fetch_gitlab_release(transport, spec, headers, opts.max_retries)? {
                Some(rel) => Ok(Some(rel)),
                None if spec.repository_url.is_some() => {
                    fetch_git_tag_release(transport, spec, opts.timeout_secs)
                }
                None => Ok(None),
            }
        }
        DiscoveryAdapterKind::PackageMetadata => {
            fetch_package_release(transport, spec, headers, opts.max_retries)
        }
        DiscoveryAdapterKind::VendorMetadata => {
            if spec.package_source.is_some() {
                if let Some(rel) =
                    fetch_package_release(transport, spec, headers, opts.max_retries)?
                {
                    return Ok(Some(rel));
                }
            }
            if spec.repository_url.is_some() {
                return fetch_git_tag_release(transport, spec, opts.timeout_secs);
            }
            Err(RepositoryError::UnsupportedSource(
                "vendor release metadata requires manual/override endpoint".into(),
            ))
        }
        DiscoveryAdapterKind::GitTags => fetch_git_tag_release(transport, spec, opts.timeout_secs),
        DiscoveryAdapterKind::None => Ok(None),
    }
}

fn evaluate_discovered_release(
    tool_id: &str,
    prior: &PriorVersionState,
    discovered: DiscoveredRelease,
    checked_at: String,
) -> ReleaseCheckOutcome {
    let comparison_against_prior = prior
        .latest_available_version
        .as_deref()
        .map(|prev| compare_versions(prev, &discovered.version));

    let comparison_against_installed = prior
        .installed_version
        .as_deref()
        .map(|inst| compare_versions(inst, &discovered.version));

    let (status, update_available, msg) = match comparison_against_installed {
        Some(VersionComparison::Newer) => (ReleaseCheckStatus::NewVersionFound, true, None),
        Some(VersionComparison::Same | VersionComparison::Older) => {
            (ReleaseCheckStatus::NoNewVersion, false, None)
        }
        Some(VersionComparison::Inconclusive) => (
            ReleaseCheckStatus::VersionInconclusive,
            false,
            Some(format!(
                "Could not reliably compare installed version {:?} with upstream {:?}",
                prior.installed_version, discovered.version
            )),
        ),
        None => match comparison_against_prior {
            Some(VersionComparison::Newer) | None => {
                (ReleaseCheckStatus::NewVersionFound, false, None)
            }
            Some(VersionComparison::Same | VersionComparison::Older) => {
                (ReleaseCheckStatus::NoNewVersion, false, None)
            }
            Some(VersionComparison::Inconclusive) => (
                ReleaseCheckStatus::VersionInconclusive,
                false,
                Some(format!(
                    "Upstream version '{}' format could not be cleanly ordered",
                    discovered.version
                )),
            ),
        },
    };

    // Never overwrite previously verified version if comparison is inconclusive
    if status == ReleaseCheckStatus::VersionInconclusive && prior.latest_available_version.is_some()
    {
        return preserved_outcome(tool_id, status, prior, checked_at, msg);
    }

    ReleaseCheckOutcome {
        tool_id: tool_id.to_string(),
        status,
        installed_version: prior.installed_version.clone(),
        latest_available_version: Some(discovered.version.clone()),
        last_verified_upstream_version: Some(discovered.version),
        release_url: discovered.release_url.or_else(|| prior.release_url.clone()),
        release_date: discovered
            .release_date
            .or_else(|| prior.release_date.clone()),
        checksum_sha256: discovered
            .checksum_sha256
            .or_else(|| prior.checksum_sha256.clone()),
        etag: discovered.etag.or_else(|| prior.etag.clone()),
        last_modified: discovered
            .last_modified
            .or_else(|| prior.last_modified.clone()),
        update_available,
        installation_changed: false,
        checked_at: checked_at.clone(),
        last_successful_check_at: Some(checked_at),
        message: msg,
    }
}

fn preserved_outcome(
    tool_id: &str,
    status: ReleaseCheckStatus,
    prior: &PriorVersionState,
    checked_at: String,
    message: Option<String>,
) -> ReleaseCheckOutcome {
    let update_available = match (
        prior.installed_version.as_deref(),
        prior.latest_available_version.as_deref(),
    ) {
        (Some(inst), Some(avail)) => compare_versions(inst, avail) == VersionComparison::Newer,
        _ => false,
    };

    ReleaseCheckOutcome {
        tool_id: tool_id.to_string(),
        status,
        installed_version: prior.installed_version.clone(),
        latest_available_version: prior.latest_available_version.clone(),
        last_verified_upstream_version: prior.last_verified_upstream_version.clone(),
        release_url: prior.release_url.clone(),
        release_date: prior.release_date.clone(),
        checksum_sha256: prior.checksum_sha256.clone(),
        etag: prior.etag.clone(),
        last_modified: prior.last_modified.clone(),
        update_available,
        installation_changed: false,
        checked_at,
        last_successful_check_at: prior.last_successful_check_at.clone(),
        message,
    }
}
