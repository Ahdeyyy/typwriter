//! Disk-cached Typst Universe package index with stale-while-revalidate refresh.
//!
//! Serves cached entries immediately from memory (backed by `<cache_dir>/package-index/`)
//! and refreshes in the background using HTTP conditional requests (`If-None-Match` /
//! `If-Modified-Since`). Replaces the previous `OnceLock` fetch, which permanently
//! cached an empty list after any offline launch and re-downloaded the full index on
//! every restart.

use std::{
    collections::HashMap,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, LazyLock,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use ecow::EcoString;
use log::{info, warn};
use parking_lot::{Condvar, Mutex, RwLock};
use serde::{Deserialize, Serialize};
use typst::syntax::package::{PackageSpec, PackageVersion};

const INDEX_URL: &str = "https://packages.typst.org/preview/index.json";
const INDEX_FILE: &str = "preview-index.json";
const META_FILE: &str = "preview-index.meta.json";

/// How long a successfully fetched or 304-validated index is considered fresh.
const INDEX_TTL: Duration = Duration::from_secs(6 * 60 * 60);
/// Base retry backoff after a failed refresh attempt (doubles up to `MAX_BACKOFF`).
const BASE_BACKOFF: Duration = Duration::from_secs(60);
const MAX_BACKOFF: Duration = Duration::from_secs(15 * 60);
/// TCP connect timeout for conditional index fetches.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Overall timeout covering connect, redirects, and full body read.
const OVERALL_TIMEOUT: Duration = Duration::from_secs(30);
/// Cap how long an explicit browser open waits for an in-flight cold fetch.
const BROWSER_WAIT_TIMEOUT: Duration = Duration::from_secs(10);
/// Upper bound on accepted index payload size (guards memory and disk against DoS).
const MAX_INDEX_BYTES: usize = 32 * 1024 * 1024;
/// Upper bound on initial `Vec::with_capacity` hint from `Content-Length`.
const MAX_PREALLOC_BYTES: usize = 4 * 1024 * 1024;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateMetadata {
    pub path: String,
    pub entrypoint: String,
}

#[derive(Default)]
pub struct PackageSnapshot {
    pub packages: Vec<(PackageSpec, Option<EcoString>)>,
    pub templates: HashMap<(EcoString, EcoString), TemplateMetadata>,
}

static EMPTY_SNAPSHOT: LazyLock<PackageSnapshot> = LazyLock::new(PackageSnapshot::default);

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct CacheMeta {
    etag: Option<String>,
    last_modified: Option<String>,
    /// Unix epoch seconds of the last successful 200 fetch or 304 validation.
    fetched_at: u64,
}

#[derive(Default)]
struct RefreshState {
    disk_loaded: bool,
    meta: Option<CacheMeta>,
    failures: u32,
    next_retry_at: Option<Instant>,
}

enum FetchOutcome {
    NotModified,
    Updated {
        body: Vec<u8>,
        etag: Option<String>,
        last_modified: Option<String>,
    },
}

/// Shared, thread-safe package index with persistent disk caching and ETag revalidation.
///
/// `IdeWorld::packages` must return a borrowed slice `&[(PackageSpec, Option<EcoString>)]`.
/// Like `EditorWorld`'s `FontStore`, newly loaded snapshots are intentionally leaked to
/// `&'static PackageSnapshot` so previously handed-out slices stay valid without holding
/// any lock. Refreshes happen at most once per `INDEX_TTL` when remote data actually
/// changes, so total leaked memory over a session is negligible.
pub struct PackageIndex {
    cache_dir: Option<PathBuf>,
    user_agent: String,
    snapshot: RwLock<&'static PackageSnapshot>,
    state: Mutex<RefreshState>,
    refreshing: AtomicBool,
    done_cv: Condvar,
}

struct RefreshGuard {
    index: Arc<PackageIndex>,
}

impl Drop for RefreshGuard {
    fn drop(&mut self) {
        // Clear `refreshing` under `state` so `wait_if_empty` can never miss
        // the notification between checking the flag and waiting, and even a
        // panic inside the refresh cycle cannot leave `refreshing` wedged.
        let _state = self.index.state.lock();
        self.index.refreshing.store(false, Ordering::Release);
        self.index.done_cv.notify_all();
    }
}

impl PackageIndex {
    /// Creates an empty index handle without performing any disk or network I/O.
    pub fn new(cache_dir: Option<PathBuf>, user_agent: String) -> Self {
        Self {
            cache_dir,
            user_agent,
            snapshot: RwLock::new(&EMPTY_SNAPSHOT),
            state: Mutex::new(RefreshState::default()),
            refreshing: AtomicBool::new(false),
            done_cv: Condvar::new(),
        }
    }

    /// Returns the currently cached snapshot atomically, triggering a background
    /// load/refresh if the index has not been loaded yet or is stale.
    pub fn snapshot(self: &Arc<Self>) -> &'static PackageSnapshot {
        let snap = *self.snapshot.read();
        self.maybe_spawn_refresh(false);
        snap
    }

    /// Returns the currently cached packages immediately, triggering a background
    /// load/refresh if the index has not been loaded yet or is stale.
    pub fn packages(self: &Arc<Self>) -> &[(PackageSpec, Option<EcoString>)] {
        self.snapshot().packages.as_slice()
    }

    /// Starts loading the disk cache and, if stale or absent, refreshing from the
    /// network on a background thread. Safe to call during app startup.
    pub fn start_background_load(self: &Arc<Self>) {
        self.maybe_spawn_refresh(false);
    }

    /// Ensures the package browser has given at least one load/refresh attempt a
    /// chance to finish when the snapshot is currently empty. Ignores retry backoff
    /// so reopening the browser after reconnecting retries immediately.
    pub fn wait_if_empty(self: &Arc<Self>) {
        let is_empty = self.snapshot.read().packages.is_empty();
        if !is_empty {
            self.maybe_spawn_refresh(false);
            return;
        }

        // Remember whether a refresh was already running or if we kick off a new one.
        let started = self.maybe_spawn_refresh(true);
        if !started && !self.refreshing.load(Ordering::Acquire) {
            return;
        }

        let deadline = Instant::now() + BROWSER_WAIT_TIMEOUT;
        let mut guard = self.state.lock();
        while self.refreshing.load(Ordering::Acquire) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            if self.done_cv.wait_for(&mut guard, remaining).timed_out() {
                break;
            }
        }
    }

    fn maybe_spawn_refresh(self: &Arc<Self>, ignore_backoff: bool) -> bool {
        if !self.should_refresh(ignore_backoff) {
            return false;
        }
        if self
            .refreshing
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return false;
        }

        let guard = RefreshGuard {
            index: Arc::clone(self),
        };
        let spawn = std::thread::Builder::new()
            .name("typst-package-index".into())
            .spawn(move || {
                let guard = guard;
                guard.index.run_refresh_cycle(ignore_backoff);
            });

        if let Err(err) = spawn {
            warn!("package_index: failed to spawn refresh thread: {err}");
            // Dropping the closure above already ran `RefreshGuard::drop`.
            return false;
        }
        true
    }

    fn should_refresh(&self, ignore_backoff: bool) -> bool {
        let now_unix = now_unix_secs();
        let now = Instant::now();
        let has_data = !self.snapshot.read().packages.is_empty();
        let state = self.state.lock();

        if !state.disk_loaded {
            return true;
        }
        if !ignore_backoff && state.next_retry_at.is_some_and(|at| now < at) {
            return false;
        }
        if !has_data {
            return true;
        }
        match &state.meta {
            Some(meta) => !is_fresh(meta.fetched_at, now_unix, INDEX_TTL),
            None => true,
        }
    }

    fn run_refresh_cycle(&self, ignore_backoff: bool) {
        let should_load_disk = !self.state.lock().disk_loaded;
        if should_load_disk {
            self.load_from_disk();
        }

        let needs_fetch = {
            let now_unix = now_unix_secs();
            let now = Instant::now();
            let has_data = !self.snapshot.read().packages.is_empty();
            let state = self.state.lock();

            if !ignore_backoff && state.next_retry_at.is_some_and(|at| now < at) {
                return;
            }
            let fresh = has_data
                && state
                    .meta
                    .as_ref()
                    .is_some_and(|m| is_fresh(m.fetched_at, now_unix, INDEX_TTL));
            !fresh
        };

        if !needs_fetch {
            return;
        }

        let user_agent = self.user_agent.clone();
        let _ = self.refresh_with(now_unix_secs(), Instant::now(), move |etag, lm| {
            fetch_remote_index(&user_agent, etag, lm)
        });
    }

    fn load_from_disk(&self) {
        let mut loaded_snapshot: Option<PackageSnapshot> = None;
        let mut loaded_meta: Option<CacheMeta> = None;

        if let Some(dir) = &self.cache_dir {
            let index_path = dir.join(INDEX_FILE);
            let meta_path = dir.join(META_FILE);

            match std::fs::read(&index_path) {
                Ok(bytes) => match parse_index_json(&bytes) {
                    Ok(snapshot) => {
                        info!(
                            "package_index: loaded {} packages from disk cache",
                            snapshot.packages.len()
                        );
                        loaded_snapshot = Some(snapshot);
                        if let Ok(meta_bytes) = std::fs::read(&meta_path) {
                            loaded_meta = serde_json::from_slice(&meta_bytes).ok();
                        }
                    }
                    Err(err) => {
                        warn!("package_index: ignoring corrupt disk cache: {err}");
                    }
                },
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => {
                    warn!("package_index: failed to read disk cache: {err}");
                }
            }
        }

        if let Some(snapshot) = loaded_snapshot {
            let leaked: &'static PackageSnapshot = Box::leak(Box::new(snapshot));
            *self.snapshot.write() = leaked;
        }

        let mut state = self.state.lock();
        state.disk_loaded = true;
        state.meta = loaded_meta;
    }

    fn refresh_with<F>(&self, now_unix: u64, now: Instant, fetcher: F) -> bool
    where
        F: FnOnce(Option<&str>, Option<&str>) -> Result<FetchOutcome, String>,
    {
        let has_data = !self.snapshot.read().packages.is_empty();
        let (etag, last_modified) = if has_data {
            let state = self.state.lock();
            (
                state.meta.as_ref().and_then(|m| m.etag.clone()),
                state.meta.as_ref().and_then(|m| m.last_modified.clone()),
            )
        } else {
            (None, None)
        };

        let t = Instant::now();
        match fetcher(etag.as_deref(), last_modified.as_deref()) {
            Ok(FetchOutcome::NotModified) => {
                if self.snapshot.read().packages.is_empty() {
                    self.record_failure(now, "received 304 Not Modified with empty cache");
                    return false;
                }
                let updated_meta = {
                    let mut state = self.state.lock();
                    state.failures = 0;
                    state.next_retry_at = None;
                    let mut meta = state.meta.clone().unwrap_or_default();
                    meta.fetched_at = now_unix;
                    state.meta = Some(meta.clone());
                    meta
                };
                self.persist_meta(&updated_meta);
                info!(
                    "package_index: 304 Not Modified ({:.1}ms)",
                    t.elapsed().as_secs_f64() * 1000.0
                );
                true
            }
            Ok(FetchOutcome::Updated {
                body,
                etag: new_etag,
                last_modified: new_lm,
            }) => match parse_index_json(&body) {
                Ok(snapshot) => {
                    let count = snapshot.packages.len();
                    let templates = snapshot.templates.len();
                    let leaked: &'static PackageSnapshot = Box::leak(Box::new(snapshot));
                    *self.snapshot.write() = leaked;

                    let meta = CacheMeta {
                        etag: new_etag,
                        last_modified: new_lm,
                        fetched_at: now_unix,
                    };
                    {
                        let mut state = self.state.lock();
                        state.failures = 0;
                        state.next_retry_at = None;
                        state.meta = Some(meta.clone());
                    }
                    self.persist_index(&body, &meta);
                    info!(
                        "package_index: fetched {count} packages, {templates} templates ({:.1}ms)",
                        t.elapsed().as_secs_f64() * 1000.0
                    );
                    true
                }
                Err(err) => {
                    self.record_failure(now, &format!("parse error: {err}"));
                    false
                }
            },
            Err(err) => {
                self.record_failure(now, &err);
                false
            }
        }
    }

    fn record_failure(&self, now: Instant, reason: &str) {
        let (failures, backoff) = {
            let mut state = self.state.lock();
            state.failures = state.failures.saturating_add(1);
            let backoff = backoff_for_attempt(state.failures);
            state.next_retry_at = Some(now + backoff);
            (state.failures, backoff)
        };
        warn!(
            "package_index: refresh failed ({reason}); attempt={failures}, next retry in {}s",
            backoff.as_secs()
        );
    }

    fn persist_index(&self, body: &[u8], meta: &CacheMeta) {
        let Some(dir) = &self.cache_dir else {
            return;
        };
        if let Err(err) = write_atomic(&dir.join(INDEX_FILE), body) {
            warn!("package_index: failed to persist index cache: {err}");
            return;
        }
        self.persist_meta(meta);
    }

    fn persist_meta(&self, meta: &CacheMeta) {
        let Some(dir) = &self.cache_dir else {
            return;
        };
        match serde_json::to_vec(meta) {
            Ok(bytes) => {
                if let Err(err) = write_atomic(&dir.join(META_FILE), &bytes) {
                    warn!("package_index: failed to persist index metadata: {err}");
                }
            }
            Err(err) => warn!("package_index: failed to serialize index metadata: {err}"),
        }
    }
}

fn build_agent(user_agent: &str, url: &str) -> Result<ureq::Agent, String> {
    let connector = native_tls::TlsConnector::new()
        .map_err(|err| format!("TLS init error: {err}"))?;
    let mut builder = ureq::AgentBuilder::new()
        .user_agent(user_agent)
        .tls_connector(Arc::new(connector))
        .timeout_connect(REQUEST_TIMEOUT)
        .timeout(OVERALL_TIMEOUT);

    if let Some(proxy) = env_proxy::for_url_str(url)
        .to_url()
        .and_then(|proxy_url| ureq::Proxy::new(proxy_url).ok())
    {
        builder = builder.proxy(proxy);
    }

    Ok(builder.build())
}

fn read_bounded_body(
    reader: impl Read,
    content_length: Option<usize>,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    if let Some(len) = content_length {
        if len > max_bytes {
            return Err(format!("response too large ({len} bytes > {max_bytes})"));
        }
    }
    let initial_cap = content_length.unwrap_or(0).min(MAX_PREALLOC_BYTES);
    let mut body = Vec::with_capacity(initial_cap);
    let limit = (max_bytes as u64).saturating_add(1);
    reader
        .take(limit)
        .read_to_end(&mut body)
        .map_err(|err| err.to_string())?;
    if body.len() > max_bytes {
        return Err(format!("response exceeded {max_bytes} byte limit"));
    }
    Ok(body)
}

fn fetch_remote_index(
    user_agent: &str,
    etag: Option<&str>,
    last_modified: Option<&str>,
) -> Result<FetchOutcome, String> {
    fetch_index_url(INDEX_URL, user_agent, etag, last_modified, MAX_INDEX_BYTES)
}

fn fetch_index_url(
    url: &str,
    user_agent: &str,
    etag: Option<&str>,
    last_modified: Option<&str>,
    max_bytes: usize,
) -> Result<FetchOutcome, String> {
    let agent = build_agent(user_agent, url)?;
    let mut request = agent.get(url);
    if let Some(etag) = etag {
        request = request.set("If-None-Match", etag);
    }
    if let Some(last_modified) = last_modified {
        request = request.set("If-Modified-Since", last_modified);
    }

    let response = request.call().map_err(|err| err.to_string())?;
    if response.status() == 304 {
        return Ok(FetchOutcome::NotModified);
    }
    if response.status() != 200 {
        return Err(format!("unexpected HTTP status {}", response.status()));
    }

    let new_etag = response.header("ETag").map(str::to_string);
    let new_lm = response.header("Last-Modified").map(str::to_string);
    let len_hint = response
        .header("Content-Length")
        .and_then(|h| h.parse::<usize>().ok());
    let body = read_bounded_body(response.into_reader(), len_hint, max_bytes)?;

    Ok(FetchOutcome::Updated {
        body,
        etag: new_etag,
        last_modified: new_lm,
    })
}

fn parse_index_json(data: &[u8]) -> Result<PackageSnapshot, String> {
    let json: serde_json::Value =
        serde_json::from_slice(data).map_err(|err| format!("invalid JSON: {err}"))?;
    let array = json
        .as_array()
        .ok_or_else(|| "expected JSON array".to_string())?;

    let mut packages: Vec<(PackageSpec, Option<EcoString>)> = Vec::with_capacity(array.len());
    let mut templates: HashMap<(EcoString, EcoString), TemplateMetadata> = HashMap::new();

    for entry in array {
        let Some(name) = entry.get("name").and_then(|n| n.as_str()) else {
            continue;
        };
        let Some(version_str) = entry.get("version").and_then(|v| v.as_str()) else {
            continue;
        };
        let Ok(version) = version_str.parse::<PackageVersion>() else {
            continue;
        };
        let description = entry
            .get("description")
            .and_then(|d| d.as_str())
            .map(EcoString::from);
        let spec = PackageSpec {
            namespace: EcoString::from("preview"),
            name: EcoString::from(name),
            version,
        };

        if let Some(tmpl) = entry.get("template").and_then(|t| t.as_object()) {
            let path = tmpl
                .get("path")
                .and_then(|p| p.as_str())
                .unwrap_or("template")
                .to_string();
            let entrypoint = tmpl
                .get("entrypoint")
                .and_then(|e| e.as_str())
                .unwrap_or("main.typ")
                .to_string();
            templates.insert(
                (spec.namespace.clone(), spec.name.clone()),
                TemplateMetadata { path, entrypoint },
            );
        }

        packages.push((spec, description));
    }

    if packages.is_empty() {
        return Err("index contained no valid packages".to_string());
    }

    Ok(PackageSnapshot {
        packages,
        templates,
    })
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("cache");
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_file_name(format!("{file_name}.{}.{seq}.tmp", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

fn is_fresh(fetched_at: u64, now_unix: u64, ttl: Duration) -> bool {
    now_unix >= fetched_at && now_unix - fetched_at < ttl.as_secs()
}

fn backoff_for_attempt(failures: u32) -> Duration {
    let shift = failures.saturating_sub(1).min(8);
    let secs = BASE_BACKOFF.as_secs().saturating_mul(1u64 << shift);
    Duration::from_secs(secs.min(MAX_BACKOFF.as_secs()))
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!("typwriter-pkg-idx-{tag}-{nanos}"));
            std::fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const SAMPLE_JSON: &[u8] = br#"[
        {"name":"cetz","version":"0.3.2","description":"Drawing library"},
        {"name":"charged-ieee","version":"0.1.3","description":"IEEE template","template":{"path":"template","entrypoint":"main.typ"}},
        {"name":"broken","version":"not-a-semver"}
    ]"#;

    #[test]
    fn parses_packages_and_templates_skipping_malformed_entries() {
        let parsed = parse_index_json(SAMPLE_JSON).expect("valid sample json");
        assert_eq!(parsed.packages.len(), 2);
        assert_eq!(parsed.packages[0].0.name, "cetz");
        assert_eq!(parsed.packages[0].0.version.to_string(), "0.3.2");
        assert_eq!(parsed.packages[0].1.as_deref(), Some("Drawing library"));

        let tmpl = parsed
            .templates
            .get(&(EcoString::from("preview"), EcoString::from("charged-ieee")))
            .expect("template metadata present");
        assert_eq!(tmpl.path, "template");
        assert_eq!(tmpl.entrypoint, "main.typ");
    }

    #[test]
    fn rejects_invalid_empty_or_non_array_json() {
        assert!(parse_index_json(b"<html>captive portal</html>").is_err());
        assert!(parse_index_json(br#"{"error":"nope"}"#).is_err());
        assert!(parse_index_json(b"[]").is_err());
        assert!(parse_index_json(br#"[{"name":"broken","version":"nope"}]"#).is_err());
    }

    #[test]
    fn not_modified_with_empty_cache_fails_and_backs_off() {
        let idx = PackageIndex::new(None, "test-agent".into());
        let now = Instant::now();
        assert!(!idx.refresh_with(1_000, now, |etag, lm| {
            assert_eq!(etag, None);
            assert_eq!(lm, None);
            Ok(FetchOutcome::NotModified)
        }));
        assert_eq!(idx.state.lock().failures, 1);
        assert!(idx.state.lock().next_retry_at.is_some());
    }

    #[test]
    fn empty_remote_response_does_not_wipe_existing_cache() {
        let tmp = TempDir::new("empty-remote");
        let idx = PackageIndex::new(Some(tmp.0.clone()), "test-agent".into());
        assert!(idx.refresh_with(1_000, Instant::now(), |_, _| Ok(FetchOutcome::Updated {
            body: SAMPLE_JSON.to_vec(),
            etag: Some("\"v1\"".into()),
            last_modified: None,
        })));
        assert!(!idx.refresh_with(2_000, Instant::now(), |_, _| Ok(FetchOutcome::Updated {
            body: b"[]".to_vec(),
            etag: Some("\"v2\"".into()),
            last_modified: None,
        })));
        assert_eq!(idx.snapshot.read().packages.len(), 2);
        assert_eq!(
            idx.state.lock().meta.as_ref().and_then(|m| m.etag.as_deref()),
            Some("\"v1\"")
        );
        assert_eq!(idx.state.lock().failures, 1);
    }

    #[test]
    fn bounded_body_enforces_size_limit_and_caps_content_length() {
        let ok = read_bounded_body(&b"hello"[..], Some(5), 16).expect("within limit");
        assert_eq!(ok, b"hello");

        let too_big_header = read_bounded_body(&b""[..], Some(usize::MAX), 16);
        assert!(too_big_header.is_err());

        let too_big_stream = read_bounded_body(&b"0123456789abcdefX"[..], None, 16);
        assert!(too_big_stream.is_err());
    }

    #[test]
    fn build_agent_initializes_native_tls_connector() {
        let agent = build_agent("test-agent", INDEX_URL).expect("native-tls agent builds");
        // Verify HTTPS is not rejected as UnknownScheme ("no TLS backend is configured"):
        // connecting to an unreachable localhost port must fail at transport/TCP, not scheme.
        let err = agent
            .get("https://127.0.0.1:1/")
            .call()
            .expect_err("port 1 should refuse connection")
            .to_string();
        assert!(
            !err.contains("no TLS backend"),
            "TLS backend was not configured: {err}"
        );
    }

    #[test]
    fn refresh_guard_resets_flag_and_wakes_waiters_on_panic() {
        let idx = Arc::new(PackageIndex::new(None, "test-agent".into()));
        idx.refreshing.store(true, Ordering::Release);
        let guard = RefreshGuard {
            index: Arc::clone(&idx),
        };
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _guard = guard;
            panic!("simulated panic in refresh");
        }));
        assert!(res.is_err());
        assert!(!idx.refreshing.load(Ordering::Acquire));
    }

    #[test]
    fn persists_and_reloads_cache_with_metadata() {
        let tmp = TempDir::new("persist");
        let idx = PackageIndex::new(Some(tmp.0.clone()), "test-agent".into());

        let ok = idx.refresh_with(1_000, Instant::now(), |etag, lm| {
            assert_eq!(etag, None);
            assert_eq!(lm, None);
            Ok(FetchOutcome::Updated {
                body: SAMPLE_JSON.to_vec(),
                etag: Some("\"abc\"".into()),
                last_modified: Some("Wed, 01 Jan 2026 00:00:00 GMT".into()),
            })
        });
        assert!(ok);
        assert_eq!(idx.snapshot.read().packages.len(), 2);

        let reloaded = PackageIndex::new(Some(tmp.0.clone()), "test-agent".into());
        reloaded.load_from_disk();
        assert_eq!(reloaded.snapshot.read().packages.len(), 2);
        let state = reloaded.state.lock();
        assert!(state.disk_loaded);
        assert_eq!(
            state.meta.as_ref().and_then(|m| m.etag.as_deref()),
            Some("\"abc\"")
        );
        assert_eq!(state.meta.as_ref().map(|m| m.fetched_at), Some(1_000));
    }

    #[test]
    fn not_modified_updates_fetched_at_and_keeps_snapshot() {
        let tmp = TempDir::new("304");
        let idx = PackageIndex::new(Some(tmp.0.clone()), "test-agent".into());

        assert!(idx.refresh_with(1_000, Instant::now(), |_, _| Ok(FetchOutcome::Updated {
            body: SAMPLE_JSON.to_vec(),
            etag: Some("\"v1\"".into()),
            last_modified: None,
        })));

        let ok = idx.refresh_with(50_000, Instant::now(), |etag, _| {
            assert_eq!(etag, Some("\"v1\""));
            Ok(FetchOutcome::NotModified)
        });
        assert!(ok);
        assert_eq!(idx.snapshot.read().packages.len(), 2);
        assert_eq!(idx.state.lock().meta.as_ref().map(|m| m.fetched_at), Some(50_000));
    }

    #[test]
    fn failed_or_corrupt_refresh_preserves_cache_and_backs_off() {
        let tmp = TempDir::new("fail");
        let idx = PackageIndex::new(Some(tmp.0.clone()), "test-agent".into());

        assert!(idx.refresh_with(1_000, Instant::now(), |_, _| Ok(FetchOutcome::Updated {
            body: SAMPLE_JSON.to_vec(),
            etag: Some("\"v1\"".into()),
            last_modified: None,
        })));

        let now = Instant::now();
        assert!(!idx.refresh_with(2_000, now, |_, _| Err("offline".into())));
        assert_eq!(idx.snapshot.read().packages.len(), 2);
        assert_eq!(idx.state.lock().failures, 1);
        assert!(idx.state.lock().next_retry_at.is_some());

        // Malformed 200 body must also leave the existing cache untouched.
        assert!(!idx.refresh_with(3_000, now, |_, _| Ok(FetchOutcome::Updated {
            body: b"not json".to_vec(),
            etag: Some("\"bad\"".into()),
            last_modified: None,
        })));
        assert_eq!(idx.snapshot.read().packages.len(), 2);
        assert_eq!(
            idx.state.lock().meta.as_ref().and_then(|m| m.etag.as_deref()),
            Some("\"v1\"")
        );
        assert_eq!(idx.state.lock().failures, 2);
    }

    #[test]
    fn ignores_corrupt_disk_cache_without_panicking() {
        let tmp = TempDir::new("corrupt");
        std::fs::write(tmp.0.join(INDEX_FILE), b"{truncated").expect("write corrupt");

        let idx = PackageIndex::new(Some(tmp.0.clone()), "test-agent".into());
        idx.load_from_disk();
        assert!(idx.snapshot.read().packages.is_empty());
        assert!(idx.state.lock().disk_loaded);
    }

    #[test]
    fn backoff_doubles_and_caps_at_max() {
        assert_eq!(backoff_for_attempt(1), Duration::from_secs(60));
        assert_eq!(backoff_for_attempt(2), Duration::from_secs(120));
        assert_eq!(backoff_for_attempt(3), Duration::from_secs(240));
        assert_eq!(backoff_for_attempt(20), MAX_BACKOFF);
    }

    #[test]
    fn freshness_respects_ttl_and_clock_skew() {
        let ttl = Duration::from_secs(3600);
        assert!(is_fresh(1_000, 1_000, ttl));
        assert!(is_fresh(1_000, 4_599, ttl));
        assert!(!is_fresh(1_000, 4_600, ttl));
        // Clock jumped backwards → treat as stale rather than panicking.
        assert!(!is_fresh(5_000, 4_000, ttl));
    }
}
