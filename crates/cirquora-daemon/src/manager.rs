//! The endpoint pool **Manager**: owns storage, the shared Tor client, and one proxy listener +
//! health supervisor + metrics entry per endpoint.
//!
//! Locking discipline (no lock is ever held across an `.await` unless stated):
//! * `cfg_lock` (async) serialises *configuration mutations* (storage write + catalog update).
//! * `Endpoint::op` (async) serialises *user operations* on one endpoint.
//! * `cat`, `runtime` (std) guard in-memory maps and are held only for short, sync sections.

use crate::endpoint::{
    clone_err, lock, Acct, Endpoint, EndpointController, EngineProber, GuardedEngine,
};
use crate::geoip::{GeoEngine, GeoEnv, GeoipConfig};
use crate::pool::ExitPool;
use crate::ports;
use crate::rotation::{spawn_rotation_scheduler, RotationTuning};
use crate::stats::StatsFeed;
use cirquora_core::validate::validate_proxy;
use cirquora_core::{
    resolve, ActivityEvent, AppSettings, CirquoraError, CountryCode, EffectiveSettings, EngineKind,
    EngineState, GeoPolicy, GeoProfile, GroupConfig, GroupId, HealthState, LogLevel, ProfileId,
    ProxyConfig, ProxyId, ProxyStatus, Result, SystemStatus,
};
use cirquora_engine::{IsolationKey, TorEngine};
use cirquora_health::{
    HealthSupervisor, IntervalConfig, PassiveConfig, StateChange, SupervisorConfig,
};
use cirquora_ipc::{
    ActivityQueryParams, ConflictDto, CountryDto, EffectiveDto, EndpointRateDto, EngineStatusDto,
    Event, ExportResult, GlobalStatsDto, ImportResult, OverviewDto, ProfileFormat, ProxyView,
    StatusBatchDto, VersionInfo, PROTOCOL_VERSION,
};
use cirquora_metrics::{
    redact, spawn_publisher, ActivityFilter, ActivityLog, MetricsRegistry, PublisherConfig,
    StatusBatch,
};
use cirquora_proxy::{ConnLimits, ProxyServer};
use cirquora_storage::{ImportMode, ImportOptions, Storage};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, Mutex as AsyncMutex, Semaphore};
use tokio::task::{JoinHandle, JoinSet};
use tokio_util::sync::CancellationToken;

/// Resolves a `secret_ref` (keychain entry name) to the secret. The secret itself never lives
/// in configs, exports, logs or IPC.
pub trait SecretResolver: Send + Sync + 'static {
    fn resolve(&self, secret_ref: &str) -> Option<String>;
}

/// Default resolver: environment variable `CIRQUORA_SECRET_<REF>` (non-alphanumerics -> `_`,
/// upper-cased). OS keychain integration plugs in by implementing [`SecretResolver`].
pub struct EnvSecrets;
impl SecretResolver for EnvSecrets {
    fn resolve(&self, secret_ref: &str) -> Option<String> {
        let k: String = secret_ref
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_uppercase()
                } else {
                    '_'
                }
            })
            .collect();
        std::env::var(format!("CIRQUORA_SECRET_{k}"))
            .ok()
            .filter(|v| !v.is_empty())
    }
}

#[derive(Clone)]
pub struct ManagerConfig {
    pub db_path: PathBuf,
    pub engine: Arc<dyn TorEngine>,
    /// Override of the supervisor tuning (tests). `recovery` is always taken from the
    /// effective endpoint settings.
    pub supervisor: Option<SupervisorConfig>,
    pub publisher: PublisherConfig,
    /// How often proxy counters / health facts are folded into the metrics registry.
    pub sample_interval: Duration,
    /// Deadline for bootstrapping the Tor client.
    pub engine_start_timeout: Duration,
    /// After a failed (non user-initiated) engine start, others fail fast for this long.
    pub engine_retry_cooldown: Duration,
    /// How long a stopping endpoint lets live connections drain.
    pub proxy_shutdown_grace: Duration,
    /// Deadline of each graceful-shutdown phase.
    pub shutdown_deadline: Duration,
    /// Overall bound of crash recovery (`recover`).
    pub recovery_deadline: Duration,
    pub secrets: Arc<dyn SecretResolver>,
    /// Exit-IP rotation / uniqueness convergence tuning.
    pub rotation: RotationTuning,
    /// Descriptor limit in effect (see [`crate::fdlimit`]). When set, settings whose
    /// `limits.max_endpoints` cannot fit are rejected. `None` = unchecked.
    pub fd_limit: Option<crate::fdlimit::NofileLimit>,
    /// Backoff (initial, max) of the automatic engine restart after the Tor client died
    /// (`EngineState::Failed`) while endpoints are serving.
    pub engine_restart_backoff: (Duration, Duration),
    /// Local GeoIP database (docs/design-notes.md): location of the files and whether the updater runs.
    pub geoip: GeoipConfig,
    /// Statistics recorder tuning (flush cadence, queue size, row caps); see `cirquora-stats`.
    pub stats: cirquora_stats::StatsConfig,
    /// Minimum gap between two traffic hand-overs of one endpoint to the statistics recorder.
    pub stats_traffic_interval: Duration,
    /// `stats_updated` events are emitted at most this often (and only when something was recorded).
    pub stats_event_interval: Duration,
    /// Whole-system mode wiring (helper socket, TUN source, test overrides); see [`crate::SystemOptions`].
    pub system: crate::SystemOptions,
}

impl ManagerConfig {
    pub fn new(db_path: impl Into<PathBuf>, engine: Arc<dyn TorEngine>) -> Self {
        let db_path: PathBuf = db_path.into();
        let geoip = GeoipConfig::for_db(&db_path);
        Self {
            db_path,
            engine,
            supervisor: None,
            publisher: PublisherConfig::default(),
            sample_interval: Duration::from_millis(250),
            engine_start_timeout: Duration::from_secs(180),
            engine_retry_cooldown: Duration::from_secs(5),
            proxy_shutdown_grace: Duration::from_secs(3),
            shutdown_deadline: Duration::from_secs(15),
            recovery_deadline: Duration::from_secs(300),
            secrets: Arc::new(EnvSecrets),
            rotation: RotationTuning::default(),
            fd_limit: None,
            engine_restart_backoff: (Duration::from_secs(2), Duration::from_secs(60)),
            geoip,
            stats: cirquora_stats::StatsConfig::default(),
            stats_traffic_interval: Duration::from_secs(1),
            stats_event_interval: Duration::from_secs(5),
            system: crate::SystemOptions::default(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecoveryOutcome {
    pub attempted: usize,
    pub started: usize,
    pub failed: Vec<(ProxyId, String)>,
}

#[derive(Default)]
pub(crate) struct Catalog {
    pub proxies: HashMap<ProxyId, ProxyConfig>,
    pub groups: HashMap<GroupId, GroupConfig>,
    pub settings: AppSettings,
}

pub(crate) struct Inner {
    pub cfg: ManagerConfig,
    pub storage: Storage,
    pub engine: Arc<dyn TorEngine>,
    /// Local GeoIP database handle + its self-updating service (docs/design-notes.md).
    pub geo: cirquora_geo::GeoService,
    pub registry: Arc<MetricsRegistry>,
    /// Statistics writer/reader (settings, flush, shutdown) and the recorder every source feeds.
    pub stats: Arc<cirquora_stats::Stats>,
    pub feed: StatsFeed,
    /// Whole-system mode (None when disabled or not compiled in).
    #[allow(dead_code)]
    pub system: Option<Arc<crate::system::SystemHost>>,
    pub activity: Arc<ActivityLog>,
    pub events: broadcast::Sender<Event>,
    pub cat: RwLock<Catalog>,
    pub cfg_lock: AsyncMutex<()>,
    pub runtime: Mutex<HashMap<ProxyId, Arc<Endpoint>>>,
    /// Measured exit IPs of serving endpoints (`exit IP -> endpoints`), see `pool.rs`.
    pub pool: Mutex<ExitPool>,
    /// Global bound on concurrent rotate+probe operations.
    pub rotate_sem: Arc<Semaphore>,
    pub start_sem: Arc<Semaphore>,
    pub conn_global: Arc<Semaphore>,
    pub hs: HealthSupervisor,
    pub engine_lock: AsyncMutex<()>,
    pub engine_user_stopped: AtomicBool,
    pub engine_restarting: AtomicBool,
    pub engine_failure: Mutex<Option<(Instant, CirquoraError)>>,
    pub shutting_down: AtomicBool,
    pub cancel: CancellationToken,
    pub sup_cancel: CancellationToken,
    pub act_tx: mpsc::Sender<ActivityEvent>,
    pub global_rates: Mutex<GlobalStatsDto>,
    pub tasks: Mutex<Vec<JoinHandle<()>>>,
    pub writer: Mutex<Option<JoinHandle<()>>>,
    pub started_at: Instant,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.sup_cancel.cancel();
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn state_name(s: HealthState) -> String {
    serde_json::to_value(s)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// Cheap to clone handle to the endpoint pool.
#[derive(Clone)]
pub struct Manager {
    pub(crate) inner: Arc<Inner>,
}

impl Manager {
    /// Open storage (with corruption recovery), load configuration and start the background
    /// machinery. Does **not** start the Tor client or any endpoint; see [`Manager::recover`].
    pub async fn open(cfg: ManagerConfig) -> Result<Manager> {
        let storage = Storage::open(&cfg.db_path).await?;
        let settings = storage.settings().await?;
        let groups = storage.list_groups().await?;
        let proxies = storage.list_proxies().await?;
        let lim = settings.limits.clone();

        let registry = Arc::new(MetricsRegistry::new());
        for p in &proxies {
            registry.register(&p.id);
        }
        let activity = Arc::new(ActivityLog::new(
            (lim.log_retention_rows as usize).clamp(100, 100_000),
        ));
        let cap = lim.event_queue_capacity as usize;
        let (events, _) = broadcast::channel(cap.max(16));
        let cancel = CancellationToken::new();
        let sup_cancel = CancellationToken::new();
        let (hs, hs_rx) = HealthSupervisor::new(
            lim.max_parallel_health_checks as usize,
            cap,
            sup_cancel.clone(),
        );
        let (act_tx, act_rx) = mpsc::channel::<ActivityEvent>(1024);

        // Local GeoIP database: load what is on disk (a missing or damaged database is not an
        // error; the updater fetches it), and enrich every probed exit from it.
        let geo_dir = cfg.geoip.dir.clone();
        let geo_db = tokio::task::spawn_blocking(move || cirquora_geo::GeoDb::load_dir(&geo_dir))
            .await
            .unwrap_or_default();
        let geo = cirquora_geo::GeoService::new(
            cfg.geoip.dir.clone(),
            geo_db.clone(),
            cfg.geoip.service.clone(),
        );

        let stats = Arc::new(cirquora_stats::Stats::start(
            storage.clone(),
            settings.stats.clone(),
            cfg.stats.clone(),
        ));
        let feed = StatsFeed::new(stats.recorder());
        let engine = GeoEngine::wrap(cfg.engine.clone(), geo_db);
        #[cfg(feature = "system")]
        let system = match crate::system::build_host(
            &cfg.system,
            &cfg.db_path,
            &settings,
            engine.clone(),
            feed.clone(),
            events.clone(),
        ) {
            Ok(h) => h,
            Err(e) => {
                tracing::error!(error = %e, "whole-system mode is disabled: invalid configuration");
                None
            }
        };
        #[cfg(not(feature = "system"))]
        let system = None;
        let inner = Arc::new(Inner {
            stats,
            feed,
            system,
            engine,
            geo: geo.clone(),
            storage,
            registry: registry.clone(),
            activity,
            events,
            cat: RwLock::new(Catalog {
                proxies: proxies.into_iter().map(|p| (p.id.clone(), p)).collect(),
                groups: groups.into_iter().map(|g| (g.id.clone(), g)).collect(),
                settings,
            }),
            cfg_lock: AsyncMutex::new(()),
            runtime: Mutex::new(HashMap::new()),
            pool: Mutex::new(ExitPool::new()),
            rotate_sem: Arc::new(Semaphore::new(cfg.rotation.max_parallel.max(1))),
            start_sem: Arc::new(Semaphore::new(lim.max_parallel_starts.max(1) as usize)),
            conn_global: Arc::new(Semaphore::new(
                (lim.max_connections_total as usize).min(Semaphore::MAX_PERMITS),
            )),
            hs,
            engine_lock: AsyncMutex::new(()),
            engine_user_stopped: AtomicBool::new(false),
            engine_restarting: AtomicBool::new(false),
            engine_failure: Mutex::new(None),
            shutting_down: AtomicBool::new(false),
            cancel: cancel.clone(),
            sup_cancel,
            act_tx,
            global_rates: Mutex::new(GlobalStatsDto::default()),
            tasks: Mutex::new(Vec::new()),
            writer: Mutex::new(None),
            started_at: Instant::now(),
            cfg,
        });

        // Seed the in-memory activity log from storage (oldest first).
        if let Ok(mut rows) = inner
            .storage
            .query_activity(&cirquora_storage::ActivityQuery {
                limit: 500,
                ..Default::default()
            })
            .await
        {
            rows.reverse();
            for r in rows {
                inner.activity.push(r.event);
            }
        }

        let weak = Arc::downgrade(&inner);
        let mut tasks = Vec::new();
        spawn_activity_writer(inner.storage.clone(), act_rx, cancel.clone(), &inner);
        tasks.push(spawn_sampler(weak.clone(), cancel.clone()));
        tasks.push(spawn_health_events(weak.clone(), hs_rx, cancel.clone()));
        tasks.push(spawn_engine_watch(weak.clone(), cancel.clone()));
        tasks.push(spawn_rotation_scheduler(weak.clone(), cancel.clone()));
        if inner.cfg.geoip.updates {
            tasks.push(geo.spawn(
                Arc::new(GeoEnv {
                    inner: weak.clone(),
                }),
                cancel.clone(),
            ));
        }
        tasks.push(spawn_stats_events(weak.clone(), cancel.clone()));
        tasks.push(spawn_status_forwarder(
            weak,
            registry,
            inner.cfg.publisher.clone(),
            cancel,
        ));
        *lock(&inner.tasks) = tasks;

        let rep = inner.storage.recovery_report();
        if let Some(p) = &rep.corrupt_db_moved_to {
            inner.log(
                LogLevel::Error,
                "storage",
                None,
                format!(
                    "database was corrupt ({}); moved to {} and started with an empty database",
                    rep.corruption_reason.clone().unwrap_or_default(),
                    p.display()
                ),
            );
        }
        if let (Some(a), Some(b)) = (rep.upgraded_from, rep.upgraded_to) {
            inner.log(
                LogLevel::Info,
                "storage",
                None,
                format!("database upgraded v{a} -> v{b} (backup kept)"),
            );
        }
        let n = lock_read(&inner.cat).proxies.len();
        inner.log(
            LogLevel::Info,
            "manager",
            None,
            format!(
                "manager opened: {n} endpoint(s), engine {:?}",
                inner.engine.kind()
            ),
        );
        Ok(Manager { inner })
    }

    // ------------------------------------------------------------------ misc

    /// Event stream (status batches, engine, activity, config changes).
    pub fn events(&self) -> broadcast::Receiver<Event> {
        self.inner.events.subscribe()
    }

    pub fn engine_kind(&self) -> EngineKind {
        self.inner.engine.kind()
    }

    /// Status of the local GeoIP database (docs/design-notes.md).
    pub fn geoip_status(&self) -> cirquora_core::GeoipStatus {
        self.inner.geo.status()
    }

    /// Ask the updater to check for a newer GeoIP database now. Returns the current status
    /// immediately; progress is published as `geoip_status` events.
    pub fn geoip_check_now(&self) -> cirquora_core::GeoipStatus {
        self.inner.geo.check_now();
        self.inner.geo.status()
    }

    /// The local GeoIP database handle (cheap to clone, hot-swapped on update).
    pub fn geoip_db(&self) -> cirquora_geo::GeoDb {
        self.inner.geo.db()
    }

    pub fn storage(&self) -> &Storage {
        &self.inner.storage
    }

    pub fn is_shutting_down(&self) -> bool {
        self.inner.shutting_down.load(SeqCst)
    }

    pub fn version_info(&self) -> VersionInfo {
        VersionInfo {
            protocol_version: PROTOCOL_VERSION,
            daemon_version: env!("CARGO_PKG_VERSION").to_string(),
            engine_kind: self.inner.engine.kind(),
            target: format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS),
        }
    }

    /// Re-start `auto_start` endpoints (crash/boot recovery). Bounded by
    /// `recovery_deadline`; failures are reported, never fatal.
    pub async fn recover(&self) -> RecoveryOutcome {
        let ids: Vec<ProxyId> = {
            let c = lock_read(&self.inner.cat);
            let mut v: Vec<_> = c.proxies.values().filter(|p| p.auto_start).collect();
            v.sort_by(|a, b| a.name.cmp(&b.name));
            v.into_iter().map(|p| p.id.clone()).collect()
        };
        let mut out = RecoveryOutcome {
            attempted: ids.len(),
            ..Default::default()
        };
        if ids.is_empty() {
            return out;
        }
        self.inner.log(
            LogLevel::Info,
            "manager",
            None,
            format!("recovering {} auto-start endpoint(s)", ids.len()),
        );
        let res =
            tokio::time::timeout(self.inner.cfg.recovery_deadline, self.start_many(&ids)).await;
        match res {
            Ok(results) => {
                for (id, r) in results {
                    match r {
                        Ok(_) => out.started += 1,
                        Err(e) => out.failed.push((id, e.to_string())),
                    }
                }
            }
            Err(_) => {
                out.failed
                    .push((ProxyId::from(""), "recovery deadline exceeded".into()));
            }
        }
        self.inner.log(
            LogLevel::Info,
            "manager",
            None,
            format!(
                "recovery finished: {} started, {} failed",
                out.started,
                out.failed.len()
            ),
        );
        out
    }

    // ------------------------------------------------------------------ engine

    pub fn engine_status(&self) -> EngineStatusDto {
        EngineStatusDto {
            kind: self.inner.engine.kind(),
            state: self.inner.engine.state().borrow().clone(),
        }
    }

    pub async fn engine_start(&self) -> Result<EngineStatusDto> {
        self.inner.ensure_engine(true).await?;
        Ok(self.engine_status())
    }

    /// Stops every endpoint, then the Tor client. Endpoints are not restarted automatically
    /// until the engine is started again (`engine_start` / `start_proxy`).
    pub async fn engine_stop(&self) -> Result<EngineStatusDto> {
        // Whole-system mode depends on the Tor client: stopping it would only block the network (and the
        // controller restarts it). Disconnect first.
        if self.inner.system_active() {
            return Err(CirquoraError::Engine(
                "whole-system mode is connected: disconnect it (cirquora system disconnect) before stopping the Tor client".into(),
            ));
        }
        self.inner.engine_user_stopped.store(true, SeqCst);
        let d = self.inner.cfg.shutdown_deadline;
        self.inner.stop_all_endpoints(d).await;
        let _g = self.inner.engine_lock.lock().await;
        tokio::time::timeout(d, self.inner.engine.stop())
            .await
            .map_err(|_| CirquoraError::Timeout("engine stop".into()))??;
        self.inner
            .log(LogLevel::Info, "engine", None, "engine stopped by user");
        Ok(self.engine_status())
    }

    // ------------------------------------------------------------------ overview / views

    pub fn overview(&self) -> OverviewDto {
        let inner = &self.inner;
        {
            let rt = lock(&inner.runtime);
            for ep in rt.values() {
                ep.sync(inner);
            }
        }
        let snap = inner.registry.snapshot();
        let mut by_state: BTreeMap<String, u32> = cirquora_health::ALL_STATES
            .iter()
            .map(|s| (state_name(*s), 0))
            .collect();
        for e in &snap.endpoints {
            *by_state.entry(state_name(e.state)).or_default() += 1;
        }
        let rates = lock(&inner.global_rates).clone();
        OverviewDto {
            engine: self.engine_status(),
            endpoints: snap.global.endpoints,
            by_state,
            serving: snap.global.serving,
            problems: snap.global.problems,
            active_connections: snap.global.active_connections,
            bytes_in: snap.global.bytes_in,
            bytes_out: snap.global.bytes_out,
            in_bps: rates.in_bps,
            out_bps: rates.out_bps,
        }
    }

    fn effective_dto(&self, p: &ProxyConfig) -> EffectiveDto {
        let e = self.inner.effective(p);
        EffectiveDto {
            geo: e.geo,
            recovery: e.recovery,
            rotation: e.rotation,
            unique_exit: e.unique_exit,
        }
    }

    fn view_from(&self, p: ProxyConfig, statuses: &HashMap<ProxyId, ProxyStatus>) -> ProxyView {
        let status = statuses
            .get(&p.id)
            .cloned()
            .unwrap_or_else(|| ProxyStatus::stopped(p.id.clone()));
        ProxyView {
            effective: self.effective_dto(&p),
            config: p,
            status,
        }
    }

    fn statuses(&self) -> HashMap<ProxyId, ProxyStatus> {
        let inner = &self.inner;
        {
            let rt = lock(&inner.runtime);
            for ep in rt.values() {
                ep.sync(inner);
            }
        }
        inner
            .registry
            .snapshot()
            .endpoints
            .into_iter()
            .map(|s| (s.id.clone(), s))
            .collect()
    }

    pub async fn list_proxies(&self) -> Result<Vec<ProxyView>> {
        let list = self.inner.storage.list_proxies().await?;
        let st = self.statuses();
        Ok(list.into_iter().map(|p| self.view_from(p, &st)).collect())
    }

    pub fn get_proxy(&self, id: &ProxyId) -> Result<ProxyView> {
        let p = self.inner.proxy_cfg(id)?;
        let st = self.statuses();
        Ok(self.view_from(p, &st))
    }

    // ------------------------------------------------------------------ proxy CRUD

    pub async fn create_proxy(&self, mut cfg: ProxyConfig) -> Result<ProxyView> {
        let inner = &self.inner;
        inner.check_alive()?;
        let _g = inner.cfg_lock.lock().await;
        {
            let c = lock_read(&inner.cat);
            if c.proxies.len() >= c.settings.limits.max_endpoints as usize {
                return Err(CirquoraError::LimitExceeded(format!(
                    "max_endpoints ({}) reached",
                    c.settings.limits.max_endpoints
                )));
            }
            // Default exit-country preference applies to *new* endpoints without any geo policy.
            let group_geo = cfg
                .group
                .as_ref()
                .and_then(|g| c.groups.get(g))
                .and_then(|g| g.defaults.geo.clone());
            if cfg.overrides.geo.is_none() && group_geo.is_none() {
                if let Some(cc) = c.settings.default_exit_country.clone() {
                    cfg.overrides.geo = Some(GeoPolicy {
                        allow: vec![cc],
                        exclude: vec![],
                        strict: false,
                    });
                }
            }
        }
        validate_proxy(&cfg)?;
        inner.storage.create_proxy(&cfg).await?;
        inner.registry.register(&cfg.id);
        lock_write(&inner.cat)
            .proxies
            .insert(cfg.id.clone(), cfg.clone());
        inner.config_changed();
        inner.log(
            LogLevel::Info,
            "config",
            Some(&cfg.id),
            format!("endpoint '{}' created ({})", cfg.name, cfg.endpoint()),
        );
        drop(_g);
        self.get_proxy(&cfg.id)
    }

    pub async fn update_proxy(&self, cfg: ProxyConfig) -> Result<ProxyView> {
        let inner = &self.inner;
        inner.check_alive()?;
        let old = {
            let _g = inner.cfg_lock.lock().await;
            let old = inner.proxy_cfg(&cfg.id)?;
            validate_proxy(&cfg)?;
            inner.storage.update_proxy(&cfg).await?;
            lock_write(&inner.cat)
                .proxies
                .insert(cfg.id.clone(), cfg.clone());
            inner.config_changed();
            old
        };
        inner.log(
            LogLevel::Info,
            "config",
            Some(&cfg.id),
            format!("endpoint '{}' updated", cfg.name),
        );
        let network_changed = old.listen_ip != cfg.listen_ip
            || old.listen_port != cfg.listen_port
            || old.protocol != cfg.protocol
            || old.allow_external != cfg.allow_external
            || old.auth != cfg.auth;
        inner.refresh_geo(&cfg.id);
        inner.reeval_policy(&cfg.id);
        let running = lock(&inner.runtime)
            .get(&cfg.id)
            .map(|e| e.state() != HealthState::Stopped)
            .unwrap_or(false);
        if network_changed && running {
            self.restart_proxy(&cfg.id).await?;
        }
        self.get_proxy(&cfg.id)
    }

    pub async fn delete_proxy(&self, id: &ProxyId) -> Result<()> {
        let inner = &self.inner;
        inner.check_alive()?;
        inner.proxy_cfg(id)?;
        self.stop_proxy(id, true).await?;
        let _g = inner.cfg_lock.lock().await;
        inner.storage.delete_proxy(id).await?;
        let name = lock_write(&inner.cat)
            .proxies
            .remove(id)
            .map(|p| p.name)
            .unwrap_or_default();
        let ep = lock(&inner.runtime).remove(id);
        if let Some(ep) = ep {
            inner.teardown(&ep).await;
            inner.exit_gone(&ep);
        }
        // Drop the engine's per-endpoint tables (isolation token / generation / SOCKS identity).
        inner
            .engine
            .forget_isolation(&IsolationKey(id.to_string()))
            .await;
        inner.registry.remove(id);
        inner.config_changed();
        inner.log(
            LogLevel::Info,
            "config",
            Some(id),
            format!("endpoint '{name}' deleted"),
        );
        Ok(())
    }

    // ------------------------------------------------------------------ lifecycle

    /// Start an endpoint and wait until it is serving (or failed).
    pub async fn start_proxy(&self, id: &ProxyId) -> Result<ProxyView> {
        self.start_proxy_opts(id, true).await
    }

    /// With `wait = false` only the start is requested (state becomes Starting); progress is
    /// observable through status events.
    pub async fn start_proxy_opts(&self, id: &ProxyId, wait: bool) -> Result<ProxyView> {
        self.inner.start_endpoint(id, wait).await?;
        self.get_proxy(id)
    }

    /// Stop an endpoint and wait until its listener is closed. `force` is accepted for API
    /// compatibility: draining is always bounded by `proxy_shutdown_grace`.
    pub async fn stop_proxy(&self, id: &ProxyId, _force: bool) -> Result<ProxyView> {
        self.inner.stop_endpoint(id).await?;
        self.get_proxy(id)
    }

    pub async fn restart_proxy(&self, id: &ProxyId) -> Result<ProxyView> {
        self.inner.stop_endpoint(id).await?;
        self.inner.start_endpoint(id, true).await?;
        self.get_proxy(id)
    }

    /// Start many endpoints concurrently. Actual engine/bind work is bounded by
    /// `limits.max_parallel_starts`.
    pub async fn start_many(&self, ids: &[ProxyId]) -> Vec<(ProxyId, Result<()>)> {
        let mut set = JoinSet::new();
        for id in ids {
            let m = self.clone();
            let id = id.clone();
            set.spawn(async move {
                let r = m.inner.start_endpoint(&id, true).await;
                (id, r)
            });
        }
        let mut out = Vec::with_capacity(ids.len());
        while let Some(r) = set.join_next().await {
            if let Ok(x) = r {
                out.push(x);
            }
        }
        out
    }

    pub async fn stop_many(&self, ids: &[ProxyId]) -> Vec<(ProxyId, Result<()>)> {
        let mut set = JoinSet::new();
        for id in ids {
            let m = self.clone();
            let id = id.clone();
            set.spawn(async move {
                let r = m.inner.stop_endpoint(&id).await;
                (id, r)
            });
        }
        let mut out = Vec::with_capacity(ids.len());
        while let Some(r) = set.join_next().await {
            if let Ok(x) = r {
                out.push(x);
            }
        }
        out
    }

    /// Suggest a free local port (actually test-binds it on loopback).
    pub async fn suggest_port(&self, preferred: Option<u16>) -> Result<u16> {
        let used: std::collections::HashSet<u16> = lock_read(&self.inner.cat)
            .proxies
            .values()
            .map(|p| p.listen_port)
            .collect();
        ports::suggest(preferred, &used).await
    }

    // ------------------------------------------------------------------ groups & geo

    pub async fn list_groups(&self) -> Result<Vec<GroupConfig>> {
        self.inner.storage.list_groups().await
    }

    pub async fn upsert_group(&self, g: GroupConfig) -> Result<GroupConfig> {
        let inner = &self.inner;
        inner.check_alive()?;
        cirquora_core::validate::validate_group(&g)?;
        {
            let _l = inner.cfg_lock.lock().await;
            let exists = lock_read(&inner.cat).groups.contains_key(&g.id);
            if exists {
                inner.storage.update_group(&g).await?;
            } else {
                inner.storage.create_group(&g).await?;
            }
            lock_write(&inner.cat)
                .groups
                .insert(g.id.clone(), g.clone());
            inner.config_changed();
        }
        inner.refresh_geo_for_group(&g.id);
        inner.reeval_all();
        inner.log(
            LogLevel::Info,
            "config",
            None,
            format!("group '{}' saved", g.name),
        );
        Ok(g)
    }

    /// Returns the number of endpoints that were ungrouped.
    pub async fn delete_group(&self, id: &GroupId) -> Result<usize> {
        let inner = &self.inner;
        inner.check_alive()?;
        let members: Vec<ProxyId> = {
            let _l = inner.cfg_lock.lock().await;
            let n = inner.storage.delete_group(id).await?;
            let mut c = lock_write(&inner.cat);
            c.groups.remove(id);
            let mut members = vec![];
            for p in c.proxies.values_mut() {
                if p.group.as_ref() == Some(id) {
                    p.group = None;
                    members.push(p.id.clone());
                }
            }
            drop(c);
            inner.config_changed();
            inner.log(
                LogLevel::Info,
                "config",
                None,
                format!("group deleted; {n} endpoint(s) ungrouped"),
            );
            members
        };
        for m in &members {
            inner.refresh_geo(m);
        }
        Ok(members.len())
    }

    pub async fn list_countries(&self) -> Result<Vec<CountryDto>> {
        // Only what the backend reports; an empty list means "unknown", never a guess.
        let mut v = self.inner.engine.available_countries().await?;
        v.sort();
        v.dedup();
        Ok(v.into_iter()
            .map(|c| CountryDto {
                name: cirquora_core::country_name(c.as_str())
                    .or_else(|| cirquora_geo::country_name(c.as_str()))
                    .map(str::to_owned),
                code: c.to_string(),
            })
            .collect())
    }

    pub async fn list_geo_profiles(&self) -> Result<Vec<GeoProfile>> {
        self.inner.storage.list_geo_profiles().await
    }

    pub async fn upsert_geo_profile(&self, p: GeoProfile) -> Result<GeoProfile> {
        let _l = self.inner.cfg_lock.lock().await;
        if self.inner.storage.get_geo_profile(&p.id).await?.is_some() {
            self.inner.storage.update_geo_profile(&p).await?;
        } else {
            self.inner.storage.create_geo_profile(&p).await?;
        }
        self.inner.config_changed();
        Ok(p)
    }

    pub async fn delete_geo_profile(&self, id: &ProfileId) -> Result<()> {
        let _l = self.inner.cfg_lock.lock().await;
        self.inner.storage.delete_geo_profile(id).await?;
        self.inner.config_changed();
        Ok(())
    }

    // ------------------------------------------------------------------ settings

    pub fn settings(&self) -> AppSettings {
        lock_read(&self.inner.cat).settings.clone()
    }

    /// Persist settings. `limits.max_endpoints`/`event_queue_capacity`-style bounds are read
    /// dynamically where cheap; connection/probe/start semaphores and the engine choice are
    /// fixed at `open` and apply after a restart.
    pub async fn set_settings(&self, s: AppSettings) -> Result<AppSettings> {
        let inner = &self.inner;
        inner.check_alive()?;
        let _l = inner.cfg_lock.lock().await;
        if let Some(l) = inner.cfg.fd_limit {
            crate::fdlimit::ensure_capacity(l, s.limits.max_endpoints)?;
        }
        // A build cannot switch to a backend it does not contain (keeping the stored one is fine).
        if s.engine != lock_read(&inner.cat).settings.engine && !crate::engine_compiled_in(s.engine)
        {
            return Err(CirquoraError::InvalidConfig(format!(
                "the {:?} engine is not available in this build",
                s.engine
            )));
        }
        s.stats.validate()?;
        // Whole-system settings are validated here and in storage (lanes 8-22, rotation floor, ...).
        s.system.validate()?;
        // Live changes (lanes, dispatch, rotation, protection on) go to a running session first: when it
        // refuses, nothing is stored.
        if let Err(e) = self.system_apply_settings(&s).await {
            return Err(match e.code.as_str() {
                "invalid_config" => CirquoraError::InvalidConfig(e.message),
                _ => CirquoraError::Engine(format!("{}: {}", e.code, e.message)),
            });
        }
        inner.storage.set_settings(&s).await?;
        lock_write(&inner.cat).settings = s.clone();
        // Statistics: collection on/off and retention apply immediately.
        inner.stats.set_settings(s.stats.clone())?;
        inner.config_changed();
        // GeoIP schedule / editions / download path may have changed.
        inner.geo.poke();
        inner.log(LogLevel::Info, "config", None, "settings updated");
        Ok(s)
    }

    // ------------------------------------------------------------------ activity / diagnostics

    pub fn activity_query(&self, q: &ActivityQueryParams) -> Vec<ActivityEvent> {
        let limit = q.limit.unwrap_or(500).min(5000) as usize;
        let f = ActivityFilter {
            min_level: q.min_level,
            component: q.component.clone(),
            proxy: q.proxy.clone(),
            text: q.text.clone(),
            limit: if q.since_ms.is_some() {
                None
            } else {
                Some(limit)
            },
        };
        let mut v = self.inner.activity.query(&f);
        if let Some(since) = q.since_ms {
            v.retain(|e| e.ts_ms >= since);
            if v.len() > limit {
                v.drain(..v.len() - limit);
            }
        }
        v
    }

    /// Secret-free diagnostics bundle (counts, states, recent redacted activity).
    pub async fn export_diagnostics(&self) -> Result<String> {
        let ov = self.overview();
        let st = self.statuses();
        let (endpoints, settings) = {
            let c = lock_read(&self.inner.cat);
            let endpoints: Vec<serde_json::Value> = c
                .proxies
                .values()
                .map(|p| {
                    let s = st.get(&p.id);
                    serde_json::json!({
                        "id": p.id,
                        "protocol": p.protocol,
                        "loopback": p.listen_ip.is_loopback(),
                        "group": p.group,
                        "state": s.map(|s| state_name(s.state)),
                        "last_error": s.and_then(|s| s.last_error.as_deref().map(redact)),
                    })
                })
                .collect();
            (endpoints, c.settings.clone())
        };
        let report = self.inner.storage.recovery_report().clone();
        let recent = self.activity_query(&ActivityQueryParams {
            limit: Some(200),
            ..Default::default()
        });
        let v = serde_json::json!({
            "version": self.version_info(),
            "uptime_secs": self.inner.started_at.elapsed().as_secs(),
            "overview": ov,
            "settings": settings,
            "storage": {
                "schema_version": self.inner.storage.schema_version().await.ok(),
                "corrupt_db_moved": report.corrupt_db_moved_to.is_some(),
                "upgraded_from": report.upgraded_from,
            },
            "endpoints": endpoints,
            "recent_activity": recent,
        });
        serde_json::to_string_pretty(&v).map_err(|e| CirquoraError::Io(e.to_string()))
    }

    pub async fn export_profile(&self, format: ProfileFormat) -> Result<ExportResult> {
        let text = self
            .inner
            .storage
            .export_string(to_storage_fmt(format))
            .await?;
        Ok(ExportResult { format, text })
    }

    pub async fn import_profile(
        &self,
        text: &str,
        format: Option<ProfileFormat>,
        dry_run: bool,
        replace: bool,
    ) -> Result<ImportResult> {
        let inner = &self.inner;
        inner.check_alive()?;
        let fmt = format.unwrap_or_else(|| {
            if text.trim_start().starts_with('{') {
                ProfileFormat::Json
            } else {
                ProfileFormat::Toml
            }
        });
        let profile = cirquora_storage::parse_profile(text, to_storage_fmt(fmt))?;
        let _l = inner.cfg_lock.lock().await;
        let current = lock_read(&inner.cat).proxies.len();
        let max = lock_read(&inner.cat).settings.limits.max_endpoints as usize;
        let projected = if replace {
            profile.proxies.len()
        } else {
            current + profile.proxies.len()
        };
        if projected > max {
            return Err(CirquoraError::LimitExceeded(format!(
                "import would exceed max_endpoints ({max})"
            )));
        }
        let rep = inner
            .storage
            .import_profile(
                &profile,
                &ImportOptions {
                    mode: if replace {
                        ImportMode::Replace
                    } else {
                        ImportMode::Merge
                    },
                    overwrite_existing: false,
                    import_settings: true,
                    dry_run,
                },
            )
            .await?;
        let result = ImportResult {
            applied: rep.applied,
            added: rep.added,
            updated: rep.updated,
            removed: rep.removed,
            ignored_settings: rep.ignored_settings.clone(),
            warnings: rep.warnings.clone(),
            conflicts: rep
                .conflicts
                .iter()
                .map(|c| ConflictDto {
                    kind: format!("{:?}", c.kind),
                    entity: c.entity.to_string(),
                    id: c.id.clone(),
                    name: c.name.clone(),
                    detail: c.detail.clone(),
                })
                .collect(),
        };
        if rep.applied {
            drop(_l);
            inner.reload_catalog().await?;
            inner.log(
                LogLevel::Info,
                "config",
                None,
                format!(
                    "profile imported: {} added, {} updated, {} removed",
                    rep.added, rep.updated, rep.removed
                ),
            );
        }
        Ok(result)
    }

    // ------------------------------------------------------------------ shutdown

    /// Graceful shutdown with deadlines: stop endpoints (ports released) -> supervisors ->
    /// background tasks -> engine -> storage. Idempotent.
    pub async fn shutdown(&self) {
        let inner = &self.inner;
        if inner.shutting_down.swap(true, SeqCst) {
            return;
        }
        let d = inner.cfg.shutdown_deadline;
        inner.log(LogLevel::Info, "manager", None, "shutting down");
        // 0. whole-system mode: the session stops, the kill switch STAYS armed when protection is on
        self.system_shutdown().await;
        // 1. proxies
        inner.stop_all_endpoints(d).await;
        // 2. supervisors
        let eps: Vec<Arc<Endpoint>> = lock(&inner.runtime).drain().map(|(_, e)| e).collect();
        let mut set = JoinSet::new();
        for ep in eps {
            let inner = inner.clone();
            set.spawn(async move { inner.teardown(&ep).await });
        }
        let _ = tokio::time::timeout(d, async { while set.join_next().await.is_some() {} }).await;
        inner.sup_cancel.cancel();
        // 3. engine
        inner.engine_user_stopped.store(true, SeqCst);
        match tokio::time::timeout(d, inner.engine.stop()).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::warn!(error = %e, "engine stop failed"),
            Err(_) => tracing::warn!("engine stop timed out"),
        }
        inner.log(LogLevel::Info, "manager", None, "shutdown complete");
        // 4. background tasks, activity flush, storage
        inner.cancel.cancel();
        let tasks: Vec<_> = lock(&inner.tasks).drain(..).collect();
        for t in tasks {
            let _ = tokio::time::timeout(Duration::from_secs(2), t).await;
        }
        let w = lock(&inner.writer).take();
        if let Some(w) = w {
            let _ = tokio::time::timeout(Duration::from_secs(5), w).await;
        }
        // Statistics: everything queued is written before the database closes.
        let _ = tokio::time::timeout(Duration::from_secs(5), inner.stats.shutdown()).await;
        inner.storage.close().await;
    }
}

fn to_storage_fmt(f: ProfileFormat) -> cirquora_storage::ProfileFormat {
    match f {
        ProfileFormat::Json => cirquora_storage::ProfileFormat::Json,
        ProfileFormat::Toml => cirquora_storage::ProfileFormat::Toml,
    }
}

pub(crate) fn lock_read<T>(l: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    l.read().unwrap_or_else(|p| p.into_inner())
}
pub(crate) fn lock_write<T>(l: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    l.write().unwrap_or_else(|p| p.into_inner())
}

// ====================================================================== Inner

impl Inner {
    pub(crate) fn check_alive(&self) -> Result<()> {
        if self.shutting_down.load(SeqCst) {
            Err(CirquoraError::Cancelled)
        } else {
            Ok(())
        }
    }

    pub(crate) fn proxy_cfg(&self, id: &ProxyId) -> Result<ProxyConfig> {
        lock_read(&self.cat)
            .proxies
            .get(id)
            .cloned()
            .ok_or_else(|| CirquoraError::NotFound(format!("proxy {id}")))
    }

    pub(crate) fn effective(&self, p: &ProxyConfig) -> EffectiveSettings {
        let c = lock_read(&self.cat);
        resolve(p, p.group.as_ref().and_then(|g| c.groups.get(g)))
    }

    /// Fold every endpoint's counters into the metrics and hand the pending traffic deltas to the
    /// statistics recorder (so a query sees everything up to now).
    pub(crate) fn stats_sync_now(&self) {
        let eps: Vec<Arc<Endpoint>> = lock(&self.runtime).values().cloned().collect();
        for ep in eps {
            ep.flush_stats(self);
        }
    }

    pub(crate) fn config_changed(&self) {
        let _ = self.events.send(Event::ConfigChanged);
    }

    /// Record, redact, broadcast and persist an activity entry. Never contains secrets.
    pub(crate) fn log(
        &self,
        level: LogLevel,
        component: &str,
        proxy: Option<&ProxyId>,
        msg: impl Into<String>,
    ) {
        let message = redact(&msg.into());
        match level {
            LogLevel::Error => tracing::error!(component, "{message}"),
            LogLevel::Warn => tracing::warn!(component, "{message}"),
            LogLevel::Info => tracing::info!(component, "{message}"),
            LogLevel::Debug => tracing::debug!(component, "{message}"),
        }
        let ev = ActivityEvent {
            ts_ms: now_ms(),
            level,
            component: component.to_string(),
            proxy: proxy.cloned(),
            message,
        };
        self.activity.push(ev.clone());
        let _ = self.events.send(Event::Activity { event: ev.clone() });
        let _ = self.act_tx.try_send(ev);
    }

    pub(crate) async fn reload_catalog(self: &Arc<Self>) -> Result<()> {
        let _l = self.cfg_lock.lock().await;
        let proxies = self.storage.list_proxies().await?;
        let groups = self.storage.list_groups().await?;
        let settings = self.storage.settings().await?;
        let new_ids: std::collections::HashSet<ProxyId> =
            proxies.iter().map(|p| p.id.clone()).collect();
        let old: HashMap<ProxyId, ProxyConfig> = {
            let mut c = lock_write(&self.cat);
            let old = std::mem::take(&mut c.proxies);
            c.proxies = proxies.iter().map(|p| (p.id.clone(), p.clone())).collect();
            c.groups = groups.into_iter().map(|g| (g.id.clone(), g)).collect();
            c.settings = settings.clone();
            old
        };
        let _ = self.stats.set_settings(settings.stats);
        for p in &proxies {
            self.registry.register(&p.id);
        }
        // Endpoints that vanished or changed network settings are stopped (not restarted).
        let eps: Vec<(ProxyId, Arc<Endpoint>)> = lock(&self.runtime)
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (id, ep) in eps {
            let gone = !new_ids.contains(&id);
            let changed = !gone
                && old.get(&id).map(|o| {
                    let n = self.proxy_cfg(&id).ok();
                    n.map(|n| {
                        o.listen_ip != n.listen_ip
                            || o.listen_port != n.listen_port
                            || o.protocol != n.protocol
                            || o.auth != n.auth
                            || o.allow_external != n.allow_external
                    })
                    .unwrap_or(true)
                }) == Some(true);
            if gone || changed {
                let _ = self.stop_endpoint_rt(&ep).await;
            }
            if gone {
                lock(&self.runtime).remove(&id);
                self.teardown(&ep).await;
                self.registry.remove(&id);
            } else {
                self.refresh_geo(&id);
            }
        }
        for id in old.keys() {
            if !new_ids.contains(id) {
                self.registry.remove(id);
            }
        }
        self.reeval_all();
        self.config_changed();
        Ok(())
    }

    /// Apply the endpoint's current effective geo policy to running listeners/probers.
    pub(crate) fn refresh_geo(&self, id: &ProxyId) {
        let Some(ep) = lock(&self.runtime).get(id).cloned() else {
            return;
        };
        let Ok(cfg) = self.proxy_cfg(id) else { return };
        let eff = self.effective(&cfg);
        let geo = eff.geo;
        // Auto-recover can be switched while the endpoint runs (or sits Failed).
        if let Ok(g) = ep.sup.try_lock() {
            if let Some(h) = g.as_ref() {
                h.set_auto_recover(eff.recovery.auto_recover);
            }
        }
        ep.geo_tx.send_replace(geo.clone());
        let srv = lock(&ep.server).clone();
        if let Some(s) = srv {
            s.set_geo(geo);
        }
    }

    pub(crate) fn refresh_geo_for_group(&self, gid: &GroupId) {
        let ids: Vec<ProxyId> = lock_read(&self.cat)
            .proxies
            .values()
            .filter(|p| p.group.as_ref() == Some(gid))
            .map(|p| p.id.clone())
            .collect();
        for id in ids {
            self.refresh_geo(&id);
        }
    }

    // ------------------------------------------------------------------ engine

    /// Make sure the shared Tor client is Ready, starting it if allowed. Single-flight.
    /// `user_initiated` overrides the "user stopped the engine" latch and the failure cooldown.
    pub(crate) async fn ensure_engine(&self, user_initiated: bool) -> Result<()> {
        if user_initiated {
            self.engine_user_stopped.store(false, SeqCst);
        }
        let deadline = Instant::now() + self.cfg.engine_start_timeout + Duration::from_secs(5);
        let mut rx = self.engine.state();
        loop {
            self.check_alive()?;
            let st = rx.borrow_and_update().clone();
            match st {
                EngineState::Ready => return Ok(()),
                EngineState::Bootstrapping { .. } | EngineState::Stopping => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Err(CirquoraError::Timeout("engine bootstrap".into()));
                    }
                    match tokio::time::timeout(left.min(Duration::from_millis(250)), rx.changed())
                        .await
                    {
                        Ok(Err(_)) => return Err(CirquoraError::Engine("engine gone".into())),
                        _ => continue,
                    }
                }
                EngineState::Stopped | EngineState::Failed { .. } => {
                    if self.engine_user_stopped.load(SeqCst) {
                        return Err(CirquoraError::Engine("the Tor client is stopped".into()));
                    }
                    if !user_initiated {
                        if let Some((at, e)) = lock(&self.engine_failure).as_ref() {
                            if at.elapsed() < self.cfg.engine_retry_cooldown {
                                return Err(clone_err(e));
                            }
                        }
                    }
                    let _g = tokio::select! {
                        _ = self.cancel.cancelled() => return Err(CirquoraError::Cancelled),
                        g = self.engine_lock.lock() => g,
                    };
                    if *self.engine.state().borrow() == EngineState::Ready {
                        return Ok(());
                    }
                    self.log(LogLevel::Info, "engine", None, "starting Tor client");
                    // Shutdown must not wait for a bootstrap in flight: dropping the `start`
                    // future cancels it (engines clean up their own half-started state).
                    let r = tokio::select! {
                        _ = self.cancel.cancelled() => Err(CirquoraError::Cancelled),
                        r = tokio::time::timeout(
                            self.cfg.engine_start_timeout,
                            self.engine.start(),
                        ) => r.unwrap_or_else(|_| Err(CirquoraError::Timeout("engine start".into()))),
                    };
                    if matches!(r, Err(CirquoraError::Cancelled)) {
                        return r;
                    }
                    match r {
                        Ok(()) => {
                            *lock(&self.engine_failure) = None;
                        }
                        Err(e) => {
                            self.log(
                                LogLevel::Error,
                                "engine",
                                None,
                                format!("Tor client failed to start: {e}"),
                            );
                            *lock(&self.engine_failure) = Some((Instant::now(), clone_err(&e)));
                            return Err(e);
                        }
                    }
                }
            }
        }
    }

    /// True when at least one endpoint listener is bound (it fails closed while the engine is down).
    fn has_serving_endpoints(&self) -> bool {
        lock(&self.runtime)
            .values()
            .any(|ep| lock(&ep.server).is_some())
    }

    /// The Tor client died (`Failed`, or `Stopped` without a user request) while endpoints are
    /// bound: call `start()` again with exponential backoff until it is Ready, the user stops the
    /// engine, nothing is serving any more, or the manager shuts down. Single-flight. Independent
    /// of the per-endpoint health intervals, which can be minutes long.
    pub(crate) async fn engine_restart_loop(self: Arc<Self>) {
        if self.engine_restarting.swap(true, SeqCst) {
            return;
        }
        let (mut delay, max) = self.cfg.engine_restart_backoff;
        let mut attempt = 0u32;
        loop {
            tokio::select! {
                _ = self.cancel.cancelled() => break,
                _ = tokio::time::sleep(delay) => {}
            }
            if self.shutting_down.load(SeqCst)
                || self.engine_user_stopped.load(SeqCst)
                || !self.has_serving_endpoints()
            {
                break;
            }
            let st = self.engine.state().borrow().clone();
            if matches!(st, EngineState::Ready) {
                break;
            }
            attempt += 1;
            if !matches!(
                st,
                EngineState::Bootstrapping { .. } | EngineState::Stopping
            ) {
                self.log(
                    LogLevel::Warn,
                    "engine",
                    None,
                    format!("restarting the Tor client (attempt {attempt})"),
                );
            }
            match self.ensure_engine(false).await {
                Ok(()) => break,
                Err(e) => {
                    tracing::debug!(error = %e, attempt, "engine restart failed");
                    delay = (delay * 2).min(max);
                }
            }
        }
        self.engine_restarting.store(false, SeqCst);
    }

    // ------------------------------------------------------------------ runtime endpoints

    fn supervisor_cfg(&self, eff: &EffectiveSettings, s: &AppSettings) -> SupervisorConfig {
        let mut c = self.cfg.supervisor.clone().unwrap_or_else(|| {
            let normal = Duration::from_secs(s.health_interval_secs.max(1) as u64);
            SupervisorConfig {
                interval: IntervalConfig {
                    fast: normal.min(Duration::from_secs(5)),
                    normal,
                    max: normal * 8,
                    ..IntervalConfig::default()
                },
                passive: PassiveConfig::default(),
                start_timeout: self.cfg.engine_start_timeout + Duration::from_secs(30),
                ..SupervisorConfig::default()
            }
        });
        c.recovery = eff.recovery.clone();
        c
    }

    fn get_or_create_runtime(self: &Arc<Self>, cfg: &ProxyConfig) -> Arc<Endpoint> {
        let eff = self.effective(cfg);
        let settings = lock_read(&self.cat).settings.clone();
        let mut rt = lock(&self.runtime);
        if let Some(e) = rt.get(&cfg.id) {
            return e.clone();
        }
        let (geo_tx, geo_rx) = tokio::sync::watch::channel(eff.geo.clone());
        let (seq_tx, _) = tokio::sync::watch::channel(0u64);
        let ep = Arc::new(Endpoint {
            id: cfg.id.clone(),
            sup: AsyncMutex::new(None),
            snap: std::sync::OnceLock::new(),
            server: Mutex::new(None),
            geo_tx,
            metrics: self.registry.register(&cfg.id),
            recovery: eff.recovery.clone(),
            acct: Mutex::new(Acct::default()),
            start_seq: seq_tx,
            last_start: Mutex::new(None),
            op: Arc::new(AsyncMutex::new(())),
            rot: Arc::new(AsyncMutex::new(())),
            next_auto: Mutex::new(None),
            last_exhausted: Mutex::new(None),
            self_conns: std::sync::atomic::AtomicU64::new(0),
        });
        let prober = Arc::new(EngineProber {
            engine: self.engine.clone(),
            // Must be the key the proxy server uses for real traffic, so the probe measures the
            // very circuits the endpoint's clients use.
            isolation: IsolationKey(cfg.id.to_string()),
            geo: geo_rx,
            ep: Arc::downgrade(&ep),
            registry: self.registry.clone(),
            id: cfg.id.clone(),
            timeout: Duration::from_secs(60),
            owner: Arc::downgrade(self),
        });
        let ctrl = Arc::new(EndpointController {
            inner: Arc::downgrade(self),
            ep: Arc::downgrade(&ep),
        });
        let handle = self.hs.spawn(
            cfg.id.clone(),
            self.supervisor_cfg(&eff, &settings),
            prober,
            ctrl,
        );
        let _ = ep.snap.set(handle.subscribe());
        if let Ok(mut g) = ep.sup.try_lock() {
            *g = Some(handle);
        }
        rt.insert(cfg.id.clone(), ep.clone());
        ep
    }

    /// Build + bind the listener for an endpoint (called by the supervisor's controller).
    pub(crate) async fn controller_start(self: &Arc<Self>, ep: &Arc<Endpoint>) -> Result<()> {
        self.ensure_engine(false).await?;
        self.check_alive()?;
        let cfg = self.proxy_cfg(&ep.id)?;
        if lock(&ep.server).is_some() {
            return Ok(());
        }
        let eff = self.effective(&cfg);
        ep.geo_tx.send_replace(eff.geo.clone());
        let secret = match &cfg.auth {
            Some(a) => Some(self.cfg.secrets.resolve(&a.secret_ref).ok_or_else(|| {
                CirquoraError::InvalidConfig(format!(
                    "secret '{}' for listener authentication is not available",
                    a.secret_ref
                ))
            })?),
            None => None,
        };
        let lim = lock_read(&self.cat).settings.limits.clone();
        let mut limits = ConnLimits::new(
            lim.max_connections_per_endpoint as usize,
            lim.max_connections_total as usize,
        )
        .with_global(self.conn_global.clone());
        limits.shutdown_grace = self.cfg.proxy_shutdown_grace;
        let guarded: Arc<dyn TorEngine> = Arc::new(GuardedEngine {
            inner: self.engine.clone(),
            ep: Arc::downgrade(ep),
        });
        let srv = ProxyServer::start(cfg.clone(), guarded, eff.geo, limits, secret).await?;
        {
            let mut a = lock(&ep.acct);
            a.last = Default::default();
            a.reg_active = 0;
        }
        *lock(&ep.server) = Some(Arc::new(srv));
        Ok(())
    }

    pub(crate) async fn start_endpoint(self: &Arc<Self>, id: &ProxyId, wait: bool) -> Result<()> {
        self.check_alive()?;
        let cfg = self.proxy_cfg(id)?;
        let eff = self.effective(&cfg);
        // Get the runtime; replace it if the effective recovery settings changed while idle.
        let (ep, _op) = loop {
            let ep = self.get_or_create_runtime(&cfg);
            let g = ep.op.clone().lock_owned().await;
            if (
                ep.recovery.enabled,
                ep.recovery.max_attempts,
                ep.recovery.base_backoff_ms,
                ep.recovery.max_backoff_ms,
            ) != (
                eff.recovery.enabled,
                eff.recovery.max_attempts,
                eff.recovery.base_backoff_ms,
                eff.recovery.max_backoff_ms,
            ) && matches!(ep.state(), HealthState::Stopped | HealthState::Failed)
            {
                {
                    let mut rt = lock(&self.runtime);
                    if rt.get(id).map(|e| Arc::ptr_eq(e, &ep)).unwrap_or(false) {
                        rt.remove(id);
                    }
                }
                drop(g);
                self.teardown(&ep).await;
                continue;
            }
            break (ep, g);
        };
        let state = ep.state();
        if state.is_serving() {
            return Ok(());
        }
        let idle = matches!(state, HealthState::Stopped | HealthState::Failed);
        if !wait {
            if idle {
                let g = ep.sup.lock().await;
                match g.as_ref() {
                    Some(h) => h.start().await,
                    None => return Err(CirquoraError::Cancelled),
                }
            }
            self.log(
                LogLevel::Info,
                "proxy",
                Some(id),
                format!("start requested for endpoint '{}'", cfg.name),
            );
            return Ok(());
        }
        if idle {
            // Pre-flight: fail with a precise error before touching the supervisor.
            self.ensure_engine(true).await?;
            self.preflight_geo(&eff.geo).await?;
            if lock(&ep.server).is_none() {
                ports::check_port(cfg.listen_ip, cfg.listen_port)
                    .await
                    .map_err(|e| match e {
                        CirquoraError::PortInUse(_) => CirquoraError::PortInUse(cfg.endpoint()),
                        other => other,
                    })?;
            }
        }
        let mut seq_rx = ep.start_seq.subscribe();
        let seq0 = *seq_rx.borrow();
        if idle {
            let g = ep.sup.lock().await;
            match g.as_ref() {
                Some(h) => h.start().await,
                None => return Err(CirquoraError::Cancelled),
            }
        }
        self.log(
            LogLevel::Info,
            "proxy",
            Some(id),
            format!("starting endpoint '{}'", cfg.name),
        );
        let wait = self.cfg.engine_start_timeout + Duration::from_secs(35);
        let res = tokio::select! {
            _ = self.cancel.cancelled() => return Err(CirquoraError::Cancelled),
            r = tokio::time::timeout(wait, async { seq_rx.wait_for(|v| *v > seq0).await.map(|_| ()) }) => r,
        };
        if res.is_err() || res.is_ok_and(|r| r.is_err()) {
            self.fail_stop(&ep).await;
            return Err(CirquoraError::Timeout(format!(
                "starting endpoint {}",
                cfg.name
            )));
        }
        let outcome = lock(&ep.last_start).as_ref().map(|r| match r {
            Ok(()) => Ok(()),
            Err(e) => Err(clone_err(e)),
        });
        if let Some(Err(e)) = outcome {
            self.log(
                LogLevel::Error,
                "proxy",
                Some(id),
                format!("endpoint '{}' failed to start: {e}", cfg.name),
            );
            self.fail_stop(&ep).await;
            return Err(e);
        }
        // Listener is bound; wait for the supervisor to publish a serving state.
        if let Some(mut rx) = ep.snap.get().cloned() {
            let _ = tokio::time::timeout(
                Duration::from_secs(5),
                rx.wait_for(|s| s.state.is_serving() || s.state == HealthState::Failed),
            )
            .await;
        }
        ep.sync(self);
        if !ep.state().is_serving() {
            let e = ep
                .snapshot()
                .and_then(|s| s.last_error)
                .unwrap_or_else(|| "endpoint is not serving".into());
            return Err(CirquoraError::Engine(e));
        }
        self.log(
            LogLevel::Info,
            "proxy",
            Some(id),
            format!("endpoint '{}' listening on {}", cfg.name, cfg.endpoint()),
        );
        Ok(())
    }

    /// A user-initiated start failed: leave the endpoint stopped instead of retrying in the
    /// background behind the user's back.
    async fn fail_stop(&self, ep: &Arc<Endpoint>) {
        let _ = self.stop_endpoint_rt_locked(ep).await;
    }

    async fn preflight_geo(&self, geo: &GeoPolicy) -> Result<()> {
        if !geo.strict || geo.allow.is_empty() {
            return Ok(());
        }
        let avail: Vec<CountryCode> = self.engine.available_countries().await.unwrap_or_default();
        if !avail.is_empty() && !avail.iter().any(|c| geo.permits(c)) {
            return Err(CirquoraError::NoExitForPolicy(format!(
                "no exit relay in {:?} (strict policy)",
                geo.allow.iter().map(|c| c.as_str()).collect::<Vec<_>>()
            )));
        }
        Ok(())
    }

    pub(crate) async fn stop_endpoint(self: &Arc<Self>, id: &ProxyId) -> Result<()> {
        self.proxy_cfg(id)?;
        let Some(ep) = lock(&self.runtime).get(id).cloned() else {
            return Ok(());
        };
        self.stop_endpoint_rt(&ep).await
    }

    /// Stop under the endpoint's op lock.
    pub(crate) async fn stop_endpoint_rt(&self, ep: &Arc<Endpoint>) -> Result<()> {
        let _op = ep.op.lock().await;
        self.stop_endpoint_rt_locked(ep).await
    }

    async fn stop_endpoint_rt_locked(&self, ep: &Arc<Endpoint>) -> Result<()> {
        if ep.state() == HealthState::Stopped {
            // Already stopped, but record the user's intent anyway (a start may still be queued
            // in the supervisor): a stopped endpoint must never be auto-recovered.
            let g = ep.sup.lock().await;
            if let Some(h) = g.as_ref() {
                h.stop().await;
            }
            return Ok(());
        }
        {
            let g = ep.sup.lock().await;
            if let Some(h) = g.as_ref() {
                h.stop().await;
            }
        }
        if let Some(mut rx) = ep.snap.get().cloned() {
            let to = self.cfg.proxy_shutdown_grace + self.cfg.shutdown_deadline;
            tokio::time::timeout(to, rx.wait_for(|s| s.state == HealthState::Stopped))
                .await
                .map_err(|_| CirquoraError::Timeout("stopping endpoint".into()))?
                .map_err(|_| CirquoraError::Cancelled)?;
        }
        ep.sync(self);
        self.log(LogLevel::Info, "proxy", Some(&ep.id), "endpoint stopped");
        Ok(())
    }

    /// Shut the supervisor down and release the listener (used on delete/replace/shutdown).
    pub(crate) async fn teardown(&self, ep: &Arc<Endpoint>) {
        let h = ep.sup.lock().await.take();
        if let Some(h) = h {
            let _ = tokio::time::timeout(self.cfg.shutdown_deadline, h.shutdown()).await;
        }
        // A user start may be waiting for this endpoint's start to complete (it holds the op
        // lock, so every other operation on the endpoint queues behind it). The supervisor is
        // gone, so the start can never finish: wake the waiter with `Cancelled` instead of
        // letting it (and the queue) hang for the whole start timeout.
        *lock(&ep.last_start) = Some(Err(CirquoraError::Cancelled));
        ep.start_seq.send_modify(|v| *v += 1);
        let srv = lock(&ep.server).take();
        if let Some(s) = srv {
            s.shutdown().await;
            ep.finish_server(s.stats(), &self.feed);
        }
    }

    pub(crate) async fn stop_all_endpoints(&self, deadline: Duration) {
        let eps: Vec<Arc<Endpoint>> = lock(&self.runtime).values().cloned().collect();
        let mut set = JoinSet::new();
        for ep in eps {
            // Fresh Arc<Inner> is not needed: only cheap fields are used.
            let grace = self.cfg.proxy_shutdown_grace + deadline;
            set.spawn(async move {
                let _ = tokio::time::timeout(deadline, async {
                    if ep.state() == HealthState::Stopped {
                        let g = ep.sup.lock().await;
                        if let Some(h) = g.as_ref() {
                            h.stop().await;
                        }
                        return;
                    }
                    {
                        let g = ep.sup.lock().await;
                        if let Some(h) = g.as_ref() {
                            h.stop().await;
                        }
                    }
                    if let Some(mut rx) = ep.snap.get().cloned() {
                        let _ = tokio::time::timeout(
                            grace,
                            rx.wait_for(|s| s.state == HealthState::Stopped),
                        )
                        .await;
                    }
                })
                .await;
            });
        }
        let _ = tokio::time::timeout(deadline + Duration::from_secs(1), async {
            while set.join_next().await.is_some() {}
        })
        .await;
    }
}

// ====================================================================== background tasks

fn spawn_activity_writer(
    storage: Storage,
    mut rx: mpsc::Receiver<ActivityEvent>,
    cancel: CancellationToken,
    inner: &Arc<Inner>,
) {
    // The writer handle is tracked separately so shutdown can flush before closing storage.
    let h = tokio::spawn(async move {
        let mut batch = Vec::with_capacity(128);
        loop {
            let first = tokio::select! {
                _ = cancel.cancelled() => None,
                e = rx.recv() => e,
            };
            let done = first.is_none();
            if let Some(e) = first {
                batch.push(e);
            }
            while batch.len() < 128 {
                match rx.try_recv() {
                    Ok(e) => batch.push(e),
                    Err(_) => break,
                }
            }
            if !batch.is_empty() {
                if let Err(e) = storage.append_activity_batch(&batch).await {
                    tracing::warn!(error = %e, "could not persist activity log");
                }
                batch.clear();
            }
            if done {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    });
    *lock(&inner.writer) = Some(h);
}

fn spawn_sampler(weak: std::sync::Weak<Inner>, cancel: CancellationToken) -> JoinHandle<()> {
    let period = weak
        .upgrade()
        .map(|i| i.cfg.sample_interval)
        .unwrap_or(Duration::from_millis(250));
    tokio::spawn(async move {
        let mut iv = tokio::time::interval(period);
        iv.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = iv.tick() => {}
            }
            let Some(inner) = weak.upgrade() else { break };
            let eps: Vec<Arc<Endpoint>> = lock(&inner.runtime).values().cloned().collect();
            for ep in eps {
                ep.sync(&inner);
            }
        }
    })
}

fn spawn_health_events(
    weak: std::sync::Weak<Inner>,
    mut rx: mpsc::Receiver<StateChange>,
    cancel: CancellationToken,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            let ch = tokio::select! {
                _ = cancel.cancelled() => break,
                c = rx.recv() => match c { Some(c) => c, None => break },
            };
            let Some(inner) = weak.upgrade() else { break };
            let ep = lock(&inner.runtime).get(&ch.id).cloned();
            if let Some(ep) = ep {
                ep.sync(&inner);
            }
            let level = match ch.to {
                HealthState::Degraded | HealthState::Recovering => LogLevel::Warn,
                HealthState::Failed => LogLevel::Error,
                _ => LogLevel::Debug,
            };
            inner.log(
                level,
                "health",
                Some(&ch.id),
                format!("{} -> {}", state_name(ch.from), state_name(ch.to)),
            );
            if ch.auto_retry {
                inner.log(
                    LogLevel::Info,
                    "health",
                    Some(&ch.id),
                    "auto-recover: restarting the failed endpoint",
                );
            }
            if ch.auto_recovered {
                inner.log(
                    LogLevel::Info,
                    "health",
                    Some(&ch.id),
                    "auto-recovered: the endpoint is serving again",
                );
            }
        }
    })
}

fn spawn_engine_watch(weak: std::sync::Weak<Inner>, cancel: CancellationToken) -> JoinHandle<()> {
    let rx = weak.upgrade().map(|i| i.engine.state());
    tokio::spawn(async move {
        let Some(mut rx) = rx else { return };
        let mut was_ready = false;
        // Statistics: seconds the Tor client was Ready, accounted in whole seconds every few
        // seconds (so a crash loses little) and when it stops being Ready.
        let mut ready_mark: Option<Instant> = None;
        let mut acct = tokio::time::interval(Duration::from_secs(5));
        acct.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // Consensus facts (relay counts) are re-read about every 10 minutes while Ready.
        let mut net_due: Option<Instant> = None;
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = acct.tick() => {
                    if let (Some(mark), Some(inner)) = (ready_mark.as_mut(), weak.upgrade()) {
                        let whole = mark.elapsed().as_secs();
                        if whole > 0 {
                            inner.feed.engine_ready_secs(whole);
                            *mark += Duration::from_secs(whole);
                        }
                        if net_due.is_some_and(|d| Instant::now() >= d) {
                            net_due = Some(Instant::now() + Duration::from_secs(600));
                            tokio::spawn(record_network_info(inner.clone()));
                        }
                    }
                    continue;
                }
                r = rx.changed() => { if r.is_err() { break } }
            }
            let st = rx.borrow_and_update().clone();
            let Some(inner) = weak.upgrade() else { break };
            let _ = inner.events.send(Event::Engine { state: st.clone() });
            if !matches!(st, EngineState::Ready) {
                if let Some(mark) = ready_mark.take() {
                    inner.feed.engine_ready_secs(mark.elapsed().as_secs());
                }
            }
            match &st {
                EngineState::Ready => {
                    if !was_ready {
                        // One session per transition into Ready.
                        inner.feed.session_started();
                        ready_mark = Some(Instant::now());
                        net_due = Some(Instant::now() + Duration::from_secs(600));
                        tokio::spawn(record_network_info(inner.clone()));
                    }
                    was_ready = true;
                    inner.log(LogLevel::Info, "engine", None, "Tor client ready");
                }
                EngineState::Failed { reason } => {
                    inner.log(
                        LogLevel::Error,
                        "engine",
                        None,
                        format!("Tor client failed: {reason}"),
                    );
                    was_ready = false;
                    if !inner.engine_user_stopped.load(SeqCst) {
                        tokio::spawn(inner.clone().engine_restart_loop());
                    }
                }
                EngineState::Stopped if was_ready && !inner.engine_user_stopped.load(SeqCst) => {
                    inner.log(
                        LogLevel::Warn,
                        "engine",
                        None,
                        "Tor client stopped unexpectedly; endpoints fail closed and will recover",
                    );
                    was_ready = false;
                    tokio::spawn(inner.clone().engine_restart_loop());
                }
                EngineState::Stopped | EngineState::Stopping => was_ready = false,
                _ => {}
            }
        }
        // Final accounting on shutdown.
        if let (Some(mark), Some(inner)) = (ready_mark, weak.upgrade()) {
            inner.feed.engine_ready_secs(mark.elapsed().as_secs());
        }
    })
}

/// Ask the engine for facts about the current consensus and record them (statistics "network" block).
/// Engines that cannot tell answer with an error or all-`None`: nothing is recorded (the UI then
/// shows "no data"; nothing is invented).
async fn record_network_info(inner: Arc<Inner>) {
    let r = tokio::time::timeout(Duration::from_secs(15), inner.engine.network_info()).await;
    match r {
        Ok(Ok(mut info)) => {
            if info.relays_known.is_some()
                || info.exit_relays_known.is_some()
                || info.exit_countries_known.is_some()
            {
                info.taken_at.get_or_insert_with(|| {
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs() as i64)
                        .unwrap_or(0)
                });
                inner.feed.network_info(info);
            }
        }
        Ok(Err(e)) => tracing::debug!(error = %e, "network info unavailable"),
        Err(_) => tracing::debug!("network info timed out"),
    }
}

/// `stats_updated` events: at most one per `stats_event_interval`, and only if something was
/// recorded since the previous one. Pending data is written first so a re-query sees it.
fn spawn_stats_events(weak: std::sync::Weak<Inner>, cancel: CancellationToken) -> JoinHandle<()> {
    let period = weak
        .upgrade()
        .map(|i| i.cfg.stats_event_interval)
        .unwrap_or(Duration::from_secs(5));
    tokio::spawn(async move {
        let mut iv = tokio::time::interval(period.max(Duration::from_millis(20)));
        iv.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        iv.tick().await;
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = iv.tick() => {}
            }
            let Some(inner) = weak.upgrade() else { break };
            if inner.feed.take_dirty() {
                inner.stats_sync_now();
                inner.feed.recorder().flush().await;
                let _ = inner.events.send(Event::StatsUpdated);
            }
        }
    })
}

fn spawn_status_forwarder(
    weak: std::sync::Weak<Inner>,
    registry: Arc<MetricsRegistry>,
    cfg: PublisherConfig,
    cancel: CancellationToken,
) -> JoinHandle<()> {
    let (mut rx, pub_task) = spawn_publisher(registry, cfg, cancel.clone());
    tokio::spawn(async move {
        let mut last_pool: Option<SystemStatus> = None;
        loop {
            let b = tokio::select! {
                _ = cancel.cancelled() => break,
                b = rx.recv() => match b { Some(b) => b, None => break },
            };
            let Some(inner) = weak.upgrade() else { break };
            let dto = batch_dto(&b);
            if let Some(g) = &dto.global {
                *lock(&inner.global_rates) = g.clone();
            }
            let _ = inner.events.send(Event::StatusBatch { batch: dto });
            // Proxy-pool mode: the Home/system phase is derived from the proxies, so tell the tray / CLI /
            // UI when it changes (the controller's own stream is silent while whole-system mode is idle).
            if let Some(s) = inner.pool_system_status() {
                if last_pool.as_ref() != Some(&s) {
                    last_pool = Some(s.clone());
                    let _ = inner.events.send(Event::System {
                        status: Box::new(s),
                    });
                }
            } else {
                last_pool = None;
            }
        }
        pub_task.abort();
    })
}

fn batch_dto(b: &StatusBatch) -> StatusBatchDto {
    StatusBatchDto {
        seq: b.seq,
        changed: b.changed.clone(),
        removed: b.removed.clone(),
        rates: b
            .rates
            .iter()
            .map(|r| EndpointRateDto {
                id: r.id.clone(),
                in_bps: r.in_bps,
                out_bps: r.out_bps,
            })
            .collect(),
        global: b.global.as_ref().map(|g| GlobalStatsDto {
            endpoints: g.endpoints,
            serving: g.serving,
            problems: g.problems,
            active_connections: g.active_connections,
            accepted: g.accepted,
            errors: g.errors,
            bytes_in: g.bytes_in,
            bytes_out: g.bytes_out,
            in_bps: g.in_bps,
            out_bps: g.out_bps,
        }),
    }
}
