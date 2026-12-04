//! Command execution for backends: argument arrays only (never a shell), a fixed tool search path,
//! timeouts, output limits, and the uniform dry-run mechanism.
//!
//! Backends never spawn processes themselves. They call [`OpCtx::run`]; in dry-run mode nothing is
//! executed and the rendered command is recorded instead (see `BACKENDS.md` for the format).

use crate::error::{NetdError, Result};
use async_trait::async_trait;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// One external command. `stdin` is a script fed to the tool (nft `-f -`, `pfctl -f -`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cmd {
    /// Bare tool name (`nft`, `ip`, `pfctl`, `route`, `netsh`, `powershell`) resolved in the fixed
    /// search path, or an absolute path.
    pub program: String,
    pub args: Vec<String>,
    pub stdin: Option<String>,
    /// Exit statuses besides 0 that are not errors (e.g. "already exists", "no such rule").
    pub ok_codes: Vec<i32>,
}

impl Cmd {
    pub fn new<S: Into<String>, I, A>(program: S, args: I) -> Self
    where
        I: IntoIterator<Item = A>,
        A: Into<String>,
    {
        Self {
            program: program.into(),
            args: args.into_iter().map(Into::into).collect(),
            stdin: None,
            ok_codes: vec![],
        }
    }
    pub fn with_stdin(mut self, s: impl Into<String>) -> Self {
        self.stdin = Some(s.into());
        self
    }
    pub fn allow_codes(mut self, c: &[i32]) -> Self {
        self.ok_codes.extend_from_slice(c);
        self
    }

    /// Dry-run / audit rendering (display only, never executed by a shell):
    /// `+ <program> <arg>...` where an argument is single-quoted when it has characters outside
    /// `[A-Za-z0-9_@%+=:,./-]`; each stdin script line follows as `| <line>`. Joined with `\n`.
    pub fn render(&self) -> String {
        let mut s = format!("+ {}", shell_quote(&self.program));
        for a in &self.args {
            s.push(' ');
            s.push_str(&shell_quote(a));
        }
        if let Some(i) = &self.stdin {
            for l in i.lines() {
                s.push_str("\n| ");
                s.push_str(l);
            }
        }
        s
    }
}

fn shell_quote(a: &str) -> String {
    if !a.is_empty()
        && a.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&c))
    {
        a.to_string()
    } else {
        format!("'{}'", a.replace('\'', "'\\''"))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CmdOutput {
    pub status: i32,
    pub stdout: String,
    pub stderr: String,
    /// True when nothing was executed (dry-run): stdout is empty and must not be parsed.
    pub dry_run: bool,
}

impl CmdOutput {
    pub fn dry() -> Self {
        Self {
            dry_run: true,
            ..Default::default()
        }
    }
    pub fn ok(stdout: impl Into<String>) -> Self {
        Self {
            stdout: stdout.into(),
            ..Default::default()
        }
    }
}

#[async_trait]
pub trait CommandRunner: Send + Sync {
    async fn run(&self, cmd: &Cmd) -> Result<CmdOutput>;
}

/// Directories searched for bare tool names. Root-owned system directories only: never `$PATH`.
pub const TOOL_DIRS: &[&str] = &[
    "/usr/sbin",
    "/usr/bin",
    "/sbin",
    "/bin",
    "/usr/local/sbin",
    "/usr/local/bin",
];
pub const MAX_OUTPUT_BYTES: usize = 1 << 20;
pub const CMD_TIMEOUT: Duration = Duration::from_secs(20);

pub struct SystemRunner;

fn resolve_tool(program: &str) -> Result<std::path::PathBuf> {
    use std::path::Path;
    if program.contains('/') || program.contains('\\') {
        let p = Path::new(program);
        return if p.is_absolute() {
            Ok(p.to_path_buf())
        } else {
            Err(NetdError::Invalid(format!(
                "tool path not absolute: {program}"
            )))
        };
    }
    if cfg!(windows) {
        return Ok(program.into()); // resolved by CreateProcess in System32 first
    }
    TOOL_DIRS
        .iter()
        .map(|d| Path::new(d).join(program))
        .find(|p| p.is_file())
        .ok_or_else(|| NetdError::Unsupported(format!("required tool not found: {program}")))
}

#[async_trait]
impl CommandRunner for SystemRunner {
    async fn run(&self, cmd: &Cmd) -> Result<CmdOutput> {
        use std::process::Stdio;
        use tokio::io::AsyncWriteExt;
        let path = resolve_tool(&cmd.program)?;
        let mut c = tokio::process::Command::new(path);
        c.args(&cmd.args)
            .env_clear()
            .env("LC_ALL", "C")
            .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
            .stdin(if cmd.stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = c
            .spawn()
            .map_err(|e| NetdError::backend(&cmd.program, format!("spawn failed: {e}")))?;
        if let (Some(script), Some(mut si)) = (&cmd.stdin, child.stdin.take()) {
            si.write_all(script.as_bytes())
                .await
                .map_err(|e| NetdError::backend(&cmd.program, format!("stdin: {e}")))?;
            drop(si);
        }
        let out = tokio::time::timeout(CMD_TIMEOUT, child.wait_with_output())
            .await
            .map_err(|_| NetdError::Timeout(format!("{} timed out", cmd.program)))?
            .map_err(|e| NetdError::backend(&cmd.program, e.to_string()))?;
        let trunc = |b: Vec<u8>| {
            let mut s = String::from_utf8_lossy(&b).into_owned();
            if s.len() > MAX_OUTPUT_BYTES {
                let mut n = MAX_OUTPUT_BYTES;
                while !s.is_char_boundary(n) {
                    n -= 1;
                }
                s.truncate(n);
            }
            s
        };
        Ok(CmdOutput {
            status: out.status.code().unwrap_or(-1),
            stdout: trunc(out.stdout),
            stderr: trunc(out.stderr),
            dry_run: false,
        })
    }
}

/// Test runner for backend unit tests: pops scripted outputs (default: success, empty), records commands.
#[derive(Default)]
pub struct ScriptedRunner {
    pub outputs: Mutex<VecDeque<Result<CmdOutput>>>,
    pub seen: Mutex<Vec<Cmd>>,
}

impl ScriptedRunner {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }
    pub fn push(&self, o: Result<CmdOutput>) {
        self.outputs.lock().unwrap().push_back(o);
    }
    pub fn commands(&self) -> Vec<Cmd> {
        self.seen.lock().unwrap().clone()
    }
}

#[async_trait]
impl CommandRunner for ScriptedRunner {
    async fn run(&self, cmd: &Cmd) -> Result<CmdOutput> {
        self.seen.lock().unwrap().push(cmd.clone());
        self.outputs
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Ok(CmdOutput::default()))
    }
}

/// Per-operation context handed to every backend method.
pub struct OpCtx {
    dry_run: bool,
    allow_tunnel_up: bool,
    runner: Arc<dyn CommandRunner>,
    log: Mutex<Vec<String>>,
}

impl OpCtx {
    pub fn new(dry_run: bool, runner: Arc<dyn CommandRunner>) -> Self {
        Self {
            dry_run,
            allow_tunnel_up: false,
            runner,
            log: Mutex::new(vec![]),
        }
    }
    /// Only meaningful for `disarm`: the caller explicitly accepts disarming while the tunnel is up.
    pub fn with_allow_tunnel_up(mut self, v: bool) -> Self {
        self.allow_tunnel_up = v;
        self
    }
    pub fn allow_tunnel_up(&self) -> bool {
        self.allow_tunnel_up
    }
    /// Executes for real with the system runner.
    pub fn real() -> Self {
        Self::new(false, Arc::new(SystemRunner))
    }
    /// Nothing is executed; commands are recorded.
    pub fn dry_run() -> Self {
        Self::new(true, Arc::new(SystemRunner))
    }
    pub fn is_dry_run(&self) -> bool {
        self.dry_run
    }

    /// Run a command (or record it in dry-run). A non-zero exit status not listed in
    /// `cmd.ok_codes` is an error carrying the (secret-free) stderr.
    pub async fn run(&self, cmd: Cmd) -> Result<CmdOutput> {
        self.log.lock().unwrap().push(cmd.render());
        if self.dry_run {
            return Ok(CmdOutput::dry());
        }
        let out = self.runner.run(&cmd).await?;
        if out.status != 0 && !cmd.ok_codes.contains(&out.status) {
            return Err(NetdError::backend(
                &cmd.program,
                format!("exit status {}: {}", out.status, out.stderr.trim()),
            ));
        }
        Ok(out)
    }

    /// Like `run` but returns the output even for a failing status (for probes: "does X exist?").
    pub async fn probe(&self, cmd: Cmd) -> Result<CmdOutput> {
        self.log.lock().unwrap().push(cmd.render());
        if self.dry_run {
            return Ok(CmdOutput::dry());
        }
        self.runner.run(&cmd).await
    }

    /// Record a NON-PROCESS effect (netlink/FFI call, file write, registry/WFP change) in the operation log
    /// without executing anything. Backends call it next to every such effect so the log (dry-run: the plan;
    /// real run: the audit trail of `OpReport.commands`) is complete. Rendered as `~ <kind> <detail>`
    /// (commands are `+ <program> <args>`). Records in dry-run and real mode alike.
    pub fn record(&self, kind: &str, detail: impl AsRef<str>) {
        let d = detail.as_ref();
        let line = if d.is_empty() {
            format!("~ {kind}")
        } else {
            format!("~ {kind} {}", d.replace('\n', " "))
        };
        self.log.lock().unwrap().push(line);
    }

    pub fn take_log(&self) -> Vec<String> {
        std::mem::take(&mut *self.log.lock().unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_quotes_and_scripts() {
        let c = Cmd::new("nft", ["-f", "-"]).with_stdin("table inet x {\n}\n");
        assert_eq!(c.render(), "+ nft -f -\n| table inet x {\n| }");
        let c = Cmd::new("ip", ["route", "add", "a b", "it's", ""]);
        assert_eq!(c.render(), "+ ip route add 'a b' 'it'\\''s' ''");
    }

    #[tokio::test]
    async fn non_process_effects_are_recorded_in_order() {
        let ctx = OpCtx::dry_run();
        ctx.run(Cmd::new("ip", ["link"])).await.unwrap();
        ctx.record("netlink", "RTM_NEWROUTE 10.0.0.0/8 dev tun0");
        ctx.record("file-write", "/var/lib/x\ny");
        ctx.record("ffi", "");
        assert_eq!(
            ctx.take_log(),
            vec![
                "+ ip link",
                "~ netlink RTM_NEWROUTE 10.0.0.0/8 dev tun0",
                "~ file-write /var/lib/x y",
                "~ ffi"
            ]
        );
    }

    #[tokio::test]
    async fn dry_run_records_without_running() {
        let ctx = OpCtx::dry_run();
        let o = ctx
            .run(Cmd::new("definitely-not-a-tool", ["x"]))
            .await
            .unwrap();
        assert!(o.dry_run);
        assert_eq!(ctx.take_log(), vec!["+ definitely-not-a-tool x"]);
    }

    #[tokio::test]
    async fn nonzero_status_is_error_unless_allowed() {
        let r = ScriptedRunner::new();
        r.push(Ok(CmdOutput {
            status: 2,
            stderr: "boom".into(),
            ..Default::default()
        }));
        r.push(Ok(CmdOutput {
            status: 2,
            ..Default::default()
        }));
        let ctx = OpCtx::new(false, r);
        assert!(ctx.run(Cmd::new("x", ["a"])).await.is_err());
        assert!(ctx
            .run(Cmd::new("x", ["a"]).allow_codes(&[2]))
            .await
            .is_ok());
    }

    #[tokio::test]
    async fn missing_tool_is_reported_not_panicked() {
        let e = SystemRunner
            .run(&Cmd::new("definitely-not-a-tool", ["x"]))
            .await
            .unwrap_err();
        assert!(matches!(e, NetdError::Unsupported(_)));
        let e = SystemRunner
            .run(&Cmd::new("rel/tool", ["x"]))
            .await
            .unwrap_err();
        assert!(matches!(e, NetdError::Invalid(_)));
    }
}
