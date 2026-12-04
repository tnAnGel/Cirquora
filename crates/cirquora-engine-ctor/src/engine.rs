use crate::attach::{AttachCfg, Attacher, Registry};
use crate::auth::authenticate;
use crate::bootstrap::{map_bootstrap, parse_bootstrap};
use crate::config::CTorConfig;
use crate::control::ControlConn;
use crate::discover::{check_version, discover_from_env};
use crate::netinfo::{exit_ips, parse_country, parse_listener, parse_ns, relay_counts, NsRelay};
use crate::process::{LaunchPlan, Launcher, LogTail, RealLauncher, Supervisor};
use crate::socks::{is_local_ip, socks5_connect, socks5_resolve, socks5_resolve_ptr, SocksError};
use crate::torrc::{generate, Layout};
use async_trait::async_trait;
use cirquora_core::{
    CirquoraError, CountryCode, EngineKind, EngineState, ExitInfo, NetworkInfo, Result,
};
use cirquora_engine::{
    BoxStream, IsolationKey, RelayEndpoints, RelayRegistry, StreamOptions, TargetAddr, TorEngine,
    MAX_RELAY_ENDPOINTS,
};
use std::collections::{BTreeSet, HashMap};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio::sync::{watch, Mutex};
use tokio::task::JoinHandle;

/// Upper bound on remembered rotated keys (beyond it rotation is refused, fail closed).
const MAX_ROTATED_KEYS: usize = 100_000;

fn lock<T>(m: &StdMutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Everything that exists while a tor process is up.
struct Session {
    ctl: Arc<ControlConn>,
    socks: SocketAddr,
    attacher: Arc<Attacher>,
    sup: Supervisor,
    stopping: Arc<AtomicBool>,
    tasks: Vec<JoinHandle<()>>,
}

impl Drop for Session {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

/// Aborts the task unless released (a failed `bring_up` must not leave the relay tracker running).
struct AbortOnDrop(Option<JoinHandle<()>>);
impl AbortOnDrop {
    fn release(mut self) -> JoinHandle<()> {
        self.0.take().expect("released once")
    }
}
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        if let Some(h) = self.0.take() {
            h.abort();
        }
    }
}

/// Process started by an in-flight `start` (so cancel/timeout can still clean it up).
struct PendingStart {
    sup: Supervisor,
    stopping: Arc<AtomicBool>,
}

/// Dropped while a `start` is still in flight (caller gave up / future cancelled): kill the tor
/// process that start launched instead of leaving it running, and leave the engine in
/// `Stopped`. Disarmed once `start` reaches its own cleanup.
struct StartGuard<'a> {
    engine: &'a CTorEngine,
    armed: bool,
}

impl Drop for StartGuard<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let pending = lock(&self.engine.pending).take();
        if let Some(p) = pending {
            p.stopping.store(true, Ordering::SeqCst);
            match tokio::runtime::Handle::try_current() {
                Ok(h) => {
                    h.spawn(async move { p.sup.shutdown(Duration::ZERO).await });
                }
                // No runtime to run the async shutdown on: dropping the last handle makes the
                // supervisor task kill the child (it does so when its channel closes).
                Err(_) => drop(p),
            }
        }
        self.engine.state_tx.send_if_modified(|cur| match cur {
            EngineState::Bootstrapping { .. } => {
                *cur = EngineState::Stopped;
                true
            }
            _ => false,
        });
    }
}

/// Real Tor backend driving ONE managed C Tor process. See crate docs.
pub struct CTorEngine {
    cfg: CTorConfig,
    launcher: Option<Arc<dyn Launcher>>,
    state_tx: watch::Sender<EngineState>,
    cancel_tx: watch::Sender<u64>,
    lifecycle: Mutex<()>,
    session: StdMutex<Option<Arc<Session>>>,
    pending: StdMutex<Option<PendingStart>>,
    registry: Arc<Registry>,
    generations: StdMutex<HashMap<IsolationKey, u64>>,
    countries: StdMutex<Option<(Instant, Vec<CountryCode>)>>,
    netinfo: cirquora_engine::netinfo::NetInfoCache,
    /// Best-effort set of the relays tor dials; never `complete` (see `relays`).
    relays: Arc<RelayRegistry>,
}

/// Map a SOCKS-level failure (plus anything the attacher recorded for the identity) to an error.
pub fn map_socks_error(e: SocksError, recorded: Option<crate::attach::Failure>) -> CirquoraError {
    if let Some(f) = recorded {
        return f.into_error();
    }
    match e {
        SocksError::Io(e) => CirquoraError::Io(e.to_string()),
        SocksError::Reply(0x06) => CirquoraError::Timeout("tor: TTL expired".into()),
        SocksError::BadRequest(m) => CirquoraError::InvalidConfig(m),
        other => CirquoraError::Engine(other.to_string()),
    }
}

impl CTorEngine {
    /// Engine that discovers the `tor` binary (config -> `CIRQUORA_TOR_BIN` -> `PATH`) at `start`.
    pub fn new(cfg: CTorConfig) -> Result<Self> {
        cfg.validate()?;
        Ok(Self::build(cfg, None))
    }

    /// Engine with an injected launcher (tests).
    pub fn with_launcher(cfg: CTorConfig, launcher: Arc<dyn Launcher>) -> Result<Self> {
        cfg.validate()?;
        Ok(Self::build(cfg, Some(launcher)))
    }

    fn build(cfg: CTorConfig, launcher: Option<Arc<dyn Launcher>>) -> Self {
        let (state_tx, _) = watch::channel(EngineState::Stopped);
        let (cancel_tx, _) = watch::channel(0);
        let registry = Arc::new(Registry::new(cfg.max_identities));
        Self {
            cfg,
            launcher,
            state_tx,
            cancel_tx,
            lifecycle: Mutex::new(()),
            session: StdMutex::new(None),
            pending: StdMutex::new(None),
            registry,
            generations: StdMutex::new(HashMap::new()),
            countries: StdMutex::new(None),
            netinfo: cirquora_engine::netinfo::NetInfoCache::new(),
            relays: Arc::new(RelayRegistry::new(MAX_RELAY_ENDPOINTS)),
        }
    }

    /// Address of tor's SocksPort while running (diagnostics; it only accepts Cirquora identities).
    pub fn socks_addr(&self) -> Option<SocketAddr> {
        lock(&self.session).as_ref().map(|s| s.socks)
    }

    fn ready_session(&self) -> Result<Arc<Session>> {
        if *self.state_tx.borrow() != EngineState::Ready {
            return Err(CirquoraError::Engine("tor is not ready".into()));
        }
        match lock(&self.session).clone() {
            Some(s) if !s.ctl.is_closed() => Ok(s),
            _ => Err(CirquoraError::Engine("tor is not running".into())),
        }
    }

    /// Number of keys with a remembered generation (diagnostics/tests).
    pub fn tracked_generations(&self) -> usize {
        lock(&self.generations).len()
    }

    fn generation(&self, key: &IsolationKey) -> u64 {
        lock(&self.generations).get(key).copied().unwrap_or(0)
    }

    /// One SOCKS DNS operation over a fresh connection with the same per-isolation credentials
    /// (hence the same circuit and exit policy, enforced by the attacher) as `connect`.
    /// SOCKS reply 0x04 (host unreachable) is how Tor reports a failed lookup: `NotFound`.
    async fn socks_dns<T, F>(
        &self,
        s: &Arc<Session>,
        opts: &StreamOptions,
        what: &str,
        variant: u32,
        op: F,
    ) -> Result<T>
    where
        F: for<'a> FnOnce(
            &'a mut TcpStream,
            String,
            String,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = std::result::Result<T, SocksError>> + Send + 'a>,
        >,
    {
        let mut seed = opts.isolation.seed(self.generation(&opts.isolation));
        if variant > 0 {
            // A retry on another exit: a different identity gets a different circuit.
            seed = format!("{seed}#dns{variant}");
        }
        let (user, pass) = self.registry.credentials(&seed, &opts.geo);
        let fut = async {
            let mut st = TcpStream::connect(s.socks).await?;
            st.set_nodelay(true).ok();
            op(&mut st, user.clone(), pass).await.map_err(|e| match e {
                SocksError::Io(io) => SocksIoOrProto::Io(io),
                other => SocksIoOrProto::Socks(other),
            })
        };
        let mapped = |e: SocksError, rec: Option<crate::attach::Failure>| match e {
            SocksError::Reply(0x04) if rec.is_none() => {
                CirquoraError::NotFound(format!("{what}: Tor could not resolve it"))
            }
            e => map_socks_error(e, rec),
        };
        match tokio::time::timeout(self.cfg.connect_timeout, fut).await {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(SocksIoOrProto::Io(e))) => {
                Err(mapped(SocksError::Io(e), s.attacher.take_failure(&user)))
            }
            Ok(Err(SocksIoOrProto::Socks(e))) => Err(mapped(e, s.attacher.take_failure(&user))),
            Err(_) => Err(match s.attacher.take_failure(&user) {
                Some(f) => f.into_error(),
                None => CirquoraError::Timeout(what.to_string()),
            }),
        }
    }

    /// Countries of the usable exits via tor's own GeoIP (`ip-to-country`, local control port).
    async fn countries_of(s: &Arc<Session>, relays: &[NsRelay]) -> Result<Vec<CountryCode>> {
        let mut set = BTreeSet::new();
        for chunk in exit_ips(relays).chunks(100) {
            let keys: Vec<String> = chunk
                .iter()
                .map(|ip| format!("ip-to-country/{ip}"))
                .collect();
            let refs: Vec<&str> = keys.iter().map(String::as_str).collect();
            for (_, v) in s.ctl.getinfo(&refs).await? {
                if let Some(c) = parse_country(&v) {
                    set.insert(c);
                }
            }
        }
        Ok(set.into_iter().collect())
    }

    async fn launcher(&self) -> Result<Arc<dyn Launcher>> {
        if let Some(l) = &self.launcher {
            return Ok(l.clone());
        }
        let bin = discover_from_env(self.cfg.tor_bin.as_deref())?;
        let v = check_version(&bin).await?;
        tracing::info!(
            "using tor {}.{}.{}.{} at {}",
            v.0,
            v.1,
            v.2,
            v.3,
            bin.display()
        );
        Ok(Arc::new(RealLauncher { bin }))
    }

    async fn prepare_dirs(&self, layout: &Layout) -> Result<()> {
        for d in [&layout.data_dir, &layout.tor_data()] {
            tokio::fs::create_dir_all(d).await?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                tokio::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700)).await?;
            }
        }
        let torrc = generate(
            layout,
            self.cfg.geoip_file.as_deref(),
            self.cfg.geoip6_file.as_deref(),
        )?;
        write_private(&layout.torrc, torrc.as_bytes()).await?;
        write_private(&layout.defaults_torrc, b"").await?;
        Ok(())
    }

    async fn bring_up(&self) -> Result<Session> {
        let layout = Layout::new(&self.cfg.data_dir);
        self.prepare_dirs(&layout).await?;
        let launcher = self.launcher().await?;
        let plan = LaunchPlan {
            torrc: layout.torrc.clone(),
            defaults_torrc: layout.defaults_torrc.clone(),
            control_port_file: layout.control_port_file.clone(),
            data_dir: layout.data_dir.clone(),
            startup_timeout: self.cfg.startup_timeout,
        };
        let launched = launcher.launch(&plan).await?;
        let log: Arc<LogTail> = launched.log.clone();
        let stopping = Arc::new(AtomicBool::new(false));
        let sup = {
            let stopping = stopping.clone();
            let state_tx = self.state_tx.clone();
            let log = log.clone();
            let relays = self.relays.clone();
            Supervisor::spawn(launched.child, move |desc| {
                if !stopping.swap(true, Ordering::SeqCst) {
                    relays.set_complete(false);
                    // Crash / external kill: signal it; the health supervisor restarts via start().
                    state_tx.send_replace(EngineState::Failed {
                        reason: format!(
                            "tor process exited unexpectedly ({desc}): {}",
                            log.last(5)
                        ),
                    });
                }
            })
        };
        *lock(&self.pending) = Some(PendingStart {
            sup: sup.clone(),
            stopping: stopping.clone(),
        });

        let ctl = ControlConn::connect(launched.control_addr, self.cfg.command_timeout).await?;
        authenticate(&ctl, &layout.cookie_file).await?;
        // Tor exits when this control connection closes: no orphan even if we are killed.
        ctl.command_ok("TAKEOWNERSHIP").await?;
        let mut boot_ev = ctl.subscribe();
        let attach_ev = ctl.subscribe();
        let relay_ev = ctl.subscribe();
        ctl.command_ok("SETEVENTS STATUS_CLIENT STREAM CIRC NEWCONSENSUS GUARD ORCONN")
            .await?;
        let tracker = AbortOnDrop(Some(tokio::spawn(crate::relays::track(
            ctl.clone(),
            self.relays.clone(),
            relay_ev,
            self.cfg.relay_refresh,
        ))));

        let apply = |line: &str| -> bool {
            let Some(st) = parse_bootstrap(line) else {
                return false;
            };
            let next = map_bootstrap(&st);
            let done = next == EngineState::Ready;
            if !done {
                self.state_tx.send_if_modified(|cur| {
                    if matches!(cur, EngineState::Bootstrapping { .. }) && *cur != next {
                        *cur = next;
                        true
                    } else {
                        false
                    }
                });
            }
            done
        };
        let mut done = match ctl.getinfo_one("status/bootstrap-phase").await {
            Ok(v) => apply(&v),
            Err(_) => false,
        };
        while !done {
            match boot_ev.recv().await {
                Some(ev) if ev.kind == "STATUS_CLIENT" => done = apply(&ev.rest),
                Some(_) => {}
                None => {
                    return Err(CirquoraError::Engine(format!(
                        "tor control connection lost during bootstrap: {}",
                        log.last(5)
                    )))
                }
            }
        }
        drop(boot_ev); // otherwise later STATUS_CLIENT events would pile up unread

        let socks = parse_listener(&ctl.getinfo_one("net/listeners/socks").await?)?;
        let attacher = Attacher::new(
            ctl.clone(),
            self.registry.clone(),
            AttachCfg {
                circuit_build_timeout: self.cfg.circuit_build_timeout,
                circuit_max_age: self.cfg.circuit_max_age,
                max_pending_streams: self.cfg.max_pending_streams,
            },
        );
        let pump = tokio::spawn(attacher.clone().run(attach_ev));
        let watcher = {
            let mut closed = ctl.closed();
            let stopping = stopping.clone();
            let state_tx = self.state_tx.clone();
            let sup = sup.clone();
            let log = log.clone();
            let relays = self.relays.clone();
            tokio::spawn(async move {
                if closed.wait_for(|v| *v).await.is_ok() && !stopping.swap(true, Ordering::SeqCst) {
                    relays.set_complete(false);
                    state_tx.send_replace(EngineState::Failed {
                        reason: format!("tor control connection lost: {}", log.last(5)),
                    });
                    sup.shutdown(Duration::ZERO).await; // do not leave a half-dead tor behind
                }
            })
        };
        Ok(Session {
            ctl,
            socks,
            attacher,
            sup,
            stopping,
            tasks: vec![pump, watcher, tracker.release()],
        })
    }

    async fn kill_pending(&self) {
        let p = lock(&self.pending).take();
        if let Some(p) = p {
            p.stopping.store(true, Ordering::SeqCst);
            p.sup.shutdown(Duration::ZERO).await;
        }
    }

    async fn teardown(&self, grace: Duration) {
        self.kill_pending().await;
        let s = lock(&self.session).take();
        if let Some(s) = s {
            s.stopping.store(true, Ordering::SeqCst);
            if !grace.is_zero() && !s.ctl.is_closed() {
                let _ =
                    tokio::time::timeout(Duration::from_secs(2), s.ctl.command("SIGNAL SHUTDOWN"))
                        .await;
            }
            s.sup.shutdown(grace).await;
        }
    }
}

async fn write_private(path: &std::path::Path, data: &[u8]) -> Result<()> {
    #[cfg(unix)]
    {
        use tokio::io::AsyncWriteExt;
        let mut f = tokio::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .await?;
        f.write_all(data).await?;
        f.flush().await?;
    }
    #[cfg(not(unix))]
    tokio::fs::write(path, data).await?;
    Ok(())
}

#[async_trait]
impl TorEngine for CTorEngine {
    fn kind(&self) -> EngineKind {
        EngineKind::CTor
    }

    async fn start(&self) -> Result<()> {
        self.cfg.validate()?;
        let _g = self.lifecycle.lock().await;
        if *self.state_tx.borrow() == EngineState::Ready {
            if let Some(s) = lock(&self.session).as_ref() {
                if !s.ctl.is_closed() {
                    return Ok(());
                }
            }
        }
        // Leftovers of a crashed run (state Failed): reap before starting again.
        self.teardown(Duration::ZERO).await;
        let mut cancel = self.cancel_tx.subscribe();
        cancel.borrow_and_update();
        self.state_tx.send_replace(EngineState::Bootstrapping {
            percent: 0,
            note: "starting tor".into(),
        });
        let mut guard = StartGuard {
            engine: self,
            armed: true,
        };
        let result = tokio::select! {
            _ = cancel.changed() => Err(CirquoraError::Cancelled),
            r = tokio::time::timeout(self.cfg.bootstrap_timeout, self.bring_up()) => match r {
                Err(_) => Err(CirquoraError::Timeout(format!(
                    "tor bootstrap exceeded {:?}", self.cfg.bootstrap_timeout))),
                Ok(r) => r,
            },
        };
        guard.armed = false;
        match result {
            Ok(session) => {
                *lock(&self.pending) = None;
                *lock(&self.session) = Some(Arc::new(session));
                self.state_tx.send_replace(EngineState::Ready);
                Ok(())
            }
            Err(e) => {
                self.kill_pending().await;
                self.relays.clear();
                let st = if matches!(e, CirquoraError::Cancelled) {
                    EngineState::Stopped
                } else {
                    EngineState::Failed {
                        reason: e.to_string(),
                    }
                };
                self.state_tx.send_replace(st);
                Err(e)
            }
        }
    }

    async fn stop(&self) -> Result<()> {
        // Cancel an in-flight start first (it holds the lifecycle lock).
        self.cancel_tx.send_modify(|v| *v += 1);
        let _g = self.lifecycle.lock().await;
        let idle = lock(&self.session).is_none() && lock(&self.pending).is_none();
        if idle && matches!(*self.state_tx.borrow(), EngineState::Stopped) {
            return Ok(());
        }
        self.state_tx.send_replace(EngineState::Stopping);
        self.teardown(self.cfg.shutdown_grace).await;
        *lock(&self.countries) = None;
        self.netinfo.clear();
        self.relays.clear();
        self.state_tx.send_replace(EngineState::Stopped);
        Ok(())
    }

    async fn relay_endpoints(&self) -> Result<RelayEndpoints> {
        Ok(self.relays.snapshot())
    }

    fn relay_endpoints_changed(&self) -> watch::Receiver<u64> {
        self.relays.subscribe()
    }

    fn ack_relay_endpoints(&self, generation: u64) {
        // tor dials on its own and cannot be held back: nothing waits for this.
        self.relays.ack(generation);
    }

    fn state(&self) -> watch::Receiver<EngineState> {
        self.state_tx.subscribe()
    }

    async fn connect(&self, target: &TargetAddr, opts: &StreamOptions) -> Result<BoxStream> {
        let s = self.ready_session()?;
        if let TargetAddr::Ip(a) = target {
            if is_local_ip(a.ip()) {
                return Err(CirquoraError::Engine(format!(
                    "refusing to connect to local/private address {a} through Tor"
                )));
            }
        }
        let seed = opts.isolation.seed(self.generation(&opts.isolation));
        let (user, pass) = self.registry.credentials(&seed, &opts.geo);
        let fut = async {
            let mut st = TcpStream::connect(s.socks).await?;
            st.set_nodelay(true).ok();
            socks5_connect(&mut st, &user, &pass, target)
                .await
                .map(|()| st)
                .map_err(|e| match e {
                    SocksError::Io(io) => SocksIoOrProto::Io(io),
                    other => SocksIoOrProto::Socks(other),
                })
        };
        match tokio::time::timeout(self.cfg.connect_timeout, fut).await {
            Ok(Ok(st)) => Ok(Box::new(st)),
            Ok(Err(SocksIoOrProto::Io(e))) => Err(map_socks_error(
                SocksError::Io(e),
                s.attacher.take_failure(&user),
            )),
            Ok(Err(SocksIoOrProto::Socks(e))) => {
                Err(map_socks_error(e, s.attacher.take_failure(&user)))
            }
            Err(_) => Err(match s.attacher.take_failure(&user) {
                Some(f) => f.into_error(),
                None => CirquoraError::Timeout(format!("connect to {target}")),
            }),
        }
    }

    async fn resolve(&self, name: &str, opts: &StreamOptions) -> Result<Vec<IpAddr>> {
        use cirquora_engine::resolve::{validate_name, ResolveName};
        let host = match validate_name(name)? {
            ResolveName::Ip(ip) => return Ok(vec![ip]),
            ResolveName::Host(h) => h,
        };
        let s = self.ready_session()?;
        let geo = !opts.geo.is_unrestricted();
        let extra = cirquora_engine::resolve::nxdomain_confirmations(geo);
        let mut variant = 0u32;
        let ip = loop {
            let r = self
                .socks_dns(&s, opts, &format!("resolve {host}"), variant, |st, u, p| {
                    let h = host.clone();
                    Box::pin(async move { socks5_resolve(st, &u, &p, &h).await })
                })
                .await;
            match r {
                // One exit's resolver error is not proof of NXDOMAIN: ask other exits.
                Err(CirquoraError::NotFound(m)) => {
                    if variant as usize >= extra {
                        return Err(cirquora_engine::resolve::not_found_verdict(
                            geo,
                            variant as usize + 1,
                            m,
                        ));
                    }
                    variant += 1;
                }
                other => break other?,
            }
        };
        // Tor's SOCKS RESOLVE yields exactly one address; an answer pointing at local space
        // (DNS rebinding through the exit) is passed on: the caller decides, nothing is lost.
        Ok(vec![ip])
    }

    async fn resolve_ptr(&self, ip: IpAddr, opts: &StreamOptions) -> Result<Vec<String>> {
        if is_local_ip(ip) {
            return Err(CirquoraError::NotFound(format!(
                "no reverse lookup of local/private address {ip} through Tor"
            )));
        }
        let s = self.ready_session()?;
        let name = self
            .socks_dns(&s, opts, &format!("reverse resolve {ip}"), 0, |st, u, p| {
                Box::pin(async move { socks5_resolve_ptr(st, &u, &p, ip).await })
            })
            .await?;
        Ok(vec![name])
    }

    async fn refresh_circuits(&self) -> Result<()> {
        let s = self.ready_session()?;
        s.ctl.command_ok("SIGNAL NEWNYM").await?;
        s.attacher.reset_circuits().await;
        Ok(())
    }

    async fn rotate_isolation(&self, key: &IsolationKey) -> Result<u64> {
        let s = self.ready_session()?;
        let (old_seed, new_gen) = {
            let mut g = lock(&self.generations);
            if !g.contains_key(key) && g.len() >= MAX_ROTATED_KEYS {
                return Err(CirquoraError::LimitExceeded(
                    "too many rotated isolation keys".into(),
                ));
            }
            let e = g.entry(key.clone()).or_insert(0);
            let old = key.seed(*e);
            *e += 1;
            (old, *e)
        };
        // New generation => new SOCKS identity => new circuit for this key only.
        s.attacher.retire_seed(&old_seed).await;
        Ok(new_gen)
    }

    async fn forget_isolation(&self, key: &IsolationKey) {
        let seed = {
            let mut g = lock(&self.generations);
            // Remove the counter (no unbounded growth) and retire the identity of the generation
            // it was on, so a later endpoint reusing the id starts clean.
            let gen = g.remove(key).unwrap_or(0);
            key.seed(gen)
        };
        let session = lock(&self.session).clone();
        match session {
            Some(s) => s.attacher.retire_seed(&seed).await,
            None => {
                self.registry.remove_seed(&seed);
            }
        }
    }

    async fn available_countries(&self) -> Result<Vec<CountryCode>> {
        let s = self.ready_session()?;
        if let Some((at, v)) = lock(&self.countries).as_ref() {
            if at.elapsed() < self.cfg.countries_cache_ttl {
                return Ok(v.clone());
            }
        }
        let ns = s.ctl.getinfo_one("ns/all").await?;
        let v = Self::countries_of(&s, &parse_ns(&ns)).await?;
        *lock(&self.countries) = Some((Instant::now(), v.clone()));
        Ok(v)
    }

    async fn network_info(&self) -> Result<NetworkInfo> {
        if let Some(v) = self.netinfo.fresh(cirquora_engine::netinfo::NETINFO_TTL) {
            return Ok(v);
        }
        let Ok(s) = self.ready_session() else {
            return Ok(NetworkInfo::default());
        };
        // Control-port only (local IPC); the consensus is already in tor's memory.
        let ns = s.ctl.getinfo_one("ns/all").await?;
        let relays = parse_ns(&ns);
        let (total, exits) = relay_counts(&relays);
        let cached = lock(&self.countries)
            .as_ref()
            .and_then(|(at, v)| (at.elapsed() < self.cfg.countries_cache_ttl).then(|| v.clone()));
        let countries = match cached {
            Some(v) => Some(v),
            None => match Self::countries_of(&s, &relays).await {
                Ok(v) => {
                    *lock(&self.countries) = Some((Instant::now(), v.clone()));
                    Some(v)
                }
                Err(_) => None, // GeoIP data unavailable: leave the field unknown
            },
        };
        Ok(self.netinfo.put(NetworkInfo {
            relays_known: Some(total),
            exit_relays_known: Some(exits),
            exit_countries_known: countries.map(|v| v.len() as u64),
            taken_at: Some(cirquora_engine::netinfo::unix_now()),
        }))
    }

    async fn probe_exit(&self, opts: &StreamOptions) -> Result<ExitInfo> {
        // Authenticated probe (HTTPS, pinned hostnames, two independent sources that must agree).
        // Both source streams share the endpoint identity, hence the same circuit/exit.
        let fut = cirquora_engine::probe::probe_exit_ip(&self.cfg.probe, |t| {
            let opts = opts.clone();
            async move { self.connect(&t, &opts).await }
        });
        let ip = tokio::time::timeout(self.cfg.probe_timeout, fut)
            .await
            .map_err(|_| CirquoraError::Timeout("exit probe".into()))??;
        let ip = Some(ip);
        // Country of the *measured* IP via tor's own GeoIP; None if unknown. Never guessed.
        let country = match ip {
            Some(ip) => self.ready_session()?.attacher.country_of_ip(ip).await,
            None => None,
        };
        Ok(ExitInfo {
            ip,
            country,
            ..ExitInfo::default()
        })
    }
}

enum SocksIoOrProto {
    Io(std::io::Error),
    Socks(SocksError),
}

impl From<std::io::Error> for SocksIoOrProto {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}
