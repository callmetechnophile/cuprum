//! Namespaced Redis cache adapter and quota-bounded content-addressed disk cache.
//!
//! Guarantees strict isolation between Cuprum cache categories and CIRCUIT's
//! `circuit:awareness:*` keys on a shared loopback Redis instance (`127.0.0.1:6379`):
//! - `cuprum:tool:{tool_id}:{key}`     — tool metadata, versions, resolution cache
//! - `cuprum:sim:{sha256}`             — simulation/workload metadata & disk pointers
//! - `cuprum:agent:{run_id}:{key}`     — Google ADK / autonomous loop working state & leases
//! - `cuprum:circuit:{project_id}:{key}` — CIRCUIT bridge handoff & correlation pointers
//! - `cuprum:admin:{request_id}`       — hot admin service-request status cache
//!
//! Large binary artifacts stay on disk inside `ContentAddressedCache` (never in Redis)
//! with LRU eviction bounded by an explicit byte quota.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use thiserror::Error;

const DEFAULT_REDIS_TIMEOUT: Duration = Duration::from_millis(500);
const MAX_REDIS_VALUE_BYTES: usize = 1024 * 1024; // 1 MiB cap: binaries belong on disk.

#[derive(Debug, Error)]
pub enum CacheError {
    #[error("invalid cache key component `{0}`")]
    InvalidKeyComponent(String),

    #[error("refusing to write outside `cuprum:*` namespace (`{0}`)")]
    NamespaceViolation(String),

    #[error("redis value size {size} bytes exceeds {limit} byte metadata cap (store binaries in ContentAddressedCache)")]
    ValueTooLarge { size: usize, limit: usize },

    #[error("non-loopback Redis host `{0}` rejected unless explicitly permitted")]
    NonLoopbackHost(String),

    #[error("disk cache quota {quota_bytes} bytes exceeded by single artifact of {artifact_bytes} bytes")]
    ArtifactExceedsQuota {
        quota_bytes: u64,
        artifact_bytes: u64,
    },

    #[error("cache I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Strictly disjoint Cuprum Redis cache namespaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheNamespace {
    Tool,
    Sim,
    Agent,
    Circuit,
    Admin,
}

impl CacheNamespace {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tool => "tool",
            Self::Sim => "sim",
            Self::Agent => "agent",
            Self::Circuit => "circuit",
            Self::Admin => "admin",
        }
    }
}

fn validate_key_part(part: &str) -> Result<&str, CacheError> {
    let trimmed = part.trim();
    if trimmed.is_empty()
        || trimmed.contains(char::is_whitespace)
        || trimmed.contains(':')
        || trimmed.contains('\0')
        || trimmed.contains("..")
    {
        return Err(CacheError::InvalidKeyComponent(part.to_string()));
    }
    Ok(trimmed)
}

/// Builds a strictly isolated `cuprum:<namespace>:<scope>:<key>` Redis key.
pub fn build_namespaced_key(
    ns: CacheNamespace,
    scope: &str,
    key: &str,
) -> Result<String, CacheError> {
    let s = validate_key_part(scope)?;
    let k = validate_key_part(key)?;
    Ok(format!("cuprum:{}:{s}:{k}", ns.as_str()))
}

/// Builds a key for single-segment namespaces (`cuprum:sim:<sha256>` or `cuprum:admin:<req_id>`).
pub fn build_scoped_key(ns: CacheNamespace, id: &str) -> Result<String, CacheError> {
    let clean = validate_key_part(id)?;
    Ok(format!("cuprum:{}:{clean}", ns.as_str()))
}

/// Ensures Cuprum never mutates CIRCUIT's `circuit:awareness:*` or any foreign key prefix.
pub fn ensure_cuprum_owned_key(full_key: &str) -> Result<(), CacheError> {
    if !full_key.starts_with("cuprum:") {
        return Err(CacheError::NamespaceViolation(full_key.to_string()));
    }
    Ok(())
}

/// Configuration for the shared loopback Redis cache connection.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RedisCacheConfig {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub allow_non_loopback: bool,
    pub connect_timeout_ms: u64,
    pub default_ttl_secs: u64,
}

impl Default for RedisCacheConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: "127.0.0.1".to_string(),
            port: 6379,
            allow_non_loopback: false,
            connect_timeout_ms: 500,
            default_ttl_secs: 3600,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedisHealth {
    pub enabled: bool,
    pub available: bool,
    pub mode: String,
    pub loopback_only: bool,
}

fn is_loopback_host(host: &str) -> bool {
    matches!(host.trim(), "127.0.0.1" | "localhost" | "::1")
}

/// Minimal RESP2 Redis client with strict namespace guard and graceful offline degradation.
#[derive(Debug, Clone)]
pub struct NamespacedRedisCache {
    config: RedisCacheConfig,
    /// Optional in-process fallback map used when Redis is disabled or unreachable.
    fallback: Arc<Mutex<BTreeMap<String, String>>>,
}

impl NamespacedRedisCache {
    pub fn new(config: RedisCacheConfig) -> Result<Self, CacheError> {
        if config.enabled && !config.allow_non_loopback && !is_loopback_host(&config.host) {
            return Err(CacheError::NonLoopbackHost(config.host));
        }
        Ok(Self {
            config,
            fallback: Arc::new(Mutex::new(BTreeMap::new())),
        })
    }

    #[must_use]
    pub fn disabled_with_fallback() -> Self {
        Self {
            config: RedisCacheConfig::default(),
            fallback: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    fn connect(&self) -> Option<TcpStream> {
        if !self.config.enabled {
            return None;
        }
        let addr = format!("{}:{}", self.config.host, self.config.port);
        let timeout = Duration::from_millis(self.config.connect_timeout_ms.max(50))
            .min(Duration::from_secs(5));
        let stream = TcpStream::connect(addr).ok()?;
        let _ = stream.set_read_timeout(Some(timeout.max(DEFAULT_REDIS_TIMEOUT)));
        let _ = stream.set_write_timeout(Some(timeout.max(DEFAULT_REDIS_TIMEOUT)));
        Some(stream)
    }

    fn send_resp_cmd(stream: &mut TcpStream, parts: &[&str]) -> Option<String> {
        let mut buf = format!("*{}\r\n", parts.len());
        for part in parts {
            buf.push_str(&format!("${}\r\n{}\r\n", part.len(), part));
        }
        stream.write_all(buf.as_bytes()).ok()?;
        stream.flush().ok()?;
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        if let Some(len_str) = line.strip_prefix('$') {
            let len: isize = len_str.trim().parse().ok()?;
            if len < 0 {
                return None;
            }
            let mut val = String::new();
            reader.read_line(&mut val).ok()?;
            return Some(val.trim_end_matches(&['\r', '\n'][..]).to_string());
        }
        Some(line.trim_end_matches(&['\r', '\n'][..]).to_string())
    }

    #[must_use]
    pub fn health(&self) -> RedisHealth {
        let loopback = is_loopback_host(&self.config.host);
        if !self.config.enabled {
            return RedisHealth {
                enabled: false,
                available: false,
                mode: "disabled_local_fallback".to_string(),
                loopback_only: loopback,
            };
        }
        if let Some(mut stream) = self.connect() {
            let pong = Self::send_resp_cmd(&mut stream, &["PING"]);
            if pong.as_deref() == Some("+PONG") {
                return RedisHealth {
                    enabled: true,
                    available: true,
                    mode: "healthy".to_string(),
                    loopback_only: loopback,
                };
            }
        }
        RedisHealth {
            enabled: true,
            available: false,
            mode: "degraded_unreachable_fallback".to_string(),
            loopback_only: loopback,
        }
    }

    pub fn set_ex(
        &self,
        full_key: &str,
        value: &str,
        ttl_secs: Option<u64>,
    ) -> Result<bool, CacheError> {
        ensure_cuprum_owned_key(full_key)?;
        if value.len() > MAX_REDIS_VALUE_BYTES {
            return Err(CacheError::ValueTooLarge {
                size: value.len(),
                limit: MAX_REDIS_VALUE_BYTES,
            });
        }
        let ttl = ttl_secs.unwrap_or(self.config.default_ttl_secs).max(1);
        let ttl_str = ttl.to_string();
        if let Some(mut stream) = self.connect() {
            if let Some(resp) =
                Self::send_resp_cmd(&mut stream, &["SET", full_key, value, "EX", &ttl_str])
            {
                if resp == "+OK" {
                    return Ok(true);
                }
            }
        }
        self.fallback
            .lock()
            .unwrap()
            .insert(full_key.to_string(), value.to_string());
        Ok(false)
    }

    pub fn get(&self, full_key: &str) -> Result<Option<String>, CacheError> {
        ensure_cuprum_owned_key(full_key)?;
        if let Some(mut stream) = self.connect() {
            if let Some(resp) = Self::send_resp_cmd(&mut stream, &["GET", full_key]) {
                if !resp.starts_with('-') {
                    return Ok(Some(resp));
                }
            }
        }
        Ok(self.fallback.lock().unwrap().get(full_key).cloned())
    }

    /// Acquires an advisory lease (`SET key owner NX EX ttl`). Returns `true` if acquired.
    pub fn try_acquire_lease(
        &self,
        full_key: &str,
        owner: &str,
        ttl_secs: u64,
    ) -> Result<bool, CacheError> {
        ensure_cuprum_owned_key(full_key)?;
        let ttl_str = ttl_secs.max(1).to_string();
        if let Some(mut stream) = self.connect() {
            if let Some(resp) =
                Self::send_resp_cmd(&mut stream, &["SET", full_key, owner, "NX", "EX", &ttl_str])
            {
                return Ok(resp == "+OK");
            }
        }
        let mut map = self.fallback.lock().unwrap();
        if map.contains_key(full_key) {
            return Ok(false);
        }
        map.insert(full_key.to_string(), owner.to_string());
        Ok(true)
    }

    pub fn delete(&self, full_key: &str) -> Result<(), CacheError> {
        ensure_cuprum_owned_key(full_key)?;
        if let Some(mut stream) = self.connect() {
            let _ = Self::send_resp_cmd(&mut stream, &["DEL", full_key]);
        }
        self.fallback.lock().unwrap().remove(full_key);
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CacheEntryMeta {
    digest: String,
    size_bytes: u64,
    last_access_nanos: u128,
}

/// Quota-bounded content-addressed disk cache with deterministic LRU eviction.
/// Never touches protected user project or final simulation result directories.
#[derive(Debug)]
pub struct ContentAddressedCache {
    root: PathBuf,
    max_bytes: u64,
    entries: BTreeMap<String, CacheEntryMeta>,
}

impl ContentAddressedCache {
    pub fn open(root: &Path, max_bytes: u64) -> Result<Self, CacheError> {
        std::fs::create_dir_all(root)?;
        Ok(Self {
            root: root.to_path_buf(),
            max_bytes: max_bytes.max(1),
            entries: BTreeMap::new(),
        })
    }

    fn now_nanos() -> u128 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    }

    fn entry_path(&self, digest_key: &str) -> Result<PathBuf, CacheError> {
        let clean = validate_key_part(digest_key)?;
        Ok(self.root.join(clean))
    }

    #[must_use]
    pub fn total_bytes(&self) -> u64 {
        self.entries.values().map(|e| e.size_bytes).sum()
    }

    #[must_use]
    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    pub fn put(&mut self, digest_key: &str, bytes: &[u8]) -> Result<PathBuf, CacheError> {
        let size = bytes.len() as u64;
        if size > self.max_bytes {
            return Err(CacheError::ArtifactExceedsQuota {
                quota_bytes: self.max_bytes,
                artifact_bytes: size,
            });
        }
        let path = self.entry_path(digest_key)?;
        let prev_size = self
            .entries
            .get(digest_key)
            .map(|e| e.size_bytes)
            .unwrap_or(0);
        let needed = size.saturating_sub(prev_size);
        self.evict_lru_to_fit(needed)?;
        std::fs::write(&path, bytes)?;
        self.entries.insert(
            digest_key.to_string(),
            CacheEntryMeta {
                digest: digest_key.to_string(),
                size_bytes: size,
                last_access_nanos: Self::now_nanos(),
            },
        );
        Ok(path)
    }

    pub fn get(&mut self, digest_key: &str) -> Result<Option<Vec<u8>>, CacheError> {
        let path = self.entry_path(digest_key)?;
        if !path.is_file() {
            self.entries.remove(digest_key);
            return Ok(None);
        }
        if let Some(meta) = self.entries.get_mut(digest_key) {
            meta.last_access_nanos = Self::now_nanos();
        }
        Ok(Some(std::fs::read(&path)?))
    }

    fn evict_lru_to_fit(&mut self, additional_bytes: u64) -> Result<(), CacheError> {
        while self.total_bytes().saturating_add(additional_bytes) > self.max_bytes {
            let Some(oldest_key) = self
                .entries
                .values()
                .min_by_key(|m| m.last_access_nanos)
                .map(|m| m.digest.clone())
            else {
                break;
            };
            if let Ok(path) = self.entry_path(&oldest_key) {
                let _ = std::fs::remove_file(path);
            }
            self.entries.remove(&oldest_key);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_disjoint_cuprum_namespaces_and_blocks_circuit_writes() {
        let tool_k = build_namespaced_key(CacheNamespace::Tool, "verilator", "latest").unwrap();
        let sim_k = build_scoped_key(CacheNamespace::Sim, "abc123").unwrap();
        let agent_k = build_namespaced_key(CacheNamespace::Agent, "run-1", "state").unwrap();
        let circ_k = build_namespaced_key(CacheNamespace::Circuit, "proj-a", "handoff").unwrap();
        let admin_k = build_scoped_key(CacheNamespace::Admin, "req-42").unwrap();

        assert_eq!(tool_k, "cuprum:tool:verilator:latest");
        assert_eq!(sim_k, "cuprum:sim:abc123");
        assert_eq!(agent_k, "cuprum:agent:run-1:state");
        assert_eq!(circ_k, "cuprum:circuit:proj-a:handoff");
        assert_eq!(admin_k, "cuprum:admin:req-42");

        let cache = NamespacedRedisCache::disabled_with_fallback();
        assert!(cache
            .set_ex("circuit:awareness:p1:events", "x", None)
            .is_err());
        assert!(cache.set_ex(&tool_k, "5.034", Some(60)).is_ok());
        assert_eq!(cache.get(&tool_k).unwrap().as_deref(), Some("5.034"));
        assert!(cache.try_acquire_lease(&agent_k, "agent-a", 30).unwrap());
        assert!(!cache.try_acquire_lease(&agent_k, "agent-b", 30).unwrap());
        cache.delete(&agent_k).unwrap();
        assert!(cache.try_acquire_lease(&agent_k, "agent-b", 30).unwrap());
    }

    #[test]
    fn rejects_non_loopback_redis_by_default_and_large_values() {
        let bad = RedisCacheConfig {
            enabled: true,
            host: "10.0.0.5".to_string(),
            ..RedisCacheConfig::default()
        };
        assert!(matches!(
            NamespacedRedisCache::new(bad),
            Err(CacheError::NonLoopbackHost(_))
        ));

        let cache = NamespacedRedisCache::disabled_with_fallback();
        let big = "a".repeat(MAX_REDIS_VALUE_BYTES + 1);
        assert!(matches!(
            cache.set_ex("cuprum:sim:big", &big, None),
            Err(CacheError::ValueTooLarge { .. })
        ));
    }

    #[test]
    fn content_addressed_disk_cache_evicts_lru_within_quota() {
        let tmp = std::env::temp_dir().join(format!("cuprum-ca-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let mut cache = ContentAddressedCache::open(&tmp, 10).unwrap();

        cache.put("a", b"12345").unwrap();
        std::thread::sleep(Duration::from_millis(2));
        cache.put("b", b"67890").unwrap();
        // Touch `a` so `b` becomes least recently used.
        std::thread::sleep(Duration::from_millis(2));
        assert_eq!(cache.get("a").unwrap().as_deref(), Some(&b"12345"[..]));
        std::thread::sleep(Duration::from_millis(2));
        cache.put("c", b"ABCDE").unwrap();

        assert_eq!(cache.total_bytes(), 10);
        assert!(cache.get("b").unwrap().is_none());
        assert_eq!(cache.get("a").unwrap().as_deref(), Some(&b"12345"[..]));
        assert_eq!(cache.get("c").unwrap().as_deref(), Some(&b"ABCDE"[..]));
        assert!(matches!(
            cache.put("huge", b"0123456789X"),
            Err(CacheError::ArtifactExceedsQuota { .. })
        ));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
