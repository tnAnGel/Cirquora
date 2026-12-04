//! `TorEngine` abstraction: the single contract every Tor backend implements.
//!
//! One engine instance == one *Tor client*, shared by many proxy endpoints.
//! Endpoints are separated by an [`IsolationKey`], never by separate processes.

#[cfg(feature = "mock-engine")]
mod mock;
#[cfg(feature = "mock-engine")]
pub use mock::{MockBehavior, MockEngine};

pub mod netinfo;
pub mod probe;
pub mod relays;
pub mod resolve;

pub use relays::{RelayEndpoints, RelayRegistry, MAX_RELAY_ENDPOINTS};

use async_trait::async_trait;
use cirquora_core::{
    CountryCode, EngineKind, EngineState, ExitInfo, GeoPolicy, NetworkInfo, Result,
};
use std::fmt;
use std::net::IpAddr;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::watch;

/// Destination of a proxied stream. Domains are resolved by the Tor exit, never locally.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TargetAddr {
    Domain(String, u16),
    Ip(std::net::SocketAddr),
}
impl TargetAddr {
    pub fn port(&self) -> u16 {
        match self {
            Self::Domain(_, p) => *p,
            Self::Ip(a) => a.port(),
        }
    }
}
impl fmt::Display for TargetAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Domain(d, p) => write!(f, "{d}:{p}"),
            Self::Ip(a) => write!(f, "{a}"),
        }
    }
}

/// Streams with different keys must not share circuits.
///
/// A key identifies one endpoint (`proxy_id`). Engines additionally track a per-key
/// *generation* counter ([`TorEngine::rotate_isolation`]): the effective isolation identity is
/// `key + generation`, so bumping the generation gives that endpoint (and only that endpoint)
/// fresh circuits while every other key keeps its own.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct IsolationKey(pub String);

impl IsolationKey {
    /// Effective identity string for `generation`: `ep:{len}:{id}:g{generation}`.
    ///
    /// The id is length-prefixed and there is no generation-0 special case, so the mapping
    /// `(id, generation) -> seed` is injective for arbitrary strings (parse: `ep:`, decimal length,
    /// `:`, exactly `len` bytes of id, `:g`, decimal generation). Used by engines to derive stable
    /// per-generation choices (country pick, SOCKS identity).
    pub fn seed(&self, generation: u64) -> String {
        format!("ep:{}:{}:g{generation}", self.0.len(), self.0)
    }
}

#[derive(Clone, Debug)]
pub struct StreamOptions {
    pub isolation: IsolationKey,
    pub geo: GeoPolicy,
}

pub trait AsyncStream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> AsyncStream for T {}
pub type BoxStream = Box<dyn AsyncStream>;

#[async_trait]
pub trait TorEngine: Send + Sync {
    fn kind(&self) -> EngineKind;

    /// Bootstrap the Tor client. Idempotent; resolves when `Ready` or fails.
    async fn start(&self) -> Result<()>;

    /// Graceful shutdown; closes outstanding streams.
    async fn stop(&self) -> Result<()>;

    /// Live lifecycle state (bootstrap progress etc.).
    fn state(&self) -> watch::Receiver<EngineState>;

    /// Open a stream to `target` through Tor honoring isolation + geo policy.
    /// MUST fail closed: no direct connection fallback, no silent policy relaxation.
    async fn connect(&self, target: &TargetAddr, opts: &StreamOptions) -> Result<BoxStream>;

    /// Retire existing circuits so new streams build fresh ones ("new identity").
    async fn refresh_circuits(&self) -> Result<()>;

    /// Give `key` (one endpoint) a brand-new isolation identity: its next streams use new
    /// circuits and therefore typically a different exit. Other keys' circuits are untouched.
    /// Existing streams keep running. Returns the key's new generation.
    ///
    /// Additive: engines that cannot rotate a single key refuse instead of silently resetting
    /// everybody (use [`TorEngine::refresh_circuits`] for the global variant).
    async fn rotate_isolation(&self, key: &IsolationKey) -> Result<u64> {
        let _ = key;
        Err(cirquora_core::CirquoraError::Engine(
            "per-endpoint circuit rotation is not supported by this engine".into(),
        ))
    }

    /// The endpoint behind `key` is gone for good (deleted): drop every per-key resource the
    /// engine holds (isolation token, generation counter, SOCKS identity). Without this the
    /// per-key tables only ever grow. Never affects other keys. Default: nothing to forget.
    async fn forget_isolation(&self, key: &IsolationKey) {
        let _ = key;
    }

    /// Resolve `name` (A and AAAA) at the Tor exit. NEVER resolves locally: no system resolver,
    /// no DNS packet leaves this machine except through Tor. Same isolation and geo semantics
    /// as [`TorEngine::connect`] (an identical `opts` rides the same circuit and fails closed
    /// under a strict policy).
    ///
    /// Contract:
    /// * the name is validated with [`resolve::validate_name`] (IDNA, lengths, charset); an IP
    ///   literal is returned as is
    /// * at most [`resolve::MAX_RESOLVE_ANSWERS`] distinct addresses, both families allowed
    ///   (the engine may only know one family: callers filter)
    /// * [`cirquora_core::CirquoraError::NotFound`] means the name does not exist (NXDOMAIN);
    ///   every other error (timeout, engine not ready, policy) is a transient failure (SERVFAIL)
    /// * bounded by the engine's own timeout
    ///
    /// Additive: the default refuses with an explicit "unsupported" engine error.
    async fn resolve(&self, name: &str, opts: &StreamOptions) -> Result<Vec<IpAddr>> {
        let _ = (name, opts);
        Err(resolve::unsupported("DNS resolution"))
    }

    /// Reverse lookup of `ip` at the Tor exit (PTR). Same contract as [`TorEngine::resolve`];
    /// returns at most [`resolve::MAX_PTR_ANSWERS`] names. Default: unsupported.
    async fn resolve_ptr(&self, ip: IpAddr, opts: &StreamOptions) -> Result<Vec<String>> {
        let _ = (ip, opts);
        Err(resolve::unsupported("reverse DNS resolution"))
    }

    /// Countries the backend can currently select exits in. Empty if unknown.
    async fn available_countries(&self) -> Result<Vec<CountryCode>>;

    /// Facts about the Tor network from the engine's current consensus. Additive: the default
    /// knows nothing (all `None`). Implementations cache for at least
    /// [`netinfo::NETINFO_TTL`], do no network I/O beyond what the engine already has and
    /// report `None` fields instead of guessing (no consensus yet, no GeoIP data).
    async fn network_info(&self) -> Result<NetworkInfo> {
        Ok(NetworkInfo::default())
    }

    /// The relay/bridge/directory-source addresses this engine dials (system-mode kill switch
    /// input). See [`relays`]. Additive: the default knows nothing and says so
    /// (`complete: false`, empty list), so an engine that does not implement it can never make
    /// the firewall believe it is covered.
    async fn relay_endpoints(&self) -> Result<RelayEndpoints> {
        Ok(RelayEndpoints::default())
    }

    /// Change notification: the value is [`RelayEndpoints::generation`] and changes whenever the
    /// set (or its `complete` flag) changes. Engines that can intercept their own dials (Arti)
    /// announce a new address here BEFORE dialing it and, while a receiver exists, wait (bounded)
    /// for [`TorEngine::ack_relay_endpoints`]; the orchestrator therefore calls
    /// `update_relay_allowlist` on every change and then acknowledges the generation it applied.
    /// The default never changes.
    fn relay_endpoints_changed(&self) -> watch::Receiver<u64> {
        relays::closed_receiver()
    }

    /// The firewall now permits every endpoint up to `generation` (see
    /// [`TorEngine::relay_endpoints_changed`]). Default: nothing waits for it.
    fn ack_relay_endpoints(&self, generation: u64) {
        let _ = generation;
    }

    /// Observe the real exit for the given options (active probe). Returns only measured facts.
    async fn probe_exit(&self, opts: &StreamOptions) -> Result<ExitInfo>;
}

#[cfg(test)]
mod seed_tests {
    use super::IsolationKey;
    use std::collections::HashMap;

    #[test]
    fn seed_format_is_length_prefixed_and_has_no_generation_zero_special_case() {
        assert_eq!(IsolationKey("ab".into()).seed(0), "ep:2:ab:g0");
        assert_eq!(IsolationKey("ab".into()).seed(7), "ep:2:ab:g7");
    }

    /// the old `base#gN` scheme collided (`a`,1) == (`a#g1`,0). No pair may collide,
    /// including adversarial ids that imitate the format itself or the system keys.
    #[test]
    fn no_collisions_across_id_generation_pairs() {
        let mut ids: Vec<String> = vec![
            "a",
            "a#g1",
            "a#g0",
            "ep:1:a:g0",
            "ep:1:a:g1",
            "1:a",
            ":g1",
            "a:g1",
            "a:g",
            "",
            "g1",
            "sys:geoip",
            "geoip-update",
            "a\0",
            "é",
            "a#g10",
            "a#g1#g1",
            "ep:",
            "ep:3:a:g0:g0",
            "ep:3:a:g0",
            "3:a:g0",
            "a:g0:g1",
            "0:",
            ":",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        for i in 0..40u32 {
            ids.push(format!("id-{i}"));
            ids.push(format!("id-{i}#g{i}"));
            ids.push(format!("ep:{}:id-{i}:g{i}", format!("id-{i}").len()));
        }
        let mut seen: HashMap<String, (String, u64)> = HashMap::new();
        for id in &ids {
            for g in [0u64, 1, 2, 9, 10, 11, 100, u64::MAX] {
                let seed = IsolationKey(id.clone()).seed(g);
                if let Some(prev) = seen.insert(seed.clone(), (id.clone(), g)) {
                    if prev != (id.clone(), g) {
                        panic!("collision: {prev:?} vs {:?} -> {seed}", (id, g));
                    }
                }
            }
        }
    }

    #[test]
    fn system_geoip_key_never_matches_any_endpoint_seed() {
        // Seeds of every key start with `ep:`, and `sys:geoip` is a different key string anyway.
        let sys = IsolationKey("sys:geoip".into());
        let victim = IsolationKey("geoip".into());
        for g in 0..5 {
            assert_ne!(sys.seed(g), victim.seed(g));
            assert!(sys.seed(g).starts_with("ep:9:sys:geoip:g"));
        }
    }
}
