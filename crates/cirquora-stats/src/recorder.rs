//! Write side: non-blocking inputs, in-memory aggregation, batched transactional writes, retention.

use crate::store::{now_secs, Shared, StatsStore};
use cirquora_core::{NetworkInfo, Result, StatsSettings};
use cirquora_storage::{
    EndpointHourlyDelta, ExitHourlyDelta, ExitUpsert, HourlyDelta, StatsBatch, StatsCaps, Storage,
    LATENCY_BOUNDS_MS,
};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch};

/// Longest gap credited as "held" time between two observations of the same exit.
const MAX_HOLD_GAP_SECS: i64 = 3600;
const UNATTRIBUTED_SOURCE_CAP: usize = 4096;

#[derive(Clone, Debug)]
pub struct StatsConfig {
    /// Bounded input queue; overflow drops and counts events.
    pub queue_capacity: usize,
    pub flush_interval: Duration,
    /// Flush as soon as this many events are pending.
    pub flush_events: usize,
    pub prune_interval: Duration,
    pub caps: StatsCaps,
}

impl Default for StatsConfig {
    fn default() -> Self {
        Self {
            queue_capacity: 16_384,
            flush_interval: Duration::from_secs(5),
            flush_events: 500,
            prune_interval: Duration::from_secs(24 * 3600),
            caps: StatsCaps::default(),
        }
    }
}

enum Event {
    Exit {
        source: String,
        ip: IpAddr,
        country: Option<String>,
        asn: Option<u32>,
        asn_org: Option<String>,
        city: Option<String>,
        latency_ms: Option<u32>,
        ts: i64,
    },
    Identity {
        source: String,
        new_ip: Option<IpAddr>,
        ts: i64,
    },
    Traffic {
        source: String,
        bytes_in: u64,
        bytes_out: u64,
        connections: u64,
        ts: i64,
    },
    Probe {
        ok: bool,
        latency_ms: Option<u32>,
        ts: i64,
    },
    Session(i64),
    Uptime(u64, i64),
    Duplicate(i64),
    Network(NetworkInfo),
    /// Flush now and acknowledge.
    Flush(oneshot::Sender<()>),
    /// Drop attribution state (collection was switched off).
    Forget,
}

struct Inner {
    tx: mpsc::Sender<Event>,
    shared: Arc<Shared>,
    dropped: AtomicU64,
    write_errors: AtomicU64,
}

/// Cheap clone-able handle for the hot path. Every method is non-blocking.
#[derive(Clone)]
pub struct StatsRecorder {
    inner: Arc<Inner>,
}

impl StatsRecorder {
    fn send(&self, ev: Event) {
        if !self.inner.shared.enabled.load(Ordering::Relaxed) {
            return;
        }
        if self.inner.tx.try_send(ev).is_err() {
            self.inner.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// A probe measured `ip` as the current exit of `endpoint_or_lane`.
    #[allow(clippy::too_many_arguments)]
    pub fn exit_observed(
        &self,
        endpoint_or_lane: &str,
        ip: IpAddr,
        country: Option<&str>,
        asn: Option<u32>,
        asn_org: Option<&str>,
        city: Option<&str>,
        latency_ms: Option<u32>,
        ts: i64,
    ) {
        self.send(Event::Exit {
            source: endpoint_or_lane.to_owned(),
            ip,
            country: country.map(str::to_ascii_uppercase),
            asn,
            asn_org: asn_org.map(str::to_owned),
            city: city.map(str::to_owned),
            latency_ms,
            ts,
        });
    }

    /// The source's identity changed. `old_ip` is informational; `new_ip` (if known) becomes the
    /// source's attribution target, `None` means "unknown until the next probe".
    pub fn identity_changed(
        &self,
        source: &str,
        _old_ip: Option<IpAddr>,
        new_ip: Option<IpAddr>,
        ts: i64,
    ) {
        self.send(Event::Identity {
            source: source.to_owned(),
            new_ip,
            ts,
        });
    }

    /// Bytes/connections moved by `source` (never destinations).
    pub fn traffic_delta(
        &self,
        source: &str,
        bytes_in: u64,
        bytes_out: u64,
        connections: u64,
        ts: i64,
    ) {
        if bytes_in == 0 && bytes_out == 0 && connections == 0 {
            return;
        }
        self.send(Event::Traffic {
            source: source.to_owned(),
            bytes_in,
            bytes_out,
            connections,
            ts,
        });
    }

    pub fn probe(&self, ok: bool, latency_ms: Option<u32>) {
        self.send(Event::Probe {
            ok,
            latency_ms,
            ts: now_secs(),
        });
    }
    pub fn session_started(&self) {
        self.send(Event::Session(now_secs()));
    }
    pub fn engine_ready_secs(&self, delta: u64) {
        if delta > 0 {
            self.send(Event::Uptime(delta, now_secs()));
        }
    }
    pub fn duplicate_unresolved(&self) {
        self.send(Event::Duplicate(now_secs()));
    }
    pub fn network_info(&self, info: NetworkInfo) {
        self.send(Event::Network(info));
    }

    /// Events dropped because the queue was full.
    pub fn dropped(&self) -> u64 {
        self.inner.dropped.load(Ordering::Relaxed)
    }
    /// Batches that failed to write (their events are lost, never retried unboundedly).
    pub fn write_errors(&self) -> u64 {
        self.inner.write_errors.load(Ordering::Relaxed)
    }
    pub fn is_enabled(&self) -> bool {
        self.inner.shared.enabled.load(Ordering::Relaxed)
    }

    /// Wait until everything queued so far is written (tests, shutdown, "export now").
    pub async fn flush(&self) {
        let (tx, rx) = oneshot::channel();
        if self.inner.tx.send(Event::Flush(tx)).await.is_ok() {
            let _ = rx.await;
        }
    }
}

/// Owns the writer task; hands out the recorder and the store.
pub struct Stats {
    recorder: StatsRecorder,
    store: StatsStore,
    settings: watch::Sender<StatsSettings>,
    task: tokio::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
    stop: watch::Sender<bool>,
}

impl Stats {
    /// Spawn the writer (must be called inside a Tokio runtime). Prunes once at start.
    pub fn start(storage: Storage, settings: StatsSettings, cfg: StatsConfig) -> Stats {
        let (tx, rx) = mpsc::channel(cfg.queue_capacity.max(16));
        let shared = Arc::new(Shared::default());
        shared.enabled.store(settings.enabled, Ordering::Relaxed);
        let inner = Arc::new(Inner {
            tx,
            shared: shared.clone(),
            dropped: AtomicU64::new(0),
            write_errors: AtomicU64::new(0),
        });
        let (settings_tx, settings_rx) = watch::channel(settings);
        let (stop_tx, stop_rx) = watch::channel(false);
        let writer = Writer {
            storage: storage.clone(),
            inner: inner.clone(),
            cfg,
            current: HashMap::new(),
            acc: Acc::default(),
            pending: 0,
        };
        let task = tokio::spawn(writer.run(rx, settings_rx, stop_rx));
        Stats {
            recorder: StatsRecorder { inner },
            store: StatsStore::with_shared(storage, shared),
            settings: settings_tx,
            task: tokio::sync::Mutex::new(Some(task)),
            stop: stop_tx,
        }
    }

    pub fn recorder(&self) -> StatsRecorder {
        self.recorder.clone()
    }
    pub fn store(&self) -> StatsStore {
        self.store.clone()
    }

    /// Live settings change: toggles collection immediately, retention applies at the next prune
    /// (which also runs right away when retention shrinks).
    pub fn set_settings(&self, s: StatsSettings) -> Result<()> {
        s.validate()?;
        let was = self
            .recorder
            .inner
            .shared
            .enabled
            .swap(s.enabled, Ordering::Relaxed);
        if was && !s.enabled {
            let _ = self.recorder.inner.tx.try_send(Event::Forget);
        }
        self.settings.send_replace(s);
        Ok(())
    }

    pub fn settings(&self) -> StatsSettings {
        self.settings.borrow().clone()
    }

    /// Flush pending events and stop the writer.
    pub async fn shutdown(&self) {
        let _ = self.stop.send(true);
        if let Some(t) = self.task.lock().await.take() {
            let _ = t.await;
        }
    }
}

#[derive(Default)]
struct ExitAcc {
    country: Option<String>,
    asn: Option<u32>,
    asn_org: Option<String>,
    city: Option<String>,
    first_seen: i64,
    last_seen: i64,
    times_used: u64,
    seconds_used: u64,
    bytes_in: u64,
    bytes_out: u64,
    connections: u64,
    latency_ms: Option<u32>,
}

#[derive(Default)]
struct Acc {
    exits: HashMap<IpAddr, ExitAcc>,
    exit_hourly: HashMap<(IpAddr, i64), ExitHourlyDelta>,
    hourly: HashMap<i64, HourlyDelta>,
    endpoint_hourly: HashMap<(String, i64), EndpointHourlyDelta>,
    latency: HashMap<(i64, u8), u64>,
    unattributed: (u64, u64, u64),
    sessions: u64,
    uptime: u64,
    network: Option<NetworkInfo>,
    min_ts: Option<i64>,
}

struct Cur {
    ip: IpAddr,
    last_ts: i64,
}

struct Writer {
    storage: Storage,
    inner: Arc<Inner>,
    cfg: StatsConfig,
    /// Source -> its current exit (attribution target).
    current: HashMap<String, Cur>,
    acc: Acc,
    pending: usize,
}

fn bin(ms: u32) -> u8 {
    if ms <= LATENCY_BOUNDS_MS[0] {
        0
    } else if ms <= LATENCY_BOUNDS_MS[1] {
        1
    } else {
        2
    }
}

impl Writer {
    fn touch(&mut self, ts: i64) {
        self.acc.min_ts = Some(self.acc.min_ts.map_or(ts, |m| m.min(ts)));
        self.pending += 1;
    }

    fn exit_entry(&mut self, ip: IpAddr, ts: i64) -> &mut ExitAcc {
        let e = self.acc.exits.entry(ip).or_insert_with(|| ExitAcc {
            first_seen: ts,
            last_seen: ts,
            ..Default::default()
        });
        e.first_seen = e.first_seen.min(ts);
        e.last_seen = e.last_seen.max(ts);
        e
    }

    fn exit_hourly_entry(&mut self, ip: IpAddr, hour: i64) -> &mut ExitHourlyDelta {
        self.acc
            .exit_hourly
            .entry((ip, hour))
            .or_insert_with(|| ExitHourlyDelta {
                ip,
                bucket_hour: hour,
                bytes_in: 0,
                bytes_out: 0,
                connections: 0,
                times_used: 0,
                seconds_used: 0,
            })
    }

    fn publish_live(&self) {
        let mut ips: Vec<IpAddr> = self.current.values().map(|c| c.ip).collect();
        ips.sort();
        ips.dedup();
        self.inner
            .shared
            .live_ips
            .store(ips.len() as u32, Ordering::Relaxed);
    }

    fn handle(&mut self, ev: Event) {
        match ev {
            Event::Exit {
                source,
                ip,
                country,
                asn,
                asn_org,
                city,
                latency_ms,
                ts,
            } => {
                self.touch(ts);
                let hour = ts.div_euclid(3600);
                let (times, secs) = match self.current.get(&source) {
                    Some(c) if c.ip == ip => {
                        (0, (ts - c.last_ts).clamp(0, MAX_HOLD_GAP_SECS) as u64)
                    }
                    _ => (1, 0),
                };
                if self.current.len() < UNATTRIBUTED_SOURCE_CAP
                    || self.current.contains_key(&source)
                {
                    self.current.insert(source, Cur { ip, last_ts: ts });
                }
                let e = self.exit_entry(ip, ts);
                e.country = country.or(e.country.take());
                e.asn = asn.or(e.asn);
                e.asn_org = asn_org.or(e.asn_org.take());
                e.city = city.or(e.city.take());
                e.latency_ms = latency_ms.or(e.latency_ms);
                e.times_used += times;
                e.seconds_used += secs;
                let h = self.exit_hourly_entry(ip, hour);
                h.times_used += times;
                h.seconds_used += secs;
                self.publish_live();
            }
            Event::Identity { source, new_ip, ts } => {
                self.touch(ts);
                let hour = ts.div_euclid(3600);
                self.acc.hourly.entry(hour).or_default().identity_changes += 1;
                self.acc
                    .endpoint_hourly
                    .entry((source.clone(), hour))
                    .or_default()
                    .identity_changes += 1;
                match new_ip {
                    Some(ip) => {
                        let landing = self.current.get(&source).is_none_or(|c| c.ip != ip);
                        if landing {
                            self.exit_entry(ip, ts).times_used += 1;
                            self.exit_hourly_entry(ip, hour).times_used += 1;
                        }
                        if self.current.len() < UNATTRIBUTED_SOURCE_CAP
                            || self.current.contains_key(&source)
                        {
                            self.current.insert(source, Cur { ip, last_ts: ts });
                        }
                    }
                    None => {
                        self.current.remove(&source);
                    }
                }
                self.publish_live();
            }
            Event::Traffic {
                source,
                bytes_in,
                bytes_out,
                connections,
                ts,
            } => {
                self.touch(ts);
                let hour = ts.div_euclid(3600);
                let h = self.acc.hourly.entry(hour).or_default();
                h.bytes_in += bytes_in;
                h.bytes_out += bytes_out;
                h.connections += connections;
                let eh = self
                    .acc
                    .endpoint_hourly
                    .entry((source.clone(), hour))
                    .or_default();
                eh.bytes_in += bytes_in;
                eh.bytes_out += bytes_out;
                eh.connections += connections;
                if let Some(ip) = self.current.get(&source).map(|c| c.ip) {
                    let e = self.exit_entry(ip, ts);
                    e.bytes_in += bytes_in;
                    e.bytes_out += bytes_out;
                    e.connections += connections;
                    let x = self.exit_hourly_entry(ip, hour);
                    x.bytes_in += bytes_in;
                    x.bytes_out += bytes_out;
                    x.connections += connections;
                } else {
                    self.acc.unattributed.0 += bytes_in;
                    self.acc.unattributed.1 += bytes_out;
                    self.acc.unattributed.2 += connections;
                }
            }
            Event::Probe { ok, latency_ms, ts } => {
                self.touch(ts);
                let hour = ts.div_euclid(3600);
                let h = self.acc.hourly.entry(hour).or_default();
                if ok {
                    h.probes_ok += 1;
                    if let Some(ms) = latency_ms {
                        *self
                            .acc
                            .latency
                            .entry((ts.div_euclid(86_400), bin(ms)))
                            .or_default() += 1;
                    }
                } else {
                    h.probes_failed += 1;
                }
            }
            Event::Session(ts) => {
                self.touch(ts);
                self.acc.sessions += 1;
            }
            Event::Uptime(d, ts) => {
                self.touch(ts);
                self.acc.uptime += d;
            }
            Event::Duplicate(ts) => {
                self.touch(ts);
                self.acc
                    .hourly
                    .entry(ts.div_euclid(3600))
                    .or_default()
                    .duplicate_unresolved += 1;
            }
            Event::Network(n) => {
                self.pending += 1;
                self.acc.network = Some(n);
            }
            Event::Forget => {
                self.current.clear();
                self.publish_live();
            }
            Event::Flush(_) => unreachable!("handled by the loop"),
        }
    }

    async fn flush(&mut self) {
        if self.pending == 0 {
            return;
        }
        let acc = std::mem::take(&mut self.acc);
        self.pending = 0;
        let batch = StatsBatch {
            exits: acc
                .exits
                .into_iter()
                .map(|(ip, e)| ExitUpsert {
                    ip: Some(ip),
                    country: e.country,
                    asn: e.asn,
                    asn_org: e.asn_org,
                    city: e.city,
                    first_seen: e.first_seen,
                    last_seen: e.last_seen,
                    times_used: e.times_used,
                    seconds_used: e.seconds_used,
                    bytes_in: e.bytes_in,
                    bytes_out: e.bytes_out,
                    connections: e.connections,
                    latency_ms: e.latency_ms,
                })
                .collect(),
            exit_hourly: acc.exit_hourly.into_values().collect(),
            hourly: acc.hourly.into_iter().collect(),
            endpoint_hourly: acc
                .endpoint_hourly
                .into_iter()
                .map(|((id, h), d)| (id, h, d))
                .collect(),
            latency: acc
                .latency
                .into_iter()
                .map(|((d, b), n)| (d, b, n))
                .collect(),
            unattributed_in: acc.unattributed.0,
            unattributed_out: acc.unattributed.1,
            unattributed_connections: acc.unattributed.2,
            sessions: acc.sessions,
            uptime_secs: acc.uptime,
            network: acc.network,
            min_ts: acc.min_ts,
        };
        if let Err(e) = self.storage.stats_apply(&batch).await {
            self.inner.write_errors.fetch_add(1, Ordering::Relaxed);
            tracing::warn!(error = %e, "statistics batch dropped");
        }
    }

    async fn prune(&self, retention_days: u32) {
        match self
            .storage
            .stats_prune(retention_days, now_secs(), self.cfg.caps)
            .await
        {
            Ok(r) if r.exit_ips + r.hourly_rows > 0 => {
                tracing::info!(
                    exit_ips = r.exit_ips,
                    hourly_rows = r.hourly_rows,
                    "statistics pruned"
                )
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "statistics prune failed"),
        }
    }

    async fn run(
        mut self,
        mut rx: mpsc::Receiver<Event>,
        mut settings: watch::Receiver<StatsSettings>,
        mut stop: watch::Receiver<bool>,
    ) {
        let mut retention = settings.borrow().retention_days;
        self.prune(retention).await;
        let mut flush_tick = tokio::time::interval(self.cfg.flush_interval);
        flush_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        flush_tick.tick().await; // first tick is immediate
        let mut prune_tick = tokio::time::interval(self.cfg.prune_interval);
        prune_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        prune_tick.tick().await; // first tick is immediate; start-up prune already ran
        loop {
            tokio::select! {
                ev = rx.recv() => match ev {
                    None => break,
                    Some(Event::Flush(ack)) => {
                        // Drain everything already queued so a flush covers prior sends.
                        while let Ok(more) = rx.try_recv() {
                            match more {
                                Event::Flush(a2) => { self.flush().await; let _ = a2.send(()); }
                                other => self.handle(other),
                            }
                        }
                        self.flush().await;
                        let _ = ack.send(());
                    }
                    Some(ev) => {
                        self.handle(ev);
                        if self.pending >= self.cfg.flush_events {
                            self.flush().await;
                        }
                    }
                },
                _ = flush_tick.tick() => self.flush().await,
                _ = prune_tick.tick() => self.prune(retention).await,
                Ok(()) = settings.changed() => {
                    let new = settings.borrow_and_update().retention_days;
                    if new < retention {
                        self.prune(new).await;
                    }
                    retention = new;
                }
                Ok(()) = stop.changed() => {
                    if *stop.borrow() {
                        rx.close();
                        while let Some(ev) = rx.recv().await {
                            match ev {
                                Event::Flush(a) => { let _ = a.send(()); }
                                other => self.handle(other),
                            }
                        }
                        break;
                    }
                }
            }
        }
        self.flush().await;
    }
}
