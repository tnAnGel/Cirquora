//! Daemon side of the local GeoIP database (docs/design-notes.md): the exit-probe enrichment wrapper, the
//! Tor dialer used by the updater, and the service environment bound to the manager.

use crate::manager::Inner;
use async_trait::async_trait;
use cirquora_core::{
    CountryCode, EngineKind, EngineState, ExitInfo, GeoPolicy, GeoipVia, LogLevel, Result,
};
use cirquora_engine::{BoxStream, IsolationKey, StreamOptions, TargetAddr, TorEngine};
use cirquora_geo::{
    BoxIo, Dial, DirectDial, Env, GeoDb, GeoError, GeoEvent, GeoSettings, ServiceConfig, Via,
};
use cirquora_ipc::Event;
use std::path::PathBuf;
use std::sync::{Arc, Weak};
use tokio::sync::watch;

/// Isolation key of the GeoIP download: its circuits are never shared with any endpoint.
/// Contains `:`, so it can never equal a validated proxy id (`[A-Za-z0-9_-]{1,64}`); engine seeds
/// (`ep:{len}:{id}:gN`) are injective on top of that.
pub const GEOIP_ISOLATION_KEY: &str = "sys:geoip";

/// GeoIP configuration of a [`crate::ManagerConfig`].
#[derive(Clone, Debug)]
pub struct GeoipConfig {
    /// Where the `.mmdb` files and `meta.json` live (`<data dir>/geoip`).
    pub dir: PathBuf,
    /// Run the self-updating service (first-run download, daily checks). Off by default for
    /// library users and tests; the daemon binary and the desktop shell turn it on.
    pub updates: bool,
    pub service: ServiceConfig,
}

impl GeoipConfig {
    pub fn for_db(db_path: &std::path::Path) -> Self {
        let dir = db_path
            .parent()
            .map(|p| p.join("geoip"))
            .unwrap_or_else(|| PathBuf::from("geoip"));
        Self {
            dir,
            updates: false,
            service: ServiceConfig::default(),
        }
    }
}

/// Wraps the real engine: every probed exit is enriched from the local GeoIP database. The
/// engine's own measurement always wins; the database only fills gaps (and adds city/ASN).
pub(crate) struct GeoEngine {
    inner: Arc<dyn TorEngine>,
    db: GeoDb,
}

impl GeoEngine {
    pub fn wrap(inner: Arc<dyn TorEngine>, db: GeoDb) -> Arc<dyn TorEngine> {
        Arc::new(Self { inner, db })
    }
}

pub(crate) fn enrich(db: &GeoDb, mut e: ExitInfo) -> ExitInfo {
    let Some(ip) = e.ip else { return e };
    let l = db.lookup(ip);
    if e.country.is_none() {
        e.country = l.country.and_then(|c| CountryCode::new(&c.code));
    }
    if e.city.is_none() {
        e.city = l.city;
    }
    if let Some(a) = l.asn {
        e.asn = Some(a.number);
        e.asn_org = a.org;
    }
    e
}

#[async_trait]
impl TorEngine for GeoEngine {
    fn kind(&self) -> EngineKind {
        self.inner.kind()
    }
    async fn start(&self) -> Result<()> {
        self.inner.start().await
    }
    async fn stop(&self) -> Result<()> {
        self.inner.stop().await
    }
    fn state(&self) -> watch::Receiver<EngineState> {
        self.inner.state()
    }
    async fn connect(&self, target: &TargetAddr, opts: &StreamOptions) -> Result<BoxStream> {
        self.inner.connect(target, opts).await
    }
    async fn refresh_circuits(&self) -> Result<()> {
        self.inner.refresh_circuits().await
    }
    async fn rotate_isolation(&self, key: &IsolationKey) -> Result<u64> {
        self.inner.rotate_isolation(key).await
    }
    async fn forget_isolation(&self, key: &IsolationKey) {
        self.inner.forget_isolation(key).await
    }
    async fn relay_endpoints(&self) -> Result<cirquora_engine::RelayEndpoints> {
        self.inner.relay_endpoints().await
    }
    fn relay_endpoints_changed(&self) -> watch::Receiver<u64> {
        self.inner.relay_endpoints_changed()
    }
    fn ack_relay_endpoints(&self, generation: u64) {
        self.inner.ack_relay_endpoints(generation)
    }
    async fn resolve(&self, name: &str, opts: &StreamOptions) -> Result<Vec<std::net::IpAddr>> {
        self.inner.resolve(name, opts).await
    }
    async fn resolve_ptr(&self, ip: std::net::IpAddr, opts: &StreamOptions) -> Result<Vec<String>> {
        self.inner.resolve_ptr(ip, opts).await
    }
    async fn available_countries(&self) -> Result<Vec<CountryCode>> {
        self.inner.available_countries().await
    }
    async fn probe_exit(&self, opts: &StreamOptions) -> Result<ExitInfo> {
        let e = self.inner.probe_exit(opts).await?;
        Ok(enrich(&self.db, e))
    }
    async fn network_info(&self) -> Result<cirquora_core::NetworkInfo> {
        self.inner.network_info().await
    }
}

/// Opens streams through the shared Tor client (names resolve at the exit, never locally).
struct TorDial {
    engine: Arc<dyn TorEngine>,
}

#[async_trait]
impl Dial for TorDial {
    async fn dial(&self, host: &str, port: u16) -> std::result::Result<BoxIo, GeoError> {
        let opts = StreamOptions {
            isolation: IsolationKey(GEOIP_ISOLATION_KEY.to_string()),
            geo: GeoPolicy::default(),
        };
        let s = self
            .engine
            .connect(&TargetAddr::Domain(host.to_string(), port), &opts)
            .await
            .map_err(|e| GeoError::Network(e.to_string()))?;
        Ok(Box::new(s))
    }
}

pub(crate) struct GeoEnv {
    pub inner: Weak<Inner>,
}

#[async_trait]
impl Env for GeoEnv {
    fn settings(&self) -> GeoSettings {
        match self.inner.upgrade() {
            Some(i) => {
                let c = i.cat.read().unwrap_or_else(|e| e.into_inner());
                GeoSettings {
                    auto_update: c.settings.geoip_auto_update,
                    via: c.settings.geoip_update_via,
                    asn: c.settings.geoip_asn,
                    city: c.settings.geoip_city,
                }
            }
            None => GeoSettings {
                auto_update: false,
                via: GeoipVia::Tor,
                asn: false,
                city: false,
            },
        }
    }

    async fn dialer(&self, via: Via) -> std::result::Result<Arc<dyn Dial>, GeoError> {
        let inner = self.inner.upgrade().ok_or(GeoError::NotReady)?;
        match via {
            GeoipVia::Direct => {
                // The user chose this explicitly. While whole-system mode is on it is the one network use
                // of the daemon that bypasses Tor (the kill switch permits the daemon's own egress), so
                // say so loudly every time.
                if inner.system_protected() {
                    // Defence in depth (the connect and the settings path already refuse/declare it): a
                    // direct dial under an active kill switch would show the real address.
                    inner.log(
                        LogLevel::Error,
                        "geoip",
                        None,
                        "GeoIP update REFUSED: geoip_update_via=direct would connect directly while \
                         whole-system mode runs with the IP-exposure protection on. Set it to `tor` or switch \
                         the protection off",
                    );
                    return Err(GeoError::Network(
                        "direct GeoIP update refused while the IP-exposure protection is on".into(),
                    ));
                }
                if inner.system_active() {
                    inner.log(
                        LogLevel::Warn,
                        "geoip",
                        None,
                        "GeoIP update connects DIRECTLY (geoip_update_via=direct) while whole-system mode is on: \
                         your real IP address is visible to the GeoIP host",
                    );
                }
                Ok(Arc::new(DirectDial))
            }
            GeoipVia::Tor => {
                // Starts the Tor client on demand (unless the user stopped it: then we wait).
                inner
                    .ensure_engine(false)
                    .await
                    .map_err(|_| GeoError::NotReady)?;
                Ok(Arc::new(TorDial {
                    engine: inner.engine.clone(),
                }))
            }
        }
    }

    fn emit(&self, ev: GeoEvent) {
        let Some(inner) = self.inner.upgrade() else {
            return;
        };
        match ev {
            GeoEvent::Updated {
                version,
                build_epoch,
            } => {
                inner.log(
                    LogLevel::Info,
                    "geoip",
                    None,
                    format!("GeoIP database updated automatically (build {version})"),
                );
                let _ = inner.events.send(Event::GeoipUpdated {
                    version,
                    build_epoch,
                });
            }
            GeoEvent::StatusChanged(status) => {
                if let Some(err) = &status.error {
                    inner.log(
                        LogLevel::Warn,
                        "geoip",
                        None,
                        format!("GeoIP database update failed: {err}"),
                    );
                }
                let _ = inner.events.send(Event::GeoipStatus { status });
            }
        }
    }
}

#[cfg(all(test, feature = "system"))]
mod system_tests {
    use super::*;
    use crate::{Manager, ManagerConfig, SystemOptions};
    use cirquora_core::{ConnectMode, SystemState};
    use cirquora_engine::{MockBehavior, MockEngine};
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    /// While whole-system mode is Connected the updater's only possible network use is the Tor engine,
    /// unless the user explicitly chose `direct` (then it is allowed, but warned about every time).
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn updater_goes_through_tor_while_system_mode_is_connected() {
        let dir = tempfile::tempdir().unwrap();
        let mock = MockEngine::new(MockBehavior::default());
        let mut cfg = ManagerConfig::new(dir.path().join("cirquora.db"), mock.clone());
        let helper = cirquora_netd::MockBackend::shared();
        cfg.system = SystemOptions {
            backend: Some(helper),
            tun: Some(cirquora_system::MemTunProvider::new(1500)),
            config: Some(cirquora_system::SystemConfig::for_tests()),
            ..SystemOptions::default()
        };
        let mgr = Manager::open(cfg).await.unwrap();
        mgr.system_connect(Some(ConnectMode::WholeSystem))
            .await
            .unwrap();
        let end = tokio::time::Instant::now() + Duration::from_secs(20);
        while mgr.system_status().state != SystemState::Connected {
            assert!(tokio::time::Instant::now() < end, "never connected");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let env = GeoEnv {
            inner: Arc::downgrade(&mgr.inner),
        };
        // default setting is Tor ...
        assert_eq!(env.settings().via, GeoipVia::Tor);
        // ... and the Tor dialer opens its stream through the engine (never a socket of its own)
        let before = mock.connects.load(Ordering::SeqCst);
        let d = env.dialer(GeoipVia::Tor).await.unwrap();
        let _s = d.dial("download.example", 443).await.unwrap();
        assert_eq!(mock.connects.load(Ordering::SeqCst), before + 1);

        // `direct` while the kill switch is on: refused at dial time.
        assert!(env.dialer(GeoipVia::Direct).await.is_err());
        let logs = mgr.activity_query(&Default::default());
        assert!(
            logs.iter()
                .any(|e| e.component == "geoip" && e.message.contains("REFUSED")),
            "a direct GeoIP dial must be refused under the kill switch"
        );
        // Without the protection it is the user's explicit choice: allowed, but it warns loudly.
        mgr.system_set_protection(false, true).await.unwrap();
        let _ = env.dialer(GeoipVia::Direct).await.unwrap();
        let logs = mgr.activity_query(&Default::default());
        assert!(
            logs.iter()
                .any(|e| e.component == "geoip" && e.message.contains("DIRECTLY")),
            "direct GeoIP route must warn while system mode is on"
        );
        mgr.shutdown().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cirquora_geo::{testkit, validate, Edition};

    fn db() -> GeoDb {
        let db = GeoDb::empty();
        for e in Edition::ALL {
            db.install(validate(testkit::build(e, 1_796_000_000), e, false).unwrap());
        }
        db
    }

    #[test]
    fn enrich_fills_gaps_but_never_overrides_the_engines_measurement() {
        let db = db();
        let ip: std::net::IpAddr = "1.1.1.1".parse().unwrap();
        // engine reported no country: the local database fills it, plus city and ASN
        let e = enrich(
            &db,
            ExitInfo {
                ip: Some(ip),
                ..ExitInfo::default()
            },
        );
        assert_eq!(e.country.as_ref().map(|c| c.as_str()), Some("AU"));
        assert_eq!(e.city.as_deref(), Some("Sydney"));
        assert_eq!(
            (e.asn, e.asn_org.as_deref()),
            (Some(13335), Some("CLOUDFLARENET"))
        );
        // engine reported a country: it stays
        let e = enrich(
            &db,
            ExitInfo {
                ip: Some(ip),
                country: CountryCode::new("NL"),
                ..ExitInfo::default()
            },
        );
        assert_eq!(e.country.as_ref().map(|c| c.as_str()), Some("NL"));
        // no IP / unknown IP / empty database: nothing is invented
        assert_eq!(enrich(&db, ExitInfo::default()), ExitInfo::default());
        let unknown = ExitInfo {
            ip: Some("10.0.0.1".parse().unwrap()),
            ..ExitInfo::default()
        };
        assert_eq!(enrich(&db, unknown.clone()), unknown);
        assert_eq!(
            enrich(
                &GeoDb::empty(),
                ExitInfo {
                    ip: Some(ip),
                    ..ExitInfo::default()
                }
            )
            .country,
            None
        );
    }
}
