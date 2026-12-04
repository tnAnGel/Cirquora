//! Live test against a real `tor` binary and the public Tor network (needs internet).
//! `cargo test -p cirquora-engine-ctor --test live -- --ignored --nocapture`
//! Skips (passes) when no `tor` is discoverable (config -> CIRQUORA_TOR_BIN -> PATH).

use cirquora_core::{CountryCode, EngineState, GeoPolicy};
use cirquora_engine::{IsolationKey, StreamOptions, TorEngine};
use cirquora_engine_ctor::discover::discover_from_env;
use cirquora_engine_ctor::{CTorConfig, CTorEngine};

fn opts(k: &str, geo: GeoPolicy) -> StreamOptions {
    StreamOptions {
        isolation: IsolationKey(k.into()),
        geo,
    }
}

#[tokio::test]
#[ignore = "needs a tor binary and internet"]
async fn live_tor_bootstrap_geo_rotate_shutdown() {
    if discover_from_env(None).is_err() {
        eprintln!("tor not found; skipping live test");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let cfg = CTorConfig::new(dir.path().join("ctor"));
    let engine = CTorEngine::new(cfg).unwrap();
    engine.start().await.expect("bootstrap");
    assert_eq!(*engine.state().borrow(), EngineState::Ready);

    let countries = engine.available_countries().await.unwrap();
    eprintln!("{} exit countries", countries.len());
    assert!(!countries.is_empty());

    let any = engine
        .probe_exit(&opts("live-a", GeoPolicy::default()))
        .await
        .expect("probe through tor");
    eprintln!("unrestricted exit: {any:?}");
    assert!(any.ip.is_some());

    let de = CountryCode::new("DE").unwrap();
    if countries.contains(&de) {
        let geo = GeoPolicy {
            allow: vec![de.clone()],
            exclude: vec![],
            strict: true,
        };
        let info = engine
            .probe_exit(&opts("live-de", geo))
            .await
            .expect("DE probe");
        eprintln!("strict DE exit: {info:?}");
        assert_eq!(info.country, Some(de));
    }

    let g = engine
        .rotate_isolation(&IsolationKey("live-a".into()))
        .await
        .unwrap();
    assert_eq!(g, 1);
    engine.refresh_circuits().await.unwrap();
    engine
        .probe_exit(&opts("live-a", GeoPolicy::default()))
        .await
        .expect("probe after rotate");

    engine.stop().await.unwrap();
    assert_eq!(*engine.state().borrow(), EngineState::Stopped);
}

/// One authenticated (HTTPS, two-source) probe: the gentlest live check.
#[tokio::test]
#[ignore = "needs a tor binary and internet"]
async fn live_single_probe() {
    if discover_from_env(None).is_err() {
        eprintln!("tor not found; skipping live test");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let engine = CTorEngine::new(CTorConfig::new(dir.path().join("ctor"))).unwrap();
    engine.start().await.expect("bootstrap");
    let r = engine
        .probe_exit(&opts("live-one", GeoPolicy::default()))
        .await;
    eprintln!("ctor probe: {r:?}");
    engine.stop().await.unwrap();
    let info = r.expect("probe");
    assert!(info.ip.is_some());
}

/// DNS through C Tor (SOCKS RESOLVE / RESOLVE_PTR): a handful of lookups on one bootstrap.
#[tokio::test]
#[ignore = "needs a tor binary and internet"]
async fn live_resolve() {
    if discover_from_env(None).is_err() {
        eprintln!("tor not found; skipping live test");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let engine = CTorEngine::new(CTorConfig::new(dir.path().join("ctor"))).unwrap();
    engine.start().await.expect("bootstrap");
    let o = opts("live-dns", GeoPolicy::default());
    let mut failures = vec![];
    for n in ["example.com", "torproject.org", "wikipedia.org"] {
        let r = engine.resolve(n, &o).await;
        eprintln!("ctor resolve {n}: {r:?}");
        if r.is_err() {
            failures.push(n);
        }
    }
    let nx = engine
        .resolve("cirquora-no-such-name-93kf.example.com", &o)
        .await;
    eprintln!("ctor resolve nxdomain: {nx:?}");
    let ptr = engine.resolve_ptr("8.8.8.8".parse().unwrap(), &o).await;
    eprintln!("ctor ptr 8.8.8.8: {ptr:?}");
    let de = CountryCode::new("DE").unwrap();
    let geo = GeoPolicy {
        allow: vec![de],
        exclude: vec![],
        strict: true,
    };
    let strict = engine
        .resolve("example.com", &opts("live-dns-de", geo))
        .await;
    eprintln!("ctor resolve via strict DE: {strict:?}");
    engine.stop().await.unwrap();
    assert!(failures.is_empty(), "failed: {failures:?}");
}

/// Strict-DE DNS (several identities; never NXDOMAIN for exit problems) and network facts.
#[tokio::test]
#[ignore = "needs a tor binary and internet"]
async fn live_resolve_strict_geo_and_network_info() {
    if discover_from_env(None).is_err() {
        eprintln!("tor not found; skipping live test");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let engine = CTorEngine::new(CTorConfig::new(dir.path().join("ctor"))).unwrap();
    engine.start().await.expect("bootstrap");
    let geo = |c: &str| GeoPolicy {
        allow: vec![CountryCode::new(c).unwrap()],
        exclude: vec![],
        strict: true,
    };
    let mut ok = 0;
    for i in 0..4 {
        let r = engine
            .resolve("example.com", &opts(&format!("geo-dns-{i}"), geo("DE")))
            .await;
        eprintln!("ctor strict DE #{i}: {r:?}");
        match r {
            Ok(_) => ok += 1,
            Err(e) => assert_ne!(e.code(), "not_found", "{e}"),
        }
    }
    eprintln!("ctor strict DE resolved {ok}/4");
    let none = engine
        .resolve("example.com", &opts("geo-dns-va", geo("VA")))
        .await;
    eprintln!("ctor strict VA: {none:?}");
    let t = std::time::Instant::now();
    let a = engine.network_info().await.unwrap();
    let first = t.elapsed();
    let t = std::time::Instant::now();
    let b = engine.network_info().await.unwrap();
    eprintln!(
        "ctor network_info: {a:?} (first {first:?}, cached {:?})",
        t.elapsed()
    );
    engine.stop().await.unwrap();
    assert!(ok >= 1);
    assert_eq!(a, b);
    assert!(a.relays_known.unwrap() > 1000);
    assert!(
        none.is_err() && none.unwrap_err().code() == "no_exit_for_policy",
        "unsatisfiable policy must be no_exit_for_policy"
    );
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

/// Peers of the tor child of THIS test (found by its unique data dir; `pgrep`/`lsof`, read-only).
fn tor_tcp_peers(marker: &str) -> Option<std::collections::BTreeSet<std::net::SocketAddr>> {
    let pg = std::process::Command::new("pgrep")
        .args(["-f", marker])
        .output()
        .ok()?;
    let pids: Vec<String> = String::from_utf8_lossy(&pg.stdout)
        .split_whitespace()
        .map(str::to_string)
        .collect();
    if pids.is_empty() {
        return None;
    }
    let mut set = std::collections::BTreeSet::new();
    for pid in pids {
        let out = std::process::Command::new("lsof")
            .args(["-nP", "-a", "-p", &pid, "-iTCP"])
            .output()
            .ok()?;
        for l in String::from_utf8_lossy(&out.stdout).lines() {
            if let Some(i) = l.find("->") {
                if let Ok(a) = l[i + 2..].split_whitespace().next().unwrap_or("").parse() {
                    set.insert(a);
                }
            }
        }
    }
    Some(set)
}

/// Diagnostics for a stray peer: ask the same tor (second control connection) what it knows about
/// the address. Prints masked addresses and flags only.
async fn describe_strays(base: &std::path::Path, strays: &[std::net::SocketAddr]) {
    let Ok(txt) = std::fs::read_to_string(base.join("control-port")) else {
        return;
    };
    let Some(addr) = txt
        .trim()
        .strip_prefix("PORT=")
        .and_then(|a| a.parse().ok())
    else {
        return;
    };
    let Ok(ctl) = cirquora_engine_ctor::control::ControlConn::connect(
        addr,
        std::time::Duration::from_secs(20),
    )
    .await
    else {
        return;
    };
    if cirquora_engine_ctor::auth::authenticate(&ctl, &base.join("control_auth_cookie"))
        .await
        .is_err()
    {
        return;
    }
    let ns = ctl.getinfo_one("ns/all").await.unwrap_or_default();
    let eg = ctl.getinfo_one("entry-guards").await.unwrap_or_default();
    let entries = cirquora_engine_ctor::relays::parse_ns_entries(&ns);
    eprintln!(
        "diag: consensus entries {}, entry-guards lines {}",
        entries.len(),
        eg.lines().count()
    );
    for s in strays {
        let hit = entries
            .iter()
            .find(|e| e.ip == s.ip() && e.orport == s.port());
        eprintln!(
            "diag: stray {} -> {:?}",
            mask(s),
            hit.map(|e| e.flags.clone())
        );
    }
}

/// Relay endpoints of a real tor: measures how much of what tor really connects to (lsof every few
/// seconds) is covered by the best-effort list (strays are reported, not asserted: C Tor dials
/// non-guard directory caches), `complete` must stay false, generations must be observable. Duration: `CQ_RELAY_LIVE_SECS` (default 150 s).
#[tokio::test]
#[ignore = "needs a tor binary and internet"]
async fn live_relay_endpoints() {
    if discover_from_env(None).is_err() {
        eprintln!("tor not found; skipping live test");
        return;
    }
    let secs: u64 = std::env::var("CQ_RELAY_LIVE_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(150);
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().to_string_lossy().to_string();
    let engine = CTorEngine::new(CTorConfig::new(dir.path().join("ctor"))).unwrap();
    let rx = engine.relay_endpoints_changed();
    let boot = engine.relay_endpoints().await.unwrap();
    eprintln!(
        "before start: {} endpoints complete={}",
        boot.endpoints.len(),
        boot.complete
    );
    engine.start().await.expect("bootstrap");
    let t0 = std::time::Instant::now();
    let mut last = 0;
    let mut seen_gens = vec![];
    let (mut strays_total, mut peers_total) = (0usize, 0usize);
    while t0.elapsed().as_secs() < secs {
        let peers = tor_tcp_peers(&marker); // peers first, listing second
        let snap = engine.relay_endpoints().await.unwrap();
        if snap.generation != last {
            last = snap.generation;
            seen_gens.push(last);
            let guards = snap.endpoints.len();
            eprintln!(
                "[{:>3}s] generation {} complete={} endpoints={}",
                t0.elapsed().as_secs(),
                snap.generation,
                snap.complete,
                guards
            );
        }
        if let Some(peers) = peers {
            let listed: std::collections::BTreeSet<_> = snap.endpoints.iter().copied().collect();
            let stray: Vec<String> = peers
                .difference(&listed)
                .filter(|a| !a.ip().is_loopback())
                .map(mask)
                .collect();
            eprintln!(
                "[{:>3}s] tor peers: {:?} (all listed: {})",
                t0.elapsed().as_secs(),
                peers.iter().map(mask).collect::<Vec<_>>(),
                stray.is_empty()
            );
            if !stray.is_empty() {
                let raw: Vec<std::net::SocketAddr> = peers
                    .difference(&listed)
                    .filter(|a| !a.ip().is_loopback())
                    .copied()
                    .collect();
                describe_strays(&dir.path().join("ctor"), &raw).await;
            }
            strays_total += stray.len();
            peers_total += peers.iter().filter(|a| !a.ip().is_loopback()).count();
        }
        if t0.elapsed().as_secs() % 40 < 5 {
            let _ = engine.refresh_circuits().await;
        }
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    }
    let snap = engine.relay_endpoints().await.unwrap();
    // C Tor cannot be gated: the list is best effort and must say so.
    assert!(!snap.complete);
    assert!(snap.endpoints.len() > 100);
    eprintln!(
        "coverage: {} of {} sampled peer observations were outside the list",
        strays_total, peers_total
    );
    eprintln!(
        "final: generation {} endpoints {} (changes observed: {})",
        snap.generation,
        snap.endpoints.len(),
        rx.has_changed().unwrap_or(false)
    );
    eprintln!("generations seen: {seen_gens:?}");
    engine.stop().await.unwrap();
    let after = engine.relay_endpoints().await.unwrap();
    assert!(after.endpoints.is_empty() && !after.complete);
}
