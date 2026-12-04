//! Process-level measurements: RSS, open FDs, threads, CPU time, alive tokio tasks.

use std::time::Duration;
use sysinfo::{Pid, ProcessesToUpdate, System};

pub struct Probe {
    sys: System,
    pid: Pid,
}

impl Probe {
    pub fn new() -> Self {
        Self {
            sys: System::new(),
            pid: Pid::from_u32(std::process::id()),
        }
    }
    /// Resident set size in KiB.
    pub fn rss_kib(&mut self) -> u64 {
        self.sys
            .refresh_processes(ProcessesToUpdate::Some(&[self.pid]), true);
        self.sys
            .process(self.pid)
            .map(|p| p.memory() / 1024)
            .unwrap_or(0)
    }
}

pub fn fd_count() -> usize {
    for d in ["/proc/self/fd", "/dev/fd"] {
        if let Ok(rd) = std::fs::read_dir(d) {
            // one entry is the directory handle itself
            return rd.count().saturating_sub(1);
        }
    }
    0
}

pub fn threads() -> usize {
    if let Ok(s) = std::fs::read_to_string("/proc/self/status") {
        for l in s.lines() {
            if let Some(v) = l.strip_prefix("Threads:") {
                return v.trim().parse().unwrap_or(0);
            }
        }
    }
    // macOS: `ps -M` prints one line per thread after the header.
    if let Ok(o) = std::process::Command::new("ps")
        .args(["-M", "-p", &std::process::id().to_string()])
        .output()
    {
        let n = String::from_utf8_lossy(&o.stdout).lines().count();
        return n.saturating_sub(1);
    }
    0
}

/// Total user+system CPU time consumed by this process so far.
pub fn cpu_time() -> Duration {
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
    let tv = |t: libc::timeval| Duration::new(t.tv_sec as u64, (t.tv_usec as u32) * 1000);
    tv(ru.ru_utime) + tv(ru.ru_stime)
}

pub fn alive_tasks() -> usize {
    tokio::runtime::Handle::current()
        .metrics()
        .num_alive_tasks()
}

/// Percentile (0..=100) of an unsorted sample, microseconds in, milliseconds out.
pub fn pct_ms(v: &mut [u64], p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_unstable();
    let idx = ((p / 100.0) * (v.len() - 1) as f64).round() as usize;
    v[idx] as f64 / 1000.0
}

pub fn cpu_model() -> String {
    let mut s = System::new();
    s.refresh_cpu_all();
    s.cpus()
        .first()
        .map(|c| c.brand().to_string())
        .unwrap_or_default()
}
