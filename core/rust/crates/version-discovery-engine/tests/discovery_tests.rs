use jiff::{SignedDuration, Timestamp};
use rusqlite::Connection;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use version_discovery_engine::{
    acquire_discovery_lock, check_tool_release, ensure_discovery_schema, evaluate_schedule,
    get_version_state, run_discovery_cycle, CheckOptions, DiscoveryAdapterKind, HttpRequestHeaders,
    HttpResponseData, PriorVersionState, ReleaseCheckStatus, RepositoryError, ToolSourceSpec,
    UpstreamTransport, DEFAULT_DISCOVERY_INTERVAL_HOURS,
};

#[derive(Default)]
struct MockTransport {
    responses: Mutex<HashMap<String, Vec<Result<HttpResponseData, RepositoryError>>>>,
    git_tags: Mutex<HashMap<String, Result<Vec<String>, RepositoryError>>>,
    seen_headers: Mutex<Vec<(String, HttpRequestHeaders)>>,
}

impl MockTransport {
    fn push_http(&self, url: &str, res: Result<HttpResponseData, RepositoryError>) {
        self.responses
            .lock()
            .unwrap()
            .entry(url.to_string())
            .or_default()
            .push(res);
    }

    fn set_git_tags(&self, repo_url: &str, res: Result<Vec<String>, RepositoryError>) {
        self.git_tags
            .lock()
            .unwrap()
            .insert(repo_url.to_string(), res);
    }
}

impl UpstreamTransport for MockTransport {
    fn get(
        &self,
        url: &str,
        req: &HttpRequestHeaders,
    ) -> Result<HttpResponseData, RepositoryError> {
        self.seen_headers
            .lock()
            .unwrap()
            .push((url.to_string(), req.clone()));
        let mut guard = self.responses.lock().unwrap();
        if let Some(queue) = guard.get_mut(url) {
            if !queue.is_empty() {
                return queue.remove(0);
            }
        }
        Err(RepositoryError::Network {
            url: url.to_string(),
            message: "no mock response queued".to_string(),
        })
    }

    fn git_ls_remote_tags(
        &self,
        repo_url: &str,
        _timeout_secs: u64,
    ) -> Result<Vec<String>, RepositoryError> {
        self.git_tags
            .lock()
            .unwrap()
            .remove(repo_url)
            .unwrap_or_else(|| {
                Err(RepositoryError::GitCommand {
                    repo: repo_url.to_string(),
                    message: "no mock git tags configured".to_string(),
                })
            })
    }
}

fn github_spec(id: &str, owner_repo: &str, prerelease_allowed: bool) -> ToolSourceSpec {
    ToolSourceSpec {
        tool_id: id.to_string(),
        adapter: DiscoveryAdapterKind::GithubReleases,
        repository_url: Some(format!("https://github.com/{owner_repo}")),
        release_url: Some(format!("https://github.com/{owner_repo}/releases")),
        package_source: None,
        official_website: None,
        prerelease_allowed,
        deprecated: false,
    }
}

fn prior_with_installed(installed: Option<&str>, prior_latest: Option<&str>) -> PriorVersionState {
    PriorVersionState {
        installed_version: installed.map(String::from),
        latest_available_version: prior_latest.map(String::from),
        last_verified_upstream_version: prior_latest.map(String::from),
        last_checked_at: None,
        last_successful_check_at: prior_latest.map(|_| "2026-11-29T00:00:00Z".to_string()),
        release_url: None,
        release_date: None,
        checksum_sha256: None,
        etag: None,
        last_modified: None,
    }
}

#[test]
fn detects_new_release_and_skips_prereleases_by_default() {
    let transport = MockTransport::default();
    let url = "https://api.github.com/repos/YosysHQ/yosys/releases?per_page=10";
    transport.push_http(
        url,
        Ok(HttpResponseData {
            status: 200,
            body: r#"[
              {"tag_name":"v0.54-rc1","prerelease":true,"draft":false,"html_url":"https://github.com/YosysHQ/yosys/releases/tag/v0.54-rc1","published_at":"2026-12-12T00:00:00Z"},
              {"tag_name":"v0.53","prerelease":false,"draft":false,"html_url":"https://github.com/YosysHQ/yosys/releases/tag/v0.53","published_at":"2026-12-10T00:00:00Z"}
            ]"#
            .to_string(),
            headers: HashMap::from([("etag".to_string(), "\"e1\"".to_string())]),
        }),
    );

    let spec = github_spec("yosys", "YosysHQ/yosys", false);
    let outcome = check_tool_release(
        &transport,
        &spec,
        &prior_with_installed(Some("0.52"), Some("0.52")),
        CheckOptions::default(),
    );

    assert_eq!(outcome.status, ReleaseCheckStatus::NewVersionFound);
    assert_eq!(outcome.latest_available_version.as_deref(), Some("0.53"));
    assert!(outcome.update_available);
    assert!(!outcome.installation_changed);
    assert_eq!(outcome.etag.as_deref(), Some("\"e1\""));
}

#[test]
fn allows_prerelease_only_when_explicitly_enabled() {
    let transport = MockTransport::default();
    let url = "https://api.github.com/repos/YosysHQ/yosys/releases?per_page=10";
    transport.push_http(
        url,
        Ok(HttpResponseData {
            status: 200,
            body: r#"[
              {"tag_name":"v0.54-rc1","prerelease":true,"draft":false}
            ]"#
            .to_string(),
            headers: HashMap::new(),
        }),
    );

    let spec = github_spec("yosys", "YosysHQ/yosys", true);
    let outcome = check_tool_release(
        &transport,
        &spec,
        &prior_with_installed(Some("0.53"), None),
        CheckOptions::default(),
    );

    assert_eq!(outcome.status, ReleaseCheckStatus::NewVersionFound);
    assert_eq!(
        outcome.latest_available_version.as_deref(),
        Some("0.54-rc1")
    );
}

#[test]
fn handles_no_new_version_and_etag_not_modified() {
    let transport = MockTransport::default();
    let url = "https://api.github.com/repos/verilator/verilator/releases?per_page=10";
    transport.push_http(
        url,
        Ok(HttpResponseData {
            status: 304,
            body: String::new(),
            headers: HashMap::from([("etag".to_string(), "\"v5036\"".to_string())]),
        }),
    );

    let mut prior = prior_with_installed(Some("5.036"), Some("5.036"));
    prior.etag = Some("\"v5036\"".to_string());
    let spec = github_spec("verilator", "verilator/verilator", false);
    let outcome = check_tool_release(&transport, &spec, &prior, CheckOptions::default());

    assert_eq!(outcome.status, ReleaseCheckStatus::NotModified);
    assert_eq!(outcome.latest_available_version.as_deref(), Some("5.036"));
    assert!(!outcome.update_available);

    let seen = transport.seen_headers.lock().unwrap();
    assert_eq!(seen[0].1.etag.as_deref(), Some("\"v5036\""));
}

#[test]
fn preserves_prior_verified_version_on_network_failure_or_rate_limit() {
    let transport = MockTransport::default();
    let url = "https://api.github.com/repos/devsim/devsim/releases?per_page=10";
    transport.push_http(
        url,
        Err(RepositoryError::RateLimited {
            url: url.to_string(),
            status: 429,
            retry_after_secs: Some(60),
        }),
    );

    let prior = prior_with_installed(Some("2.8.0"), Some("2.9.0"));
    let spec = github_spec("devsim", "devsim/devsim", false);
    let outcome = check_tool_release(
        &transport,
        &spec,
        &prior,
        CheckOptions {
            timeout_secs: 5,
            max_retries: 0,
        },
    );

    assert_eq!(outcome.status, ReleaseCheckStatus::RateLimited);
    assert_eq!(outcome.latest_available_version.as_deref(), Some("2.9.0"));
    assert_eq!(
        outcome.last_successful_check_at.as_deref(),
        Some("2026-11-29T00:00:00Z")
    );
    assert!(outcome.update_available);
}

#[test]
fn parses_gitlab_pypi_and_git_tags_adapters() {
    let transport = MockTransport::default();
    transport.push_http(
        "https://gitlab.onelab.info/api/v4/projects/gmsh%2Fgmsh/releases?per_page=10",
        Ok(HttpResponseData {
            status: 200,
            body: r#"[{"tag_name":"gmsh_4_13_1","released_at":"2026-10-01T00:00:00Z"}]"#
                .to_string(),
            headers: HashMap::new(),
        }),
    );
    let gmsh_spec = ToolSourceSpec {
        tool_id: "gmsh".into(),
        adapter: DiscoveryAdapterKind::GitlabReleases,
        repository_url: Some("https://gitlab.onelab.info/gmsh/gmsh".into()),
        release_url: None,
        package_source: None,
        official_website: None,
        prerelease_allowed: false,
        deprecated: false,
    };
    let gmsh = check_tool_release(
        &transport,
        &gmsh_spec,
        &prior_with_installed(Some("4.13.0"), None),
        CheckOptions::default(),
    );
    assert_eq!(gmsh.status, ReleaseCheckStatus::NewVersionFound);
    assert_eq!(gmsh.latest_available_version.as_deref(), Some("4_13_1"));

    transport.push_http(
        "https://pypi.org/pypi/cocotb/json",
        Ok(HttpResponseData {
            status: 200,
            body: r#"{"info":{"version":"1.9.2","release_url":"https://pypi.org/project/cocotb/1.9.2/"},"releases":{"1.9.2":[{"upload_time_iso_8601":"2026-11-01T00:00:00Z","digests":{"sha256":"abc123"}}]}}"#.to_string(),
            headers: HashMap::new(),
        }),
    );
    let cocotb_spec = ToolSourceSpec {
        tool_id: "cocotb".into(),
        adapter: DiscoveryAdapterKind::PackageMetadata,
        repository_url: None,
        release_url: None,
        package_source: Some("pypi:cocotb".into()),
        official_website: None,
        prerelease_allowed: false,
        deprecated: false,
    };
    let cocotb = check_tool_release(
        &transport,
        &cocotb_spec,
        &prior_with_installed(Some("1.9.0"), None),
        CheckOptions::default(),
    );
    assert_eq!(cocotb.status, ReleaseCheckStatus::NewVersionFound);
    assert_eq!(cocotb.checksum_sha256.as_deref(), Some("abc123"));

    transport.set_git_tags(
        "https://git.code.sf.net/p/ngspice/ngspice",
        Ok(vec![
            "ngspice-42".into(),
            "ngspice-44.2".into(),
            "ngspice-45-rc1".into(),
        ]),
    );
    let ngspice_spec = ToolSourceSpec {
        tool_id: "ngspice".into(),
        adapter: DiscoveryAdapterKind::GitTags,
        repository_url: Some("https://git.code.sf.net/p/ngspice/ngspice".into()),
        release_url: None,
        package_source: None,
        official_website: None,
        prerelease_allowed: false,
        deprecated: false,
    };
    let ngspice = check_tool_release(
        &transport,
        &ngspice_spec,
        &prior_with_installed(Some("42"), None),
        CheckOptions::default(),
    );
    assert_eq!(ngspice.status, ReleaseCheckStatus::NewVersionFound);
    assert_eq!(ngspice.latest_available_version.as_deref(), Some("44.2"));
}

#[test]
fn scheduler_handles_partial_failure_lock_14d_cadence_and_metadata_only_invariant() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE tool_installations (
           tool_id TEXT PRIMARY KEY,
           installed_version TEXT,
           approved_version TEXT,
           container_image TEXT NOT NULL,
           image_digest TEXT,
           dependencies_json TEXT NOT NULL DEFAULT '[]',
           installation_source TEXT,
           install_state TEXT NOT NULL,
           update_state TEXT NOT NULL DEFAULT 'unknown',
           project_associations_json TEXT NOT NULL DEFAULT '[]',
           verified_at TEXT
         );
         CREATE TABLE installed_tools (
           tool_id TEXT PRIMARY KEY,
           version TEXT NOT NULL,
           container_id TEXT,
           installed_at TEXT NOT NULL
         );",
    )
    .unwrap();
    ensure_discovery_schema(&conn).unwrap();

    // Seed an existing installed tool version (MUST NOT BE MODIFIED by discovery)
    conn.execute(
        "INSERT INTO tool_installations (tool_id, installed_version, approved_version, container_image, image_digest, install_state, update_state, verified_at)
         VALUES ('yosys', '0.52', '0.52', 'localhost/cuprum-fpga:latest', 'sha256:fixed', 'installed', 'up_to_date', '2026-12-01T00:00:00Z')",
        [],
    )
    .unwrap();

    // Before first run: never checked + catch-up required
    let sched_before =
        evaluate_schedule(&conn, Timestamp::now(), DEFAULT_DISCOVERY_INTERVAL_HOURS).unwrap();
    assert!(sched_before.never_checked);
    assert!(sched_before.is_overdue);
    assert!(sched_before.catch_up_required);

    let temp_dir = std::env::temp_dir().join(format!("cuprum-vde-test-{}", uuid::Uuid::new_v4()));
    let transport = Arc::new(MockTransport::default());
    transport.push_http(
        "https://api.github.com/repos/YosysHQ/yosys/releases?per_page=10",
        Ok(HttpResponseData {
            status: 200,
            body: r#"[{"tag_name":"v0.53","prerelease":false,"draft":false}]"#.to_string(),
            headers: HashMap::new(),
        }),
    );
    transport.push_http(
        "https://api.github.com/repos/broken/tool/releases?per_page=10",
        Err(RepositoryError::Network {
            url: "https://api.github.com/repos/broken/tool/releases?per_page=10".into(),
            message: "timed out".into(),
        }),
    );

    let specs = vec![
        github_spec("yosys", "YosysHQ/yosys", false),
        github_spec("broken_tool", "broken/tool", false),
    ];

    let report = run_discovery_cycle(
        &conn,
        &temp_dir,
        transport.as_ref(),
        &specs,
        "manual",
        CheckOptions {
            timeout_secs: 2,
            max_retries: 0,
        },
    )
    .unwrap();

    assert_eq!(report.tools_checked, 2);
    assert_eq!(report.updates_found, 1);
    assert_eq!(report.failures, 1);
    assert!(report.partial_failure);
    assert!(report.metadata_only);
    assert!(!report.installation_changed);

    // STRICT INVARIANT CHECK: installed_version remained 0.52 and digest stayed untouched!
    let (inst_ver, digest): (Option<String>, Option<String>) = conn
        .query_row(
            "SELECT installed_version, image_digest FROM tool_installations WHERE tool_id = 'yosys'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(inst_ver.as_deref(), Some("0.52"));
    assert_eq!(digest.as_deref(), Some("sha256:fixed"));

    let state = get_version_state(&conn, "yosys").unwrap().unwrap();
    assert_eq!(state.latest_available_version.as_deref(), Some("0.53"));
    assert!(state.update_available);

    // Within 14 days: NOT overdue
    let sched_now =
        evaluate_schedule(&conn, Timestamp::now(), DEFAULT_DISCOVERY_INTERVAL_HOURS).unwrap();
    assert!(!sched_now.never_checked);
    assert!(!sched_now.is_overdue);

    // 14 days + 1 hour later: overdue + catch-up required
    let sched_later = evaluate_schedule(
        &conn,
        Timestamp::now()
            .checked_add(SignedDuration::from_hours(
                DEFAULT_DISCOVERY_INTERVAL_HOURS + 1,
            ))
            .unwrap(),
        DEFAULT_DISCOVERY_INTERVAL_HOURS,
    )
    .unwrap();
    assert!(sched_later.is_overdue);
    assert!(sched_later.catch_up_required);

    // Lock guard rejects concurrent discovery pass
    let _guard = acquire_discovery_lock(&temp_dir).unwrap();
    let err = run_discovery_cycle(
        &conn,
        &temp_dir,
        transport.as_ref(),
        &specs,
        "timer",
        CheckOptions::default(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("already running"));

    drop(_guard);
    let _ = std::fs::remove_dir_all(&temp_dir);
}
