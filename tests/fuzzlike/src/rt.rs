//! Process-wide plumbing: panic recording (panics inside spawned tokio tasks are otherwise
//! swallowed), a shared multi-thread runtime, and bounded-time helpers.

use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, Once, OnceLock};

static PANICS: AtomicU64 = AtomicU64::new(0);
static PANIC_LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());
static HOOK: Once = Once::new();

/// Record every panic (any thread, including detached tokio tasks) and chain to the previous hook.
pub fn install_panic_hook() {
    HOOK.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let ours = info.location().is_some_and(|l| l.file().ends_with("rt.rs"));
            if !ours {
                PANICS.fetch_add(1, Ordering::SeqCst);
                if let Ok(mut l) = PANIC_LOG.lock() {
                    if l.len() < 8 {
                        l.push(info.to_string());
                    }
                }
            }
            if std::env::var_os("FUZZLIKE_QUIET").is_none() {
                prev(info);
            }
        }));
    });
}

pub fn panic_count() -> u64 {
    PANICS.load(Ordering::SeqCst)
}

pub fn panic_log() -> Vec<String> {
    PANIC_LOG.lock().map(|l| l.clone()).unwrap_or_default()
}

/// Panics if any panic was recorded since process start (used after each iteration).
pub fn assert_no_panics(ctx: &str) {
    let n = panic_count();
    assert!(n == 0, "{ctx}: {n} panic(s) recorded: {:?}", panic_log());
}

pub fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        install_panic_hook();
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(3)
            .enable_all()
            .build()
            .expect("runtime")
    })
}

/// Run a future to completion from a plain (non-runtime) thread.
pub fn block_on<F: Future>(f: F) -> F::Output {
    runtime().block_on(f)
}

/// Small deterministic 64-bit hash (FNV-1a + avalanche) used to derive per-input parameters.
pub fn hash64(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in data {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51afd7ed558ccd);
    h ^ (h >> 29)
}

/// Forget recorded panics (the runner does this between targets after reporting).
pub fn reset_panics() {
    PANICS.store(0, Ordering::SeqCst);
    if let Ok(mut l) = PANIC_LOG.lock() {
        l.clear();
    }
}
