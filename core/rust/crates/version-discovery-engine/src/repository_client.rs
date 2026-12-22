use crate::version_resolver::{compare_versions, is_prerelease, normalize_tag, VersionComparison};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;

pub const MAX_UPSTREAM_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedHttpsUrl {
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub path_and_query: String,
    pub has_userinfo: bool,
}

#[must_use]
pub fn is_globally_routable_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_globally_routable_ipv4(v4),
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_globally_routable_ipv4(mapped);
            }
            let seg0 = v6.segments()[0];
            let seg1 = v6.segments()[1];
            let is_ula = (seg0 & 0xfe00) == 0xfc00;
            let is_link_local = (seg0 & 0xffc0) == 0xfe80;
            let is_doc = seg0 == 0x2001 && seg1 == 0x0db8;
            let is_benchmark = seg0 == 0x2001 && seg1 == 0x0002;
            let is_teredo = seg0 == 0x2001 && seg1 == 0x0000;
            let is_discard = seg0 == 0x0100 && seg1 == 0x0000;
            !v6.is_loopback()
                && !v6.is_unspecified()
                && !v6.is_multicast()
                && !is_ula
                && !is_link_local
                && !is_doc
                && !is_benchmark
                && !is_teredo
                && !is_discard
        }
    }
}

fn is_globally_routable_ipv4(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    let is_cgnat = o[0] == 100 && (o[1] & 0xc0) == 64; // 100.64.0.0/10
    let is_ietf_proto = o[0] == 192 && o[1] == 0 && o[2] == 0;
    let is_doc1 = o[0] == 192 && o[1] == 0 && o[2] == 2;
    let is_bench = o[0] == 198 && (o[1] == 18 || o[1] == 19);
    let is_doc2 = o[0] == 198 && o[1] == 51 && o[2] == 100;
    let is_doc3 = o[0] == 203 && o[1] == 0 && o[2] == 113;
    let is_reserved = o[0] >= 240;
    !v4.is_loopback()
        && !v4.is_private()
        && !v4.is_link_local()
        && !v4.is_unspecified()
        && !v4.is_broadcast()
        && !v4.is_multicast()
        && o[0] != 0
        && !is_cgnat
        && !is_ietf_proto
        && !is_doc1
        && !is_bench
        && !is_doc2
        && !is_doc3
        && !is_reserved
}

pub fn parse_safe_upstream_url(raw_url: &str) -> Result<ParsedHttpsUrl, RepositoryError> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(RepositoryError::UnsupportedSource(format!(
            "rejected unsafe upstream URL `{raw_url}`"
        )));
    }
    let Some(after_scheme) = trimmed.strip_prefix("https://") else {
        return Err(RepositoryError::UnsupportedSource(format!(
            "only HTTPS upstream URLs are permitted (rejected `{raw_url}`)"
        )));
    };
    let split_idx = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let authority = after_scheme[..split_idx].trim();
    let suffix = &after_scheme[split_idx..];
    let path_and_query = if suffix.is_empty() {
        "/".to_string()
    } else {
        suffix.to_string()
    };
    if authority.is_empty() || authority.contains('@') {
        return Err(RepositoryError::UnsupportedSource(format!(
            "rejected upstream URL with empty authority or embedded credentials `{raw_url}`"
        )));
    }
    let (host_raw, port) = if let Some(rest) = authority.strip_prefix('[') {
        let Some(end_bracket) = rest.find(']') else {
            return Err(RepositoryError::UnsupportedSource(format!(
                "malformed IPv6 host in URL `{raw_url}`"
            )));
        };
        let host_part = &rest[..end_bracket];
        let after_bracket = &rest[end_bracket + 1..];
        let port = if after_bracket.is_empty() {
            443
        } else if let Some(port_str) = after_bracket.strip_prefix(':') {
            let p: u16 = port_str.parse().map_err(|_| {
                RepositoryError::UnsupportedSource(format!("invalid port in URL `{raw_url}`"))
            })?;
            if p == 0 {
                return Err(RepositoryError::UnsupportedSource(format!(
                    "port 0 is not permitted in URL `{raw_url}`"
                )));
            }
            p
        } else {
            return Err(RepositoryError::UnsupportedSource(format!(
                "malformed authority in URL `{raw_url}`"
            )));
        };
        (host_part, port)
    } else if let Some((h, p_str)) = authority.split_once(':') {
        if h.contains(':') || p_str.contains(':') {
            return Err(RepositoryError::UnsupportedSource(format!(
                "malformed host/port authority in URL `{raw_url}`"
            )));
        }
        let p: u16 = p_str.parse().map_err(|_| {
            RepositoryError::UnsupportedSource(format!("invalid port in URL `{raw_url}`"))
        })?;
        if p == 0 {
            return Err(RepositoryError::UnsupportedSource(format!(
                "port 0 is not permitted in URL `{raw_url}`"
            )));
        }
        (h, p)
    } else {
        (authority, 443)
    };

    let host_lower = host_raw.to_ascii_lowercase();
    if host_lower.is_empty()
        || host_lower.ends_with('.')
        || host_lower.contains("..")
        || host_lower == "localhost"
        || host_lower.ends_with(".localhost")
        || host_lower.ends_with(".local")
        || host_lower.ends_with(".internal")
    {
        return Err(RepositoryError::UnsupportedSource(format!(
            "refusing local/internal or malformed upstream host `{host_raw}`"
        )));
    }
    if let Ok(ip) = host_lower.parse::<IpAddr>() {
        if !is_globally_routable_ip(ip) {
            return Err(RepositoryError::UnsupportedSource(format!(
                "refusing loopback, private, link-local, or reserved IP `{ip}`"
            )));
        }
    }
    Ok(ParsedHttpsUrl {
        scheme: "https".to_string(),
        host: host_lower,
        port,
        path_and_query,
        has_userinfo: false,
    })
}

/// Strictly authorizes GitHub bearer token attachment ONLY for `https://api.github.com` on port `443`
/// without userinfo (closes `AUD-001` substring/suffix/redirect credential leakage).
#[must_use]
pub fn is_authorized_github_api_target(parsed: &ParsedHttpsUrl) -> bool {
    parsed.scheme == "https"
        && parsed.host == "api.github.com"
        && parsed.port == 443
        && !parsed.has_userinfo
}

pub fn validate_safe_upstream_url(raw_url: &str) -> Result<(), RepositoryError> {
    parse_safe_upstream_url(raw_url).map(|_| ())
}

pub trait UpstreamCredentialProvider: Send + Sync {
    fn github_bearer_token(&self) -> Option<String>;
}

/// Default fail-closed credential provider that performs anonymous requests only
/// (never reads ambient `GITHUB_TOKEN` / `GH_TOKEN` from process environment).
#[derive(Debug, Default, Clone, Copy)]
pub struct NoCredentials;

impl UpstreamCredentialProvider for NoCredentials {
    fn github_bearer_token(&self) -> Option<String> {
        None
    }
}

/// Explicit opt-in bearer token provider (never implicitly reads environment variables).
#[derive(Clone)]
pub struct ExplicitBearerCredentialProvider {
    token: String,
}

impl ExplicitBearerCredentialProvider {
    #[must_use]
    pub fn new(token: impl Into<String>) -> Self {
        Self {
            token: token.into().trim().to_string(),
        }
    }
}

impl std::fmt::Debug for ExplicitBearerCredentialProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExplicitBearerCredentialProvider")
            .field("token", &"[REDACTED]")
            .finish()
    }
}

impl UpstreamCredentialProvider for ExplicitBearerCredentialProvider {
    fn github_bearer_token(&self) -> Option<String> {
        (!self.token.is_empty()).then(|| self.token.clone())
    }
}

pub trait DnsResolver: Send + Sync {
    fn resolve_host(&self, host: &str, port: u16) -> Result<Vec<SocketAddr>, RepositoryError>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemDnsResolver;

impl DnsResolver for SystemDnsResolver {
    fn resolve_host(&self, host: &str, port: u16) -> Result<Vec<SocketAddr>, RepositoryError> {
        (host, port)
            .to_socket_addrs()
            .map(|iter| iter.collect())
            .map_err(|e| RepositoryError::Network {
                url: format!("https://{host}:{port}"),
                message: format!("DNS resolution failed: {e}"),
            })
    }
}

/// Resolves A/AAAA records once and verifies ALL returned addresses are globally routable before
/// pinning them directly on the transport socket (closing `AUD-002` DNS SSRF and rebinding).
pub fn resolve_and_validate_upstream_addrs(
    resolver: &dyn DnsResolver,
    parsed: &ParsedHttpsUrl,
) -> Result<Vec<SocketAddr>, RepositoryError> {
    let addrs = resolver.resolve_host(&parsed.host, parsed.port)?;
    if addrs.is_empty() {
        return Err(RepositoryError::UnsupportedSource(format!(
            "DNS resolution for `{}` returned no addresses",
            parsed.host
        )));
    }
    for addr in &addrs {
        if !is_globally_routable_ip(addr.ip()) {
            return Err(RepositoryError::UnsupportedSource(format!(
                "refusing resolved non-global IP `{}` for upstream host `{}`",
                addr.ip(),
                parsed.host
            )));
        }
    }
    Ok(addrs)
}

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

pub struct HardenedUpstreamTransport<C: UpstreamCredentialProvider, R: DnsResolver> {
    credentials: C,
    resolver: R,
}

impl Default for HardenedUpstreamTransport<NoCredentials, SystemDnsResolver> {
    fn default() -> Self {
        Self::new(NoCredentials, SystemDnsResolver)
    }
}

impl<C: UpstreamCredentialProvider, R: DnsResolver> HardenedUpstreamTransport<C, R> {
    #[must_use]
    pub fn new(credentials: C, resolver: R) -> Self {
        Self {
            credentials,
            resolver,
        }
    }

    pub fn build_authorized_headers(
        &self,
        parsed: &ParsedHttpsUrl,
        req: &HttpRequestHeaders,
    ) -> Vec<(String, String)> {
        let mut hdrs = vec![
            (
                "User-Agent".to_string(),
                "cuprum-version-discovery/0.1".to_string(),
            ),
            ("Accept".to_string(), "application/json".to_string()),
        ];
        if is_authorized_github_api_target(parsed) {
            if let Some(tok) = self.credentials.github_bearer_token() {
                let clean = tok.trim();
                if !clean.is_empty() {
                    hdrs.push(("Authorization".to_string(), format!("Bearer {clean}")));
                }
            }
        }
        if let Some(etag) = &req.etag {
            hdrs.push(("If-None-Match".to_string(), etag.clone()));
        }
        if let Some(lm) = &req.last_modified {
            hdrs.push(("If-Modified-Since".to_string(), lm.clone()));
        }
        hdrs
    }

    pub fn get_with_pinned_addrs(
        &self,
        raw_url: &str,
        parsed: &ParsedHttpsUrl,
        pinned_addrs: Vec<SocketAddr>,
        req: &HttpRequestHeaders,
    ) -> Result<HttpResponseData, RepositoryError> {
        use std::io::Read;
        let timeout = Duration::from_secs(req.timeout_secs.clamp(1, 120));
        let pinned = Arc::new(pinned_addrs);
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout_connect(timeout)
            .timeout_read(timeout)
            .timeout_write(timeout)
            .resolver(move |_addr: &str| Ok(pinned.as_ref().clone()))
            .build();

        let mut request = agent.get(raw_url);
        for (name, val) in self.build_authorized_headers(parsed, req) {
            request = request.set(&name, &val);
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
                let mut body_bytes = Vec::new();
                resp.into_reader()
                    .take((MAX_UPSTREAM_RESPONSE_BYTES + 1) as u64)
                    .read_to_end(&mut body_bytes)
                    .map_err(|e| RepositoryError::Network {
                        url: raw_url.to_string(),
                        message: e.to_string(),
                    })?;
                if body_bytes.len() > MAX_UPSTREAM_RESPONSE_BYTES {
                    return Err(RepositoryError::Network {
                        url: raw_url.to_string(),
                        message: format!(
                            "upstream response exceeds max {MAX_UPSTREAM_RESPONSE_BYTES} bytes"
                        ),
                    });
                }
                let body = String::from_utf8(body_bytes).map_err(|e| RepositoryError::Parse {
                    url: raw_url.to_string(),
                    message: format!("invalid UTF-8 upstream response: {e}"),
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
                        url: raw_url.to_string(),
                        status,
                        retry_after_secs: retry_after,
                    });
                }

                Err(RepositoryError::HttpStatus {
                    url: raw_url.to_string(),
                    status,
                })
            }
            Err(ureq::Error::Transport(err)) => Err(RepositoryError::Network {
                url: raw_url.to_string(),
                message: err.to_string(),
            }),
        }
    }
}

impl<C: UpstreamCredentialProvider, R: DnsResolver> UpstreamTransport
    for HardenedUpstreamTransport<C, R>
{
    fn get(
        &self,
        url: &str,
        req: &HttpRequestHeaders,
    ) -> Result<HttpResponseData, RepositoryError> {
        let parsed = parse_safe_upstream_url(url)?;
        let pinned_addrs = resolve_and_validate_upstream_addrs(&self.resolver, &parsed)?;
        self.get_with_pinned_addrs(url, &parsed, pinned_addrs, req)
    }

    fn git_ls_remote_tags(
        &self,
        repo_url: &str,
        _timeout_secs: u64,
    ) -> Result<Vec<String>, RepositoryError> {
        let _ = parse_safe_upstream_url(repo_url)?;
        Err(RepositoryError::UnsupportedSource(
            "remote `git ls-remote` is disabled by SSRF destination-pinning policy; use HTTPS release APIs with pinned DNS validation".into(),
        ))
    }
}

#[derive(Debug, Default, Clone)]
pub struct LiveUpstreamTransport;

impl UpstreamTransport for LiveUpstreamTransport {
    fn get(
        &self,
        url: &str,
        req: &HttpRequestHeaders,
    ) -> Result<HttpResponseData, RepositoryError> {
        HardenedUpstreamTransport::default().get(url, req)
    }

    fn git_ls_remote_tags(
        &self,
        repo_url: &str,
        timeout_secs: u64,
    ) -> Result<Vec<String>, RepositoryError> {
        HardenedUpstreamTransport::default().git_ls_remote_tags(repo_url, timeout_secs)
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

#[cfg(test)]
mod security_tests {
    use super::*;

    #[test]
    fn p0_3_rejects_untrusted_http_git_ext_and_ssrf_targets() {
        for bad in [
            "http://github.com/callmetechnophile/cuprum",
            "file:///etc/passwd",
            "ext::sh -c id",
            "ssh://git@github.com/callmetechnophile/cuprum.git",
            "https://127.0.0.1/api",
            "https://169.254.169.254/latest/meta-data/",
            "https://10.0.0.5/internal",
            "https://192.168.1.1/admin",
            "https://localhost:8080/health",
            "https://user:pass@github.com/org/repo",
            "-oProxyCommand=evil",
        ] {
            assert!(
                validate_safe_upstream_url(bad).is_err(),
                "must reject `{bad}`"
            );
            let transport = LiveUpstreamTransport;
            let hdrs = HttpRequestHeaders {
                etag: None,
                last_modified: None,
                timeout_secs: 2,
            };
            assert!(transport.get(bad, &hdrs).is_err());
            assert!(transport.git_ls_remote_tags(bad, 2).is_err());
        }
        assert!(validate_safe_upstream_url("https://github.com/callmetechnophile/cuprum").is_ok());
        assert!(
            validate_safe_upstream_url("https://api.github.com/repos/foo/bar/releases/latest")
                .is_ok()
        );
    }

    #[test]
    fn p0_1_github_token_attached_only_for_exact_api_github_origin_and_explicit_provider() {
        let cred = ExplicitBearerCredentialProvider::new("ghp_dummy_test_token_only");
        let hdrs = HttpRequestHeaders {
            etag: None,
            last_modified: None,
            timeout_secs: 5,
        };
        let transport = HardenedUpstreamTransport::new(cred, SystemDnsResolver);

        // Adversarial origin bypasses MUST NEVER receive Authorization header
        for deceptive in [
            "https://attacker.example/path/api.github.com",
            "https://attacker.example/?q=api.github.com",
            "https://api.github.com.attacker.example/repos/x/y",
            "https://evil-api.github.com/repos/x/y",
            "https://api.github.com:8443/repos/x/y",
        ] {
            let parsed = parse_safe_upstream_url(deceptive).unwrap();
            assert!(
                !is_authorized_github_api_target(&parsed),
                "must reject {deceptive}"
            );
            let sent = transport.build_authorized_headers(&parsed, &hdrs);
            assert!(
                !sent
                    .iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case("authorization")),
                "leaked token to {deceptive}: {sent:?}"
            );
        }

        // Exact https://api.github.com (port 443) receives bearer from explicit provider
        let exact = parse_safe_upstream_url("https://api.github.com/repos/foo/bar/releases/latest")
            .unwrap();
        assert!(is_authorized_github_api_target(&exact));
        let sent_ok = transport.build_authorized_headers(&exact, &hdrs);
        assert!(sent_ok
            .iter()
            .any(|(k, v)| k == "Authorization" && v == "Bearer ghp_dummy_test_token_only"));

        // Default NoCredentials stays strictly anonymous even if ambient env tokens exist
        let anon = HardenedUpstreamTransport::default();
        let sent_anon = anon.build_authorized_headers(&exact, &hdrs);
        assert!(!sent_anon
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("authorization")));
    }

    #[test]
    fn p0_2_dns_ssrf_and_rebinding_pinning_blocks_private_and_mixed_answers() {
        use std::net::{Ipv4Addr, Ipv6Addr};
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct SequenceResolver(Vec<Vec<SocketAddr>>, AtomicUsize);
        impl DnsResolver for SequenceResolver {
            fn resolve_host(
                &self,
                _host: &str,
                _port: u16,
            ) -> Result<Vec<SocketAddr>, RepositoryError> {
                let idx = self.1.fetch_add(1, Ordering::SeqCst);
                Ok(self.0.get(idx).cloned().unwrap_or_default())
            }
        }

        let parsed = parse_safe_upstream_url("https://releases.example.org/latest.json").unwrap();
        let pub_v4 = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)), 443);
        let loop_v4 = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 443);
        let rfc1918 = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5)), 443);
        let cgnat = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(100, 64, 1, 2)), 443);
        let ll_v4 = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)), 443);
        let ula_v6 = SocketAddr::new(IpAddr::V6("fd00::1".parse::<Ipv6Addr>().unwrap()), 443);

        // Private, loopback, CGNAT, link-local, ULA, and mixed public+private answers all rejected
        for bad_set in [
            vec![loop_v4],
            vec![rfc1918],
            vec![cgnat],
            vec![ll_v4],
            vec![ula_v6],
            vec![pub_v4, rfc1918],
        ] {
            let res = SequenceResolver(vec![bad_set], AtomicUsize::new(0));
            assert!(
                resolve_and_validate_upstream_addrs(&res, &parsed).is_err(),
                "must reject non-global or mixed DNS answer"
            );
        }

        // First answer is public -> returns pinned [pub_v4]; rebinding answer on second query would fail
        let rebind = SequenceResolver(vec![vec![pub_v4], vec![loop_v4]], AtomicUsize::new(0));
        let pinned = resolve_and_validate_upstream_addrs(&rebind, &parsed).unwrap();
        assert_eq!(pinned, vec![pub_v4]);
        // Only ONE lookup occurred (ureq uses pinned list directly, not a second OS lookup)
        assert_eq!(rebind.1.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn p0_2_http_wire_test_proves_no_token_sent_to_untrusted_server() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut req_lines = Vec::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                req_lines.push(line);
            }
            let mut raw = reader.into_inner();
            let _ = raw.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
            req_lines
        });

        let cred = ExplicitBearerCredentialProvider::new("ghp_should_not_leak");
        let transport = HardenedUpstreamTransport::new(cred, SystemDnsResolver);
        let parsed =
            parse_safe_upstream_url("https://attacker.example/path/api.github.com").unwrap();
        // Force plain HTTP local socket ONLY against our test harness URL to capture wire headers
        let agent = ureq::AgentBuilder::new().redirects(0).build();
        let hdrs = HttpRequestHeaders {
            etag: None,
            last_modified: None,
            timeout_secs: 2,
        };
        let mut req = agent.get(&format!("http://{addr}/path/api.github.com"));
        for (k, v) in transport.build_authorized_headers(&parsed, &hdrs) {
            req = req.set(&k, &v);
        }
        let resp = req.call().unwrap();
        assert_eq!(resp.status(), 200);
        let captured = srv.join().unwrap();
        assert!(
            !captured
                .iter()
                .any(|l| l.to_ascii_lowercase().starts_with("authorization:")),
            "wire capture leaked Authorization header: {captured:?}"
        );
    }
}
