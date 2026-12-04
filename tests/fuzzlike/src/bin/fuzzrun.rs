//! Rand-driven, structure-aware, coverage-less fuzz runner for the Cirquora parsers.
//!
//! fuzzrun <target|all> [--secs N] [--threads N] [--seed N] [--out DIR] [--list]
//!
//! Every input that violates an invariant is written to `<out>/<target>/crash-<hash>`; copy a
//! minimized reproducer into `regressions/<target>/` to pin it (see docs/fuzzing.md).

use cirquora_fuzzlike::rt::{hash64, install_panic_hook, panic_log, reset_panics};
use cirquora_fuzzlike::targets::{self, next_input, Target, TARGETS};
use rand::rngs::StdRng;
use rand::SeedableRng;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Opts {
    target: String,
    secs: u64,
    threads: usize,
    seed: u64,
    out: PathBuf,
}

fn parse() -> Opts {
    let mut o = Opts {
        target: "all".into(),
        secs: 30,
        threads: 4,
        seed: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(1),
        out: cirquora_fuzzlike::crate_dir().join("artifacts"),
    };
    let mut a = std::env::args().skip(1);
    while let Some(x) = a.next() {
        match x.as_str() {
            "--secs" => o.secs = a.next().and_then(|v| v.parse().ok()).expect("--secs N"),
            "--threads" => o.threads = a.next().and_then(|v| v.parse().ok()).expect("--threads N"),
            "--seed" => o.seed = a.next().and_then(|v| v.parse().ok()).expect("--seed N"),
            "--out" => o.out = a.next().map(PathBuf::from).expect("--out DIR"),
            "--replay" => {
                // fuzzrun <target> --replay FILE : run one input once (for triage/minimizing).
                let f = a.next().expect("--replay FILE");
                let t = targets::by_name(&o.target).expect("give the target name first");
                let d = std::fs::read(&f).expect("read replay file");
                (t.run)(&d);
                println!("replay ok: {} bytes", d.len());
                std::process::exit(0);
            }
            "--make-corpus" => {
                // Regenerate the committed seed corpus deterministically (generated + handcrafted).
                for t in TARGETS {
                    let dir = cirquora_fuzzlike::crate_dir().join("corpus").join(t.name);
                    let _ = std::fs::remove_dir_all(&dir);
                    std::fs::create_dir_all(&dir).unwrap();
                    let mut rng = StdRng::seed_from_u64(0x5EED_C0DE ^ hash64(t.name.as_bytes()));
                    let mut seeds: Vec<Vec<u8>> = (0..14).map(|_| (t.generate)(&mut rng)).collect();
                    seeds.extend(cirquora_fuzzlike::handcrafted_seeds(t.name));
                    for d in seeds {
                        std::fs::write(dir.join(format!("{:016x}", hash64(&d))), d).unwrap();
                    }
                }
                std::process::exit(0);
            }
            "--list" => {
                for t in TARGETS {
                    println!("{}", t.name);
                }
                std::process::exit(0);
            }
            "-h" | "--help" => {
                println!(
                    "fuzzrun <target|all> [--secs N] [--threads N] [--seed N] [--out DIR] [--list]"
                );
                std::process::exit(0);
            }
            t if !t.starts_with('-') => o.target = t.to_string(),
            other => panic!("unknown flag {other}"),
        }
    }
    o
}

struct Worker {
    beat: AtomicU64,
    input: Mutex<Vec<u8>>,
}

fn run_target(t: &'static Target, o: &Opts) -> bool {
    let corpus: Vec<Vec<u8>> = cirquora_fuzzlike::corpus(t.name)
        .into_iter()
        .chain(cirquora_fuzzlike::regressions(t.name))
        .map(|(_, b)| b)
        .collect();
    let dir = o.out.join(t.name);
    let _ = std::fs::create_dir_all(&dir);
    let start = Instant::now();
    let deadline = start + Duration::from_secs(o.secs);
    let iters = Arc::new(AtomicU64::new(0));
    let failed = Arc::new(AtomicBool::new(false));
    let stop = Arc::new(AtomicBool::new(false));
    let workers: Vec<Arc<Worker>> = (0..o.threads)
        .map(|_| {
            Arc::new(Worker {
                beat: AtomicU64::new(0),
                input: Mutex::new(vec![]),
            })
        })
        .collect();
    let save = {
        let dir = dir.clone();
        move |tag: &str, d: &[u8]| -> PathBuf {
            let p = dir.join(format!("{tag}-{:016x}", hash64(d)));
            let _ = std::fs::write(&p, d);
            p
        }
    };

    // Watchdog: a single iteration stuck for >30 s is a hang finding.
    let wd = {
        let workers = workers.clone();
        let stop = stop.clone();
        let failed = failed.clone();
        let save = save.clone();
        std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(500));
                let now = start.elapsed().as_millis() as u64;
                for (i, w) in workers.iter().enumerate() {
                    let b = w.beat.load(Ordering::SeqCst);
                    if b != 0 && now.saturating_sub(b) > 30_000 {
                        let d = w.input.lock().unwrap().clone();
                        let p = save("hang", &d);
                        eprintln!(
                            "[{}] HANG in worker {i}: input saved to {}",
                            t.name,
                            p.display()
                        );
                        failed.store(true, Ordering::SeqCst);
                        std::process::exit(3);
                    }
                }
            }
        })
    };

    let mut handles = vec![];
    for (i, w) in workers.iter().enumerate() {
        let (w, iters, failed, stop, corpus, save) = (
            w.clone(),
            iters.clone(),
            failed.clone(),
            stop.clone(),
            corpus.clone(),
            save.clone(),
        );
        let seed = o.seed.wrapping_add(i as u64 * 0x9e37_79b9);
        let inflight = dir.join(format!("inflight-{i}.bin"));
        let h = std::thread::Builder::new()
            .name(format!("fz-{}-{i}", t.name))
            .stack_size(2 * 1024 * 1024)
            .spawn(move || {
                let mut rng = StdRng::seed_from_u64(seed);
                let mut n = 0u64;
                let step = |d: Vec<u8>, w: &Worker| -> bool {
                    w.beat.store(
                        (start.elapsed().as_millis() as u64).max(1),
                        Ordering::SeqCst,
                    );
                    if matches!(
                        t.name,
                        "profile_json"
                            | "profile_toml"
                            | "ipc_request"
                            | "validate"
                            | "profile_import"
                    ) && d.len() > 512
                    {
                        let _ = std::fs::write(&inflight, &d);
                    }
                    *w.input.lock().unwrap() = d.clone();
                    let r = catch_unwind(AssertUnwindSafe(|| (t.run)(&d)));
                    w.beat.store(0, Ordering::SeqCst);
                    if let Err(e) = r {
                        let msg = e
                            .downcast_ref::<String>()
                            .cloned()
                            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
                            .unwrap_or_default();
                        let p = save("crash", &d);
                        eprintln!(
                            "[{}] FAILURE ({} bytes) -> {}\n{}\n{:?}",
                            t.name,
                            d.len(),
                            p.display(),
                            msg,
                            panic_log()
                        );
                        failed.store(true, Ordering::SeqCst);
                        stop.store(true, Ordering::SeqCst);
                        return false;
                    }
                    true
                };
                // Pass 1: replay committed corpus and regressions.
                if i == 0 {
                    for c in &corpus {
                        if !step(c.clone(), &w) {
                            return;
                        }
                    }
                }
                while Instant::now() < deadline && !stop.load(Ordering::Relaxed) {
                    let d = next_input(t, &mut rng, &corpus);
                    if !step(d, &w) {
                        return;
                    }
                    n += 1;
                    if n % 64 == 0 {
                        iters.fetch_add(64, Ordering::Relaxed);
                    }
                }
                iters.fetch_add(n % 64, Ordering::Relaxed);
                let _ = std::fs::remove_file(&inflight);
                // Leak check: every connection permit must be released once clients are gone.
                let q = catch_unwind(AssertUnwindSafe(|| match t.name {
                    "socks5" | "socks5_auth" | "http_connect" | "http_connect_auth" => {
                        targets::proxy_quiesce()
                    }
                    "ipc_server" => targets::ipc_quiesce(),
                    _ => {}
                }));
                if let Err(e) = q {
                    let msg = e
                        .downcast_ref::<String>()
                        .cloned()
                        .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
                        .unwrap_or_default();
                    eprintln!("[{}] FAILURE at quiesce: {msg}", t.name);
                    failed.store(true, Ordering::SeqCst);
                }
            })
            .unwrap();
        handles.push(h);
    }
    for h in handles {
        let _ = h.join();
    }
    stop.store(true, Ordering::SeqCst);
    let _ = wd.join();

    let n = iters.load(Ordering::Relaxed);
    let el = start.elapsed().as_secs_f64();
    println!(
        "{:<18} {:>10} iters in {:>6.1}s ({:>8.0}/s) corpus={} slow-retries={} {}",
        t.name,
        n,
        el,
        n as f64 / el.max(0.001),
        corpus.len(),
        targets::retries(),
        if failed.load(Ordering::SeqCst) {
            "FAILED"
        } else {
            "ok"
        }
    );
    !failed.load(Ordering::SeqCst)
}

fn main() {
    install_panic_hook();
    let o = parse();
    println!(
        "fuzzrun seed={} secs/target={} threads={}",
        o.seed, o.secs, o.threads
    );
    let mut ok = true;
    let list: Vec<&'static Target> = if o.target == "all" {
        TARGETS.iter().collect()
    } else {
        vec![targets::by_name(&o.target)
            .unwrap_or_else(|| panic!("unknown target {}; try --list", o.target))]
    };
    for t in list {
        reset_panics();
        ok &= run_target(t, &o);
    }
    if !ok {
        std::process::exit(1);
    }
}
