use crate::config::ArtiConfig;
use crate::isolation::IsolationMap;
use crate::policy::{select_exit_country, ExitSelection};
use crate::status::map_bootstrap;
use arti_client::{BootstrapBehavior, ErrorKind, HasKind, StreamPrefs, TorClient};
use async_trait::async_trait;
use cirquora_core::{
    CirquoraError, CountryCode, EngineKind, EngineState, ExitInfo, NetworkInfo, Result,
};
use cirquora_engine::{BoxStream, StreamOptions, TargetAddr, TorEngine};
use cirquora_engine::{RelayEndpoints, RelayRegistry, MAX_RELAY_ENDPOINTS};
use futures::StreamExt;
use std::collections::BTreeSet;
use std::net::IpAddr;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::sync::{watch, Mutex};
use tokio_util::sync::CancellationToken;
use tor_geoip::HasCountryCode;
use tor_rtcompat::PreferredRuntime;

type Client = TorClient<crate::gate::GatedRuntime>;

/// Real Tor backend on top of Arti. See crate docs.
pub struct ArtiEngine {
    cfg: ArtiConfig,
    state_tx: watch::Sender<EngineState>,
    /// Serializes start/stop.
    lifecycle: Mutex<()>,
    client: StdMutex<Option<Arc<Client>>>,
    cancel: StdMutex<CancellationToken>,
    isolation: StdMutex<IsolationMap>,
    /// Watches a Ready client for loss of directory info / liveness (see `spawn_monitor`).
    netinfo: cirquora_engine::netinfo::NetInfoCache,
    monitor: StdMutex<Option<tokio::task::JoinHandle<()>>>,
    /// Every relay address the client dials, announced by the pre-dial gate (see `gate`).
    relays: Arc<RelayRegistry>,
}

/// Aborts the wrapped task when dropped (also when a `start` future is cancelled).
struct AbortOnDrop(tokio::task::JoinHandle<()>);
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Resets a `Bootstrapping` state to `Stopped` if the `start` future is dropped mid-way, so
/// `state()` never claims a bootstrap that nobody is driving any more.
struct StartGuard<'a> {
    tx: &'a watch::Sender<EngineState>,
    armed: bool,
}
impl Drop for StartGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.tx.send_if_modified(|c| {
                if matches!(c, EngineState::Bootstrapping { .. }) {
                    *c = EngineState::Stopped;
                    true
                } else {
                    false
                }
            });
        }
    }
}

/// How long a Ready client may report "not ready for traffic" before the engine is `Failed`.
const UNHEALTHY_GRACE: Duration = Duration::from_secs(60);
const MONITOR_TICK: Duration = Duration::from_secs(5);

/// State transition for a client that was Ready, given its latest health.
/// `bad_for`: how long it has continuously been unhealthy (zero when healthy).
pub(crate) fn health_transition(
    cur: &EngineState,
    healthy: bool,
    bad_for: Duration,
    why: &str,
) -> Option<EngineState> {
    match cur {
        EngineState::Ready if !healthy && bad_for >= UNHEALTHY_GRACE => Some(EngineState::Failed {
            reason: format!("tor client lost directory/network access: {why}"),
        }),
        // Recovered by itself: Arti keeps retrying in the background.
        EngineState::Failed { reason } if healthy && reason.starts_with("tor client lost") => {
            Some(EngineState::Ready)
        }
        _ => None,
    }
}

fn lock<T>(m: &StdMutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Map an Arti error kind to a Cirquora error. `geo_applied`: an exit-country restriction was set.
pub(crate) fn map_kind(kind: ErrorKind, geo_applied: bool, msg: String) -> CirquoraError {
    match kind {
        ErrorKind::TorNetworkTimeout | ErrorKind::ExitTimeout | ErrorKind::RemoteNetworkTimeout => {
            CirquoraError::Timeout(msg)
        }
        ErrorKind::NoPath if geo_applied => CirquoraError::NoExitForPolicy(msg),
        _ => CirquoraError::Engine(msg),
    }
}

/// Like [`map_kind`] for DNS operations: a name that does not exist is `NotFound` (NXDOMAIN).
pub(crate) fn map_resolve_kind(kind: ErrorKind, geo_applied: bool, msg: String) -> CirquoraError {
    match kind {
        ErrorKind::RemoteHostNotFound => CirquoraError::NotFound(msg),
        k => map_kind(k, geo_applied, msg),
    }
}

fn map_err(e: &arti_client::Error, geo_applied: bool) -> CirquoraError {
    map_kind(e.kind(), geo_applied, e.to_string())
}

impl ArtiEngine {
    pub fn new(cfg: ArtiConfig) -> Result<Self> {
        cfg.validate()?;
        // Arti's rustls runtime needs a process-wide crypto provider. Ignore Err: another
        // component already installed one, which is fine.
        let _ = rustls::crypto::ring::default_provider().install_default();
        let (state_tx, _) = watch::channel(EngineState::Stopped);
        let cap = cfg.max_isolation_tokens;
        Ok(Self {
            cfg,
            state_tx,
            lifecycle: Mutex::new(()),
            client: StdMutex::new(None),
            cancel: StdMutex::new(CancellationToken::new()),
            isolation: StdMutex::new(IsolationMap::new(cap)),
            netinfo: cirquora_engine::netinfo::NetInfoCache::new(),
            monitor: StdMutex::new(None),
            relays: Arc::new(RelayRegistry::new(MAX_RELAY_ENDPOINTS)),
        })
    }

    /// Keep `state()` truthful after bootstrap: if Arti reports the client can no longer carry
    /// traffic for `UNHEALTHY_GRACE` (consensus expired, network gone, runtime stalled), publish
    /// `Failed` (new connects then fail closed); publish `Ready` again when it recovers.
    fn spawn_monitor(&self, client: &Client) {
        let mut events = client.bootstrap_events();
        let tx = self.state_tx.clone();
        let h = tokio::spawn(async move {
            let mut bad_since: Option<tokio::time::Instant> = None;
            let mut healthy = true;
            let mut why = String::new();
            loop {
                match tokio::time::timeout(MONITOR_TICK, events.next()).await {
                    Ok(Some(st)) => {
                        healthy = st.ready_for_traffic();
                        why = st
                            .blocked()
                            .map(|b| b.to_string())
                            .unwrap_or_else(|| st.to_string());
                    }
                    Ok(None) => {
                        // Event stream ended while the engine still holds the client: it died.
                        healthy = false;
                        why = "client event stream closed".into();
                        bad_since = Some(tokio::time::Instant::now() - UNHEALTHY_GRACE);
                    }
                    Err(_) => {}
                }
                if healthy {
                    bad_since = None;
                } else {
                    bad_since.get_or_insert_with(tokio::time::Instant::now);
                }
                let bad_for = bad_since.map_or(Duration::ZERO, |t| t.elapsed());
                tx.send_if_modified(|cur| match health_transition(cur, healthy, bad_for, &why) {
                    Some(n) => {
                        *cur = n;
                        true
                    }
                    None => false,
                });
                if !healthy && bad_for >= UNHEALTHY_GRACE && why == "client event stream closed" {
                    return;
                }
            }
        });
        if let Some(old) = lock(&self.monitor).replace(h) {
            old.abort();
        }
    }

    fn stop_monitor(&self) {
        if let Some(h) = lock(&self.monitor).take() {
            h.abort();
        }
    }

    /// Drop a previous (stale/failed) client and wait until it released the state directory,
    /// otherwise a new client could not take the lock.
    async fn release_old_client(&self) {
        self.stop_monitor();
        let old = lock(&self.client).take();
        if let Some(c) = old {
            let stopped = c.wait_for_stop();
            drop(c);
            if tokio::time::timeout(Duration::from_secs(10), stopped)
                .await
                .is_err()
            {
                tracing::warn!("previous arti client did not release its state lock within 10s");
            }
        }
    }

    fn ready_client(&self) -> Result<Arc<Client>> {
        if *self.state_tx.borrow() != EngineState::Ready {
            return Err(CirquoraError::Engine("tor client is not ready".into()));
        }
        lock(&self.client)
            .clone()
            .ok_or_else(|| CirquoraError::Engine("tor client is not running".into()))
    }

    /// Countries with at least one exit-capable relay in the current netdir (genuine GeoIP data).
    fn exit_countries(client: &Client) -> BTreeSet<CountryCode> {
        let mut out = BTreeSet::new();
        let Ok(dir) = client.dirmgr() else { return out };
        let Ok(nd) = dir.timely_netdir() else {
            return out;
        };
        for relay in nd.relays() {
            if !relay.low_level_details().is_flagged_exit() {
                continue;
            }
            if !relay.low_level_details().ipv4_policy().allows_some_port() {
                continue;
            }
            if let Some(cc) = relay.country_code() {
                if let Some(c) = CountryCode::new(cc.as_ref()) {
                    out.insert(c);
                }
            }
        }
        out
    }

    /// One pass over the current netdir: relay count, usable exits (Exit flag and an IPv4
    /// policy that allows some port, the same rule as `exit_countries`) and their countries.
    /// `None` fields when there is no timely netdir yet.
    fn compute_network_info(client: &Client) -> NetworkInfo {
        let Ok(dir) = client.dirmgr() else {
            return NetworkInfo::default();
        };
        let Ok(nd) = dir.timely_netdir() else {
            return NetworkInfo::default();
        };
        let (mut total, mut exits) = (0u64, 0u64);
        let mut countries = BTreeSet::new();
        for relay in nd.relays() {
            total += 1;
            let d = relay.low_level_details();
            if !d.is_flagged_exit() || !d.ipv4_policy().allows_some_port() {
                continue;
            }
            exits += 1;
            if let Some(cc) = relay.country_code() {
                countries.insert(cc.as_ref().to_string());
            }
        }
        NetworkInfo {
            relays_known: Some(total),
            exit_relays_known: Some(exits),
            exit_countries_known: Some(countries.len() as u64),
            taken_at: Some(cirquora_engine::netinfo::unix_now()),
        }
    }

    fn prefs(&self, client: &Client, opts: &StreamOptions) -> Result<(StreamPrefs, ExitSelection)> {
        let known = if opts.geo.is_unrestricted() {
            BTreeSet::new()
        } else {
            Self::exit_countries(client)
        };
        let (token, generation) = lock(&self.isolation).token_and_generation(&opts.isolation);
        // Generation is part of the seed so a rotation may also move a multi-country policy
        // to another allowed country.
        let selection = select_exit_country(&opts.geo, &known, &opts.isolation.seed(generation))?;
        if !opts.geo.is_unrestricted() && selection == ExitSelection::Any {
            tracing::warn!("non-strict geo policy not expressible; connecting without restriction");
        }
        let mut prefs = StreamPrefs::new();
        prefs.set_isolation(token);
        if let ExitSelection::Country(c) = &selection {
            let cc: arti_client::CountryCode = c.as_str().parse().map_err(|e| {
                CirquoraError::Engine(format!("country {c} not accepted by arti: {e}"))
            })?;
            prefs.exit_country(cc);
        }
        Ok((prefs, selection))
    }

    /// Run one DNS operation with the connect-path isolation and geo preferences. Same policy
    /// as `connect_inner`: strict policies fail closed, a non-strict one that cannot be
    /// expressed is retried once without the country restriction.
    async fn dns_op<T, F, Fut>(
        &self,
        client: &Arc<Client>,
        opts: &StreamOptions,
        what: &str,
        op: F,
    ) -> Result<T>
    where
        F: Fn(Arc<Client>, StreamPrefs) -> Fut,
        Fut: std::future::Future<Output = std::result::Result<T, arti_client::Error>>,
    {
        let (prefs, selection) = self.prefs(client, opts)?;
        let geo_applied = matches!(selection, ExitSelection::Country(_));
        let run = |prefs: StreamPrefs, geo: bool| {
            let fut = op(client.clone(), prefs);
            async move {
                match tokio::time::timeout(self.cfg.connect_timeout, fut).await {
                    Err(_) => Err(CirquoraError::Timeout(what.to_string())),
                    Ok(Ok(v)) => Ok(v),
                    Ok(Err(e)) => Err(map_resolve_kind(e.kind(), geo, e.to_string())),
                }
            }
        };
        let first = run(prefs.clone(), geo_applied).await;
        let result = match first {
            Err(CirquoraError::NoExitForPolicy(_)) if !opts.geo.strict => {
                tracing::warn!("no exit in selected country; relaxing (non-strict policy)");
                let token = lock(&self.isolation).token_for(&opts.isolation);
                let mut p = StreamPrefs::new();
                p.set_isolation(token);
                return run(p, false).await;
            }
            other => other,
        };
        // A "non-transient resolve error" comes from the exit's own resolver, which may be
        // broken or filtered; it is not proof the name does not exist. Ask other exits (fresh
        // circuits, same geo preferences) before believing it.
        let mut last = match result {
            Err(CirquoraError::NotFound(m)) => m,
            other => return other,
        };
        let extra = cirquora_engine::resolve::nxdomain_confirmations(geo_applied);
        for _ in 0..extra {
            let mut p = prefs.clone();
            p.set_isolation(arti_client::IsolationToken::new());
            match run(p, geo_applied).await {
                Err(CirquoraError::NotFound(m)) => last = m,
                other => return other,
            }
        }
        Err(cirquora_engine::resolve::not_found_verdict(
            geo_applied,
            extra + 1,
            last,
        ))
    }

    async fn connect_inner(
        &self,
        client: &Arc<Client>,
        target: &TargetAddr,
        opts: &StreamOptions,
    ) -> Result<BoxStream> {
        let (prefs, selection) = self.prefs(client, opts)?;
        let geo_applied = matches!(selection, ExitSelection::Country(_));
        let attempt = |prefs: StreamPrefs| async move {
            let fut = async {
                match target {
                    TargetAddr::Domain(d, p) => {
                        client.connect_with_prefs((d.as_str(), *p), &prefs).await
                    }
                    TargetAddr::Ip(a) => {
                        client
                            .connect_with_prefs(a.to_string().as_str(), &prefs)
                            .await
                    }
                }
            };
            tokio::time::timeout(self.cfg.connect_timeout, fut).await
        };
        let res = match attempt(prefs).await {
            Err(_) => Err(CirquoraError::Timeout(format!("connect to {target}"))),
            Ok(Ok(s)) => Ok(s),
            Ok(Err(e)) => Err(map_err(&e, geo_applied)),
        };
        match res {
            Ok(s) => Ok(Box::new(s)),
            // Non-strict + country pick failed: retry once without country (policy is best effort).
            Err(CirquoraError::NoExitForPolicy(_)) if !opts.geo.strict => {
                tracing::warn!("no exit in selected country; relaxing (non-strict policy)");
                let token = lock(&self.isolation).token_for(&opts.isolation);
                let mut p = StreamPrefs::new();
                p.set_isolation(token);
                match attempt(p).await {
                    Err(_) => Err(CirquoraError::Timeout(format!("connect to {target}"))),
                    Ok(Ok(s)) => Ok(Box::new(s) as BoxStream),
                    Ok(Err(e)) => Err(map_err(&e, false)),
                }
            }
            Err(e) => Err(e),
        }
    }
}

#[async_trait]
impl TorEngine for ArtiEngine {
    fn kind(&self) -> EngineKind {
        EngineKind::Arti
    }

    async fn start(&self) -> Result<()> {
        let _g = self.lifecycle.lock().await;
        if *self.state_tx.borrow() == EngineState::Ready && lock(&self.client).is_some() {
            return Ok(());
        }
        // A client that went Failed (or a half-dead one) must release the state dir first.
        self.release_old_client().await;
        let token = CancellationToken::new();
        *lock(&self.cancel) = token.clone();
        let mut guard = StartGuard {
            tx: &self.state_tx,
            armed: true,
        };
        self.state_tx.send_replace(EngineState::Bootstrapping {
            percent: 0,
            note: "starting".into(),
        });
        let result = self.bootstrap(&token).await;
        guard.armed = false;
        match result {
            Ok(client) => {
                self.spawn_monitor(&client);
                *lock(&self.client) = Some(client);
                self.state_tx.send_replace(EngineState::Ready);
                Ok(())
            }
            Err(e) => {
                *lock(&self.client) = None;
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
        lock(&self.cancel).cancel();
        let _g = self.lifecycle.lock().await;
        if matches!(*self.state_tx.borrow(), EngineState::Stopped) && lock(&self.client).is_none() {
            return Ok(());
        }
        self.state_tx.send_replace(EngineState::Stopping);
        self.stop_monitor();
        let client = lock(&self.client).take();
        if let Some(c) = client {
            // Dropping the last handle shuts the client down and releases the state lock.
            let stopped = c.wait_for_stop();
            drop(c);
            if tokio::time::timeout(Duration::from_secs(10), stopped)
                .await
                .is_err()
            {
                tracing::warn!("arti client did not release its state lock within 10s");
            }
        }
        lock(&self.isolation).clear();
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
        self.relays.ack(generation);
    }

    fn state(&self) -> watch::Receiver<EngineState> {
        self.state_tx.subscribe()
    }

    async fn connect(&self, target: &TargetAddr, opts: &StreamOptions) -> Result<BoxStream> {
        let client = self.ready_client()?;
        self.connect_inner(&client, target, opts).await
    }

    async fn resolve(&self, name: &str, opts: &StreamOptions) -> Result<Vec<IpAddr>> {
        use cirquora_engine::resolve::{bound_answers, validate_name, ResolveName};
        let host = match validate_name(name)? {
            ResolveName::Ip(ip) => return Ok(vec![ip]),
            ResolveName::Host(h) => h,
        };
        let client = self.ready_client()?;
        let what = format!("resolve {host}");
        let ips = self
            .dns_op(&client, opts, &what, |c, prefs| {
                let h = host.clone();
                async move { c.resolve_with_prefs(&h, &prefs).await }
            })
            .await?;
        let ips = bound_answers(ips);
        if ips.is_empty() {
            return Err(CirquoraError::NotFound(host));
        }
        Ok(ips)
    }

    async fn resolve_ptr(&self, ip: IpAddr, opts: &StreamOptions) -> Result<Vec<String>> {
        let client = self.ready_client()?;
        let what = format!("reverse resolve {ip}");
        let mut names = self
            .dns_op(&client, opts, &what, |c, prefs| async move {
                c.resolve_ptr_with_prefs(ip, &prefs).await
            })
            .await?;
        names.truncate(cirquora_engine::resolve::MAX_PTR_ANSWERS);
        if names.is_empty() {
            return Err(CirquoraError::NotFound(ip.to_string()));
        }
        Ok(names)
    }

    async fn network_info(&self) -> Result<NetworkInfo> {
        if let Some(v) = self.netinfo.fresh(cirquora_engine::netinfo::NETINFO_TTL) {
            return Ok(v);
        }
        // No client (not started / stopped): nothing known, not an error.
        let Ok(client) = self.ready_client() else {
            return Ok(NetworkInfo::default());
        };
        // CPU-only walk of the in-memory netdir, off the async workers.
        let info = tokio::task::spawn_blocking(move || Self::compute_network_info(&client))
            .await
            .map_err(|e| CirquoraError::Engine(format!("network info task: {e}")))?;
        Ok(self.netinfo.put(info))
    }

    async fn refresh_circuits(&self) -> Result<()> {
        // "New identity": forget all tokens; every key gets a fresh IsolationToken, so new
        // streams can never reuse circuits that carried earlier streams. Existing streams
        // are left running (like C Tor's NEWNYM).
        self.ready_client()?;
        lock(&self.isolation).clear();
        Ok(())
    }

    async fn forget_isolation(&self, key: &cirquora_engine::IsolationKey) {
        lock(&self.isolation).forget(key);
    }

    async fn rotate_isolation(&self, key: &cirquora_engine::IsolationKey) -> Result<u64> {
        // Only this key gets a new IsolationToken: its next streams cannot reuse circuits that
        // carried earlier streams, while every other endpoint keeps its circuits. Existing
        // streams are left running.
        self.ready_client()?;
        Ok(lock(&self.isolation).rotate(key))
    }

    async fn available_countries(&self) -> Result<Vec<CountryCode>> {
        let client = self.ready_client()?;
        Ok(Self::exit_countries(&client).into_iter().collect())
    }

    async fn probe_exit(&self, opts: &StreamOptions) -> Result<ExitInfo> {
        // Authenticated probe (HTTPS, pinned hostnames, two independent sources that must agree).
        // Every source stream uses the same isolation/geo options, i.e. the same exit.
        let fut = cirquora_engine::probe::probe_exit_ip(&self.cfg.probe, |t| {
            let opts = opts.clone();
            async move { self.connect(&t, &opts).await }
        });
        let ip = tokio::time::timeout(self.cfg.probe_timeout, fut)
            .await
            .map_err(|_| CirquoraError::Timeout("exit probe".into()))??;
        let ip = Some(ip);
        // Country: GeoIP lookup (embedded Tor GeoIP DB) of the *measured* exit IP; None if unknown.
        let country = ip.and_then(|ip| {
            tor_geoip::GeoipDb::new_embedded()
                .lookup_country_code(ip)
                .and_then(|c| CountryCode::new(c.as_ref()))
        });
        Ok(ExitInfo {
            ip,
            country,
            ..ExitInfo::default()
        })
    }
}

impl ArtiEngine {
    async fn bootstrap(&self, token: &CancellationToken) -> Result<Arc<Client>> {
        let arti_cfg = self.cfg.to_arti()?;
        // Gate: every relay dial of the client is announced to `self.relays` before the SYN.
        let runtime = crate::gate::gated_runtime(
            &PreferredRuntime::current()
                .map_err(|e| CirquoraError::Engine(format!("tokio runtime: {e}")))?,
            self.relays.clone(),
        );
        self.relays.set_complete(true);
        let client = TorClient::with_runtime(runtime)
            .config(arti_cfg)
            .bootstrap_behavior(BootstrapBehavior::Manual)
            .create_unbootstrapped_async()
            .await
            .map_err(|e| map_err(&e, false))?;

        // Forward progress events into the engine state while bootstrapping.
        let mut events = client.bootstrap_events();
        let tx = self.state_tx.clone();
        let fwd = AbortOnDrop(tokio::spawn(async move {
            while let Some(st) = events.next().await {
                let blocked = st.blocked().map(|b| b.to_string());
                let next = map_bootstrap(st.as_frac(), blocked, &st.to_string());
                tx.send_if_modified(|cur| {
                    if matches!(cur, EngineState::Bootstrapping { .. }) && *cur != next {
                        *cur = next;
                        true
                    } else {
                        false
                    }
                });
            }
        }));

        let outcome = tokio::select! {
            _ = token.cancelled() => Err(CirquoraError::Cancelled),
            r = tokio::time::timeout(self.cfg.bootstrap_timeout, client.bootstrap()) => match r {
                Err(_) => Err(CirquoraError::Timeout(format!(
                    "bootstrap exceeded {:?}", self.cfg.bootstrap_timeout))),
                Ok(Err(e)) => Err(map_err(&e, false)),
                Ok(Ok(())) => Ok(()),
            },
        };
        drop(fwd);
        match outcome {
            Ok(()) => Ok(client),
            Err(e) => {
                let stopped = client.wait_for_stop();
                drop(client);
                let _ = tokio::time::timeout(Duration::from_secs(5), stopped).await;
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cirquora_core::GeoPolicy;
    use cirquora_engine::IsolationKey;

    fn engine() -> ArtiEngine {
        ArtiEngine::new(ArtiConfig::new(
            "/tmp/cq-arti-test/state",
            "/tmp/cq-arti-test/cache",
        ))
        .unwrap()
    }

    #[test]
    fn config_builds_for_arti() {
        let c = ArtiConfig::new("/tmp/x/state", "/tmp/x/cache");
        c.to_arti().unwrap();
    }

    #[test]
    fn config_validation() {
        let mut c = ArtiConfig::new("/tmp/x/s", "/tmp/x/c");
        c.probe.primary_url = "http://x".into();
        assert_eq!(c.validate().unwrap_err().code(), "invalid_config");
        let mut c = ArtiConfig::new("/tmp/x/s", "/tmp/x/c");
        c.max_isolation_tokens = 0;
        assert!(c.validate().is_err());
        assert!(ArtiConfig::new("", "/c").validate().is_err());
    }

    #[test]
    fn health_transitions_keep_state_truthful() {
        let g = UNHEALTHY_GRACE;
        let ready = EngineState::Ready;
        assert_eq!(health_transition(&ready, true, Duration::ZERO, ""), None);
        assert_eq!(
            health_transition(&ready, false, g / 2, "x"),
            None,
            "within grace"
        );
        let failed = health_transition(&ready, false, g, "no consensus").unwrap();
        assert!(
            matches!(&failed, EngineState::Failed { reason } if reason.contains("no consensus"))
        );
        assert_eq!(
            health_transition(&failed, true, Duration::ZERO, ""),
            Some(EngineState::Ready)
        );
        // Failures that did not come from the monitor (bootstrap errors) are never "healed".
        let boot = EngineState::Failed {
            reason: "bootstrap exceeded".into(),
        };
        assert_eq!(health_transition(&boot, true, Duration::ZERO, ""), None);
        assert_eq!(health_transition(&EngineState::Stopped, false, g, ""), None);
    }

    #[tokio::test]
    async fn relay_endpoints_are_empty_and_incomplete_before_start() {
        let e = engine();
        let r = e.relay_endpoints().await.unwrap();
        assert!(r.endpoints.is_empty() && !r.complete && r.generation == 0);
        assert!(!e.relay_endpoints_changed().has_changed().unwrap());
    }

    #[tokio::test]
    async fn network_info_is_unknown_before_start() {
        let dir = std::env::temp_dir().join(format!("cq-arti-ni-{}", std::process::id()));
        let e = ArtiEngine::new(ArtiConfig::new(dir.join("s"), dir.join("c"))).unwrap();
        assert_eq!(e.network_info().await.unwrap(), NetworkInfo::default());
    }

    #[test]
    fn not_found_verdicts() {
        assert!(matches!(
            cirquora_engine::resolve::not_found_verdict(false, 3, "x".into()),
            CirquoraError::NotFound(_)
        ));
        let e = cirquora_engine::resolve::not_found_verdict(true, 7, "x".into());
        assert!(matches!(e, CirquoraError::Engine(_)), "{e:?}");
        assert!(
            cirquora_engine::resolve::nxdomain_confirmations(true)
                > cirquora_engine::resolve::nxdomain_confirmations(false)
        );
        // an exit-selection failure is never NotFound, with or without geo
        for geo in [true, false] {
            let e = map_resolve_kind(ErrorKind::NoPath, geo, "x".into());
            assert!(!matches!(e, CirquoraError::NotFound(_)));
        }
        assert!(matches!(
            map_resolve_kind(ErrorKind::NoPath, true, "x".into()),
            CirquoraError::NoExitForPolicy(_)
        ));
    }

    #[test]
    fn resolve_error_mapping() {
        assert_eq!(
            map_resolve_kind(ErrorKind::RemoteHostNotFound, false, "x".into()).code(),
            "not_found"
        );
        assert_eq!(
            map_resolve_kind(ErrorKind::RemoteHostResolutionFailed, false, "x".into()).code(),
            "engine"
        );
        assert_eq!(
            map_resolve_kind(ErrorKind::ExitTimeout, false, "x".into()).code(),
            "timeout"
        );
    }

    #[test]
    fn error_mapping() {
        assert_eq!(
            map_kind(ErrorKind::ExitTimeout, false, "x".into()).code(),
            "timeout"
        );
        assert_eq!(
            map_kind(ErrorKind::NoPath, true, "x".into()).code(),
            "no_exit_for_policy"
        );
        assert_eq!(
            map_kind(ErrorKind::NoPath, false, "x".into()).code(),
            "engine"
        );
        assert_eq!(
            map_kind(ErrorKind::TorAccessFailed, true, "x".into()).code(),
            "engine"
        );
    }

    #[tokio::test]
    async fn initial_state_and_fail_closed_before_start() {
        let e = engine();
        assert_eq!(e.kind(), EngineKind::Arti);
        assert_eq!(*e.state().borrow(), EngineState::Stopped);
        let opts = StreamOptions {
            isolation: IsolationKey("a".into()),
            geo: GeoPolicy::default(),
        };
        let r = e
            .connect(&TargetAddr::Domain("example.com".into(), 80), &opts)
            .await;
        assert_eq!(r.err().unwrap().code(), "engine");
        assert!(e.refresh_circuits().await.is_err());
        assert!(e.rotate_isolation(&opts.isolation).await.is_err());
        assert!(e.available_countries().await.is_err());
        assert!(e.resolve("example.com", &opts).await.is_err());
        assert!(e
            .resolve_ptr("8.8.8.8".parse().unwrap(), &opts)
            .await
            .is_err());
        assert!(matches!(
            e.resolve("bad name", &opts).await,
            Err(CirquoraError::InvalidConfig(_))
        ));
        // An IP literal needs no network and no running client.
        assert_eq!(
            e.resolve("9.9.9.9", &opts).await.unwrap(),
            vec!["9.9.9.9".parse::<IpAddr>().unwrap()]
        );
        e.stop().await.unwrap();
        assert_eq!(*e.state().borrow(), EngineState::Stopped);
    }
}
