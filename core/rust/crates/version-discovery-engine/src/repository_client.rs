use crate::version_resolver::{compare_versions, is_prerelease, normalize_tag, VersionComparison};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::process::Command;
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum RepositoryError {
    #[error("http request failed for {url}: {message}")]
    Network { url: String, message: String },
    #[error("rate limited by {url} (status {status})")]
    RateLimited {
        url: String,
        status: u16,
        retry_after_secs: Option<u64>,
    },
    #[error("upstream returned status {status} for {url}")]
    HttpStatus { url: String, status: u16 },
    #[error("failed to parse upstream metadata from {url}: {message}")]
    Parse { url: String, message: String },
    #[error("git command failed for {repo}: {message}")]
    GitCommand { repo: String, message: String },
    #[error("unsupported repository source: {0}")]
    UnsupportedSource(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryAdapterKind {
    GithubReleases,
    GitlabReleases,
    PackageMetadata,
    VendorMetadata,
    GitTags,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSourceSpec {
    pub tool_id: String,
    pub adapter: DiscoveryAdapterKind,
    pub repository_url: Option<String>,
    pub release_url: Option<String>,
    pub package_source: Option<String>,
    pub official_website: Option<String>,
    pub prerelease_allowed: bool,
    pub deprecated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpRequestHeaders {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub timeout_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpResponseData {
    pub status: u16,
    pub body: String,
    pub headers: HashMap<String, String>,
}

pub trait UpstreamTransport: Send + Sync {
    fn get(&self, url: &str, req: &HttpRequestHeaders)
        -> Result<HttpResponseData, RepositoryError>;
    fn git_ls_remote_tags(
        &self,
        repo_url: &str,
        timeout_secs: u64,
    ) -> Result<Vec<String>, RepositoryError>;
}

#[derive(Debug, Default, Clone)]
pub struct LiveUpstreamTransport;

impl UpstreamTransport for LiveUpstreamTransport {
    fn get(
        &self,
        url: &str,
        req: &HttpRequestHeaders,
    ) -> Result<HttpResponseData, RepositoryError> {
        let timeout = Duration::from_secs(req.timeout_secs.max(1));
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(timeout)
            .timeout_read(timeout)
            .timeout_write(timeout)
            .build();

        let mut request = agent
            .get(url)
            .set("User-Agent", "cuprum-version-discovery/0.1")
            .set("Accept", "application/json");
        if url.contains("api.github.com") {
            if let Ok(tok) = std::env::var("GITHUB_TOKEN").or_else(|_| std::env::var("GH_TOKEN")) {
                if !tok.trim().is_empty() {
                    request = request.set("Authorization", &format!("Bearer {}", tok.trim()));
                }
            }
        }
        if let Some(etag) = &req.etag {
            request = request.set("If-None-Match", etag);
        }
        if let Some(lm) = &req.last_modified {
            request = request.set("If-Modified-Since", lm);
        }

        match request.call() {
            Ok(resp) => {
                let status = resp.status();
                let mut headers = HashMap::new();
                for name in [
                    "etag",
                    "last-modified",
                    "retry-after",
                    "x-ratelimit-remaining",
                    "x-ratelimit-reset",
                ] {
                    if let Some(val) = resp.header(name) {
                        headers.insert(name.to_string(), val.to_string());
                    }
                }
                let body = resp.into_string().map_err(|e| RepositoryError::Network {
                    url: url.to_string(),
                    message: e.to_string(),
                })?;
                Ok(HttpResponseData {
                    status,
                    body,
                    headers,
                })
            }
            Err(ureq::Error::Status(status, resp)) => {
                let retry_after = resp
                    .header("retry-after")
                    .and_then(|v| v.parse::<u64>().ok());
                let remaining = resp
                    .header("x-ratelimit-remaining")
                    .and_then(|v| v.parse::<u64>().ok());

                if status == 304 {
                    let mut headers = HashMap::new();
                    if let Some(etag) = resp.header("etag") {
                        headers.insert("etag".to_string(), etag.to_string());
                    }
                    if let Some(lm) = resp.header("last-modified") {
                        headers.insert("last-modified".to_string(), lm.to_string());
                    }
                    return Ok(HttpResponseData {
                        status: 304,
                        body: String::new(),
                        headers,
                    });
                }

                if status == 429 || (status == 403 && remaining == Some(0)) {
                    return Err(RepositoryError::RateLimited {
                        url: url.to_string(),
                        status,
                        retry_after_secs: retry_after,
                    });
                }

                Err(RepositoryError::HttpStatus {
                    url: url.to_string(),
                    status,
                })
            }
            Err(ureq::Error::Transport(err)) => Err(RepositoryError::Network {
                url: url.to_string(),
                message: err.to_string(),
            }),
        }
    }

    fn git_ls_remote_tags(
        &self,
        repo_url: &str,
        timeout_secs: u64,
    ) -> Result<Vec<String>, RepositoryError> {
        use std::io::Read;
        let trimmed = repo_url.trim();
        if trimmed.is_empty() || trimmed.starts_with('-') {
            return Err(RepositoryError::GitCommand {
                repo: repo_url.to_string(),
                message: "invalid repository URL (empty or starts with `-`)".to_string(),
            });
        }

        let timeout = Duration::from_secs(timeout_secs.max(1));
        let mut child = Command::new("git")
            .args(["ls-remote", "--tags", "--refs", "--", trimmed])
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| RepositoryError::GitCommand {
                repo: repo_url.to_string(),
                message: e.to_string(),
            })?;

        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();
        let out_thread = std::thread::spawn(move || {
            let mut s = String::new();
            if let Some(mut r) = stdout_pipe {
                let _ = r.by_ref().take(8 * 1024 * 1024).read_to_string(&mut s);
            }
            s
        });
        let err_thread = std::thread::spawn(move || {
            let mut s = String::new();
            if let Some(mut r) = stderr_pipe {
                let _ = r.by_ref().take(1024 * 1024).read_to_string(&mut s);
            }
            s
        });

        let deadline = std::time::Instant::now() + timeout;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let stdout = out_thread.join().unwrap_or_default();
                    let stderr = err_thread.join().unwrap_or_default();
                    if !status.success() {
                        return Err(RepositoryError::GitCommand {
                            repo: repo_url.to_string(),
                            message: stderr.trim().to_string(),
                        });
                    }
                    let tags = stdout
                        .lines()
                        .filter_map(|line| line.split_whitespace().nth(1))
                        .map(|r| r.strip_prefix("refs/tags/").unwrap_or(r).to_string())
                        .collect();
                    return Ok(tags);
                }
                Ok(None) => {
                    if std::time::Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = out_thread.join();
                        let _ = err_thread.join();
                        return Err(RepositoryError::GitCommand {
                            repo: repo_url.to_string(),
                            message: format!(
                                "git ls-remote timed out after {}s",
                                timeout.as_secs()
                            ),
                        });
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(RepositoryError::GitCommand {
                        repo: repo_url.to_string(),
                        message: e.to_string(),
                    });
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredRelease {
    pub version: String,
    pub release_date: Option<String>,
    pub release_url: Option<String>,
    pub checksum_sha256: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub not_modified: bool,
    pub prerelease: bool,
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    html_url: Option<String>,
    published_at: Option<String>,
    draft: Option<bool>,
    prerelease: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct GitLabRelease {
    tag_name: String,
    released_at: Option<String>,
    #[serde(rename = "_links")]
    links: Option<GitLabLinks>,
}

#[derive(Debug, Deserialize)]
struct GitLabLinks {
    #[serde(rename = "self")]
    self_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PyPiProject {
    info: PyPiInfo,
    releases: Option<HashMap<String, Vec<PyPiFile>>>,
}

#[derive(Debug, Deserialize)]
struct PyPiInfo {
    version: String,
    release_url: Option<String>,
    project_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct PyPiFile {
    upload_time_iso_8601: Option<String>,
    digests: Option<HashMap<String, String>>,
}

#[derive(Debug, Deserialize)]
struct CratesResponse {
    #[serde(rename = "crate")]
    krate: CratesInfo,
}

#[derive(Debug, Deserialize)]
struct CratesInfo {
    max_stable_version: Option<String>,
    newest_version: Option<String>,
    updated_at: Option<String>,
}

pub fn parse_github_owner_repo(repo_url: &str) -> Option<(String, String)> {
    let trimmed = repo_url
        .trim()
        .trim_end_matches('/')
        .trim_end_matches(".git");
    let after = trimmed.strip_prefix("https://github.com/")?;
    let mut parts = after.split('/');
    let owner = parts.next()?.trim();
    let repo = parts.next()?.trim();
    if owner.is_empty() || repo.is_empty() {
        return None;
    }
    Some((owner.to_string(), repo.to_string()))
}

pub fn parse_gitlab_host_and_path(repo_url: &str) -> Option<(String, String)> {
    let trimmed = repo_url
        .trim()
        .trim_end_matches('/')
        .trim_end_matches(".git");
    let after = trimmed.strip_prefix("https://")?;
    let (host, path) = after.split_once('/')?;
    if host.is_empty() || path.is_empty() || !host.contains("gitlab") {
        return None;
    }
    Some((host.to_string(), path.to_string()))
}

pub fn url_encode_path(path: &str) -> String {
    path.replace('/', "%2F")
}

pub fn select_best_git_tag(tags: &[String], prerelease_allowed: bool) -> Option<String> {
    let mut best: Option<String> = None;
    for tag in tags {
        if !prerelease_allowed && is_prerelease(tag) {
            continue;
        }
        let normalized = normalize_tag(tag);
        if crate::version_resolver::parse_version(&normalized)
            .is_none_or(|p| p.components.is_empty())
        {
            continue;
        }
        match &best {
            None => best = Some(normalized),
            Some(cur) => {
                if compare_versions(cur, &normalized) == VersionComparison::Newer {
                    best = Some(normalized);
                }
            }
        }
    }
    best
}

pub fn fetch_with_retry<T: UpstreamTransport>(
    transport: &T,
    url: &str,
    headers: &HttpRequestHeaders,
    max_retries: u32,
) -> Result<HttpResponseData, RepositoryError> {
    let mut attempt = 0u32;
    let mut backoff_ms = 200u64;
    loop {
        match transport.get(url, headers) {
            Ok(resp) => return Ok(resp),
            Err(RepositoryError::RateLimited {
                url,
                status,
                retry_after_secs,
            }) => {
                return Err(RepositoryError::RateLimited {
                    url,
                    status,
                    retry_after_secs,
                });
            }
            Err(err) if attempt < max_retries => {
                let is_retryable = matches!(
                    err,
                    RepositoryError::Network { .. }
                        | RepositoryError::HttpStatus {
                            status: 500..=599,
                            ..
                        }
                );
                if !is_retryable {
                    return Err(err);
                }
                attempt += 1;
                std::thread::sleep(Duration::from_millis(backoff_ms));
                backoff_ms = backoff_ms.saturating_mul(2);
            }
            Err(err) => return Err(err),
        }
    }
}

pub fn fetch_github_release<T: UpstreamTransport>(
    transport: &T,
    spec: &ToolSourceSpec,
    headers: &HttpRequestHeaders,
    max_retries: u32,
) -> Result<Option<DiscoveredRelease>, RepositoryError> {
    let repo_url = spec
        .repository_url
        .as_deref()
        .ok_or_else(|| RepositoryError::UnsupportedSource("missing repository_url".into()))?;
    let (owner, repo) = parse_github_owner_repo(repo_url).ok_or_else(|| {
        RepositoryError::UnsupportedSource(format!("invalid github URL: {repo_url}"))
    })?;
    let api_url = format!("https://api.github.com/repos/{owner}/{repo}/releases?per_page=10");
    let resp = fetch_with_retry(transport, &api_url, headers, max_retries)?;
    if resp.status == 304 {
        return Ok(Some(DiscoveredRelease {
            version: String::new(),
            release_date: None,
            release_url: spec.release_url.clone(),
            checksum_sha256: None,
            etag: resp.headers.get("etag").cloned(),
            last_modified: resp.headers.get("last-modified").cloned(),
            not_modified: true,
            prerelease: false,
        }));
    }

    let releases: Vec<GitHubRelease> =
        serde_json::from_str(&resp.body).map_err(|e| RepositoryError::Parse {
            url: api_url.clone(),
            message: e.to_string(),
        })?;

    for rel in releases {
        if rel.draft.unwrap_or(false) {
            continue;
        }
        let is_pre = rel.prerelease.unwrap_or(false) || is_prerelease(&rel.tag_name);
        if is_pre && !spec.prerelease_allowed {
            continue;
        }
        let version = normalize_tag(&rel.tag_name);
        return Ok(Some(DiscoveredRelease {
            version,
            release_date: rel.published_at,
            release_url: rel.html_url.or_else(|| spec.release_url.clone()),
            checksum_sha256: None,
            etag: resp.headers.get("etag").cloned(),
            last_modified: resp.headers.get("last-modified").cloned(),
            not_modified: false,
            prerelease: is_pre,
        }));
    }

    Ok(None)
}

pub fn fetch_gitlab_release<T: UpstreamTransport>(
    transport: &T,
    spec: &ToolSourceSpec,
    headers: &HttpRequestHeaders,
    max_retries: u32,
) -> Result<Option<DiscoveredRelease>, RepositoryError> {
    let repo_url = spec
        .repository_url
        .as_deref()
        .ok_or_else(|| RepositoryError::UnsupportedSource("missing repository_url".into()))?;
    let (host, path) = parse_gitlab_host_and_path(repo_url).ok_or_else(|| {
        RepositoryError::UnsupportedSource(format!("invalid gitlab URL: {repo_url}"))
    })?;
    let encoded = url_encode_path(&path);
    let api_url = format!("https://{host}/api/v4/projects/{encoded}/releases?per_page=10");
    let resp = fetch_with_retry(transport, &api_url, headers, max_retries)?;
    if resp.status == 304 {
        return Ok(Some(DiscoveredRelease {
            version: String::new(),
            release_date: None,
            release_url: spec.release_url.clone(),
            checksum_sha256: None,
            etag: resp.headers.get("etag").cloned(),
            last_modified: resp.headers.get("last-modified").cloned(),
            not_modified: true,
            prerelease: false,
        }));
    }

    let releases: Vec<GitLabRelease> =
        serde_json::from_str(&resp.body).map_err(|e| RepositoryError::Parse {
            url: api_url,
            message: e.to_string(),
        })?;

    for rel in releases {
        let is_pre = is_prerelease(&rel.tag_name);
        if is_pre && !spec.prerelease_allowed {
            continue;
        }
        return Ok(Some(DiscoveredRelease {
            version: normalize_tag(&rel.tag_name),
            release_date: rel.released_at,
            release_url: rel
                .links
                .and_then(|l| l.self_url)
                .or_else(|| spec.release_url.clone()),
            checksum_sha256: None,
            etag: resp.headers.get("etag").cloned(),
            last_modified: resp.headers.get("last-modified").cloned(),
            not_modified: false,
            prerelease: is_pre,
        }));
    }

    Ok(None)
}

pub fn fetch_package_release<T: UpstreamTransport>(
    transport: &T,
    spec: &ToolSourceSpec,
    headers: &HttpRequestHeaders,
    max_retries: u32,
) -> Result<Option<DiscoveredRelease>, RepositoryError> {
    let pkg_src = spec
        .package_source
        .as_deref()
        .ok_or_else(|| RepositoryError::UnsupportedSource("missing package_source".into()))?;

    // Extract first `pypi:<name>` or `crates:<name>` token if compound string like `apt:gmsh / pypi:gmsh`
    if let Some(pypi_pkg) = extract_prefixed_pkg(pkg_src, "pypi:") {
        let api_url = format!("https://pypi.org/pypi/{pypi_pkg}/json");
        let resp = fetch_with_retry(transport, &api_url, headers, max_retries)?;
        if resp.status == 304 {
            return Ok(Some(DiscoveredRelease {
                version: String::new(),
                release_date: None,
                release_url: Some(format!("https://pypi.org/project/{pypi_pkg}/")),
                checksum_sha256: None,
                etag: resp.headers.get("etag").cloned(),
                last_modified: resp.headers.get("last-modified").cloned(),
                not_modified: true,
                prerelease: false,
            }));
        }
        let parsed: PyPiProject =
            serde_json::from_str(&resp.body).map_err(|e| RepositoryError::Parse {
                url: api_url,
                message: e.to_string(),
            })?;
        let version = parsed.info.version.clone();
        let is_pre = is_prerelease(&version);
        if is_pre && !spec.prerelease_allowed {
            return Ok(None);
        }
        let first_file = parsed
            .releases
            .and_then(|map| map.get(&version).cloned())
            .and_then(|files| files.into_iter().next());
        return Ok(Some(DiscoveredRelease {
            version: normalize_tag(&version),
            release_date: first_file
                .as_ref()
                .and_then(|f| f.upload_time_iso_8601.clone()),
            release_url: parsed.info.release_url.or(parsed.info.project_url),
            checksum_sha256: first_file
                .and_then(|f| f.digests)
                .and_then(|d| d.get("sha256").cloned()),
            etag: resp.headers.get("etag").cloned(),
            last_modified: resp.headers.get("last-modified").cloned(),
            not_modified: false,
            prerelease: is_pre,
        }));
    }

    if let Some(crate_pkg) = extract_prefixed_pkg(pkg_src, "crates:") {
        let api_url = format!("https://crates.io/api/v1/crates/{crate_pkg}");
        let resp = fetch_with_retry(transport, &api_url, headers, max_retries)?;
        let parsed: CratesResponse =
            serde_json::from_str(&resp.body).map_err(|e| RepositoryError::Parse {
                url: api_url,
                message: e.to_string(),
            })?;
        let ver = if spec.prerelease_allowed {
            parsed.krate.newest_version
        } else {
            parsed.krate.max_stable_version
        };
        if let Some(v) = ver {
            return Ok(Some(DiscoveredRelease {
                version: normalize_tag(&v),
                release_date: parsed.krate.updated_at,
                release_url: Some(format!("https://crates.io/crates/{crate_pkg}")),
                checksum_sha256: None,
                etag: resp.headers.get("etag").cloned(),
                last_modified: resp.headers.get("last-modified").cloned(),
                not_modified: false,
                prerelease: false,
            }));
        }
    }

    Err(RepositoryError::UnsupportedSource(format!(
        "unsupported package source: {pkg_src}"
    )))
}

fn extract_prefixed_pkg(raw: &str, prefix: &str) -> Option<String> {
    raw.split(|c: char| c == '/' || c == ',' || c.is_whitespace())
        .find_map(|token| token.trim().strip_prefix(prefix))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn fetch_git_tag_release<T: UpstreamTransport>(
    transport: &T,
    spec: &ToolSourceSpec,
    timeout_secs: u64,
) -> Result<Option<DiscoveredRelease>, RepositoryError> {
    let repo_url = spec
        .repository_url
        .as_deref()
        .ok_or_else(|| RepositoryError::UnsupportedSource("missing repository_url".into()))?;
    let tags = transport.git_ls_remote_tags(repo_url, timeout_secs)?;
    let Some(best) = select_best_git_tag(&tags, spec.prerelease_allowed) else {
        return Ok(None);
    };
    Ok(Some(DiscoveredRelease {
        version: best,
        release_date: None,
        release_url: spec
            .release_url
            .clone()
            .or_else(|| Some(repo_url.to_string())),
        checksum_sha256: None,
        etag: None,
        last_modified: None,
        not_modified: false,
        prerelease: false,
    }))
}
