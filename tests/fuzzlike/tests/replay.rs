//! Replays the committed seed corpus and every regression input through its target, then runs a
//! short seeded generate+mutate smoke pass. This is what plain `cargo test` (and CI) executes;
//! long budgets go through the `fuzzrun` binary (see docs/fuzzing.md).

use cirquora_fuzzlike::targets::{next_input, TARGETS};
use cirquora_fuzzlike::{corpus, regressions};
use rand::rngs::StdRng;
use rand::SeedableRng;
use std::panic::{catch_unwind, AssertUnwindSafe};

fn budget_iters(heavy: bool, proxy: bool) -> u64 {
    let scale: u64 = std::env::var("FUZZLIKE_SMOKE_SCALE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1);
    scale
        * if proxy {
            150
        } else if heavy {
            60
        } else {
            3000
        }
}

fn replay(name: &str) {
    let t = cirquora_fuzzlike::targets::by_name(name).unwrap();
    let mut failures = vec![];
    for (p, d) in corpus(name).into_iter().chain(regressions(name)) {
        if catch_unwind(AssertUnwindSafe(|| (t.run)(&d))).is_err() {
            failures.push(p.display().to_string());
        }
    }
    assert!(
        failures.is_empty(),
        "{name}: corpus/regression inputs failing: {failures:?}"
    );
    let all: Vec<Vec<u8>> = corpus(name)
        .into_iter()
        .chain(regressions(name))
        .map(|x| x.1)
        .collect();
    let proxy = name.starts_with("socks5") || name.starts_with("http_connect");
    let mut rng = StdRng::seed_from_u64(0xC1A0_0001);
    for i in 0..budget_iters(t.heavy, proxy) {
        let d = next_input(t, &mut rng, &all);
        if let Err(e) = catch_unwind(AssertUnwindSafe(|| (t.run)(&d))) {
            let m = e.downcast_ref::<String>().cloned().unwrap_or_default();
            panic!(
                "{name}: smoke iteration {i} failed on input {:?}: {m}",
                String::from_utf8_lossy(&d[..d.len().min(300)])
            );
        }
    }
}

macro_rules! replay_tests {
    ($($f:ident => $n:expr),* $(,)?) => { $( #[test] fn $f() { replay($n); } )* };
}

replay_tests! {
    replay_socks5 => "socks5",
    replay_socks5_auth => "socks5_auth",
    replay_http_connect => "http_connect",
    replay_http_connect_auth => "http_connect_auth",
    replay_ipc_frame => "ipc_frame",
    replay_ipc_request => "ipc_request",
    replay_ipc_server => "ipc_server",
    replay_profile_json => "profile_json",
    replay_profile_toml => "profile_toml",
    replay_profile_import => "profile_import",
    replay_validate => "validate",
    replay_resolve_path => "resolve_path",
}

#[test]
fn every_target_has_a_replay_test() {
    assert_eq!(TARGETS.len(), 12, "add a replay_* test for the new target");
}
