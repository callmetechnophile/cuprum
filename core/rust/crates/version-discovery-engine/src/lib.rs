pub mod discovery_store;
pub mod release_checker;
pub mod repository_client;
pub mod scheduler;
pub mod version_resolver;

pub use discovery_store::{
    ensure_discovery_schema, get_version_state, latest_discovery_run, list_all_version_states,
    load_prior_state, record_discovery_run, save_check_outcome, set_deferred_until,
    set_ignored_version, DiscoveryRunRecord, DiscoveryStoreError, ToolVersionStateRecord,
};
pub use release_checker::{
    check_tool_release, CheckOptions, PriorVersionState, ReleaseCheckOutcome, ReleaseCheckStatus,
};
pub use repository_client::{
    is_authorized_github_api_target, is_globally_routable_ip, parse_github_owner_repo,
    parse_gitlab_host_and_path, parse_safe_upstream_url, resolve_and_validate_upstream_addrs,
    select_best_git_tag, validate_safe_upstream_url, DiscoveredRelease, DiscoveryAdapterKind,
    DnsResolver, ExplicitBearerCredentialProvider, HardenedUpstreamTransport, HttpRequestHeaders,
    HttpResponseData, LiveUpstreamTransport, NoCredentials, ParsedHttpsUrl, RepositoryError,
    SystemDnsResolver, ToolSourceSpec, UpstreamCredentialProvider, UpstreamTransport,
};
pub use scheduler::{
    acquire_discovery_lock, evaluate_schedule, run_discovery_cycle, DiscoveryCycleReport,
    DiscoveryLockGuard, ScheduleStatus, SchedulerError, DEFAULT_DISCOVERY_INTERVAL_HOURS,
};
pub use version_resolver::{
    compare_versions, is_prerelease, normalize_tag, parse_version, ParsedVersion,
    VersionComparison, VersionScheme,
};
