//! Source hub: account lifecycle (OS vault), truthful catalog, bounded online
//! search cache, non-blocking aggregate search workers, audio cache downloads
//! with stream-URL refresh, artwork proxy, online lyrics and an activity log.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::adapters::{archive::ArchiveSource, audius::AudiusSource, deezer::DeezerSource, itunes::ITunesSource, navidrome::{normalize_server_url, NavidromeSource}, CallCtx, MusicSource, SessionInfo};
use crate::cache::{CacheStats, TtlLruCache};
use crate::error::{SourceError, SourceResult};
use crate::http::{host_of, HttpRequest, HttpTransport, UreqTransport};
use crate::lyrics;
use crate::model::*;
use crate::oauth;
use crate::vault::{SecretMaterial, Vault};
use aero_store::Store;

pub const EV_REMOTE_RESULTS: &str = "search.remote.results";
pub const EV_REMOTE_ERROR: &str = "search.remote.error";
pub const EV_REMOTE_DONE: &str = "search.remote.done";

pub fn now_ms() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0) }

const KV_ACCOUNTS: &str = "state.sources.accounts";
const KV_CONFIG: &str = "state.sources.config";
const MAX_AUDIO_BYTES: usize = 256 * 1024 * 1024;
const ACTIVITY_CAP: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SourceConfig {
    /// Master switch for all outbound network access (pure offline when false).
    pub online_enabled: bool,
    pub cache_ttl_ms: i64,
    pub cache_max_entries: usize,
    pub remote_cache_max_mb: u64,
    pub request_timeout_ms: u64,
    pub max_retries: u32,
}
impl Default for SourceConfig {
    fn default() -> Self { Self { online_enabled: true, cache_ttl_ms: 300_000, cache_max_entries: 512, remote_cache_max_mb: 256, request_timeout_ms: 8_000, max_retries: 1 } }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ConfigPatch {
    #[serde(default)] online_enabled: Option<bool>,
    #[serde(default)] cache_ttl_ms: Option<i64>,
    #[serde(default)] cache_max_entries: Option<usize>,
    #[serde(default)] remote_cache_max_mb: Option<u64>,
    #[serde(default)] request_timeout_ms: Option<u64>,
    #[serde(default)] max_retries: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityEntry {
    pub id: u64,
    pub ts_ms: i64,
    /// `search` | `login` | `verify` | `streamResolve` | `streamDownload` | `cover` | `lyrics` | `config`
    pub op: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    pub host: String,
    /// `ok` | `error` | `cacheHit` | `blocked`
    pub outcome: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    pub took_ms: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubEvent {
    pub name: String,
    pub data: Value,
}

#[derive(Debug, Clone)]
pub struct CachedBatch {
    pub items: Vec<(RemoteTrack, String)>, // raw upstream order; String = account id or "-"
    pub origin_took_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergedItem {
    #[serde(flatten)]
    pub track: RemoteTrack,
    pub also_from: Vec<String>,
    pub score: f32,
}

#[derive(Debug, Clone)]
pub struct CachedAudio {
    pub path: PathBuf,
    pub bytes: u64,
    pub stream_kind: String,
    pub format_hint: Option<String>,
    /// True when a rejected/expired stream URL was re-resolved and the retry succeeded.
    pub refreshed: bool,
    /// True when served from the bounded on-disk audio cache.
    pub cached: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioCacheStats {
    pub files: usize,
    pub bytes: u64,
    pub max_bytes: u64,
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
    pub dir: String,
}

#[derive(Debug, Clone)]
struct AudioEntry { size: u64, last_used_ms: i64 }

#[derive(Debug, Default, Serialize, Deserialize)]
struct PersistedAccounts { accounts: Vec<AccountInfo>, active: HashMap<String, String> }

struct HubState {
    accounts: Vec<AccountInfo>,
    active: HashMap<String, String>,
    config: SourceConfig,
    cache: TtlLruCache<CachedBatch>,
    covers: TtlLruCache<String>,
    activity: VecDeque<ActivityEntry>,
    next_activity: u64,
    audio_cache: HashMap<String, AudioEntry>,
    audio_hits: u64,
    audio_misses: u64,
    audio_evictions: u64,
}

#[derive(Clone)]
struct JobOutcome { source_id: String, status: String, items: u32, error: Option<SourceError>, from_cache: bool }

pub struct AggregateJob {
    pub request_id: String,
    pub query: String,
    pub cancel: AtomicBool,
    pub finished: AtomicBool,
    pub merged: Mutex<Vec<MergedItem>>,
    seen: Mutex<HashMap<String, usize>>, // dedupe key -> index into merged
    outcomes: Mutex<Vec<JobOutcome>>,
    remaining: AtomicUsize,
    started_ms: i64,
    started_instant: Instant,
    total_sources: usize,
    handle: Mutex<Option<JoinHandle<()>>>,
}

struct Jobs {
    active: HashMap<String, Arc<AggregateJob>>,
    finished: Vec<Arc<AggregateJob>>,
    next_id: u64,
}

pub struct SourceHub {
    pub(crate) data_dir: PathBuf,
    pub(crate) store: Mutex<Store>,
    pub(crate) vault: Vault,
    pub(crate) transport: Arc<dyn HttpTransport>,
    adapters: Vec<Arc<dyn MusicSource>>,
    state: Mutex<HubState>,
    events: Mutex<VecDeque<HubEvent>>,
    jobs: Mutex<Jobs>,
    audio_dir: PathBuf,
}

fn sha256_hex(data: impl AsRef<[u8]>) -> String { hex::encode(Sha256::digest(data.as_ref())) }
fn cache_key(source_id: &str, account_id: Option<&str>, query: &str, limit: u32) -> String {
    let norm = query.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    format!("{source_id}\u{1f}{}\u{1f}{limit}\u{1f}{norm}", account_id.unwrap_or("-"))
}

fn builtin_adapters() -> Vec<Arc<dyn MusicSource>> {
    vec![Arc::new(NavidromeSource), Arc::new(AudiusSource), Arc::new(DeezerSource), Arc::new(ITunesSource), Arc::new(ArchiveSource)]
}

fn scan_audio_cache(dir: &Path) -> HashMap<String, AudioEntry> {
    let mut out = HashMap::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            if p.extension().and_then(|e| e.to_str()) == Some("audio") {
                if let Ok(meta) = ent.metadata() {
                    if meta.is_file() {
                        let mtime = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0);
                        if let Some(name) = p.file_stem().and_then(|s| s.to_str()) { out.insert(name.to_string(), AudioEntry { size: meta.len(), last_used_ms: mtime }); }
                    }
                }
            }
        }
    }
    out
}

impl SourceHub {
    /// Production hub: real HTTPS transport + OS credential vault.
    pub fn new(data_dir: &Path, db_path: &Path) -> SourceResult<Arc<Self>> {
        let transport: Arc<dyn HttpTransport> = Arc::new(UreqTransport::new());
        let vault = Vault::os_default(data_dir, "AeroMusic");
        Self::new_with(data_dir, db_path, transport, vault)
    }

    /// Testable constructor. Scripted transports are only for fault injection tests.
    pub fn new_with(data_dir: &Path, db_path: &Path, transport: Arc<dyn HttpTransport>, vault: Vault) -> SourceResult<Arc<Self>> {
        let store = Store::open(db_path).map_err(|e| SourceError::storage(format!("cannot open store for sources: {e}")))?;
        let persisted: PersistedAccounts = store.get_kv(KV_ACCOUNTS).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        let mut config: SourceConfig = store.get_kv(KV_CONFIG).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        if let Ok(v) = std::env::var("AERO_REQUEST_TIMEOUT_MS") { if let Ok(ms) = v.parse::<u64>() { if (500..=60_000).contains(&ms) { config.request_timeout_ms = ms; } } }
        let audio_dir = data_dir.join("cache").join("remote");
        let _ = std::fs::create_dir_all(&audio_dir);
        let audio_cache = scan_audio_cache(&audio_dir);
        let mut accounts = persisted.accounts;
        for a in accounts.iter_mut() { a.active = persisted.active.get(&a.source_id) == Some(&a.account_id); }
        let state = HubState {
            accounts, active: persisted.active, cache: TtlLruCache::new(config.cache_max_entries, config.cache_ttl_ms), covers: TtlLruCache::new(4096, 24 * 3600 * 1000),
            config: config.clone(), activity: VecDeque::new(), next_activity: 1, audio_cache, audio_hits: 0, audio_misses: 0, audio_evictions: 0,
        };
        Ok(Arc::new(Self {
            data_dir: data_dir.to_path_buf(), store: Mutex::new(store), vault, transport, adapters: builtin_adapters(), state: Mutex::new(state),
            events: Mutex::new(VecDeque::new()), jobs: Mutex::new(Jobs { active: HashMap::new(), finished: Vec::new(), next_id: 1 }), audio_dir,
        }))
    }

    pub fn transport_label(&self) -> &'static str { self.transport.label() }
    pub fn vault_kind(&self) -> &'static str { self.vault.backend_kind() }
    pub fn adapter(&self, source_id: &str) -> Option<Arc<dyn MusicSource>> { self.adapters.iter().find(|a| a.id() == source_id).cloned() }
    /// Diagnostic helper: whether an OS-vault entry exists for this account (never returns the secret).
    pub fn vault_contains(&self, source_id: &str, account_id: &str) -> bool { self.vault.contains(source_id, account_id).unwrap_or(false) }
    /// Diagnostic helper for tests/audits: the non-secret account metadata as persisted in SQLite.
    pub fn raw_account_metadata(&self) -> Option<String> {
        self.store.lock().ok().and_then(|s| s.get_kv(KV_ACCOUNTS).ok().flatten())
    }

    fn effective_online(state: &HubState) -> bool {
        state.config.online_enabled && !matches!(std::env::var("AERO_OFFLINE").as_deref(), Ok("1") | Ok("true") | Ok("TRUE"))
    }

    fn persist_accounts(&self, state: &HubState) {
        let persisted = PersistedAccounts { accounts: state.accounts.clone(), active: state.active.clone() };
        if let Ok(json) = serde_json::to_string(&persisted) {
            if let Ok(mut store) = self.store.lock() { let _ = store.set_kv(KV_ACCOUNTS, &json, now_ms()); }
        }
    }
    fn persist_config(&self, config: &SourceConfig) {
        if let Ok(json) = serde_json::to_string(config) {
            if let Ok(mut store) = self.store.lock() { let _ = store.set_kv(KV_CONFIG, &json, now_ms()); }
        }
    }

    /// Re-read persisted non-secret state after the service restored a backup
    /// from disk. Clears caches so data from the previous database cannot leak.
    pub fn reload_from_store(&self) -> SourceResult<()> {
        let (persisted, mut config): (PersistedAccounts, SourceConfig) = {
            let store = self.store.lock().map_err(|_| SourceError::storage("store lock poisoned"))?;
            let p = store.get_kv(KV_ACCOUNTS).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
            let c = store.get_kv(KV_CONFIG).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
            (p, c)
        };
        if let Ok(v) = std::env::var("AERO_REQUEST_TIMEOUT_MS") { if let Ok(ms) = v.parse::<u64>() { if (500..=60_000).contains(&ms) { config.request_timeout_ms = ms; } } }
        let mut accounts = persisted.accounts;
        let mut missing_credentials = false;
        for a in accounts.iter_mut() {
            a.active = persisted.active.get(&a.source_id) == Some(&a.account_id);
            if a.status == "active" && self.vault.load(&a.source_id, &a.account_id).ok().flatten().is_none() {
                // Metadata may arrive via import or a copied DB without the OS-vault entry.
                a.status = "expired".into();
                a.status_detail = Some("credential is not present in this device's OS vault; sign in again".into());
                missing_credentials = true;
            }
        }
        let mut st = self.state.lock().unwrap();
        st.accounts = accounts;
        st.active = persisted.active;
        st.config = config.clone();
        st.cache.configure(config.cache_max_entries, config.cache_ttl_ms);
        st.cache.clear();
        st.covers.clear();
        st.activity.clear();
        if missing_credentials { self.persist_accounts(&st); }
        Ok(())
    }
    fn record_activity(&self, state: &mut HubState, op: &str, source_id: Option<&str>, host: &str, outcome: &str, bytes: Option<u64>, took_ms: f64, detail: Option<String>) {
        let id = state.next_activity;
        state.next_activity = state.next_activity.wrapping_add(1);
        state.activity.push_front(ActivityEntry { id, ts_ms: now_ms(), op: op.into(), source_id: source_id.map(str::to_string), host: host.into(), outcome: outcome.into(), bytes, took_ms: (took_ms * 1000.0).round() / 1000.0, detail: detail.map(|d| crate::error::redact(&d).chars().take(240).collect()) });
        while state.activity.len() > ACTIVITY_CAP { state.activity.pop_back(); }
    }

    // ------------------------------------------------------------ catalog/config
    pub fn config_json(&self) -> Value {
        let mut st = self.state.lock().unwrap();
        let effective = Self::effective_online(&st);
        let mut v = serde_json::to_value(&st.config).unwrap_or_else(|_| json!({}));
        v["effectiveOnline"] = json!(effective);
        v["offlineEnvOverride"] = json!(matches!(std::env::var("AERO_OFFLINE").as_deref(), Ok("1") | Ok("true") | Ok("TRUE")));
        v["vaultBackend"] = json!(self.vault.backend_kind());
        v["transport"] = json!(self.transport.label());
        v["cache"] = serde_json::to_value(st.cache.stats()).unwrap_or(Value::Null);
        let _ = &mut st;
        v
    }

    pub fn set_config(&self, patch: Value) -> SourceResult<Value> {
        let p: ConfigPatch = serde_json::from_value(patch).map_err(|e| SourceError::invalid(format!("invalid source config patch: {e}")))?;
        let mut st = self.state.lock().unwrap();
        let mut cfg = st.config.clone();
        if let Some(v) = p.online_enabled { cfg.online_enabled = v; }
        if let Some(v) = p.cache_ttl_ms { if !(0..=3_600_000).contains(&v) { return Err(SourceError::invalid("cacheTtlMs must be 0..=3600000")); } cfg.cache_ttl_ms = v; }
        if let Some(v) = p.cache_max_entries { if !(1..=10_000).contains(&v) { return Err(SourceError::invalid("cacheMaxEntries must be 1..=10000")); } cfg.cache_max_entries = v; }
        if let Some(v) = p.remote_cache_max_mb { if !(16..=4096).contains(&v) { return Err(SourceError::invalid("remoteCacheMaxMb must be 16..=4096")); } cfg.remote_cache_max_mb = v; }
        if let Some(v) = p.request_timeout_ms { if !(1_000..=60_000).contains(&v) { return Err(SourceError::invalid("requestTimeoutMs must be 1000..=60000")); } cfg.request_timeout_ms = v; }
        if let Some(v) = p.max_retries { if v > 3 { return Err(SourceError::invalid("maxRetries must be 0..=3")); } cfg.max_retries = v; }
        st.cache.configure(cfg.cache_max_entries, cfg.cache_ttl_ms);
        st.config = cfg.clone();
        drop(st);
        self.persist_config(&cfg);
        let mut st = self.state.lock().unwrap();
        let eff = Self::effective_online(&st);
        self.record_activity(&mut st, "config", None, "local", if eff { "ok" } else { "blocked" }, None, 0.0, Some(format!("onlineEnabled={}", cfg.online_enabled)));
        drop(st);
        Ok(self.config_json())
    }

    pub fn catalog(&self) -> Vec<SourceInfo> {
        let st = self.state.lock().unwrap();
        let online = Self::effective_online(&st);
        self.adapters.iter().map(|a| {
            let mut info = a.info();
            let signed_in = st.active.get(a.id()).and_then(|id| st.accounts.iter().find(|x| &x.account_id == id)).is_some();
            info.signed_in = signed_in;
            info.available = online && (!info.requires_account || signed_in);
            info
        }).collect()
    }

    pub fn list_accounts(&self) -> Vec<AccountInfo> {
        let st = self.state.lock().unwrap();
        let mut out = st.accounts.clone();
        for a in out.iter_mut() { a.active = st.active.get(&a.source_id) == Some(&a.account_id); if !Self::effective_online(&st) { if a.status == "active" { a.status_detail = Some("online access is disabled".into()); } } }
        out
    }

    pub fn accounts_json(&self) -> Value {
        let st = self.state.lock().unwrap();
        let accounts: Vec<AccountInfo> = st.accounts.iter().map(|a| { let mut c = a.clone(); c.active = st.active.get(&a.source_id) == Some(&a.account_id); c }).collect();
        json!({"items": accounts, "total": accounts.len(), "active": st.active, "onlineEnabled": Self::effective_online(&st)})
    }

    // ------------------------------------------------------------ accounts
    pub fn login(&self, source_id: &str, account_id: Option<String>, label: Option<String>, server_url: Option<String>, username: Option<String>, password: Option<String>) -> SourceResult<Value> {
        let adapter = self.adapter(source_id).ok_or_else(|| SourceError::not_found(format!("source `{source_id}` does not exist")))?;
        match adapter.auth_mode() {
            AuthMode::None => return Err(SourceError::unsupported(format!("source `{source_id}` is an anonymous public API and does not support sign-in"))),
            AuthMode::SaltedPassword => {}
        }
        {
            let st = self.state.lock().unwrap();
            if !Self::effective_online(&st) { return Err(SourceError::offline_mode()); }
        }
        let now = now_ms();
        let server = normalize_server_url(server_url.as_deref().unwrap_or(""))?;
        let user = username.unwrap_or_default().trim().to_string();
        let pass = password.unwrap_or_default();
        if user.is_empty() || user.chars().count() > 100 { return Err(SourceError::invalid("username must be 1..=100 characters")); }
        if pass.is_empty() || pass.len() > 512 { return Err(SourceError::invalid("password must be 1..=512 bytes")); }
        let material = SecretMaterial::ServerPassword { username: user.clone(), server_url: server.clone(), password: pass, api_version: None };
        let timeout = self.state.lock().unwrap().config.request_timeout_ms;
        let cancel = AtomicBool::new(false);
        let ctx = CallCtx { transport: self.transport.as_ref(), timeout_ms: timeout, cancel: &cancel, now_ms: now };
        let started = Instant::now();
        let host = host_of(&server);
        let validated = adapter.validate(&ctx, Some(&material));
        let took = started.elapsed().as_secs_f64() * 1000.0;
        match &validated {
            Ok(_) => { let mut st = self.state.lock().unwrap(); self.record_activity(&mut st, "login", Some(source_id), &host, "ok", None, took, None); }
            Err(e) => { let mut st = self.state.lock().unwrap(); self.record_activity(&mut st, "login", Some(source_id), &host, "error", None, took, Some(format!("{}: {}", e.code, e.message))); return Err(e.clone()); }
        }
        // Reuse an existing account for the same (source, server, username); otherwise allocate a new one.
        let existing_id = {
            let st = self.state.lock().unwrap();
            account_id.clone().or_else(|| st.accounts.iter().find(|a| a.source_id == source_id && a.username.as_deref() == Some(user.as_str()) && a.server_url.as_deref() == Some(server.as_str())).map(|a| a.account_id.clone()))
        };
        let was_existing = existing_id.is_some();
        let account = existing_id.unwrap_or_else(|| format!("acc_{}", uuid::Uuid::new_v4().simple().to_string().chars().take(16).collect::<String>()));
        if account.len() > 64 || !account.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') { return Err(SourceError::invalid("invalid accountId")); }
        {
            let st = self.state.lock().unwrap();
            if let Some(other) = st.accounts.iter().find(|a| a.account_id == account && a.source_id != source_id) { let _ = other; return Err(SourceError::invalid("accountId already belongs to another source")); }
        }
        // Secret first: if the vault rejects it, no metadata is written.
        self.vault.store(source_id, &account, &material)?;
        let info = validated.unwrap();
        let label = label.map(|l| l.trim().chars().take(80).collect::<String>()).filter(|l: &String| !l.is_empty()).unwrap_or_else(|| user.clone());
        let mut st = self.state.lock().unwrap();
        let entry = AccountInfo { account_id: account.clone(), source_id: source_id.into(), label, username: Some(user), server_url: Some(server), created_at_ms: now, last_verified_at_ms: Some(now), status: "active".into(), status_detail: None, active: true };
        if let Some(slot) = st.accounts.iter_mut().find(|a| a.account_id == account) {
            let created = slot.created_at_ms;
            *slot = entry; slot.created_at_ms = created; slot.last_verified_at_ms = Some(now);
        } else { st.accounts.push(entry); }
        // First account for a source becomes active automatically; an explicit re-login also selects it.
        if !st.active.contains_key(source_id) || account_id.is_some() || was_existing || st.accounts.iter().filter(|a| a.source_id == source_id).count() == 1 { st.active.insert(source_id.to_string(), account.clone()); }
        drop(st);
        { let st2 = self.state.lock().unwrap(); self.persist_accounts(&st2); }
        // Login changes session state: drop cached results so another account's data cannot leak.
        if let Ok(mut st) = self.state.lock() { st.cache.clear(); }
        let _ = info;
        let mut st = self.state.lock().unwrap();
        let out = st.accounts.iter().find(|a| a.account_id == account).cloned().unwrap();
        self.record_activity(&mut st, "login", Some(source_id), "os-vault", "ok", None, 0.0, Some("credential stored in OS vault".into()));
        Ok(json!({"account": out, "active": st.active.get(source_id) == Some(&account), "vaultBackend": self.vault.backend_kind()}))
    }

    pub fn logout(&self, account_id: &str) -> SourceResult<Value> {
        let account = {
            let st = self.state.lock().unwrap();
            st.accounts.iter().find(|a| a.account_id == account_id).cloned().ok_or_else(|| SourceError::not_found(format!("account `{account_id}` not found")))?
        };
        let secret_removed = self.vault.delete(&account.source_id, account_id)?;
        let mut st = self.state.lock().unwrap();
        st.accounts.retain(|a| a.account_id != account_id);
        if st.active.get(&account.source_id).map(|s| s == account_id).unwrap_or(false) { st.active.remove(&account.source_id); }
        let remaining = st.accounts.iter().filter(|a| a.source_id == account.source_id).count();
        st.cache.clear();
        let mut out = json!({"loggedOut": true, "accountId": account_id, "sourceId": account.source_id, "secretRemoved": secret_removed, "remainingAccountsForSource": remaining, "activeAccountId": st.active.get(&account.source_id)});
        self.persist_accounts(&st);
        self.record_activity(&mut st, "logout", Some(&account.source_id), "os-vault", "ok", None, 0.0, Some(if secret_removed { "credential deleted from OS vault".into() } else { "metadata removed; no vault entry was present".into() }));
        let _ = &mut out;
        Ok(out)
    }

    pub fn logout_all(&self, source_id: Option<&str>) -> SourceResult<Value> {
        let ids: Vec<String> = { let st = self.state.lock().unwrap(); st.accounts.iter().filter(|a| source_id.map(|s| s == a.source_id).unwrap_or(true)).map(|a| a.account_id.clone()).collect() };
        let mut removed = Vec::new();
        for id in ids { self.logout(&id)?; removed.push(id); }
        Ok(json!({"loggedOut": removed.len(), "accountIds": removed}))
    }

    pub fn set_active_account(&self, source_id: &str, account_id: Option<&str>) -> SourceResult<Value> {
        let adapter = self.adapter(source_id).ok_or_else(|| SourceError::not_found(format!("source `{source_id}` does not exist")))?;
        if adapter.auth_mode() == AuthMode::None { return Err(SourceError::unsupported(format!("source `{source_id}` is anonymous and has no selectable account"))); }
        let mut st = self.state.lock().unwrap();
        match account_id {
            None => { st.active.remove(source_id); }
            Some(id) => {
                if !st.accounts.iter().any(|a| a.account_id == id && a.source_id == source_id) { return Err(SourceError::not_found(format!("account `{id}` for source `{source_id}` not found"))); }
                if let Some(old) = st.accounts.iter_mut().find(|a| a.account_id == id) { old.active = true; }
                st.active.insert(source_id.to_string(), id.to_string());
            }
        }
        st.cache.clear();
        self.persist_accounts(&st);
        let active = st.active.get(source_id).cloned();
        self.record_activity(&mut st, "config", Some(source_id), "local", "ok", None, 0.0, Some(format!("activeAccount={}", active.as_deref().unwrap_or("none"))));
        let accounts: Vec<AccountInfo> = st.accounts.iter().filter(|a| a.source_id == source_id).map(|a| { let mut c = a.clone(); c.active = active.as_deref() == Some(a.account_id.as_str()); c }).collect();
        Ok(json!({"sourceId": source_id, "activeAccountId": active, "accounts": accounts}))
    }

    /// Resolve the active secret for a source. Returns `(accountId, secret)`; both None for anonymous sources.
    pub(crate) fn resolve_secret(&self, source_id: &str, account_id: Option<&str>) -> SourceResult<(Option<String>, Option<SecretMaterial>)> {
        let adapter = self.adapter(source_id).ok_or_else(|| SourceError::not_found(format!("source `{source_id}` does not exist")))?;
        match adapter.auth_mode() {
            AuthMode::None => Ok((None, None)),
            AuthMode::SaltedPassword => {
                let acc_id = {
                    let st = self.state.lock().unwrap();
                    match account_id {
                        Some(id) => {
                            let a = st.accounts.iter().find(|a| a.account_id == id && a.source_id == source_id).ok_or_else(|| SourceError::not_found(format!("account `{id}` for source `{source_id}` not found")))?;
                            if a.status == "expired" { return Err(SourceError::new("session_expired", "this account session has expired; sign in again", false)); }
                            id.to_string()
                        }
                        None => match st.active.get(source_id) {
                            Some(id) => {
                                if let Some(a) = st.accounts.iter().find(|a| &a.account_id == id && a.source_id == source_id) {
                                    if a.status == "expired" { return Err(SourceError::new("session_expired", "this account session has expired; sign in again", false)); }
                                }
                                id.clone()
                            }
                            None => return Err(SourceError::auth_required(source_id)),
                        },
                    }
                };
                let material = self.vault.load(source_id, &acc_id)?.ok_or_else(|| SourceError::new("session_expired", "the stored credential is missing from the OS vault; sign in again", false))?;
                Ok((Some(acc_id), Some(material)))
            }
        }
    }

    fn mark_account_status(&self, account_id: &str, status: &str, detail: Option<String>) {
        let mut st = self.state.lock().unwrap();
        if let Some(a) = st.accounts.iter_mut().find(|a| a.account_id == account_id) {
            a.status = status.into();
            a.status_detail = detail;
            if status == "active" { a.last_verified_at_ms = Some(now_ms()); }
            self.persist_accounts(&st);
        }
    }

    pub fn verify_account(&self, account_id: &str) -> SourceResult<Value> {
        let account = { let st = self.state.lock().unwrap(); st.accounts.iter().find(|a| a.account_id == account_id).cloned().ok_or_else(|| SourceError::not_found(format!("account `{account_id}` not found")))? };
        if !Self::effective_online(&self.state.lock().unwrap()) { return Err(SourceError::offline_mode()); }
        let adapter = self.adapter(&account.source_id).ok_or_else(|| SourceError::not_found("source no longer exists"))?;
        let material = match self.vault.load(&account.source_id, account_id)? { Some(m) => m, None => { self.mark_account_status(account_id, "expired", Some("credential missing from OS vault".into())); return Err(SourceError::new("session_expired", "the stored credential is missing from the OS vault; sign in again", false)); } };
        let timeout = self.state.lock().unwrap().config.request_timeout_ms;
        let cancel = AtomicBool::new(false);
        let ctx = CallCtx { transport: self.transport.as_ref(), timeout_ms: timeout, cancel: &cancel, now_ms: now_ms() };
        let started = Instant::now();
        let result: SourceResult<SessionInfo> = adapter.validate(&ctx, Some(&material));
        let took = started.elapsed().as_secs_f64() * 1000.0;
        let host = account.server_url.as_deref().map(host_of).unwrap_or_default();
        match &result {
            Ok(session) => {
                self.mark_account_status(account_id, "active", None);
                let mut st = self.state.lock().unwrap();
                self.record_activity(&mut st, "verify", Some(&account.source_id), &host, "ok", None, took, None);
                Ok(json!({"verified": true, "accountId": account_id, "sourceId": account.source_id, "session": session}))
            }
            Err(e) => {
                let status = if matches!(e.code.as_str(), "session_expired" | "auth_failed") { "expired" } else { "error" };
                self.mark_account_status(account_id, status, Some(e.message.clone()));
                let mut st = self.state.lock().unwrap();
                self.record_activity(&mut st, "verify", Some(&account.source_id), &host, "error", None, took, Some(format!("{}: {}", e.code, e.message)));
                Err(e.clone())
            }
        }
    }

    // ------------------------------------------------------------ search
    fn host_for(&self, adapter: &dyn MusicSource, account_id: Option<&str>) -> String {
        if let Some(id) = account_id {
            if let Ok(st) = self.state.lock() {
                if let Some(a) = st.accounts.iter().find(|a| a.account_id == id) {
                    if let Some(u) = &a.server_url { let h = host_of(u); if !h.is_empty() { return h; } }
                }
            }
        }
        adapter.info().hosts.first().cloned().unwrap_or_default()
    }

    fn retry_backoff(cancel: &AtomicBool, ms: u64) -> SourceResult<()> {
        let deadline = Instant::now() + std::time::Duration::from_millis(ms);
        while Instant::now() < deadline {
            if cancel.load(Ordering::Relaxed) { return Err(SourceError::cancelled()); }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if cancel.load(Ordering::Relaxed) { Err(SourceError::cancelled()) } else { Ok(()) }
    }

    #[allow(clippy::too_many_arguments)]
    fn search_upstream(&self, adapter: &Arc<dyn MusicSource>, secret: Option<&SecretMaterial>, query: &str, limit: u32, timeout_ms: u64, retries: u32, cancel: &AtomicBool, now: i64) -> SourceResult<(Vec<RemoteTrack>, u64)> {
        let started = Instant::now();
        let mut attempt = 0u32;
        loop {
            let ctx = CallCtx { transport: self.transport.as_ref(), timeout_ms, cancel, now_ms: now };
            match adapter.search(&ctx, secret, query, limit) {
                Ok(items) => return Ok((items, started.elapsed().as_millis() as u64)),
                Err(e) => {
                    let transient = matches!(e.code.as_str(), "timeout" | "network_error") || (e.code == "upstream_error" && e.upstream_status.map(|s| s >= 500).unwrap_or(false));
                    if transient && attempt < retries && !cancel.load(Ordering::Relaxed) {
                        attempt += 1;
                        Self::retry_backoff(cancel, 200 * attempt as u64)?;
                        continue;
                    }
                    return Err(e);
                }
            }
        }
    }

    /// Single-source search with bounded TTL cache. The cache critical section only
    /// clones a small batch; upstream latency is never simulated or cached as new data.
    pub fn search_source(&self, source_id: &str, account_id: Option<&str>, query: &str, limit: Option<u32>, refresh: bool, timeout_override: Option<u64>) -> SourceResult<RemoteSearchResult> {
        let adapter = self.adapter(source_id).ok_or_else(|| SourceError::not_found(format!("source `{source_id}` does not exist")))?;
        let query = query.trim().to_string();
        if query.is_empty() { return Err(SourceError::invalid("search query must not be empty")); }
        if query.chars().count() > 200 { return Err(SourceError::invalid("search query is too long (max 200 characters)")); }
        let (cfg, online) = { let st = self.state.lock().unwrap(); (st.config.clone(), Self::effective_online(&st)) };
        if !online {
            let mut st = self.state.lock().unwrap();
            self.record_activity(&mut st, "search", Some(source_id), &self.host_for(adapter.as_ref(), account_id), "blocked", None, 0.0, Some("offline_mode".into()));
            return Err(SourceError::offline_mode());
        }
        let caps = adapter.info().capabilities;
        if !caps.search { return Err(SourceError::unsupported(format!("source `{source_id}` does not support search"))); }
        let limit = limit.unwrap_or(10).clamp(1, caps.max_results_per_request);
        let host = self.host_for(adapter.as_ref(), account_id);
        let started = Instant::now();
        let now = now_ms();
        let (resolved_account, secret) = match self.resolve_secret(source_id, account_id) {
            Ok(v) => v,
            Err(e) => {
                let mut st = self.state.lock().unwrap();
                self.record_activity(&mut st, "search", Some(source_id), &host, "error", None, 0.0, Some(format!("{}: {}", e.code, e.message)));
                return Err(e);
            }
        };
        let key = cache_key(source_id, resolved_account.as_deref(), &query, limit);
        if !refresh {
            let mut st = self.state.lock().unwrap();
            if let Some((batch, stored)) = st.cache.get_entry(&key, now) {
                let items = batch.items.iter().map(|(t, _)| t.clone()).collect::<Vec<_>>();
                let took = started.elapsed().as_secs_f64() * 1000.0;
                self.record_activity(&mut st, "search", Some(source_id), &host, "cacheHit", None, took, Some(format!("entries={} storedAgeMs={}", items.len(), now.saturating_sub(stored))));
                return Ok(RemoteSearchResult { source_id: source_id.into(), account_id: resolved_account, query, total_returned: items.len() as u32, items, took_ms: (took * 1000.0).round() / 1000.0, from_cache: true, cached_at_ms: Some(stored) });
            }
        }
        let timeout = timeout_override.map(|t| t.clamp(500, 60_000)).unwrap_or(cfg.request_timeout_ms);
        let cancel = AtomicBool::new(false);
        let result = self.search_upstream(&adapter, secret.as_ref(), &query, limit, timeout, cfg.max_retries, &cancel, now);
        let took_ms = started.elapsed().as_millis() as u64;
        let mut st = self.state.lock().unwrap();
        match result {
            Ok((items, upstream_ms)) => {
                for t in &items { if let Some(cref) = &t.cover_ref { st.covers.insert(cref.clone(), source_id.to_string(), now); } }
                let batch = CachedBatch { items: items.iter().map(|t| (t.clone(), resolved_account.clone().unwrap_or_else(|| "-".into()))).collect(), origin_took_ms: upstream_ms };
                st.cache.insert(key, batch, now);
                self.record_activity(&mut st, "search", Some(source_id), &host, "ok", None, took_ms as f64, Some(format!("entries={} upstreamMs={upstream_ms}", items.len())));
                Ok(RemoteSearchResult { source_id: source_id.into(), account_id: resolved_account, query, total_returned: items.len() as u32, items, took_ms: took_ms as f64, from_cache: false, cached_at_ms: None })
            }
            Err(e) => {
                self.record_activity(&mut st, "search", Some(source_id), &host, "error", None, took_ms as f64, Some(format!("{}: {}", e.code, e.message)));
                drop(st);
                if matches!(e.code.as_str(), "session_expired" | "auth_failed") { if let Some(id) = resolved_account.as_deref() { self.mark_account_status(id, "expired", Some(e.message.clone())); } }
                Err(e)
            }
        }
    }

    // ------------------------------------------------------------ aggregate
    /// Start a non-blocking aggregate remote search. Local search is executed by the
    /// service before calling this. Workers append events into the hub queue; the
    /// transport drains them via `pump`.
    pub fn begin_aggregate(self: &Arc<Self>, request_id: &str, query: &str, limit: u32, source_ids: Option<Vec<String>>, timeout_override: Option<u64>, refresh: bool) -> Value {
        let (cfg, online) = { let st = self.state.lock().unwrap(); (st.config.clone(), Self::effective_online(&st)) };
        let mut targets: Vec<Arc<dyn MusicSource>> = Vec::new();
        let mut skipped: Vec<Value> = Vec::new();
        {
            let st = self.state.lock().unwrap();
            let requested: Vec<String> = match &source_ids {
                Some(v) => v.clone(),
                None => self.adapters.iter().map(|a| a.id().to_string()).collect(),
            };
            for id in requested {
                let Some(adapter) = self.adapter(&id) else { skipped.push(json!({"sourceId": id, "reason": "unknown_source"})); continue; };
                let caps = adapter.info().capabilities;
                if !caps.search { skipped.push(json!({"sourceId": id, "reason": "search_unsupported"})); continue; }
                if !online { skipped.push(json!({"sourceId": id, "reason": "offline_mode"})); continue; }
                if caps.auth == "account" {
                    match st.active.get(&id).and_then(|acc| st.accounts.iter().find(|a| &a.account_id == acc)) {
                        Some(a) if a.status != "expired" => {}
                        Some(_) => { skipped.push(json!({"sourceId": id, "reason": "session_expired"})); continue; }
                        None => { skipped.push(json!({"sourceId": id, "reason": "auth_required"})); continue; }
                    }
                }
                targets.push(adapter);
            }
        }
        let query = query.trim().to_string();
        let timeout = timeout_override.map(|t| t.clamp(500, 60_000)).unwrap_or(cfg.request_timeout_ms);
        let job_arc;
        let mut ids = Vec::new();
        {
            let mut jobs = self.jobs.lock().unwrap();
            jobs.next_id += 1;
            let job = Arc::new(AggregateJob {
                request_id: request_id.to_string(), query: query.clone(), cancel: AtomicBool::new(false), finished: AtomicBool::new(false),
                merged: Mutex::new(Vec::new()), seen: Mutex::new(HashMap::new()), outcomes: Mutex::new(Vec::new()), remaining: AtomicUsize::new(targets.len()),
                started_ms: now_ms(), started_instant: Instant::now(), total_sources: targets.len(), handle: Mutex::new(None),
            });
            // Spawn one scoped worker thread. All workers are joined in `prune_jobs` / shutdown.
            let hub = self.clone();
            let job_for_thread = job.clone();
            let target_ids: Vec<String> = targets.iter().map(|a| a.id().to_string()).collect();
            let handle = std::thread::Builder::new().name(format!("aero-remote-{request_id}")).spawn(move || {
                let mut children = Vec::new();
                for sid in target_ids {
                    let h = hub.clone(); let j = job_for_thread.clone();
                    let account = { let st = h.state.lock().unwrap(); st.active.get(&sid).cloned() };
                    let lim = limit.clamp(1, 25);
                    let sid_thread = sid.clone();
                    let r = std::thread::Builder::new().name(format!("aero-src-{sid}")).spawn(move || {
                        h.run_source_worker(&j, &sid_thread, account.as_deref(), lim, timeout, refresh);
                    });
                    if let Ok(ch) = r { children.push(ch); } else {
                        // Could not spawn: report an explicit error for this source and account for it in remaining.
                        hub.finish_source(&job_for_thread, JobOutcome { source_id: sid.clone(), status: "error".into(), items: 0, error: Some(SourceError::new("internal", "could not start source worker thread", true)), from_cache: false });
                    }
                }
                for c in children { let _ = c.join(); }
                if job_for_thread.remaining.load(Ordering::SeqCst) == 0 { hub.emit_done(&job_for_thread); }
            }).ok();
            if let Some(h) = handle { *job.handle.lock().unwrap() = Some(h); }
            ids = targets.iter().map(|a| a.id().to_string()).collect();
            jobs.next_id += 0;
            if targets.is_empty() {
                job.finished.store(true, Ordering::SeqCst);
                let mut st = self.state.lock().unwrap();
                self.record_activity(&mut st, "search", None, "local", "blocked", None, 0.0, Some("aggregate had no eligible remote sources".into()));
                self.push_event(EV_REMOTE_DONE, json!({"requestId": request_id, "query": query, "merged": [], "mergedCount": 0, "sources": [], "skipped": skipped, "tookMs": 0.0, "cancelled": false}));
                drop(st);
            } else {
                jobs.active.insert(request_id.to_string(), job.clone());
            }
            job_arc = job;
        }
        let _ = job_arc;
        let _ = &mut ids;
        json!({"requestId": request_id, "query": query, "pending": ids, "skipped": skipped, "totalSources": ids.len() + skipped.len(), "remoteEligible": ids.len()})
    }

    fn push_event(&self, name: &str, data: Value) {
        if let Ok(mut q) = self.events.lock() { q.push_back(HubEvent { name: name.into(), data }); }
    }

    fn finish_source(&self, job: &AggregateJob, outcome: JobOutcome) {
        {
            let mut outs = job.outcomes.lock().unwrap();
            outs.push(outcome);
        }
        job.remaining.fetch_sub(1, Ordering::SeqCst);
    }

    fn source_weight(source_id: &str) -> f32 {
        match source_id { "navidrome" => 1.15, "audius" => 1.0, "itunes" => 0.97, "deezer" => 0.95, "archive" => 0.9, _ => 0.9 }
    }

    fn emit_done(&self, job: &AggregateJob) {
        if job.finished.swap(true, Ordering::SeqCst) { return; }
        let mut merged = job.merged.lock().unwrap().clone();
        merged.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.track.title.cmp(&b.track.title)).then_with(|| a.track.id.cmp(&b.track.id)));
        let outcomes = job.outcomes.lock().unwrap().clone();
        let mut sources: Vec<Value> = outcomes.iter().map(|o| {
            let mut v = json!({"sourceId": o.source_id, "status": o.status, "items": o.items, "fromCache": o.from_cache});
            if let Some(e) = &o.error { v["error"] = serde_json::to_value(e).unwrap_or(Value::Null); }
            v
        }).collect();
        // Stable ordering by adapter catalog order for deterministic clients.
        let order: Vec<&str> = self.adapters.iter().map(|a| a.id()).collect();
        sources.sort_by_key(|v| order.iter().position(|id| Some(*id) == v.get("sourceId").and_then(|x| x.as_str())).unwrap_or(99));
        let cancelled = job.cancel.load(Ordering::SeqCst);
        self.push_event(EV_REMOTE_DONE, json!({
            "requestId": job.request_id, "query": job.query, "merged": merged, "mergedCount": merged.len(),
            "sources": sources, "tookMs": (job.started_instant.elapsed().as_secs_f64() * 1000.0 * 1000.0).round() / 1000.0,
            "cancelled": cancelled, "requestedAtMs": job.started_ms, "totalSources": job.total_sources,
        }));
    }

    fn run_source_worker(self: &Arc<Self>, job: &Arc<AggregateJob>, source_id: &str, account_id: Option<&str>, limit: u32, timeout: u64, refresh: bool) {
        let started = Instant::now();
        let Some(adapter) = self.adapter(source_id) else {
            self.finish_source(job, JobOutcome { source_id: source_id.into(), status: "error".into(), items: 0, error: Some(SourceError::not_found("source missing")), from_cache: false });
            return;
        };
        let host = self.host_for(adapter.as_ref(), account_id);
        if job.cancel.load(Ordering::Relaxed) {
            let mut st = self.state.lock().unwrap();
            self.record_activity(&mut st, "search", Some(source_id), &host, "blocked", None, 0.0, Some("cancelled before start".into()));
            drop(st);
            self.finish_source(job, JobOutcome { source_id: source_id.into(), status: "cancelled".into(), items: 0, error: Some(SourceError::cancelled()), from_cache: false });
            return;
        }
        let caps = adapter.info().capabilities;
        let limit = limit.clamp(1, caps.max_results_per_request);
        let (resolved_account, secret) = match self.resolve_secret(source_id, account_id) {
            Ok(v) => v,
            Err(e) => {
                { let mut st = self.state.lock().unwrap(); self.record_activity(&mut st, "search", Some(source_id), &host, "error", None, 0.0, Some(format!("{}: {}", e.code, e.message))); }
                self.push_event(EV_REMOTE_ERROR, json!({"requestId": job.request_id, "sourceId": source_id, "error": e, "tookMs": started.elapsed().as_secs_f64() * 1000.0}));
                self.finish_source(job, JobOutcome { source_id: source_id.into(), status: "error".into(), items: 0, error: Some(e), from_cache: false });
                return;
            }
        };
        let query = job.query.clone();
        let key = cache_key(source_id, resolved_account.as_deref(), &query, limit);
        let now = now_ms();
        if !refresh {
            let hit = { let mut st = self.state.lock().unwrap(); let r = st.cache.get_entry(&key, now); if let Some((batch, stored)) = &r { let took = started.elapsed().as_secs_f64() * 1000.0; self.record_activity(&mut st, "search", Some(source_id), &host, "cacheHit", None, took, Some(format!("aggregate cached entries={} ageMs={}", batch.items.len(), now.saturating_sub(*stored)))); } r };
            if let Some((batch, stored)) = hit {
                let items: Vec<RemoteTrack> = batch.items.iter().map(|(t, _)| t.clone()).collect();
                self.deliver_results(job, source_id, resolved_account.as_deref(), &query, items, batch.origin_took_ms, true, Some(stored), started, host.as_str());
                return;
            }
        }
        let cancel_flag = &job.cancel;
        let result = self.search_upstream(&adapter, secret.as_ref(), &query, limit, timeout, 1, cancel_flag, now);
        match result {
            Ok((items, upstream_ms)) => {
                if job.cancel.load(Ordering::Relaxed) {
                    let mut st = self.state.lock().unwrap();
                    self.record_activity(&mut st, "search", Some(source_id), &host, "blocked", None, started.elapsed().as_secs_f64() * 1000.0, Some("cancelled".into()));
                    drop(st);
                    self.finish_source(job, JobOutcome { source_id: source_id.into(), status: "cancelled".into(), items: 0, error: Some(SourceError::cancelled()), from_cache: false });
                    return;
                }
                {
                    let mut st = self.state.lock().unwrap();
                    for t in &items { if let Some(cref) = &t.cover_ref { st.covers.insert(cref.clone(), source_id.to_string(), now); } }
                    st.cache.insert(key, CachedBatch { items: items.iter().map(|t| (t.clone(), resolved_account.clone().unwrap_or_else(|| "-".into()))).collect(), origin_took_ms: upstream_ms }, now);
                    self.record_activity(&mut st, "search", Some(source_id), &host, "ok", None, started.elapsed().as_secs_f64() * 1000.0, Some(format!("aggregate entries={} upstreamMs={upstream_ms}", items.len())));
                }
                self.deliver_results(job, source_id, resolved_account.as_deref(), &query, items, upstream_ms, false, None, started, host.as_str());
            }
            Err(e) => {
                if e.code == "cancelled" || job.cancel.load(Ordering::Relaxed) {
                    let mut st = self.state.lock().unwrap();
                    self.record_activity(&mut st, "search", Some(source_id), &host, "blocked", None, started.elapsed().as_secs_f64() * 1000.0, Some("cancelled".into()));
                    drop(st);
                    self.finish_source(job, JobOutcome { source_id: source_id.into(), status: "cancelled".into(), items: 0, error: Some(SourceError::cancelled()), from_cache: false });
                    return;
                }
                {
                    let mut st = self.state.lock().unwrap();
                    self.record_activity(&mut st, "search", Some(source_id), &host, "error", None, started.elapsed().as_secs_f64() * 1000.0, Some(format!("{}: {}", e.code, e.message)));
                }
                if matches!(e.code.as_str(), "session_expired" | "auth_failed") { if let Some(id) = resolved_account.as_deref() { self.mark_account_status(id, "expired", Some(e.message.clone())); } }
                self.push_event(EV_REMOTE_ERROR, json!({"requestId": job.request_id, "sourceId": source_id, "error": e, "tookMs": started.elapsed().as_secs_f64() * 1000.0}));
                self.finish_source(job, JobOutcome { source_id: source_id.into(), status: "error".into(), items: 0, error: Some(e), from_cache: false });
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn deliver_results(self: &Arc<Self>, job: &Arc<AggregateJob>, source_id: &str, account_id: Option<&str>, query: &str, items: Vec<RemoteTrack>, upstream_ms: u64, from_cache: bool, cached_at_ms: Option<i64>, started: Instant, _host: &str) {
        let raw_count = items.len();
        let mut novel: Vec<RemoteTrack> = Vec::new();
        let mut duplicates = 0u32;
        {
            let mut seen = job.seen.lock().unwrap();
            let mut merged = job.merged.lock().unwrap();
            for item in &items {
                let key = item.dedupe_key();
                if let Some(&idx) = seen.get(&key) {
                    duplicates += 1;
                    if !merged[idx].also_from.iter().any(|s| s == source_id) { merged[idx].also_from.push(source_id.to_string()); }
                } else {
                    let score = (100.0 / (1.0 + item.source_rank as f32)) * Self::source_weight(source_id);
                    let idx = merged.len();
                    merged.push(MergedItem { track: item.clone(), also_from: Vec::new(), score: (score * 1000.0).round() / 1000.0 });
                    seen.insert(key, idx);
                    novel.push(item.clone());
                }
            }
        }
        let took_ms = started.elapsed().as_secs_f64() * 1000.0;
        self.push_event(EV_REMOTE_RESULTS, json!({
            "requestId": job.request_id, "sourceId": source_id, "accountId": account_id, "query": query,
            "items": novel, "returned": novel.len(), "rawReturned": raw_count, "duplicatesSuppressed": duplicates,
            "fromCache": from_cache, "cachedAtMs": cached_at_ms, "upstreamMs": upstream_ms,
            "tookMs": (took_ms * 1000.0).round() / 1000.0, "deliveredAtMs": now_ms(),
        }));
        self.finish_source(job, JobOutcome { source_id: source_id.into(), status: "ok".into(), items: novel.len() as u32, error: None, from_cache });
    }

    /// Cancel an in-flight aggregate request. Returns false when unknown or already finished.
    pub fn cancel_aggregate(&self, request_id: &str) -> bool {
        let jobs = self.jobs.lock().unwrap();
        match jobs.active.get(request_id) {
            Some(j) if !j.finished.load(Ordering::SeqCst) => { j.cancel.store(true, Ordering::SeqCst); true }
            _ => false,
        }
    }

    pub fn drain_events(&self) -> Vec<HubEvent> {
        self.prune_jobs();
        let mut q = match self.events.lock() { Ok(g) => g, Err(_) => return Vec::new() };
        q.drain(..).collect()
    }

    fn prune_jobs(&self) {
        let mut jobs = match self.jobs.lock() { Ok(g) => g, Err(_) => return };
        let mut still = HashMap::new();
        let drained: Vec<(String, Arc<AggregateJob>)> = jobs.active.drain().collect();
        for (id, job) in drained {
            if job.finished.load(Ordering::SeqCst) { jobs.finished.push(job); } else { still.insert(id, job); }
        }
        jobs.active = still;
        let mut keep = Vec::new();
        let done: Vec<Arc<AggregateJob>> = jobs.finished.drain(..).collect();
        for job in done {
            let handle = { job.handle.lock().unwrap().take() };
            if let Some(h) = handle { let _ = h.join(); } else { keep.push(job); }
        }
        jobs.finished = keep;
    }

    /// True while remote work or undrained events exist: transports use this to
    /// wake promptly without busy-polling when idle.
    pub fn has_pending_work(&self) -> bool {
        let events_pending = self.events.lock().map(|q| !q.is_empty()).unwrap_or(false);
        if events_pending { return true; }
        let jobs = match self.jobs.lock() { Ok(g) => g, Err(_) => return false };
        jobs.active.values().any(|j| !j.finished.load(Ordering::SeqCst)) || jobs.finished.iter().any(|j| j.handle.lock().unwrap().is_some())
    }

    /// Cancel all in-flight work and join worker threads (bounded by request timeouts).
    pub fn shutdown(&self) {
        let to_cancel: Vec<Arc<AggregateJob>> = { let jobs = self.jobs.lock().unwrap(); jobs.active.values().cloned().collect() };
        for j in &to_cancel { j.cancel.store(true, Ordering::SeqCst); }
        self.prune_jobs();
        // Join finished workers and wait for canceled ones (they observe cancel between steps).
        let deadline = Instant::now() + std::time::Duration::from_secs(20);
        loop {
            self.prune_jobs();
            let pending = { let jobs = self.jobs.lock().unwrap(); jobs.active.values().any(|j| !j.finished.load(Ordering::SeqCst)) || jobs.finished.iter().any(|j| j.handle.lock().unwrap().is_some()) };
            if !pending || Instant::now() >= deadline { break; }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    // ------------------------------------------------------------ artwork / lyrics
    /// Read the signed-in user's own playlists/albums from an account-based source.
    pub fn library_collections(&self, source_id: &str, account_id: Option<&str>, kind: &str, limit: u32) -> SourceResult<Vec<SourceCollection>> {
        let adapter = self.adapter(source_id).ok_or_else(|| SourceError::not_found(format!("source `{source_id}` does not exist")))?;
        if adapter.auth_mode() == AuthMode::None { return Err(SourceError::unsupported(format!("source `{source_id}` is anonymous and has no user library to read"))); }
        let (cfg, online) = { let st = self.state.lock().unwrap(); (st.config.clone(), Self::effective_online(&st)) };
        if !online { return Err(SourceError::offline_mode()); }
        let (resolved_account, secret) = self.resolve_secret(source_id, account_id)?;
        let host = self.host_for(adapter.as_ref(), resolved_account.as_deref());
        let started = Instant::now();
        let cancel = AtomicBool::new(false);
        let ctx = CallCtx { transport: self.transport.as_ref(), timeout_ms: cfg.request_timeout_ms, cancel: &cancel, now_ms: now_ms() };
        let result = adapter.library_collections(&ctx, secret.as_ref(), kind, limit);
        let took = started.elapsed().as_secs_f64() * 1000.0;
        let mut st = self.state.lock().unwrap();
        match result {
            Ok(items) => {
                self.record_activity(&mut st, "library", Some(source_id), &host, "ok", None, took, Some(format!("kind={kind} collections={}", items.len())));
                Ok(items)
            }
            Err(e) => {
                self.record_activity(&mut st, "library", Some(source_id), &host, "error", None, took, Some(format!("{}: {}", e.code, e.message)));
                drop(st);
                if matches!(e.code.as_str(), "session_expired" | "auth_failed") { if let Some(id) = resolved_account.as_deref() { self.mark_account_status(id, "expired", Some(e.message.clone())); } }
                Err(e)
            }
        }
    }

    /// Read tracks inside one playlist/album previously listed by `library_collections`.
    pub fn library_collection_tracks(&self, source_id: &str, account_id: Option<&str>, kind: &str, collection_id: &str) -> SourceResult<SourceCollection> {
        let adapter = self.adapter(source_id).ok_or_else(|| SourceError::not_found(format!("source `{source_id}` does not exist")))?;
        if adapter.auth_mode() == AuthMode::None { return Err(SourceError::unsupported(format!("source `{source_id}` is anonymous and has no user library to read"))); }
        let (cfg, online) = { let st = self.state.lock().unwrap(); (st.config.clone(), Self::effective_online(&st)) };
        if !online { return Err(SourceError::offline_mode()); }
        let (resolved_account, secret) = self.resolve_secret(source_id, account_id)?;
        let host = self.host_for(adapter.as_ref(), resolved_account.as_deref());
        let started = Instant::now();
        let cancel = AtomicBool::new(false);
        let ctx = CallCtx { transport: self.transport.as_ref(), timeout_ms: cfg.request_timeout_ms, cancel: &cancel, now_ms: now_ms() };
        let result = adapter.library_collection_tracks(&ctx, secret.as_ref(), kind, collection_id);
        let took = started.elapsed().as_secs_f64() * 1000.0;
        let mut st = self.state.lock().unwrap();
        match result {
            Ok(c) => {
                for t in &c.tracks { if let Some(cref) = &t.cover_ref { st.covers.insert(cref.clone(), source_id.to_string(), now_ms()); } }
                self.record_activity(&mut st, "library", Some(source_id), &host, "ok", None, took, Some(format!("kind={kind} tracks={}", c.tracks.len())));
                Ok(c)
            }
            Err(e) => {
                self.record_activity(&mut st, "library", Some(source_id), &host, "error", None, took, Some(format!("{}: {}", e.code, e.message)));
                drop(st);
                if matches!(e.code.as_str(), "session_expired" | "auth_failed") { if let Some(id) = resolved_account.as_deref() { self.mark_account_status(id, "expired", Some(e.message.clone())); } }
                Err(e)
            }
        }
    }

    pub fn fetch_cover(&self, source_id: &str, account_id: Option<&str>, cover_ref: &str) -> SourceResult<ResolvedCover> {
        let adapter = self.adapter(source_id).ok_or_else(|| SourceError::not_found(format!("source `{source_id}` does not exist")))?;
        if !adapter.info().capabilities.cover { return Err(SourceError::unsupported(format!("source `{source_id}` does not provide artwork"))); }
        let (cfg, online) = { let st = self.state.lock().unwrap(); (st.config.clone(), Self::effective_online(&st)) };
        if !online { return Err(SourceError::offline_mode()); }
        let now = now_ms();
        // Public URL references are only honoured when they were emitted by this hub for the same source.
        if adapter.auth_mode() == AuthMode::None {
            let mut st = self.state.lock().unwrap();
            let recorded = st.covers.get_entry(cover_ref, now).map(|(v, _)| v);
            drop(st);
            if recorded.as_deref() != Some(source_id) { return Err(SourceError::invalid("unknown artwork reference; run a search for this source first")); }
        }
        let started = Instant::now();
        let host = if cover_ref.starts_with("https://") { host_of(cover_ref) } else { self.host_for(adapter.as_ref(), account_id) };
        let secret = match self.resolve_secret(source_id, account_id) { Ok((_, s)) => s, Err(e) => { let mut st = self.state.lock().unwrap(); self.record_activity(&mut st, "cover", Some(source_id), &host, "error", None, 0.0, Some(e.message.clone())); return Err(e); } };
        let cancel = AtomicBool::new(false);
        let ctx = CallCtx { transport: self.transport.as_ref(), timeout_ms: cfg.request_timeout_ms, cancel: &cancel, now_ms: now };
        let result = adapter.fetch_cover(&ctx, secret.as_ref(), cover_ref);
        let took = started.elapsed().as_secs_f64() * 1000.0;
        let mut st = self.state.lock().unwrap();
        match result {
            Ok(c) => { self.record_activity(&mut st, "cover", Some(source_id), &host, "ok", Some(c.bytes.len() as u64), took, None); Ok(c) }
            Err(e) => { self.record_activity(&mut st, "cover", Some(source_id), &host, "error", None, took, Some(format!("{}: {}", e.code, e.message))); Err(e) }
        }
    }

    pub fn fetch_lyrics(&self, title: &str, artist: &str, album: Option<&str>, duration_ms: Option<u64>) -> SourceResult<OnlineLyrics> {
        let (cfg, online) = { let st = self.state.lock().unwrap(); (st.config.clone(), Self::effective_online(&st)) };
        if !online { let mut st = self.state.lock().unwrap(); self.record_activity(&mut st, "lyrics", Some("lrclib"), "lrclib.net", "blocked", None, 0.0, Some("offline_mode".into())); return Err(SourceError::offline_mode()); }
        let started = Instant::now();
        let cancel = AtomicBool::new(false);
        let result = lyrics::search_online(self.transport.as_ref(), cfg.request_timeout_ms, &cancel, now_ms(), title, artist, album, duration_ms);
        let took = started.elapsed().as_secs_f64() * 1000.0;
        let mut st = self.state.lock().unwrap();
        match result {
            Ok(l) => { self.record_activity(&mut st, "lyrics", Some("lrclib"), "lrclib.net", "ok", None, took, Some(format!("found={} synced={}", l.found, l.synced))); Ok(l) }
            Err(e) => { self.record_activity(&mut st, "lyrics", Some("lrclib"), "lrclib.net", "error", None, took, Some(format!("{}: {}", e.code, e.message))); Err(e) }
        }
    }

    // ------------------------------------------------------------ remote audio cache
    pub fn audio_cache_stats(&self) -> AudioCacheStats {
        let st = self.state.lock().unwrap();
        let bytes = st.audio_cache.values().map(|e| e.size).sum();
        AudioCacheStats { files: st.audio_cache.len(), bytes, max_bytes: st.config.remote_cache_max_mb.saturating_mul(1024 * 1024), hits: st.audio_hits, misses: st.audio_misses, evictions: st.audio_evictions, dir: self.audio_dir.to_string_lossy().to_string() }
    }

    pub fn clear_audio_cache(&self) -> Value {
        let mut st = self.state.lock().unwrap();
        let mut removed = 0u32; let mut freed = 0u64; let mut busy = 0u32;
        let keys: Vec<String> = st.audio_cache.keys().cloned().collect();
        for k in keys {
            let p = self.audio_dir.join(format!("{k}.audio"));
            match std::fs::remove_file(&p) {
                Ok(()) => { removed += 1; freed += st.audio_cache.get(&k).map(|e| e.size).unwrap_or(0); st.audio_cache.remove(&k); }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => { st.audio_cache.remove(&k); }
                Err(_) => busy += 1, // likely the file currently being played
            }
        }
        json!({"removedFiles": removed, "freedBytes": freed, "inUseSkipped": busy})
    }

    fn prune_audio_cache(st: &mut HubState, dir: &Path, max_bytes: u64, protect: Option<&str>) {
        let mut total: u64 = st.audio_cache.values().map(|e| e.size).sum();
        if total <= max_bytes { return; }
        let mut entries: Vec<(String, i64)> = st.audio_cache.iter().filter(|(k, _)| Some(k.as_str()) != protect).map(|(k, e)| (k.clone(), e.last_used_ms)).collect();
        entries.sort_by_key(|(_, t)| *t); // oldest first
        for (key, _) in entries {
            if total <= max_bytes { break; }
            let path = dir.join(format!("{key}.audio"));
            let _ = std::fs::remove_file(&path);
            if !path.exists() {
                if let Some(e) = st.audio_cache.remove(&key) { total = total.saturating_sub(e.size); st.audio_evictions += 1; }
            }
        }
    }

    /// Resolve a fresh stream URL and download the audio into the bounded app cache.
    /// If the upstream rejects a URL as expired/forbidden (or the transfer fails
    /// before completing), the adapter is asked for a new URL and the download is
    /// retried automatically (at most 2 refreshes). Secrets never leave this module.
    pub fn fetch_audio(&self, source_id: &str, account_id: Option<&str>, source_track_id: &str, format_hint: Option<&str>) -> SourceResult<CachedAudio> {
        let adapter = self.adapter(source_id).ok_or_else(|| SourceError::not_found(format!("source `{source_id}` does not exist")))?;
        if !adapter.info().capabilities.stream { return Err(SourceError::unsupported(format!("source `{source_id}` does not support audio streaming"))); }
        if source_track_id.is_empty() || source_track_id.len() > 512 { return Err(SourceError::invalid("invalid remote track reference")); }
        let (cfg, online) = { let st = self.state.lock().unwrap(); (st.config.clone(), Self::effective_online(&st)) };
        if !online {
            let mut st = self.state.lock().unwrap();
            let host = self.host_for(adapter.as_ref(), account_id);
            self.record_activity(&mut st, "streamResolve", Some(source_id), &host, "blocked", None, 0.0, Some("offline_mode".into()));
            return Err(SourceError::offline_mode());
        }
        let now = now_ms();
        let (resolved_account, secret) = self.resolve_secret(source_id, account_id)?;
        let cache_name = format!("{}_{}", source_id, &sha256_hex(format!("{}\u{1f}{}\u{1f}{}", resolved_account.as_deref().unwrap_or("-"), source_track_id, format_hint.unwrap_or("")))[..24]);
        let final_path = self.audio_dir.join(format!("{cache_name}.audio"));
        {
            let mut st = self.state.lock().unwrap();
            if final_path.exists() {
                let size = std::fs::metadata(&final_path).map(|m| m.len()).unwrap_or(0);
                if size > 0 {
                    st.audio_hits += 1;
                    st.audio_cache.insert(cache_name.clone(), AudioEntry { size, last_used_ms: now });
                    return Ok(CachedAudio { path: final_path, bytes: size, stream_kind: if adapter.info().capabilities.stream_kind == "previewOnly" { "preview".into() } else { "full".into() }, format_hint: format_hint.map(str::to_string), refreshed: false, cached: true });
                }
            }
        }
        let started = Instant::now();
        let mut last_err: Option<SourceError> = None;
        let mut refreshes = 0u32;
        const MAX_REFRESHES: u32 = 2;
        let mut attempt = 0u32;
        loop {
            attempt += 1;
            let cancel = AtomicBool::new(false);
            let ctx = CallCtx { transport: self.transport.as_ref(), timeout_ms: cfg.request_timeout_ms, cancel: &cancel, now_ms: now_ms() };
            let resolved = match adapter.resolve_stream(&ctx, secret.as_ref(), source_track_id, format_hint) {
                Ok(r) => r,
                Err(e) => {
                    let mut st = self.state.lock().unwrap();
                    let host = self.host_for(adapter.as_ref(), account_id);
                    self.record_activity(&mut st, "streamResolve", Some(source_id), &host, "error", None, started.elapsed().as_secs_f64() * 1000.0, Some(format!("{}: {}", e.code, e.message)));
                    return Err(e);
                }
            };
            let host = host_of(&resolved.url);
            let stream_kind = resolved.kind.clone();
            let fmt = resolved.format_hint.clone().or_else(|| format_hint.map(str::to_string));
            let mut req = HttpRequest::get(&resolved.url, cfg.request_timeout_ms.max(8_000), MAX_AUDIO_BYTES);
            for (k, v) in &resolved.headers { req = req.header(k, v); }
            let outcome = self.transport.execute(&req);
            match outcome {
                Ok(resp) if (200..300).contains(&resp.status) && !resp.body.is_empty() => {
                    let ct = resp.header("content-type").unwrap_or("").split(';').next().unwrap_or("").trim().to_ascii_lowercase();
                    let looks_audio = ct.starts_with("audio/") || ct == "application/octet-stream" || ct.is_empty() || ct == "binary/octet-stream";
                    if !looks_audio || resp.body.starts_with(b"<!DOCTYPE") || resp.body.starts_with(b"<html") {
                        last_err = Some(SourceError::new("upstream_error", format!("upstream returned non-audio content (content-type `{ct}`)"), false));
                        break;
                    }
                    let tmp = self.audio_dir.join(format!(".{cache_name}.{}.{}.tmp", std::process::id(), attempt));
                    let write = (|| -> std::io::Result<()> { use std::io::Write; let mut f = std::fs::File::create(&tmp)?; f.write_all(&resp.body)?; f.sync_all()?; Ok(()) })();
                    if let Err(e) = write { let _ = std::fs::remove_file(&tmp); return Err(SourceError::storage(format!("cannot write audio cache file: {}", e.kind()))); }
                    if final_path.exists() { let _ = std::fs::remove_file(&final_path); }
                    if let Err(e) = std::fs::rename(&tmp, &final_path) { let _ = std::fs::remove_file(&tmp); return Err(SourceError::storage(format!("cannot commit audio cache file: {}", e.kind()))); }
                    let size = resp.body.len() as u64;
                    let took = started.elapsed().as_secs_f64() * 1000.0;
                    let mut st = self.state.lock().unwrap();
                    let max_bytes = st.config.remote_cache_max_mb.saturating_mul(1024 * 1024);
                    st.audio_misses += 1;
                    st.audio_cache.insert(cache_name.clone(), AudioEntry { size, last_used_ms: now });
                    Self::prune_audio_cache(&mut st, &self.audio_dir, max_bytes, Some(&cache_name));
                    self.record_activity(&mut st, "streamDownload", Some(source_id), if host.is_empty() { "upstream" } else { &host }, "ok", Some(size), took, Some(format!("attempt={attempt} refreshed={} kind={stream_kind}", refreshes > 0)));
                    return Ok(CachedAudio { path: final_path, bytes: size, stream_kind, format_hint: fmt, refreshed: refreshes > 0, cached: false });
                }
                Ok(resp) => {
                    last_err = Some(SourceError::upstream(resp.status, format!("upstream returned HTTP {} with no audio", resp.status)));
                }
                Err(he) => {
                    last_err = Some(if matches!(he.status, Some(401 | 403 | 404 | 410)) {
                        // A signed/derived CDN URL was rejected: the address may have expired.
                        // Ask the adapter for a fresh one (bounded refresh loop below).
                        let mut e = SourceError::url_expired(format!("stream address rejected with HTTP {}", he.status.unwrap_or(0)));
                        e.upstream_status = he.status;
                        e
                    } else { he.to_source_error() });
                }
            }
            // Classify the failure. Auth rejection / not found / transport failure of a
            // signed URL may mean the resolved address expired → ask for a fresh one.
            let err = last_err.clone().unwrap();
            let expired_like = matches!(err.code.as_str(), "stream_url_expired" | "not_found") || (err.code == "upstream_error" && matches!(err.upstream_status, Some(401 | 403 | 404 | 410))) || matches!(err.code.as_str(), "network_error" | "timeout");
            let mut st = self.state.lock().unwrap();
            let host2 = if host.is_empty() { self.host_for(adapter.as_ref(), account_id) } else { host.clone() };
            if expired_like && refreshes < MAX_REFRESHES {
                refreshes += 1;
                self.record_activity(&mut st, "streamDownload", Some(source_id), &host2, "error", None, started.elapsed().as_secs_f64() * 1000.0, Some(format!("attempt {attempt} failed ({}); refreshing stream URL ({refreshes}/{MAX_REFRESHES})", err.code)));
                drop(st);
                continue;
            }
            self.record_activity(&mut st, "streamDownload", Some(source_id), &host2, "error", None, started.elapsed().as_secs_f64() * 1000.0, Some(format!("attempt {attempt} failed: {}: {}", err.code, err.message)));
            return Err(SourceError { code: if expired_like { "stream_url_expired".into() } else { err.code.clone() }, message: format!("audio download failed after {attempt} attempt(s): {}", err.message), retryable: err.retryable, retry_after_ms: err.retry_after_ms, upstream_status: err.upstream_status });
        }
        // Non-audio body / non-retryable failure path.
        let err = last_err.unwrap_or_else(|| SourceError::new("upstream_error", "audio download failed", false));
        let host = self.host_for(adapter.as_ref(), account_id);
        let mut st = self.state.lock().unwrap();
        self.record_activity(&mut st, "streamDownload", Some(source_id), &host, "error", None, started.elapsed().as_secs_f64() * 1000.0, Some(format!("{}: {}", err.code, err.message)));
        Err(err)
    }

    pub fn cache_stats(&self) -> CacheStats {
        let st = self.state.lock().unwrap();
        let mut s = st.cache.stats();
        s.ttl_ms = st.config.cache_ttl_ms;
        s.capacity = st.config.cache_max_entries;
        s
    }
    pub fn clear_search_cache(&self) -> Value {
        let mut st = self.state.lock().unwrap();
        let before = st.cache.len();
        st.cache.clear();
        json!({"cleared": before, "entries": st.cache.len()})
    }
    pub fn activity(&self, limit: usize) -> Vec<ActivityEntry> {
        let st = self.state.lock().unwrap();
        st.activity.iter().take(limit.clamp(1, ACTIVITY_CAP)).cloned().collect()
    }
    pub fn clear_activity(&self) -> usize {
        let mut st = self.state.lock().unwrap();
        let n = st.activity.len(); st.activity.clear(); n
    }

    // ------------------------------------------------------------ generic OAuth helper (no live provider enabled)
    /// Run a single OAuth refresh for vault-stored tokens (generic engine). Not wired to any commercial provider this round.
    pub fn oauth_ensure_fresh(&self, source_id: &str, account_id: &str, client: &oauth::OAuthClientConfig, now: i64) -> SourceResult<Value> {
        let material = self.vault.load(source_id, account_id)?.ok_or_else(|| SourceError::new("session_expired", "no OAuth token set stored for this account", false))?;
        let SecretMaterial::OAuthTokens { access_token, refresh_token, expires_at_ms, token_endpoint, client_id, .. } = material else { return Err(SourceError::invalid("stored credential is not an OAuth token set")); };
        let mut tokens = oauth::TokenSet { access_token, refresh_token, expires_at_ms, token_type: "Bearer".into() };
        let _ = (token_endpoint, client_id);
        let refreshed = oauth::ensure_fresh(&mut tokens, client, self.transport.as_ref(), 8_000, now)?;
        if refreshed {
            self.vault.store(source_id, account_id, &SecretMaterial::OAuthTokens { access_token: tokens.access_token.clone(), refresh_token: tokens.refresh_token.clone(), expires_at_ms: tokens.expires_at_ms, token_endpoint: client.token_endpoint.clone(), client_id: client.client_id.clone(), extra: None })?;
        }
        Ok(json!({"refreshed": refreshed, "expiresAtMs": tokens.expires_at_ms}))
    }
}
