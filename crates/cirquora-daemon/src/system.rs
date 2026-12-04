//! Whole-system ("direct connect") mode inside the daemon: the [`Manager`] owns an optional
//! `SystemController` (cargo feature `system`, on by default), applies `AppSettings.system`, feeds the
//! statistics recorder with `lane:N` sources and publishes `system` / `system_blocked` events.
//!
//! Division of labour (docs/system-mode-architecture.md): the daemon runs unprivileged; every network change
//! (kill switch, TUN, routes, DNS) is made by the privileged helper `cirquora-netd`, reached through
//! `NetdClient` (socket from `CIRQUORA_NETD_SOCKET`, else the platform default). A missing helper is the typed
//! error `helper_missing`; nothing is changed then.
//!
//! Statistics (privacy): only MEASURED facts reach the recorder, with the
//! source id `lane:N`: the exit IP a lane's probe saw (+ GeoIP fields), identity changes, probe outcomes and
//! traffic deltas. Destinations, client addresses and DNS names are never visible to this module: the
//! controller's status contains none.

use crate::manager::Manager;
use cirquora_core::{AppSettings, ConnectMode, SystemStatus};
use cirquora_ipc::{system_codes, SystemRefreshResult, SystemRestoreResult, WireError};

#[cfg(feature = "system")]
pub use real::*;
#[cfg(not(feature = "system"))]
pub(crate) use stub::SystemHost;

/// Options of the system-mode wiring of a [`crate::ManagerConfig`]. All fields are optional overrides;
/// production uses the defaults (`CIRQUORA_NETD_SOCKET` / platform socket, descriptor hand-over from the helper).
#[cfg(feature = "system")]
#[derive(Clone)]
pub struct SystemOptions {
    /// `false`: the daemon has no system mode (every system command answers `unsupported`).
    pub enabled: bool,
    /// Helper socket / pipe name. `None`: `$CIRQUORA_NETD_SOCKET`, then the platform default.
    pub helper_socket: Option<String>,
    /// Replace the helper client (tests: the netd MOCK backend; never a real backend on a developer machine).
    pub backend: Option<cirquora_netd::SharedBackend>,
    /// Replace the TUN provider (tests: `MemTunProvider`).
    pub tun: Option<std::sync::Arc<dyn cirquora_system::TunProvider>>,
    /// Source of the TUN descriptor (unix). `None`: the helper hand-over (`HelperFdSource`, the netd request
    /// `tun_handoff` with `SCM_RIGHTS`).
    #[cfg(unix)]
    pub fd_source: Option<std::sync::Arc<dyn cirquora_system::FdSource>>,
    /// Orchestrator configuration (timers, TUN name/addresses, stack limits). `None`: production defaults
    /// with the daemon's identity.
    pub config: Option<cirquora_system::SystemConfig>,
    /// Source of the relay addresses the kill switch permits. `None`: the engine's own list.
    pub relays: Option<std::sync::Arc<dyn cirquora_system::RelaySource>>,
    /// Replace the engine-level liveness prober (tests).
    pub prober: Option<std::sync::Arc<dyn cirquora_system::Prober>>,
    /// `Some`: this process IS the engine service (it runs as the dedicated engine account, verified against the
    /// root-owned `service.json` and the helper's pin, see [`ServiceContext::verify`]). Its helper endpoint is the
    /// GATEWAY socket and its plan identity is the verified process identity.
    pub service: Option<std::sync::Arc<ServiceContext>>,
    /// Whether whole-system mode must be refused with `requires_service`. `None` (default) = automatic: refused when
    /// the process would talk to the real helper but is not the engine service (the desktop app's embedded manager,
    /// a daemon started by the user: their identity is the interactive user's). Tests that inject a
    /// backend are not subject to the automatic rule; they can force it with `Some(true)`.
    pub require_service: Option<bool>,
    /// Replace the helper endpoint (tests with real sockets in a temporary directory).
    pub helper_endpoint: Option<cirquora_netd::transport::Endpoint>,
}

/// The verified identity of an engine service process (see `docs/system-mode-architecture.md` section 13).
#[cfg(feature = "system")]
#[derive(Clone, Debug)]
pub struct ServiceContext {
    pub config: cirquora_system::service::ServiceConfig,
    /// What this process reports in its plans: derived from the process itself, equal to the helper's pin.
    pub identity: cirquora_netd::ProcessIdentity,
}

#[cfg(feature = "system")]
impl ServiceContext {
    /// Fail closed unless this process runs as the dedicated engine account named in `service.json`, the helper's
    /// pin names exactly that identity, and `netd.json` mirrors the three roles. Never derives the identity from a
    /// data directory or from the interactive user.
    pub fn verify(
        config: cirquora_system::service::ServiceConfig,
        pin: &dyn cirquora_system::service::PinSource,
        netd: Option<&cirquora_netd::config::NetdConfig>,
    ) -> Result<Self, cirquora_system::service::ServiceError> {
        let own = cirquora_system::service::own_identity()
            .map_err(|e| cirquora_system::service::ServiceError::Identity(e.to_string()))?;
        Self::verify_as(config, pin, netd, own)
    }

    /// [`ServiceContext::verify`] with an explicit identity (tests).
    pub fn verify_as(
        config: cirquora_system::service::ServiceConfig,
        pin: &dyn cirquora_system::service::PinSource,
        netd: Option<&cirquora_netd::config::NetdConfig>,
        own: cirquora_netd::ProcessIdentity,
    ) -> Result<Self, cirquora_system::service::ServiceError> {
        config.validate()?;
        if let Some(n) = netd {
            config.cross_check_netd(n)?;
        }
        let pin = pin.pin()?;
        cirquora_system::service::verify_engine_identity(&own, &config, &pin)?;
        Ok(Self {
            config,
            identity: own,
        })
    }
}

#[cfg(feature = "system")]
impl Default for SystemOptions {
    fn default() -> Self {
        Self {
            enabled: true,
            helper_socket: None,
            backend: None,
            tun: None,
            #[cfg(unix)]
            fd_source: None,
            config: None,
            relays: None,
            prober: None,
            service: None,
            require_service: None,
            helper_endpoint: None,
        }
    }
}

#[cfg(not(feature = "system"))]
#[derive(Clone, Default)]
pub struct SystemOptions {
    pub enabled: bool,
}

/// Per-connect choices that are deliberately NOT saved in the settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SystemConnectOptions {
    /// WEAKENS the kill switch: accept an engine whose relay list is incomplete (C Tor) while protection is on.
    /// The firewall permit for Tor's own connections is then best-effort. Default `false` = refuse.
    pub accept_incomplete_relay_list: bool,
}

/// Network uses of the daemon that would dial DIRECTLY (not through Tor), derived from the settings. The
/// controller refuses a protected connect while any is declared and only warns when protection is off.
pub(crate) fn direct_egress_features(s: &AppSettings) -> Vec<String> {
    let mut v = Vec::new();
    // The GeoIP database updater (automatic and manual) dials directly when the user chose `direct`.
    if s.geoip_update_via == cirquora_core::GeoipVia::Direct {
        v.push("geoip_update_via=direct".to_string());
    }
    v
}

/// Whole-system mode refused in a process that is not the engine service.
pub(crate) fn requires_service() -> WireError {
    WireError::new(
        system_codes::REQUIRES_SERVICE,
        "Whole-system mode needs the background service: the process that Tor and the firewall exemption belong to \
         must run as a dedicated account, not as you. Install the background service (Install background service) \
         and connect through it. Nothing was changed.",
    )
}

pub(crate) fn unsupported() -> WireError {
    WireError::new(
        system_codes::UNSUPPORTED,
        "whole-system mode is not available in this build of the daemon",
    )
}

// ====================================================================== the real implementation

/// Facts about the proxy pool that decide the Home/system phase in proxy-pool mode. `desired` counts the
/// endpoints the user wants running (the supervisor's desired state, not just the observed one).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PoolCounts {
    /// Proxies that exist.
    pub total: usize,
    /// Desired running (started and not stopped by the user).
    pub desired: usize,
    /// Desired running and serving.
    pub serving: usize,
    /// Desired running and `Failed` (an auto-recover attempt may be pending).
    pub failed: usize,
    /// First failure text, for the failed state.
    pub reason: Option<String>,
}

/// The system phase the proxy pool amounts to: no desired proxy = disconnected; all serving = connected; some
/// failed while others serve = degraded; all failed (nothing starting or recovering) = failed; else connecting.
pub(crate) fn pool_state(c: &PoolCounts) -> cirquora_core::SystemState {
    use cirquora_core::SystemState as S;
    let cap = |n: usize| n.min(u8::MAX as usize) as u8;
    let pending = c.desired.saturating_sub(c.serving + c.failed);
    if c.desired == 0 {
        S::Disconnected
    } else if c.serving == c.desired {
        S::Connected
    } else if c.failed > 0 && c.serving > 0 {
        S::Degraded {
            lanes_up: cap(c.serving),
            lanes_total: cap(c.desired),
        }
    } else if c.failed > 0 && pending == 0 {
        S::Failed {
            reason: c
                .reason
                .clone()
                .unwrap_or_else(|| "no proxy endpoint is running".into()),
        }
    } else {
        S::Connecting {
            lanes_up: cap(c.serving),
            lanes_total: cap(c.desired),
        }
    }
}

/// Fold the pool into a status whose whole-system part is idle (`lanes_*` = serving / total proxies).
pub(crate) fn apply_pool(mut s: SystemStatus, c: &PoolCounts) -> SystemStatus {
    s.state = pool_state(c);
    s.lanes_alive = c.serving.min(u8::MAX as usize) as u8;
    s.lanes_total = if c.desired > 0 { c.desired } else { c.total }.min(u8::MAX as usize) as u8;
    s.last_error = c.reason.clone().filter(|_| c.failed > 0);
    s
}

#[cfg(feature = "system")]
mod real {
    use super::*;
    use crate::endpoint::lock;
    use crate::manager::Inner;
    use crate::manager::{lock_read, lock_write};
    use crate::stats::StatsFeed;
    use async_trait::async_trait;
    use cirquora_core::CirquoraError;
    use cirquora_core::{LogLevel, SystemState};
    use cirquora_engine::TorEngine;
    use cirquora_ipc::Event;
    use cirquora_netd::{Engine as NetdEngine, NetdClient, RelayAddr};
    use cirquora_system::{
        ProtectionOpts, RelaySource, ShutdownReport, StatsHook, SystemConfig, SystemController,
        SystemError, SystemEvent, TunProvider,
    };
    use std::collections::HashMap;
    use std::net::IpAddr;
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use tokio::sync::{broadcast, watch};
    use tokio::task::JoinHandle;

    /// Everything the daemon keeps for system mode.
    pub(crate) struct SystemHost {
        pub ctl: SystemController,
        /// The helper client when the real helper is used (`None` with a backend override).
        pub client: Option<Arc<NetdClient>>,
        pub socket: String,
        /// Last chosen mode (persisted in `AppSettings.system.mode`).
        pub mode: Arc<Mutex<ConnectMode>>,
        pub tasks: Mutex<Vec<JoinHandle<()>>>,
        pub shutdown: Mutex<Option<ShutdownReport>>,
        /// Direct-egress features last declared to the controller (declared again only on change).
        pub direct_features: Mutex<Vec<String>>,
        /// Whole-system mode is refused here (`requires_service`): this process is not the engine service.
        pub requires_service: bool,
    }

    /// The TUN descriptor hand-over (unix): after `prepare` created the interface, the helper passes the descriptor
    /// to this process as `SCM_RIGHTS` on a dedicated connection (`NetdClient::tun_handoff`, netd protocol
    /// request `tun_handoff`). `Utun` framing on macOS, `Raw` on Linux.
    #[cfg(unix)]
    pub struct HelperFdSource(pub Arc<NetdClient>);

    #[cfg(unix)]
    #[async_trait]
    impl cirquora_system::FdSource for HelperFdSource {
        async fn take_fd(
            &self,
            _plan: &cirquora_netd::NetPlan,
        ) -> std::io::Result<(std::os::fd::OwnedFd, cirquora_tunstack::FdFraming)> {
            let h = self.0.tun_handoff().await.map_err(std::io::Error::other)?;
            let (fd, framing) = h.into_fd().map_err(std::io::Error::other)?;
            Ok((
                fd,
                match framing {
                    cirquora_netd::TunFraming::Raw => cirquora_tunstack::FdFraming::Raw,
                    cirquora_netd::TunFraming::Utun => cirquora_tunstack::FdFraming::Utun,
                },
            ))
        }
    }

    /// No descriptor source: only reachable with a backend override and no TUN override (a configuration
    /// mistake): connecting stops at the TUN step with this explicit error (the kill switch stays armed).
    #[cfg(unix)]
    pub struct MissingFdSource;

    #[cfg(unix)]
    #[async_trait]
    impl cirquora_system::FdSource for MissingFdSource {
        async fn take_fd(
            &self,
            _plan: &cirquora_netd::NetPlan,
        ) -> std::io::Result<(std::os::fd::OwnedFd, cirquora_tunstack::FdFraming)> {
            Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "no TUN source: the daemon was configured with a helper backend override but no TUN provider",
            ))
        }
    }

    /// Windows: the helper keeps the Wintun session and offers an authenticated data pipe
    /// (`NetdClient::tun_handoff` -> `into_pipe`, a `TunDevice`-shaped `PipeTun`). Compiled on every platform
    /// (so it type-checks here) but only chosen where there is no descriptor hand-over.
    pub struct HelperPipeProvider(pub Arc<NetdClient>);

    #[async_trait]
    impl TunProvider for HelperPipeProvider {
        async fn acquire(
            &self,
            _plan: &cirquora_netd::NetPlan,
        ) -> Result<cirquora_system::AnyTun, SystemError> {
            let h = self
                .0
                .tun_handoff()
                .await
                .map_err(|e| SystemError::Tun(format!("receiving the TUN data pipe: {e}")))?;
            let pipe = h
                .into_pipe()
                .map_err(|e| SystemError::Tun(format!("adopting the TUN data pipe: {e}")))?;
            Ok(cirquora_system::AnyTun::Pipe(pipe))
        }
    }

    /// No hand-over possible: a backend override without a TUN provider (a configuration mistake) on a
    /// platform without descriptors.
    #[cfg(not(unix))]
    struct NoTun;
    #[cfg(not(unix))]
    #[async_trait]
    impl TunProvider for NoTun {
        async fn acquire(
            &self,
            _plan: &cirquora_netd::NetPlan,
        ) -> Result<cirquora_system::AnyTun, SystemError> {
            Err(SystemError::Tun(
                "no TUN source: the daemon was configured with a helper backend override but no TUN provider"
                    .into(),
            ))
        }
    }

    /// Relay addresses for the kill switch: what the Tor engine says it dials.
    struct EngineRelays(Arc<dyn TorEngine>);

    #[async_trait]
    impl RelaySource for EngineRelays {
        async fn relays(&self) -> Vec<RelayAddr> {
            match self.0.relay_endpoints().await {
                Ok(r) => r
                    .endpoints
                    .iter()
                    .map(|s| RelayAddr::new(s.ip(), s.port()))
                    .collect(),
                Err(_) => vec![],
            }
        }
    }

    /// The identity this process presents to the kill switch: what the OS says it is (effective uid on unix,
    /// executable path on Windows). NEVER the owner of the data directory (that was the interactive
    /// user). In the engine service it equals the helper's pin (verified at start-up, [`ServiceContext::verify`]).
    fn identity() -> cirquora_netd::ProcessIdentity {
        cirquora_system::service::own_identity().unwrap_or_default()
    }

    /// Production orchestrator configuration: the daemon's identity (the one the helper's `engine_uids` pin
    /// names) and the platform's TUN name. The helper's own `reconcile_secs` loop and the controller's periodic
    /// reconcile are independent (install-time `netd.json`, `Timing::reconcile_interval`).
    pub fn default_system_config(_db_path: &Path) -> SystemConfig {
        #[allow(unused_mut)]
        let mut c = SystemConfig::new(identity());
        // macOS names its utun devices itself: the plan must name `utun<N>` (never the bare `utun`, a pf
        // interface group that would permit every utun device on the machine).
        #[cfg(target_os = "macos")]
        {
            c.tun_name = MACOS_TUN_NAME.to_string();
        }
        c
    }

    /// The utun unit the daemon asks the helper to create on macOS.
    pub const MACOS_TUN_NAME: &str = "utun9";

    /// The helper endpoint of this process. The engine service talks to the GATEWAY (a socket that belongs to the
    /// controller account, which is pinned as the server identity); everything else to the helper itself (root).
    fn helper_endpoint(opts: &SystemOptions) -> (String, cirquora_netd::transport::Endpoint) {
        if let Some(e) = &opts.helper_endpoint {
            return (e.path.clone(), e.clone());
        }
        if let Some(s) = &opts.service {
            let path = s.config.gateway_socket();
            let mut ep = cirquora_netd::transport::Endpoint::system(path.clone());
            // The gateway runs as the controller account: pin it, and its directory.
            ep.expected_server_uids = s.config.controller_uids.clone();
            ep.dir_owner = s.config.controller_uids.first().copied().unwrap_or(0);
            return (path, ep);
        }
        let socket = opts
            .helper_socket
            .clone()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                std::env::var("CIRQUORA_NETD_SOCKET")
                    .ok()
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_else(|| cirquora_netd::config::default_socket().to_string());
        (
            socket.clone(),
            cirquora_netd::transport::Endpoint::system(socket),
        )
    }

    /// Build the controller (and its forwarding tasks). `None` when disabled or when the configuration is
    /// invalid (logged by the caller through the returned error text).
    pub(crate) fn build_host(
        opts: &SystemOptions,
        db_path: &Path,
        settings: &AppSettings,
        engine: Arc<dyn TorEngine>,
        feed: StatsFeed,
        events: broadcast::Sender<Event>,
    ) -> Result<Option<Arc<SystemHost>>, String> {
        if !opts.enabled {
            return Ok(None);
        }
        let (socket, endpoint) = helper_endpoint(opts);
        let (backend, client): (cirquora_netd::SharedBackend, Option<Arc<NetdClient>>) =
            match &opts.backend {
                Some(b) => (b.clone(), None),
                None => {
                    let c = Arc::new(NetdClient::new(endpoint));
                    (c.clone(), Some(c))
                }
            };
        // Refusal rule: the process that is NOT the engine service must not run whole-system mode
        // against the real helper; its identity would be the interactive user's.
        let requires_service = opts
            .require_service
            .unwrap_or(opts.service.is_none() && opts.backend.is_none());
        let netd = Arc::new(NetdEngine::new(backend));
        let tun: Arc<dyn TunProvider> = match &opts.tun {
            Some(t) => t.clone(),
            #[cfg(unix)]
            None => Arc::new(cirquora_system::FdTunProvider::new(
                opts.fd_source.clone().unwrap_or_else(|| match &client {
                    Some(c) => Arc::new(HelperFdSource(c.clone())),
                    None => Arc::new(MissingFdSource),
                }),
            )),
            #[cfg(not(unix))]
            None => match &client {
                Some(c) => Arc::new(HelperPipeProvider(c.clone())),
                None => Arc::new(NoTun),
            },
        };
        let cfg: SystemConfig = match (&opts.config, &opts.service) {
            (Some(c), _) => c.clone(),
            (None, Some(s)) => {
                let mut c = default_system_config(db_path);
                c.identity = s.identity.clone();
                c
            }
            (None, None) => default_system_config(db_path),
        };
        let relays: Arc<dyn RelaySource> = opts
            .relays
            .clone()
            .unwrap_or_else(|| Arc::new(EngineRelays(engine.clone())));
        let mode = Arc::new(Mutex::new(settings.system.mode));
        let mut b = SystemController::builder(netd, engine, tun)
            .config(cfg)
            .settings(settings.system.clone())
            .relays(relays)
            .hook(Arc::new(LaneStats::new(feed)));
        if let Some(p) = &opts.prober {
            b = b.prober(p.clone());
        }
        let ctl = b.build().map_err(|e| e.to_string())?;
        let host = Arc::new(SystemHost {
            ctl,
            client,
            socket,
            mode,
            tasks: Mutex::new(vec![]),
            shutdown: Mutex::new(None),
            direct_features: Mutex::new(vec![]),
            requires_service,
        });
        let t = spawn_forwarder(&host, events);
        lock(&host.tasks).push(t);
        Ok(Some(host))
    }

    /// `SystemStatus` as the UI/CLI shows it: the mode is the saved choice while disconnected.
    pub(crate) fn overlay(mode: &Arc<Mutex<ConnectMode>>, mut s: SystemStatus) -> SystemStatus {
        if matches!(
            s.state,
            SystemState::Disconnected | SystemState::Failed { .. }
        ) {
            s.mode = *lock(mode);
        } else {
            s.mode = ConnectMode::WholeSystem;
        }
        s
    }

    /// Controller status stream -> `Event::System` (coalesced by the controller, <= 4 Hz), controller events ->
    /// `Event::SystemBlocked`.
    fn spawn_forwarder(host: &Arc<SystemHost>, events: broadcast::Sender<Event>) -> JoinHandle<()> {
        let mut st: watch::Receiver<SystemStatus> = host.ctl.subscribe();
        let mut ev = host.ctl.events();
        let mode = host.mode.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    r = st.changed() => {
                        if r.is_err() { break }
                        let s = overlay(&mode, st.borrow_and_update().clone());
                        let _ = events.send(Event::System { status: Box::new(s) });
                    }
                    r = ev.recv() => match r {
                        Ok(SystemEvent::Blocked { since_ms, reason, network_blocked }) => {
                            let _ = events.send(Event::SystemBlocked { since_ms, reason, network_blocked });
                        }
                        Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        })
    }

    // ------------------------------------------------------------------ statistics

    #[derive(Default)]
    struct LaneSeen {
        ip: Option<IpAddr>,
        last_ok: Option<i64>,
        bytes_in: u64,
        bytes_out: u64,
        error: Option<String>,
    }

    /// Feeds the statistics recorder from controller status snapshots (called from the controller's publisher
    /// task, every ~500 ms and on change). Idempotent: everything is derived from cumulative values.
    pub(crate) struct LaneStats {
        feed: StatsFeed,
        seen: Mutex<HashMap<u8, LaneSeen>>,
    }

    impl LaneStats {
        pub fn new(feed: StatsFeed) -> Self {
            Self {
                feed,
                seen: Mutex::new(HashMap::new()),
            }
        }

        /// The state transition of one snapshot (separated for unit tests).
        pub fn observe(&self, s: &SystemStatus) {
            let mut seen = lock(&self.seen);
            if matches!(
                s.state,
                SystemState::Disconnected | SystemState::Failed { .. }
            ) {
                seen.clear();
                return;
            }
            for l in &s.lanes {
                let src = format!("lane:{}", l.id);
                let e = seen.entry(l.id).or_default();
                // Traffic first: bytes belong to the exit the lane had before this snapshot.
                let (din, dout) = (
                    delta(l.bytes_in, e.bytes_in),
                    delta(l.bytes_out, e.bytes_out),
                );
                e.bytes_in = l.bytes_in;
                e.bytes_out = l.bytes_out;
                if din > 0 || dout > 0 {
                    self.feed.traffic_delta(&src, din, dout, 0);
                }
                // A successful probe: the lane's exit is measured.
                let ok_advanced = l.last_ok.is_some() && l.last_ok != e.last_ok;
                if let Some(ip) = l.exit.as_ref().and_then(|x| x.ip) {
                    let changed = e.ip.is_some_and(|old| old != ip);
                    if changed {
                        self.feed.identity_changed(&src, e.ip, Some(ip));
                    }
                    if ok_advanced || changed || e.ip.is_none() {
                        let x = l.exit.as_ref().expect("checked above");
                        self.feed.exit_observed(
                            &src,
                            ip,
                            x.country.as_ref().map(|c| c.as_str()),
                            x.asn,
                            x.asn_org.as_deref(),
                            x.city.as_deref(),
                            l.latency_ms,
                        );
                    }
                    e.ip = Some(ip);
                }
                if ok_advanced {
                    self.feed.probe(true, l.latency_ms);
                    e.last_ok = l.last_ok;
                }
                if l.last_error != e.error {
                    if l.last_error.is_some() {
                        self.feed.probe(false, None);
                    }
                    e.error = l.last_error.clone();
                }
            }
        }
    }

    fn delta(now: u64, before: u64) -> u64 {
        // Counters restart with a new identity: a smaller value means "since restart".
        if now >= before {
            now - before
        } else {
            now
        }
    }

    impl StatsHook for LaneStats {
        fn on_status(&self, status: &SystemStatus) {
            self.observe(status);
        }
    }

    // ------------------------------------------------------------------ errors

    pub(crate) fn wire(e: &SystemError) -> WireError {
        let code = match e {
            SystemError::HelperMissing(_) => system_codes::HELPER_MISSING,
            SystemError::Netd { netd_code, .. }
                if matches!(netd_code.as_str(), "unsupported" | "permission") =>
            {
                system_codes::PROTECTION_UNAVAILABLE
            }
            SystemError::Netd { .. } => system_codes::NETD_FAILED,
            SystemError::ConfirmationRequired(_) => system_codes::CONFIRMATION_REQUIRED,
            SystemError::WrongState(_) => system_codes::WRONG_STATE,
            SystemError::Shutdown => "cancelled",
            other => other.code(),
        };
        let full = e.to_string();
        let msg = full
            .strip_prefix(&format!("{}: ", e.code()))
            .unwrap_or(&full)
            .to_string();
        WireError::new(code, msg)
    }

    // ------------------------------------------------------------------ Manager API

    impl Inner {
        pub(crate) fn host(&self) -> Option<&Arc<SystemHost>> {
            self.system.as_ref()
        }

        /// What the proxy pool is doing, from the supervisors' desired and observed states.
        pub(crate) fn pool_counts(&self) -> PoolCounts {
            let ids: Vec<_> = lock_read(&self.cat).proxies.keys().cloned().collect();
            let rt = lock(&self.runtime);
            let mut c = PoolCounts {
                total: ids.len(),
                ..PoolCounts::default()
            };
            for id in &ids {
                let Some(snap) = rt.get(id).and_then(|e| e.snapshot()) else {
                    continue;
                };
                if !snap.desired_running {
                    continue;
                }
                c.desired += 1;
                if snap.state.is_serving() {
                    c.serving += 1;
                } else if snap.state == cirquora_core::HealthState::Failed {
                    c.failed += 1;
                    if c.reason.is_none() {
                        c.reason = snap.last_error.clone();
                    }
                }
            }
            c
        }

        /// The proxy-pool status when proxy-pool mode is the saved choice and whole-system mode is idle
        /// (the only case where the pool, not the controller, is what "connected" means). `None` otherwise.
        pub(crate) fn pool_system_status(&self) -> Option<SystemStatus> {
            let h = self.host()?;
            let base = overlay(&h.mode, h.ctl.status());
            if base.state.is_active() || base.mode != ConnectMode::ProxyPool {
                return None;
            }
            Some(apply_pool(base, &self.pool_counts()))
        }

        /// True while whole-system mode is connecting/connected/degraded/blocked.
        pub(crate) fn system_active(&self) -> bool {
            self.host()
                .is_some_and(|h| h.ctl.status().state.is_active())
        }

        /// True while a whole-system session runs with the IP-exposure protection on.
        pub(crate) fn system_protected(&self) -> bool {
            self.host().is_some_and(|h| {
                let st = h.ctl.status();
                st.state.is_active() && st.ip_protection_enabled
            })
        }

        /// Persist the chosen mode (the home screen's last choice).
        pub(crate) async fn persist_system(
            &self,
            f: impl FnOnce(&mut AppSettings) -> bool,
        ) -> Result<(), CirquoraError> {
            let _l = self.cfg_lock.lock().await;
            let mut s = lock_read(&self.cat).settings.clone();
            if !f(&mut s) {
                return Ok(());
            }
            s.system.validate()?;
            self.storage.set_settings(&s).await?;
            lock_write(&self.cat).settings = s;
            self.config_changed();
            Ok(())
        }
    }

    impl Manager {
        /// Whole-system mode exists in this daemon (feature on and not disabled).
        pub fn system_available(&self) -> bool {
            self.inner.host().is_some()
        }

        /// The controller (diagnostics and tests).
        pub fn system_controller(&self) -> Option<&SystemController> {
            self.inner.host().map(|h| &h.ctl)
        }

        /// Measured status. Without a controller: a `disconnected` status built from the settings.
        pub fn system_status(&self) -> SystemStatus {
            match self.inner.host() {
                Some(h) => self
                    .inner
                    .pool_system_status()
                    .unwrap_or_else(|| overlay(&h.mode, h.ctl.status())),
                None => SystemStatus::disconnected(&self.settings().system),
            }
        }

        /// What `shutdown` found: whether the kill switch stays in the kernel.
        pub fn system_shutdown_report(&self) -> Option<ShutdownReport> {
            self.inner.host().and_then(|h| lock(&h.shutdown).clone())
        }

        /// After `shutdown`: the kill switch stays in the kernel (the machine stays blocked).
        pub fn system_rules_left_in_place(&self) -> bool {
            self.system_shutdown_report()
                .is_some_and(|r| r.rules_left_in_place)
        }

        fn host_or_err(&self) -> Result<&Arc<SystemHost>, WireError> {
            self.inner.host().ok_or_else(unsupported)
        }

        /// Quick reachability check of the real helper: a missing helper is reported before anything is
        /// started, with the socket path in the message.
        async fn require_helper(&self, h: &SystemHost) -> Result<(), WireError> {
            let Some(c) = &h.client else { return Ok(()) };
            match tokio::time::timeout(std::time::Duration::from_secs(5), c.hello()).await {
                Ok(Ok(_)) => Ok(()),
                Ok(Err(e)) => Err(WireError::new(
                    system_codes::HELPER_MISSING,
                    format!(
                        "the network helper (cirquora-netd) is not reachable at {}: {e}. Install and start \
                         it (see docs/system-mode.md); nothing was changed",
                        h.socket
                    ),
                )),
                Err(_) => Err(WireError::new(
                    system_codes::HELPER_MISSING,
                    format!(
                        "the network helper (cirquora-netd) at {} did not answer in time; nothing was changed",
                        h.socket
                    ),
                )),
            }
        }

        /// Connect the chosen mode (default: the saved one). `whole_system` installs the kill switch and the
        /// TUN (through the helper) and returns once they are measured; the lanes come up in the background.
        pub async fn system_connect(
            &self,
            mode: Option<ConnectMode>,
        ) -> Result<SystemStatus, WireError> {
            self.system_connect_with(mode, SystemConnectOptions::default())
                .await
        }

        /// [`Manager::system_connect`] with per-connect options (never saved). The default options are the
        /// safe ones: an engine with an incomplete relay list is refused while protection is on.
        pub async fn system_connect_with(
            &self,
            mode: Option<ConnectMode>,
            opts: SystemConnectOptions,
        ) -> Result<SystemStatus, WireError> {
            let inner = &self.inner;
            inner.check_alive().map_err(WireError::from)?;
            let h = self.host_or_err()?.clone();
            let mode = mode.unwrap_or_else(|| lock_read(&inner.cat).settings.system.mode);
            if inner.system_active() && mode == ConnectMode::ProxyPool {
                return Err(WireError::new(
                    system_codes::WRONG_STATE,
                    "whole-system mode is connected: disconnect it before switching to the proxy pool",
                ));
            }
            if mode == ConnectMode::ProxyPool && lock_read(&inner.cat).proxies.is_empty() {
                return Err(WireError::new(
                    system_codes::NO_PROXIES,
                    "there are no proxies yet: create a proxy first, then connect the proxy pool",
                ));
            }
            if mode == ConnectMode::WholeSystem && h.requires_service {
                return Err(requires_service());
            }
            if mode == ConnectMode::WholeSystem {
                self.require_helper(&h).await?;
            }
            // The saved choice survives restarts (and drives `auto_connect`).
            inner
                .persist_system(|s| {
                    let changed = s.system.mode != mode;
                    s.system.mode = mode;
                    changed
                })
                .await
                .map_err(WireError::from)?;
            *lock(&h.mode) = mode;
            match mode {
                ConnectMode::ProxyPool => {
                    inner
                        .engine_user_stopped
                        .store(false, std::sync::atomic::Ordering::SeqCst);
                    inner.ensure_engine(true).await.map_err(WireError::from)?;
                    let ids: Vec<_> = lock_read(&inner.cat).proxies.keys().cloned().collect();
                    let results = self.start_many(&ids).await;
                    let failed: Vec<String> = results
                        .iter()
                        .filter_map(|(id, r)| r.as_ref().err().map(|e| format!("{id}: {e}")))
                        .collect();
                    if !ids.is_empty() && failed.len() == ids.len() {
                        return Err(WireError::new(
                            "engine",
                            format!("no proxy endpoint could be started: {}", failed.join("; ")),
                        ));
                    }
                    let st = self.system_status();
                    let _ = inner.events.send(Event::System {
                        status: Box::new(st.clone()),
                    });
                    Ok(st)
                }
                ConnectMode::WholeSystem => {
                    inner
                        .engine_user_stopped
                        .store(false, std::sync::atomic::Ordering::SeqCst);
                    // Settings may have been edited since the controller was built.
                    let settings = lock_read(&inner.cat).settings.clone();
                    h.ctl
                        .apply_settings(settings.system.clone())
                        .await
                        .map_err(|e| wire(&e))?;
                    // Relay list policy (per connect, never saved).
                    h.ctl
                        .set_accept_incomplete_relay_list(opts.accept_incomplete_relay_list);
                    if opts.accept_incomplete_relay_list && settings.system.ip_protection {
                        inner.log(
                            LogLevel::Warn,
                            "system",
                            None,
                            "accept-incomplete-relay-list: the kill switch permits Tor's connections only on a \
                             best-effort basis if the engine cannot list every relay (weaker protection)",
                        );
                    }
                    // Direct-path network features: refused by the controller with protection on, a warning
                    // without it.
                    let features = direct_egress_features(&settings);
                    h.ctl.set_direct_egress_features(features.clone());
                    *lock(&h.direct_features) = features.clone();
                    if !features.is_empty() && !settings.system.ip_protection {
                        inner.log(
                            LogLevel::Warn,
                            "system",
                            None,
                            format!(
                                "direct network use while whole-system mode is on ({}): it will bypass Tor \
                                 and show your real IP address (for geoip_update_via=direct: GeoIP database \
                                 updates reach the GeoIP host from your own address)",
                                features.join(", ")
                            ),
                        );
                    }
                    inner.log(
                        LogLevel::Info,
                        "system",
                        None,
                        "whole-system mode: connecting",
                    );
                    h.ctl.connect().await.map_err(|e| {
                        inner.log(
                            LogLevel::Error,
                            "system",
                            None,
                            format!("whole-system connect failed: {e}"),
                        );
                        wire(&e)
                    })?;
                    Ok(self.system_status())
                }
            }
        }

        /// Disconnect. Whole-system mode: block, tear down, disarm, optionally followed by the stateless
        /// restore; proxy endpoints are not touched. Proxy-pool mode (saved choice, whole-system idle): stop
        /// every proxy (their desired state becomes "stopped", so auto-recover leaves them alone) and leave the
        /// whole-system rules alone, except for an explicit `restore_network`.
        pub async fn system_disconnect(
            &self,
            restore_network: bool,
        ) -> Result<SystemStatus, WireError> {
            self.inner.check_alive().map_err(WireError::from)?;
            let h = self.host_or_err()?.clone();
            self.inner.log(
                LogLevel::Info,
                "system",
                None,
                "whole-system mode: disconnecting",
            );
            if self.inner.pool_system_status().is_some() {
                self.inner.log(
                    LogLevel::Info,
                    "system",
                    None,
                    "proxy-pool mode: stopping all proxies",
                );
                let ids: Vec<_> = lock_read(&self.inner.cat).proxies.keys().cloned().collect();
                let failed: Vec<String> = self
                    .stop_many(&ids)
                    .await
                    .into_iter()
                    .filter_map(|(id, r)| r.err().map(|e| format!("{id}: {e}")))
                    .collect();
                if restore_network {
                    h.ctl.disconnect(true).await.map_err(|e| wire(&e))?;
                }
                let st = self.system_status();
                let _ = self.inner.events.send(Event::System {
                    status: Box::new(st.clone()),
                });
                if !failed.is_empty() {
                    return Err(WireError::new(
                        "engine",
                        format!("some proxies could not be stopped: {}", failed.join("; ")),
                    ));
                }
                return Ok(st);
            }
            h.ctl
                .disconnect(restore_network)
                .await
                .map_err(|e| wire(&e))?;
            Ok(self.system_status())
        }

        /// Emergency restore: removes every rule, route, TUN and DNS override.
        pub async fn system_restore(&self) -> Result<SystemRestoreResult, WireError> {
            self.inner.check_alive().map_err(WireError::from)?;
            let h = self.host_or_err()?.clone();
            if h.client.is_some() {
                self.require_helper(&h).await?;
            }
            let r = h.ctl.restore().await.map_err(|e| wire(&e))?;
            self.inner.log(
                if r.errors.is_empty() {
                    LogLevel::Info
                } else {
                    LogLevel::Warn
                },
                "system",
                None,
                format!(
                    "network restore: {} object(s) removed, {} error(s)",
                    r.removed.len(),
                    r.errors.len()
                ),
            );
            Ok(SystemRestoreResult {
                removed: r.removed,
                already_clean: r.already_clean,
                errors: r.errors,
            })
        }

        /// Switch the kill switch on/off at runtime. Off needs `confirmed`. The choice is saved.
        pub async fn system_set_protection(
            &self,
            enabled: bool,
            confirmed: bool,
        ) -> Result<SystemStatus, WireError> {
            self.inner.check_alive().map_err(WireError::from)?;
            let h = self.host_or_err()?.clone();
            // Enabling or disabling the rules is a helper operation (not needed while idle).
            if h.ctl.status().state.is_active() {
                self.require_helper(&h).await?;
            }
            h.ctl
                .set_protection(
                    enabled,
                    ProtectionOpts {
                        confirmed,
                        force: false,
                    },
                )
                .await
                .map_err(|e| wire(&e))?;
            self.inner
                .persist_system(|s| {
                    let changed = s.system.ip_protection != enabled;
                    s.system.ip_protection = enabled;
                    changed
                })
                .await
                .map_err(WireError::from)?;
            self.inner.log(
                if enabled {
                    LogLevel::Info
                } else {
                    LogLevel::Warn
                },
                "system",
                None,
                if enabled {
                    "IP exposure protection switched ON"
                } else {
                    "IP exposure protection switched OFF by the user"
                },
            );
            Ok(self.system_status())
        }

        /// New identity for the given lanes (empty = all).
        pub fn system_refresh_lanes(&self, ids: &[u8]) -> Result<SystemRefreshResult, WireError> {
            let h = self.host_or_err()?;
            let n = h.ctl.refresh_lanes(ids).map_err(|e| wire(&e))?;
            Ok(SystemRefreshResult {
                refreshed: n as u32,
            })
        }

        /// Called once by the daemon after start: measure the kernel (rules left by an earlier run are
        /// reported, never silently dropped), then honour `auto_connect`.
        pub async fn system_init(&self) {
            let Some(h) = self.inner.host().cloned() else {
                return;
            };
            if h.requires_service {
                // Embedded manager / user daemon: it is not a helper peer and must not try to be one.
                self.inner.log(
                    LogLevel::Info,
                    "system",
                    None,
                    "whole-system mode needs the background service; this process only runs the proxy pool",
                );
                return;
            }
            if h.client.is_some() {
                // No helper installed: nothing to adopt, and no error either.
                if self.require_helper(&h).await.is_err() {
                    self.inner.log(
                        LogLevel::Info,
                        "system",
                        None,
                        "no network helper reachable: whole-system mode is unavailable until it is installed",
                    );
                    return;
                }
            }
            match h.ctl.adopt().await {
                Ok(r) if r.posture != cirquora_netd::Posture::Disarmed => {
                    self.inner.log(
                        LogLevel::Warn,
                        "system",
                        None,
                        format!(
                            "network protection rules from an earlier run are still in force ({:?}); the network \
                             stays blocked until you connect, disconnect or run `cirquora system restore`",
                            r.posture
                        ),
                    );
                }
                Ok(_) => {}
                Err(e) => self.inner.log(
                    LogLevel::Warn,
                    "system",
                    None,
                    format!("cannot read the network protection state: {e}"),
                ),
            }
            let s = lock_read(&self.inner.cat).settings.system.clone();
            if s.auto_connect && s.mode == ConnectMode::WholeSystem {
                match self.system_connect(Some(ConnectMode::WholeSystem)).await {
                    Ok(_) => self.inner.log(
                        LogLevel::Info,
                        "system",
                        None,
                        "auto-connect: whole-system mode started",
                    ),
                    Err(e) => self.inner.log(
                        LogLevel::Error,
                        "system",
                        None,
                        format!("auto-connect failed: {e}"),
                    ),
                }
            }
        }

        /// Settings changed: apply the live ones to a running session. `ip_protection` goes through
        /// `set_protection` (enabling needs nothing, disabling needs `system_set_protection{confirmed}`).
        pub(crate) async fn system_apply_settings(
            &self,
            new: &AppSettings,
        ) -> Result<(), WireError> {
            let Some(h) = self.inner.host() else {
                return Ok(());
            };
            let st = h.ctl.status();
            if st.state.is_active() && new.system.ip_protection != st.ip_protection_enabled {
                if !new.system.ip_protection {
                    return Err(WireError::new(
                        system_codes::CONFIRMATION_REQUIRED,
                        "switching IP-exposure protection off while connected needs an explicit \
                         confirmation: use `cirquora system protection off`",
                    ));
                }
                h.ctl
                    .set_protection(true, ProtectionOpts::default())
                    .await
                    .map_err(|e| wire(&e))?;
            }
            h.ctl
                .apply_settings(new.system.clone())
                .await
                .map_err(|e| wire(&e))?;
            // A changed direct-path feature (GeoIP `direct`) is declared to the running session: with
            // protection on that is an event and `last_error`, never a silent leak.
            let features = direct_egress_features(new);
            let changed = {
                let mut cur = lock(&h.direct_features);
                if *cur != features {
                    *cur = features.clone();
                    true
                } else {
                    false
                }
            };
            if changed {
                h.ctl.set_direct_egress_features(features);
            }
            Ok(())
        }

        /// The machine's network changed (wake, new gateway, interface up/down): re-measure and repair routes,
        /// DNS and rules now instead of at the next periodic check. No-op without a running session. A platform
        /// watcher (the desktop shell) calls this; the helper's own reconcile loop and the controller's wake
        /// detection cover the rest.
        pub fn system_network_changed(&self) {
            if let Some(h) = self.inner.host() {
                h.ctl.notify_network_change();
            }
        }

        /// Ordered part of `shutdown`: stop the session; with protection on the kill switch STAYS.
        pub(crate) async fn system_shutdown(&self) {
            let Some(h) = self.inner.host().cloned() else {
                return;
            };
            let r = h.ctl.shutdown().await;
            if r.rules_left_in_place {
                self.inner.log(
                    LogLevel::Warn,
                    "system",
                    None,
                    "daemon stopping: the network protection stays armed in the kernel and the \
                     network remains blocked. Start the daemon and connect, or run `cirquora system restore`",
                );
            } else {
                self.inner.log(
                    LogLevel::Info,
                    "system",
                    None,
                    "daemon stopping: no network rules left in place",
                );
            }
            *lock(&h.shutdown) = Some(r);
            for t in lock(&h.tasks).drain(..) {
                t.abort();
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use cirquora_core::{ExitInfo, HealthState, LaneStatus};

        fn lane(id: u8, ip: &str, last_ok: i64, bin: u64, bout: u64) -> LaneStatus {
            LaneStatus {
                id,
                state: HealthState::Healthy,
                exit: Some(ExitInfo {
                    ip: Some(ip.parse().unwrap()),
                    ..ExitInfo::default()
                }),
                latency_ms: Some(120),
                active_flows: 0,
                bytes_in: bin,
                bytes_out: bout,
                last_error: None,
                ip_changed_at: None,
                last_ok: Some(last_ok),
                duplicate_exit: false,
            }
        }

        #[test]
        fn delta_handles_counter_restarts() {
            assert_eq!(delta(10, 4), 6);
            assert_eq!(delta(3, 100), 3);
            assert_eq!(delta(0, 0), 0);
        }

        #[test]
        fn wire_codes_are_stable() {
            let c = |e: SystemError| wire(&e).code;
            assert_eq!(c(SystemError::HelperMissing("x".into())), "helper_missing");
            assert_eq!(
                c(SystemError::Netd {
                    step: "arm".into(),
                    cause: "nope".into(),
                    netd_code: "unsupported".into(),
                    posture: None
                }),
                "protection_unavailable"
            );
            assert_eq!(
                c(SystemError::Netd {
                    step: "arm".into(),
                    cause: "boom".into(),
                    netd_code: "backend".into(),
                    posture: None
                }),
                "netd_failed"
            );
            assert_eq!(
                c(SystemError::ConfirmationRequired("x".into())),
                "confirmation_required"
            );
            assert_eq!(c(SystemError::InvalidConfig("x".into())), "invalid_config");
            assert_eq!(c(SystemError::WrongState("x".into())), "wrong_state");
            // the message does not repeat the code
            let w = wire(&SystemError::HelperMissing("gone".into()));
            assert_eq!(w.message, "gone");
        }

        #[test]
        fn pool_phase_from_counts() {
            use cirquora_core::SystemState as S;
            let c = |desired, serving, failed| PoolCounts {
                total: 4,
                desired,
                serving,
                failed,
                reason: Some("boom".into()),
            };
            assert_eq!(pool_state(&c(0, 0, 0)), S::Disconnected);
            assert_eq!(pool_state(&c(4, 4, 0)), S::Connected);
            assert_eq!(
                pool_state(&c(4, 0, 0)),
                S::Connecting {
                    lanes_up: 0,
                    lanes_total: 4
                }
            );
            assert_eq!(
                pool_state(&c(4, 3, 1)),
                S::Degraded {
                    lanes_up: 3,
                    lanes_total: 4
                }
            );
            assert_eq!(
                pool_state(&c(4, 0, 4)),
                S::Failed {
                    reason: "boom".into()
                }
            );
            // some failed, the rest still starting: not failed yet
            assert!(matches!(pool_state(&c(4, 0, 2)), S::Connecting { .. }));
            let s = apply_pool(
                SystemStatus::disconnected(&cirquora_core::SystemSettings::default()),
                &c(4, 3, 1),
            );
            assert_eq!((s.lanes_alive, s.lanes_total), (3, 4));
            assert_eq!(s.last_error.as_deref(), Some("boom"));
        }

        #[test]
        fn overlay_shows_the_saved_mode_only_while_not_active() {
            let mode = Arc::new(Mutex::new(ConnectMode::ProxyPool));
            let mut s = SystemStatus::disconnected(&cirquora_core::SystemSettings::default());
            s.mode = ConnectMode::WholeSystem;
            assert_eq!(overlay(&mode, s.clone()).mode, ConnectMode::ProxyPool);
            s.state = SystemState::Connected;
            assert_eq!(overlay(&mode, s).mode, ConnectMode::WholeSystem);
        }

        // The hook is exercised end to end in tests/system.rs; here only that it never panics on churn.
        #[tokio::test]
        async fn lane_stats_tolerates_snapshots_without_a_recorder() {
            let dir = tempfile::tempdir().unwrap();
            let st = cirquora_storage::Storage::open(&dir.path().join("a.db"))
                .await
                .unwrap();
            let stats = cirquora_stats::Stats::start(
                st,
                cirquora_core::StatsSettings::default(),
                cirquora_stats::StatsConfig::default(),
            );
            let hook = LaneStats::new(StatsFeed::new(stats.recorder()));
            let mut s = SystemStatus::disconnected(&cirquora_core::SystemSettings::default());
            s.state = SystemState::Connected;
            s.lanes = vec![lane(0, "198.51.100.1", 1, 10, 10)];
            hook.observe(&s);
            s.lanes = vec![lane(0, "198.51.100.2", 2, 5, 5)];
            hook.observe(&s);
            s.state = SystemState::Disconnected;
            hook.observe(&s);
            assert!(lock(&hook.seen).is_empty());
            stats.shutdown().await;
        }
    }
}

// ====================================================================== build without the feature

#[cfg(not(feature = "system"))]
mod stub {
    use super::*;

    pub(crate) struct SystemHost;

    impl Manager {
        pub fn system_available(&self) -> bool {
            false
        }
        pub fn system_rules_left_in_place(&self) -> bool {
            false
        }
        pub fn system_status(&self) -> SystemStatus {
            SystemStatus::disconnected(&self.settings().system)
        }
        pub async fn system_connect(
            &self,
            _m: Option<ConnectMode>,
        ) -> Result<SystemStatus, WireError> {
            Err(unsupported())
        }
        pub async fn system_connect_with(
            &self,
            _m: Option<ConnectMode>,
            _o: SystemConnectOptions,
        ) -> Result<SystemStatus, WireError> {
            Err(unsupported())
        }
        pub fn system_network_changed(&self) {}
        pub async fn system_disconnect(&self, _r: bool) -> Result<SystemStatus, WireError> {
            Err(unsupported())
        }
        pub async fn system_restore(&self) -> Result<SystemRestoreResult, WireError> {
            Err(unsupported())
        }
        pub async fn system_set_protection(
            &self,
            _e: bool,
            _c: bool,
        ) -> Result<SystemStatus, WireError> {
            Err(unsupported())
        }
        pub fn system_refresh_lanes(&self, _ids: &[u8]) -> Result<SystemRefreshResult, WireError> {
            Err(unsupported())
        }
        pub async fn system_init(&self) {}
        pub(crate) async fn system_apply_settings(
            &self,
            _s: &AppSettings,
        ) -> Result<(), WireError> {
            Ok(())
        }
        pub(crate) async fn system_shutdown(&self) {}
    }

    impl crate::manager::Inner {
        pub(crate) fn system_active(&self) -> bool {
            false
        }
        pub(crate) fn system_protected(&self) -> bool {
            false
        }
        pub(crate) fn pool_system_status(&self) -> Option<SystemStatus> {
            None
        }
    }
}
