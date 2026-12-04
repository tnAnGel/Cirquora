//! Spawning and supervising the single `tor` child process.
//!
//! Spawn rules: no shell, argument array, validated absolute binary, empty environment, null
//! stdin, piped stdout/stderr that are always drained (a full pipe would stall Tor),
//! `kill_on_drop`. Shutdown never leaves a zombie: every exit path `wait()`s the child.

use async_trait::async_trait;
use cirquora_core::{CirquoraError, Result};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::sync::{mpsc, oneshot};

/// What the launcher needs to start tor.
#[derive(Clone, Debug)]
pub struct LaunchPlan {
    pub torrc: PathBuf,
    pub defaults_torrc: PathBuf,
    pub control_port_file: PathBuf,
    pub data_dir: PathBuf,
    pub startup_timeout: Duration,
}

/// Last lines of tor's output, kept for error messages.
#[derive(Default)]
pub struct LogTail(StdMutex<VecDeque<String>>);

impl LogTail {
    const CAP: usize = 40;
    pub fn push(&self, l: String) {
        let mut g = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if g.len() == Self::CAP {
            g.pop_front();
        }
        g.push_back(l);
    }
    pub fn last(&self, n: usize) -> String {
        let g = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let skip = g.len().saturating_sub(n);
        g.iter().skip(skip).cloned().collect::<Vec<_>>().join(" | ")
    }
}

#[async_trait]
pub trait TorChild: Send {
    fn id(&self) -> Option<u32>;
    /// Resolves when the process has exited (and been reaped); returns a description.
    async fn wait(&mut self) -> String;
    /// Kill and reap.
    async fn kill(&mut self);
}

pub struct Launched {
    pub control_addr: SocketAddr,
    pub child: Box<dyn TorChild>,
    pub log: Arc<LogTail>,
}

#[async_trait]
pub trait Launcher: Send + Sync {
    async fn launch(&self, plan: &LaunchPlan) -> Result<Launched>;
}

/// Command-line arguments for tor: array form only, never a shell string.
/// `--defaults-torrc` points at our own (empty) file so a system-wide torrc-defaults cannot
/// change behaviour; `-f` is our generated torrc.
pub fn build_args(plan: &LaunchPlan) -> Vec<OsString> {
    vec![
        "--defaults-torrc".into(),
        plan.defaults_torrc.clone().into_os_string(),
        "-f".into(),
        plan.torrc.clone().into_os_string(),
    ]
}

/// `PORT=127.0.0.1:12345\n` -> address. Anything non-loopback is refused.
pub fn parse_port_file(content: &str) -> Result<SocketAddr> {
    let line = content.lines().next().unwrap_or("").trim();
    let addr = line
        .strip_prefix("PORT=")
        .ok_or_else(|| CirquoraError::Engine("unexpected control port file format".into()))?;
    let a: SocketAddr = addr
        .parse()
        .map_err(|_| CirquoraError::Engine("invalid address in control port file".into()))?;
    if !a.ip().is_loopback() {
        return Err(CirquoraError::Engine(
            "tor reported a non-loopback control port; refusing".into(),
        ));
    }
    Ok(a)
}

pub struct RealLauncher {
    pub bin: PathBuf,
}

struct RealChild(tokio::process::Child);

#[async_trait]
impl TorChild for RealChild {
    fn id(&self) -> Option<u32> {
        self.0.id()
    }
    async fn wait(&mut self) -> String {
        match self.0.wait().await {
            Ok(s) => s.to_string(),
            Err(e) => format!("wait failed: {e}"),
        }
    }
    async fn kill(&mut self) {
        let _ = self.0.kill().await; // start_kill + wait => reaped
    }
}

fn drain<R: AsyncRead + Unpin + Send + 'static>(r: R, log: Arc<LogTail>) {
    tokio::spawn(async move {
        let mut lines = BufReader::new(r).lines();
        while let Ok(Some(l)) = lines.next_line().await {
            tracing::debug!(target: "tor", "{l}");
            log.push(l);
        }
    });
}

#[async_trait]
impl Launcher for RealLauncher {
    async fn launch(&self, plan: &LaunchPlan) -> Result<Launched> {
        let _ = tokio::fs::remove_file(&plan.control_port_file).await; // stale file from a crash
        let mut cmd = tokio::process::Command::new(&self.bin);
        cmd.args(build_args(plan))
            .env_clear()
            .current_dir(&plan.data_dir)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd
            .spawn()
            .map_err(|e| CirquoraError::Engine(format!("cannot spawn tor: {e}")))?;
        let log = Arc::new(LogTail::default());
        if let Some(o) = child.stdout.take() {
            drain(o, log.clone());
        }
        if let Some(e) = child.stderr.take() {
            drain(e, log.clone());
        }
        let mut child = RealChild(child);

        // Wait for the control port file, watching for an early exit.
        let deadline = tokio::time::Instant::now() + plan.startup_timeout;
        let result: Result<SocketAddr> = loop {
            match tokio::fs::read_to_string(&plan.control_port_file).await {
                Ok(s) if s.contains('\n') => break parse_port_file(&s),
                _ => {}
            }
            match child.0.try_wait() {
                Ok(Some(st)) => {
                    // let the drainers catch the last lines
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    break Err(CirquoraError::Engine(format!(
                        "tor exited during startup ({st}): {}",
                        log.last(5)
                    )));
                }
                Ok(None) => {}
                Err(e) => break Err(e.into()),
            }
            if tokio::time::Instant::now() >= deadline {
                break Err(CirquoraError::Timeout(
                    "tor did not publish its control port in time".into(),
                ));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        match result {
            Ok(control_addr) => Ok(Launched {
                control_addr,
                child: Box::new(child),
                log,
            }),
            Err(e) => {
                child.kill().await;
                Err(e)
            }
        }
    }
}

pub enum SupCmd {
    /// Wait up to `grace` for the process to exit by itself, then kill. `done` fires once the
    /// process has been reaped.
    Shutdown {
        grace: Duration,
        done: oneshot::Sender<()>,
    },
}

/// Handle to the supervisor task that owns the child.
#[derive(Clone)]
pub struct Supervisor {
    tx: mpsc::Sender<SupCmd>,
}

impl Supervisor {
    /// Spawn the supervisor. `on_exit` runs if the child exits *without* a shutdown request
    /// (crash / external kill) with a human-readable description.
    pub fn spawn(
        mut child: Box<dyn TorChild>,
        on_exit: impl FnOnce(String) + Send + 'static,
    ) -> Self {
        let (tx, mut rx) = mpsc::channel::<SupCmd>(4);
        tokio::spawn(async move {
            tokio::select! {
                desc = child.wait() => on_exit(desc),
                cmd = rx.recv() => match cmd {
                    Some(SupCmd::Shutdown { grace, done }) => {
                        if grace.is_zero()
                            || tokio::time::timeout(grace, child.wait()).await.is_err()
                        {
                            child.kill().await;
                        }
                        let _ = done.send(());
                    }
                    // Owner dropped without asking: never leave the process behind.
                    None => child.kill().await,
                },
            }
        });
        Self { tx }
    }

    /// Request shutdown and wait until the process is gone. Idempotent.
    pub async fn shutdown(&self, grace: Duration) {
        let (done, rx) = oneshot::channel();
        if self.tx.send(SupCmd::Shutdown { grace, done }).await.is_ok() {
            let _ = rx.await;
        }
    }
}

pub fn path_str(p: &Path) -> String {
    p.display().to_string()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn plan(dir: &Path) -> LaunchPlan {
        LaunchPlan {
            torrc: dir.join("torrc"),
            defaults_torrc: dir.join("defaults"),
            control_port_file: dir.join("control-port"),
            data_dir: dir.to_path_buf(),
            startup_timeout: Duration::from_secs(5),
        }
    }

    fn fake_tor(dir: &Path, body: &str) -> PathBuf {
        let p = dir.join("faketor");
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    fn alive(pid: u32) -> bool {
        // `kill -0` succeeds for live processes AND zombies, which is exactly what we test.
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    #[test]
    fn args_are_an_array_without_shell_metachar_expansion() {
        let d = Path::new("/tmp/a b; rm -rf");
        let a = build_args(&plan(d));
        assert_eq!(a[0], "--defaults-torrc");
        assert_eq!(a[2], "-f");
        assert_eq!(a.len(), 4);
        assert!(a[3].to_string_lossy().contains("a b; rm -rf/torrc"));
    }

    #[test]
    fn port_file_parsing() {
        assert_eq!(
            parse_port_file("PORT=127.0.0.1:4242\n").unwrap(),
            "127.0.0.1:4242".parse().unwrap()
        );
        assert!(parse_port_file("PORT=10.0.0.1:1\n").is_err());
        assert!(parse_port_file("junk").is_err());
        assert!(parse_port_file("PORT=zzz\n").is_err());
    }

    #[test]
    fn log_tail_is_bounded() {
        let l = LogTail::default();
        for i in 0..100 {
            l.push(format!("l{i}"));
        }
        assert_eq!(l.last(2), "l98 | l99");
        assert!(l.0.lock().unwrap().len() <= LogTail::CAP);
    }

    #[tokio::test]
    async fn launches_discovers_port_and_kills_without_zombie() {
        let d = tempfile::tempdir().unwrap();
        // Fake tor: writes the port file named in the torrc (-f arg is $4), ignores SIGTERM.
        let bin = fake_tor(
            d.path(),
            r#"f=$(sed -n 's/^ControlPortWriteToFile "\(.*\)"$/\1/p' "$4"); echo "PORT=127.0.0.1:4242" > "$f"; trap '' TERM; while true; do sleep 1; done"#,
        );
        let p = plan(d.path());
        std::fs::write(
            &p.torrc,
            format!(
                "ControlPortWriteToFile \"{}\"\n",
                p.control_port_file.display()
            ),
        )
        .unwrap();
        let l = RealLauncher { bin }.launch(&p).await.unwrap();
        assert_eq!(l.control_addr, "127.0.0.1:4242".parse().unwrap());
        let pid = l.child.id().unwrap();
        assert!(alive(pid));
        let sup = Supervisor::spawn(l.child, |_| panic!("not a crash"));
        let t = std::time::Instant::now();
        sup.shutdown(Duration::from_millis(200)).await; // process ignores TERM -> killed after grace
        assert!(t.elapsed() < Duration::from_secs(5));
        assert!(!alive(pid), "process must be gone AND reaped (no zombie)");
        sup.shutdown(Duration::ZERO).await; // idempotent
    }

    #[tokio::test]
    async fn early_exit_is_reported_with_log_tail() {
        let d = tempfile::tempdir().unwrap();
        let bin = fake_tor(d.path(), "echo 'Could not bind to 127.0.0.1:0' >&2; exit 3");
        let e = RealLauncher { bin }
            .launch(&plan(d.path()))
            .await
            .err()
            .unwrap();
        let m = e.to_string();
        assert!(m.contains("exited during startup"), "{m}");
        assert!(m.contains("Could not bind"), "{m}");
    }

    #[tokio::test]
    async fn startup_timeout_kills_child() {
        let d = tempfile::tempdir().unwrap();
        let bin = fake_tor(d.path(), "while true; do sleep 1; done");
        let mut p = plan(d.path());
        p.startup_timeout = Duration::from_millis(200);
        let e = RealLauncher { bin }.launch(&p).await.err().unwrap();
        assert_eq!(e.code(), "timeout");
    }

    #[tokio::test]
    async fn crash_calls_on_exit() {
        let d = tempfile::tempdir().unwrap();
        let bin = fake_tor(
            d.path(),
            r#"f=$(sed -n 's/^ControlPortWriteToFile "\(.*\)"$/\1/p' "$4"); echo "PORT=127.0.0.1:1" > "$f"; sleep 0.2; exit 7"#,
        );
        let p = plan(d.path());
        std::fs::write(
            &p.torrc,
            format!(
                "ControlPortWriteToFile \"{}\"\n",
                p.control_port_file.display()
            ),
        )
        .unwrap();
        let l = RealLauncher { bin }.launch(&p).await.unwrap();
        let (tx, rx) = oneshot::channel();
        let _sup = Supervisor::spawn(l.child, move |d| {
            let _ = tx.send(d);
        });
        let desc = tokio::time::timeout(Duration::from_secs(5), rx)
            .await
            .unwrap()
            .unwrap();
        assert!(desc.contains('7'), "{desc}");
    }
}
