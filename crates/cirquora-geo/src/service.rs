//! The self-running update service: status, scheduling, retry/backoff, events.

use crate::db::{Edition, GeoDb};
use crate::error::{GeoError, Result};
use crate::http::Dial;
use crate::meta::Meta;
use crate::updater::{CheckReport, Updater, UpdaterConfig};
use async_trait::async_trait;
use rand::Rng;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{watch, Notify};
use tokio_util::sync::CancellationToken;

use cirquora_core::GeoipEditionStatus;
pub use cirquora_core::{GeoipState as GeoState, GeoipStatus as GeoStatus, GeoipVia as Via};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GeoEvent {
    /// A newer database was installed and is live.
    Updated {
        version: String,
        build_epoch: i64,
    },
    StatusChanged(GeoStatus),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GeoSettings {
    pub auto_update: bool,
    pub via: Via,
    pub asn: bool,
    pub city: bool,
}

/// What the service needs from its host (the daemon manager).
#[async_trait]
pub trait Env: Send + Sync + 'static {
    fn settings(&self) -> GeoSettings;
    /// A dialer for `via`. `Err(GeoError::NotReady)` while the Tor client is not ready.
    async fn dialer(&self, via: Via) -> Result<Arc<dyn Dial>>;
    fn emit(&self, ev: GeoEvent);
}

#[derive(Clone, Debug)]
pub struct ServiceConfig {
    pub updater: UpdaterConfig,
    /// Delay before the first check after startup.
    pub startup_delay: Duration,
    /// Regular check interval (±10 % jitter).
    pub interval: Duration,
    /// First retry delay after a failure; doubles up to `retry_max`.
    pub retry_base: Duration,
    pub retry_max: Duration,
    /// Poll interval while waiting for Tor.
    pub not_ready_poll: Duration,
}

impl Default for ServiceConfig {
    fn default() -> Self {
        Self {
            updater: UpdaterConfig::default(),
            startup_delay: Duration::from_secs(5),
            interval: Duration::from_secs(24 * 3600),
            retry_base: Duration::from_secs(300),
            retry_max: Duration::from_secs(6 * 3600),
            not_ready_poll: Duration::from_secs(15),
        }
    }
}

struct Svc {
    dir: PathBuf,
    db: GeoDb,
    cfg: ServiceConfig,
    status: watch::Sender<GeoStatus>,
    kick: Notify,
    manual: AtomicBool,
    running: tokio::sync::Mutex<()>,
    prev_emitted: Mutex<Option<GeoStatus>>,
}

/// Cheap to clone.
#[derive(Clone)]
pub struct GeoService {
    inner: Arc<Svc>,
}

pub fn version_string(epoch: i64) -> String {
    // Howard Hinnant's civil-from-days.
    let z = epoch.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

fn build_status(
    db: &GeoDb,
    meta: &Meta,
    state: GeoState,
    error: Option<String>,
    waiting: bool,
) -> GeoStatus {
    let epoch = db.build_epoch().map(|e| e as i64);
    let state = match (state, db.can_resolve_country() || !db.info().is_empty()) {
        (GeoState::Ready | GeoState::Updating, false) => GeoState::Missing,
        (s, _) => s,
    };
    GeoStatus {
        state,
        version: epoch.map(version_string),
        build_epoch: epoch,
        source: meta.source.clone(),
        last_checked: meta.last_checked,
        last_updated: meta.last_updated,
        error,
        waiting_for_tor: waiting,
        editions: db
            .info()
            .into_iter()
            .map(|i| GeoipEditionStatus {
                edition: i.edition.name().to_string(),
                build_epoch: i.build_epoch as i64,
                size: i.size,
            })
            .collect(),
    }
}

impl GeoService {
    /// `db` should already be loaded from `dir` (see [`GeoDb::load_dir`]).
    pub fn new(dir: impl Into<PathBuf>, db: GeoDb, cfg: ServiceConfig) -> Self {
        let dir = dir.into();
        // Leftovers of an interrupted download are never promoted: drop them right at startup
        // (skipped if another instance is mid-download in the same directory).
        Updater::new(dir.clone(), db.clone(), cfg.updater.clone()).cleanup_partials();
        let meta = Meta::load(&dir);
        let init_state = if db.info().is_empty() {
            GeoState::Missing
        } else {
            GeoState::Ready
        };
        let (status, _) = watch::channel(build_status(&db, &meta, init_state, None, false));
        Self {
            inner: Arc::new(Svc {
                dir,
                db,
                cfg,
                status,
                kick: Notify::new(),
                manual: AtomicBool::new(false),
                running: tokio::sync::Mutex::new(()),
                prev_emitted: Mutex::new(None),
            }),
        }
    }

    pub fn db(&self) -> GeoDb {
        self.inner.db.clone()
    }

    pub fn status(&self) -> GeoStatus {
        self.inner.status.borrow().clone()
    }

    pub fn subscribe(&self) -> watch::Receiver<GeoStatus> {
        self.inner.status.subscribe()
    }

    /// "Check now": returns immediately; progress shows up in [`GeoService::status`].
    pub fn check_now(&self) {
        self.inner.manual.store(true, SeqCst);
        self.inner.kick.notify_one();
    }

    /// Settings changed: re-evaluate the schedule (does not count as a manual check).
    pub fn poke(&self) {
        self.inner.kick.notify_one();
    }

    /// Run the service until `cancel`. Spawn it once.
    pub fn spawn(
        &self,
        env: Arc<dyn Env>,
        cancel: CancellationToken,
    ) -> tokio::task::JoinHandle<()> {
        let me = self.clone();
        tokio::spawn(async move { me.run(env, cancel).await })
    }

    fn publish(&self, env: &dyn Env, state: GeoState, error: Option<String>, waiting: bool) {
        let s = &self.inner;
        let meta = Meta::load(&s.dir);
        let st = build_status(&s.db, &meta, state, error, waiting);
        s.status.send_replace(st.clone());
        let mut last = s.prev_emitted.lock().unwrap_or_else(|e| e.into_inner());
        if last.as_ref() != Some(&st) {
            *last = Some(st.clone());
            drop(last);
            env.emit(GeoEvent::StatusChanged(st));
        }
    }

    async fn run(&self, env: Arc<dyn Env>, cancel: CancellationToken) {
        let s = self.inner.clone();
        tokio::select! {
            _ = tokio::time::sleep(s.cfg.startup_delay) => {}
            _ = cancel.cancelled() => return,
        }
        let mut failures: u32 = 0;
        let mut not_ready: u32 = 0;
        loop {
            let settings = env.settings();
            let manual = s.manual.swap(false, SeqCst);
            let wait = if settings.auto_update || manual {
                match self.run_once(env.as_ref(), settings, manual).await {
                    Outcome::Ok => {
                        failures = 0;
                        not_ready = 0;
                        jittered(s.cfg.interval)
                    }
                    Outcome::NotReady => {
                        if settings.auto_update {
                            // 15 s, doubling up to 5 min: a Tor client that cannot start must not
                            // be hammered (each attempt is logged by the manager).
                            not_ready = not_ready.saturating_add(1);
                            s.cfg
                                .not_ready_poll
                                .saturating_mul(1u32 << (not_ready - 1).min(5))
                                .min(Duration::from_secs(300).max(s.cfg.not_ready_poll))
                        } else {
                            jittered(s.cfg.interval)
                        }
                    }
                    Outcome::Busy => {
                        // Another instance is updating the shared directory: look again soon,
                        // it will most likely have installed the file by then.
                        jittered(s.cfg.retry_base)
                    }
                    Outcome::Failed(hint) => {
                        failures = failures.saturating_add(1);
                        let back = s
                            .cfg
                            .retry_base
                            .saturating_mul(1u32 << failures.saturating_sub(1).min(16))
                            .min(s.cfg.retry_max);
                        // Exponential backoff with jitter (never a tight loop, and clients do not
                        // line up on the server); a server's Retry-After is a floor.
                        let back = jittered_retry(back);
                        match hint {
                            Some(h) => back.max(h),
                            None => back,
                        }
                    }
                }
            } else {
                // Auto-update is off: nothing to do until the user changes it or asks.
                self.publish(env.as_ref(), idle_state(&s.db), None, false);
                Duration::from_secs(3600)
            };
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = s.kick.notified() => {}
                _ = cancel.cancelled() => return,
            }
        }
    }

    async fn run_once(&self, env: &dyn Env, st: GeoSettings, _manual: bool) -> Outcome {
        let s = &self.inner;
        let _g = s.running.lock().await;
        let up = Updater::new(s.dir.clone(), s.db.clone(), s.cfg.updater.clone());
        // Optional databases the user turned off are dropped (memory and disk).
        for (on, e) in [(st.asn, Edition::Asn), (st.city, Edition::City)] {
            if !on && (s.db.has(e) || s.dir.join(e.file_name()).exists()) {
                up.remove_edition(e);
            }
        }
        let mut editions = vec![Edition::Country];
        if st.asn {
            editions.push(Edition::Asn);
        }
        if st.city {
            editions.push(Edition::City);
        }
        let was_missing = !s.db.has(Edition::Country);
        let busy = if was_missing {
            GeoState::Downloading
        } else {
            GeoState::Ready
        };
        // A first run shows "downloading" right away (the file may take a while through Tor).
        self.publish(env, busy, None, false);

        let dial = match env.dialer(st.via).await {
            Ok(d) => d,
            Err(GeoError::NotReady) => {
                self.publish(env, idle_state(&s.db), None, true);
                return Outcome::NotReady;
            }
            Err(e) => {
                self.publish(env, fail_state(&s.db), Some(e.to_string()), false);
                return Outcome::Failed(None);
            }
        };
        let rep: CheckReport = {
            let started = AtomicBool::new(false);
            let on_dl = |_e: Edition| {
                started.store(true, SeqCst);
                if !was_missing {
                    self.publish(env, GeoState::Updating, None, false);
                }
            };
            up.check(dial.as_ref(), &editions, st.via.as_str(), &on_dl)
                .await
        };
        if !rep.updated.is_empty() {
            let epoch = s.db.build_epoch().unwrap_or(0) as i64;
            let version = version_string(epoch);
            self.publish(env, GeoState::Ready, None, false);
            env.emit(GeoEvent::Updated {
                version,
                build_epoch: epoch,
            });
        }
        if let Some((_, err)) = rep.errors.first() {
            if matches!(err, GeoError::NotReady) {
                self.publish(env, idle_state(&s.db), None, true);
                return Outcome::NotReady;
            }
            if matches!(err, GeoError::Locked) {
                self.publish(env, idle_state(&s.db), None, false);
                return Outcome::Busy;
            }
            let hint = match err {
                GeoError::Throttled { retry_after, .. } => Some(*retry_after),
                _ => None,
            };
            self.publish(env, fail_state(&s.db), Some(err.to_string()), false);
            return Outcome::Failed(hint);
        }
        self.publish(env, GeoState::Ready, None, false);
        Outcome::Ok
    }
}

enum Outcome {
    Ok,
    NotReady,
    Busy,
    Failed(Option<Duration>),
}

fn idle_state(db: &GeoDb) -> GeoState {
    if db.has(Edition::Country) {
        GeoState::Ready
    } else {
        GeoState::Missing
    }
}

fn fail_state(db: &GeoDb) -> GeoState {
    if db.has(Edition::Country) {
        GeoState::Ready
    } else {
        GeoState::Error
    }
}

/// Retry delays spread over +0..+25 % so they never shrink below the backoff step.
fn jittered_retry(d: Duration) -> Duration {
    let f: f64 = rand::thread_rng().gen_range(1.0..1.25);
    d.mul_f64(f)
}

fn jittered(d: Duration) -> Duration {
    let f: f64 = rand::thread_rng().gen_range(0.9..1.1);
    d.mul_f64(f)
}

#[cfg(test)]
mod tests {
    use super::version_string;
    #[test]
    fn dates() {
        assert_eq!(version_string(0), "1970-01-01");
        assert_eq!(version_string(1_764_547_200), "2025-12-01");
        assert_eq!(version_string(1_796_083_200), "2026-12-01");
    }
}
