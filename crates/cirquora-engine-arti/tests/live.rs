//! Live test against the public Tor network. Not run by default.
//!
//! Run: `cargo test -p cirquora-engine-arti --test live -- --ignored --nocapture`
//! Uses a temporary state/cache dir (removed afterwards). Needs outbound internet.

use cirquora_core::{EngineState, GeoPolicy};
use cirquora_engine::{IsolationKey, StreamOptions, TorEngine};
use cirquora_engine_arti::{ArtiConfig, ArtiEngine};

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the public Tor network"]
async fn live_bootstrap_and_probe() {
    let dir = std::env::temp_dir().join(format!("cirquora-arti-live-{}", std::process::id()));
    let engine = ArtiEngine::new(ArtiConfig::new(dir.join("state"), dir.join("cache"))).unwrap();
    let mut rx = engine.state();
    let watcher = tokio::spawn(async move {
        while rx.changed().await.is_ok() {
            eprintln!("state: {:?}", *rx.borrow());
        }
    });
    let res = async {
        engine.start().await?;
        engine.start().await?; // idempotent
        assert_eq!(*engine.state().borrow(), EngineState::Ready);
        let opts = StreamOptions {
            isolation: IsolationKey("live".into()),
            geo: GeoPolicy::default(),
        };
        let info = engine.probe_exit(&opts).await?;
        eprintln!("exit: {info:?}");
        assert!(info.ip.is_some());
        let countries = engine.available_countries().await?;
        eprintln!("countries with exits: {}", countries.len());
        engine.refresh_circuits().await?;
        Ok::<_, cirquora_core::CirquoraError>(())
    }
    .await;
    engine.stop().await.unwrap();
    watcher.abort();
    let _ = std::fs::remove_dir_all(&dir);
    res.unwrap();
}

/// DNS through Arti: a handful of lookups on one bootstrap.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the public Tor network"]
async fn live_resolve() {
    let dir = std::env::temp_dir().join(format!("cirquora-arti-dns-{}", std::process::id()));
    let engine = ArtiEngine::new(ArtiConfig::new(dir.join("state"), dir.join("cache"))).unwrap();
    let res = async {
        engine.start().await?;
        let o = StreamOptions {
            isolation: IsolationKey("live-dns".into()),
            geo: GeoPolicy::default(),
        };
        let mut failures = vec![];
        for n in ["example.com", "torproject.org", "wikipedia.org"] {
            let r = engine.resolve(n, &o).await;
            eprintln!("arti resolve {n}: {r:?}");
            if r.is_err() {
                failures.push(n);
            }
        }
        let nx = engine
            .resolve("cirquora-no-such-name-93kf.example.com", &o)
            .await;
        eprintln!("arti resolve nxdomain: {nx:?}");
        let ptr = engine.resolve_ptr("8.8.8.8".parse().unwrap(), &o).await;
        eprintln!("arti ptr 8.8.8.8: {ptr:?}");
        let geo = GeoPolicy {
            allow: vec![cirquora_core::CountryCode::new("DE").unwrap()],
            exclude: vec![],
            strict: true,
        };
        let o2 = StreamOptions {
            isolation: IsolationKey("live-dns-de".into()),
            geo,
        };
        let strict = engine.resolve("example.com", &o2).await;
        eprintln!("arti resolve via strict DE: {strict:?}");
        assert!(failures.is_empty(), "failed: {failures:?}");
        Ok::<_, cirquora_core::CirquoraError>(())
    }
    .await;
    engine.stop().await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    res.unwrap();
}

fn strict(cc: &str) -> GeoPolicy {
    GeoPolicy {
        allow: vec![cirquora_core::CountryCode::new(cc).unwrap()],
        exclude: vec![],
        strict: true,
    }
}

/// Strict geo policy and DNS: a satisfiable policy must resolve (several fresh isolation keys),
/// an unsatisfiable one must be `NoExitForPolicy`, never NotFound/NXDOMAIN.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the public Tor network"]
async fn live_resolve_strict_geo() {
    let dir = std::env::temp_dir().join(format!("cirquora-arti-dnsgeo-{}", std::process::id()));
    let engine = ArtiEngine::new(ArtiConfig::new(dir.join("state"), dir.join("cache"))).unwrap();
    let res = async {
        engine.start().await?;
        let mut ok = 0;
        for i in 0..4 {
            let o = StreamOptions {
                isolation: IsolationKey(format!("geo-dns-{i}")),
                geo: strict("DE"),
            };
            let r = engine.resolve("example.com", &o).await;
            eprintln!("strict DE #{i}: {r:?}");
            if r.is_ok() {
                ok += 1;
            } else {
                assert!(
                    !matches!(r, Err(cirquora_core::CirquoraError::NotFound(_))),
                    "exit failure reported as NXDOMAIN: {r:?}"
                );
            }
        }
        eprintln!("strict DE resolved {ok}/4");
        assert!(ok >= 1, "a satisfiable strict policy never resolved");
        let o = StreamOptions {
            isolation: IsolationKey("geo-dns-none".into()),
            geo: strict("VA"),
        };
        let r = engine.resolve("example.com", &o).await;
        eprintln!("strict VA: {r:?}");
        assert!(
            matches!(r, Err(cirquora_core::CirquoraError::NoExitForPolicy(_))),
            "{r:?}"
        );
        Ok::<_, cirquora_core::CirquoraError>(())
    }
    .await;
    engine.stop().await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    res.unwrap();
}

/// Network facts from the live netdir; second call must come from the cache.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the public Tor network"]
async fn live_network_info() {
    let dir = std::env::temp_dir().join(format!("cirquora-arti-ni-{}", std::process::id()));
    let engine = ArtiEngine::new(ArtiConfig::new(dir.join("state"), dir.join("cache"))).unwrap();
    let res = async {
        engine.start().await?;
        let t = std::time::Instant::now();
        let a = engine.network_info().await?;
        let first = t.elapsed();
        let t = std::time::Instant::now();
        let b = engine.network_info().await?;
        eprintln!(
            "arti network_info: {a:?} (first {first:?}, cached {:?})",
            t.elapsed()
        );
        assert_eq!(a, b, "second call is cached");
        assert!(a.relays_known.unwrap() > 1000);
        assert!(a.exit_relays_known.unwrap() > 50);
        assert!(a.exit_countries_known.unwrap() > 5);
        Ok::<_, cirquora_core::CirquoraError>(())
    }
    .await;
    engine.stop().await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    res.unwrap();
}

fn mask(a: &std::net::SocketAddr) -> String {
    match a.ip() {
        std::net::IpAddr::V4(v) => {
            let o = v.octets();
            format!("{}.{}.x.x:{}", o[0], o[1], a.port())
        }
        std::net::IpAddr::V6(v) => format!(
            "{:x}:{:x}:x::{}",
            v.segments()[0],
            v.segments()[1],
            a.port()
        ),
    }
}

/// Established TCP peers of this very process (`lsof`, read-only); `None` if lsof is unusable.
fn own_tcp_peers() -> Option<std::collections::BTreeSet<std::net::SocketAddr>> {
    let out = std::process::Command::new("lsof")
        .args(["-nP", "-a", "-p", &std::process::id().to_string(), "-iTCP"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut set = std::collections::BTreeSet::new();
    for l in text.lines() {
        // NAME column: local->remote (STATE)
        if let Some(arrow) = l.find("->") {
            let rest = &l[arrow + 2..];
            let peer = rest.split_whitespace().next().unwrap_or("");
            if let Ok(a) = peer.parse() {
                set.insert(a);
            }
        }
    }
    Some(set)
}

/// Relay endpoints: the pre-dial gate must list every address the process connects to, and the
/// generation must advance as new relays are used. A fake "orchestrator" subscribes and
/// acknowledges (so the gate's wait path is exercised too). Duration: `CQ_RELAY_LIVE_SECS`
/// (default 150 s). Prints masked addresses only.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the public Tor network"]
async fn live_relay_endpoints() {
    let secs: u64 = std::env::var("CQ_RELAY_LIVE_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(150);
    let dir = std::env::temp_dir().join(format!("cirquora-arti-relays-{}", std::process::id()));
    let engine = std::sync::Arc::new(
        ArtiEngine::new(ArtiConfig::new(dir.join("state"), dir.join("cache"))).unwrap(),
    );
    let mut rx = engine.relay_endpoints_changed();
    let applied = std::sync::Arc::new(std::sync::Mutex::new(std::collections::BTreeSet::new()));
    let orchestrator = {
        let (e, applied) = (engine.clone(), applied.clone());
        tokio::spawn(async move {
            while rx.changed().await.is_ok() {
                let snap = e.relay_endpoints().await.unwrap();
                eprintln!(
                    "[orchestrator] gen {} -> {} endpoints, complete={}",
                    snap.generation,
                    snap.endpoints.len(),
                    snap.complete
                );
                *applied.lock().unwrap() = snap.endpoints.iter().copied().collect();
                e.ack_relay_endpoints(snap.generation);
            }
        })
    };
    let res = async {
        engine.start().await?;
        let t0 = std::time::Instant::now();
        let mut last_gen = 0;
        let opts = StreamOptions {
            isolation: IsolationKey("live-relays".into()),
            geo: GeoPolicy::default(),
        };
        while t0.elapsed().as_secs() < secs {
            // peers first, listing second: an address connected between the two is then listed
            let peers = own_tcp_peers();
            let snap = engine.relay_endpoints().await?;
            if snap.generation != last_gen {
                last_gen = snap.generation;
                let m: Vec<String> = snap.endpoints.iter().map(mask).collect();
                eprintln!(
                    "[{:>3}s] generation {} complete={} endpoints={:?}",
                    t0.elapsed().as_secs(),
                    snap.generation,
                    snap.complete,
                    m
                );
            }
            if let Some(peers) = peers {
                let listed: std::collections::BTreeSet<_> =
                    snap.endpoints.iter().copied().collect();
                let stray: Vec<String> = peers.difference(&listed).map(mask).collect();
                assert!(
                    stray.is_empty(),
                    "process connected to unannounced addresses: {stray:?}"
                );
            }
            // new circuits now and then so guards/dir caches get exercised
            if t0.elapsed().as_secs() % 30 < 5 {
                let _ = engine.probe_exit(&opts).await;
                let _ = engine.refresh_circuits().await;
            }
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
        let snap = engine.relay_endpoints().await?;
        assert!(snap.complete && !snap.endpoints.is_empty());
        let applied = applied.lock().unwrap().clone();
        let listed: std::collections::BTreeSet<_> = snap.endpoints.iter().copied().collect();
        assert_eq!(applied, listed, "orchestrator view lags the engine");
        eprintln!(
            "final: generation {} with {} endpoints (complete)",
            snap.generation,
            snap.endpoints.len()
        );
        Ok::<_, cirquora_core::CirquoraError>(())
    }
    .await;
    engine.stop().await.unwrap();
    let after = engine.relay_endpoints().await.unwrap();
    assert!(after.endpoints.is_empty() && !after.complete);
    orchestrator.abort();
    let _ = std::fs::remove_dir_all(&dir);
    res.unwrap();
}
