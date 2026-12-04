//! The shell side of the privileged helper (`cirquora-netd`): status, install, uninstall and the
//! daemonless emergency restore, all through the operating system's own elevation prompt.
//!
//! Design (docs/system-mode-desktop.md):
//! * The webview passes NO argument to any of these commands. Every path comes from the app bundle's
//!   resource directory plus a fixed relative name; nothing user-supplied reaches a command line.
//! * Before anything is elevated the bundled installer files are verified against SHA-256 hashes that
//!   `build.rs` baked into this executable (so the trust anchor is the signed executable, not a
//!   manifest sitting next to the files). Symlinks, group/other-writable files or directories and
//!   (in release builds, Unix) files or ancestor directories not owned by root are refused.
//! * Verification and use are separate opens (TOCTOU), so nothing is elevated from the bundle in place: the
//!   elevated side is a CONSTANT stager (`stage-unix.sh` / `stage-windows.ps1`, embedded in this executable) that
//!   copies the listed files into a root-only (Windows: admin-only under Program Files, DACL verified) directory,
//!   refuses links, checks the SHA-256 of the COPY and runs the installer from the copy. On Windows the stager also
//!   refuses unless the app is installed per-machine under an admin-only path.
//! * Elevation is an argument array handed to `pkexec` (Linux), `osascript` with `quoted form of`
//!   (macOS) or PowerShell `Start-Process -Verb RunAs` (Windows, UAC). No shell string is built from
//!   variable data; Windows values are restricted to a conservative character set first.
//! * Everything is behind the [`Elevator`] trait so the flow is tested with fakes; nothing in the
//!   tests touches the machine.

use crate::error::AppError;
use async_trait::async_trait;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

mod baked {
    include!(concat!(env!("OUT_DIR"), "/helper_manifest.rs"));
}

/// Progress / result of install, uninstall and emergency restore.
pub const EV_HELPER: &str = "cirquora://helper-install";

/// Error codes (in addition to the system codes of `cirquora-ipc`).
pub mod codes {
    /// The installer files are not part of this build / bundle.
    pub const INSTALLER_MISSING: &str = "installer_missing";
    /// A bundled file differs from the baked hash, is a symlink or is writable by others.
    pub const INSTALLER_TAMPERED: &str = "installer_tampered";
    /// The bundle is not in a root-owned location: use the system package / signed installer.
    pub const INSTALLER_REQUIRED: &str = "installer_required";
    /// The user dismissed the authorization prompt.
    pub const ELEVATION_CANCELLED: &str = "elevation_cancelled";
    pub const INSTALL_FAILED: &str = "helper_install_failed";
    pub const BUSY: &str = "wrong_state";
    pub const UNSUPPORTED: &str = "unsupported";
}

// --------------------------------------------------------------------------------------- platform

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Os {
    Linux,
    Macos,
    Windows,
}

impl Os {
    pub fn current() -> Os {
        if cfg!(target_os = "macos") {
            Os::Macos
        } else if cfg!(windows) {
            Os::Windows
        } else {
            Os::Linux
        }
    }
    fn install_script(self) -> &'static str {
        match self {
            Os::Linux => "scripts/system/install-linux.sh",
            Os::Macos => "scripts/system/install-macos.sh",
            Os::Windows => "scripts/system/windows/install.ps1",
        }
    }
    fn uninstall_script(self) -> &'static str {
        match self {
            Os::Linux => "scripts/system/uninstall-linux.sh",
            Os::Macos => "scripts/system/uninstall-macos.sh",
            Os::Windows => "scripts/system/windows/uninstall.ps1",
        }
    }
    /// The installed emergency tool (root-owned location; docs/system-mode-install.md section 1).
    pub fn restore_tool(self) -> String {
        match self {
            Os::Linux => "/usr/sbin/cirquora-restore".into(),
            Os::Macos => "/usr/local/sbin/cirquora-restore".into(),
            Os::Windows => {
                let pf =
                    std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
                format!(r"{pf}\Cirquora\cirquora-restore.exe")
            }
        }
    }
}

// --------------------------------------------------------------------------------------- manifest

/// Expected hashes: `(path relative to the bundle's `system/` directory, lowercase hex SHA-256)`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Expected {
    pub files: Vec<(String, String)>,
    /// Helper binaries (`bin/...`); empty when the build did not stage them (`helper-bin/`).
    pub bins: Vec<(String, String)>,
}

impl Expected {
    /// What `build.rs` baked into this executable.
    pub fn baked() -> Self {
        let own = |l: &[(&str, &str)]| {
            l.iter()
                .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
                .collect()
        };
        Self {
            files: own(baked::BAKED_FILES),
            bins: own(baked::BAKED_BINS),
        }
    }
}

/// A relative path made of plain components only: never absolute, never `..`, no separators of the
/// other platform, no NUL or drive letters.
pub fn safe_rel(rel: &str) -> Result<PathBuf, AppError> {
    let bad = || {
        AppError::new(
            codes::INSTALLER_TAMPERED,
            format!("unsafe installer path: {rel:?}"),
        )
    };
    if rel.is_empty() || rel.len() > 200 || rel.contains('\\') || rel.contains(':') {
        return Err(bad());
    }
    let mut out = PathBuf::new();
    for part in rel.split('/') {
        let ok = !part.is_empty()
            && part != "."
            && part != ".."
            && part.len() <= 100
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        if !ok {
            return Err(bad());
        }
        out.push(part);
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug)]
pub struct VerifyOpts {
    /// Unix: every file and directory must be owned by root (release builds). Debug builds allow the
    /// current user so a developer bundle can be tested.
    pub require_root_owner: bool,
}

impl Default for VerifyOpts {
    fn default() -> Self {
        Self {
            require_root_owner: !cfg!(debug_assertions),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verified {
    /// `<resources>/system`.
    pub root: PathBuf,
    /// `<resources>/system/bin` (the binaries were verified too).
    pub bin_dir: PathBuf,
}

#[cfg(unix)]
fn check_meta(meta: &std::fs::Metadata, what: &Path, opts: VerifyOpts) -> Result<(), AppError> {
    use std::os::unix::fs::MetadataExt;
    if meta.mode() & 0o022 != 0 {
        return Err(AppError::new(
            codes::INSTALLER_TAMPERED,
            format!("{} is writable by group/other", what.display()),
        ));
    }
    if opts.require_root_owner && meta.uid() != 0 {
        return Err(AppError::new(
            codes::INSTALLER_REQUIRED,
            format!(
                "{} is not owned by root: install Cirquora from the system package or the signed installer; \
                 the app will not elevate files the current user can replace",
                what.display()
            ),
        ));
    }
    Ok(())
}
#[cfg(not(unix))]
fn check_meta(_: &std::fs::Metadata, _: &Path, _: VerifyOpts) -> Result<(), AppError> {
    // Windows: ACLs are not inspected here; the Program Files location is admin-only by default and the
    // baked hash is checked.
    Ok(())
}

/// Pure rule for one ancestor directory of the bundle (Unix, release builds): owned by root and not writable by
/// group/other. macOS: the `admin` group (80) may hold write on a root-owned directory such as `/Applications`
/// (members can already become root).
pub fn ancestor_ok(uid: u32, gid: u32, mode: u32, macos: bool) -> bool {
    uid == 0 && (mode & 0o002 == 0) && (mode & 0o020 == 0 || (macos && gid == 80))
}

/// Every directory from `/` down to the bundle must be a place only root can change (no user-writable path
/// component). Debug builds skip it, like the owner check.
#[cfg(unix)]
fn check_ancestors(root: &Path, opts: VerifyOpts) -> Result<(), AppError> {
    use std::os::unix::fs::MetadataExt;
    if !opts.require_root_owner {
        return Ok(());
    }
    let real = std::fs::canonicalize(root)
        .map_err(|e| AppError::new(codes::INSTALLER_MISSING, format!("{}: {e}", root.display())))?;
    for d in real.ancestors().skip(1) {
        let m = std::fs::metadata(d).map_err(|e| {
            AppError::new(codes::INSTALLER_TAMPERED, format!("{}: {e}", d.display()))
        })?;
        if !ancestor_ok(m.uid(), m.gid(), m.mode(), cfg!(target_os = "macos")) {
            return Err(AppError::new(
                codes::INSTALLER_REQUIRED,
                format!(
                    "{} is a directory above the installer that a non-administrator can change: install \
                     Cirquora from the system package or the signed installer",
                    d.display()
                ),
            ));
        }
    }
    Ok(())
}
#[cfg(not(unix))]
fn check_ancestors(_: &Path, _: VerifyOpts) -> Result<(), AppError> {
    Ok(())
}

fn sha256_hex(path: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Verify one entry: every directory from `root` down is a real (non-symlink) directory that others
/// cannot write, the file is a regular file with the same properties, and its hash matches.
fn verify_entry(root: &Path, rel: &str, want: &str, opts: VerifyOpts) -> Result<PathBuf, AppError> {
    let relp = safe_rel(rel)?;
    let mut cur = root.to_path_buf();
    let comps: Vec<Component> = relp.components().collect();
    for (i, c) in comps.iter().enumerate() {
        cur.push(c);
        let meta = std::fs::symlink_metadata(&cur).map_err(|e| {
            AppError::new(
                codes::INSTALLER_MISSING,
                format!("installer file {rel} is missing from this build ({e})"),
            )
        })?;
        if meta.file_type().is_symlink() {
            return Err(AppError::new(
                codes::INSTALLER_TAMPERED,
                format!("{} is a symbolic link", cur.display()),
            ));
        }
        let last = i + 1 == comps.len();
        if last != meta.is_file() || (!last && !meta.is_dir()) {
            return Err(AppError::new(
                codes::INSTALLER_TAMPERED,
                format!("{} has an unexpected type", cur.display()),
            ));
        }
        check_meta(&meta, &cur, opts)?;
    }
    let got = sha256_hex(&cur).map_err(|e| {
        AppError::new(
            codes::INSTALLER_MISSING,
            format!("cannot read {}: {e}", cur.display()),
        )
    })?;
    if !got.eq_ignore_ascii_case(want) {
        return Err(AppError::new(
            codes::INSTALLER_TAMPERED,
            format!("{rel} does not match the hash recorded in this build; refusing to elevate"),
        ));
    }
    Ok(cur)
}

/// Helper binaries an install needs: the helper, the emergency tool, the controller (gateway), the engine daemon and
/// the invariant checker (privilege separation).
pub const REQUIRED_BINS: usize = 5;

/// Verify the bundle at `root` (`<resources>/system`) against `expected`. `need_bins`: the helper
/// binaries must be part of the build (install), not just the scripts (uninstall).
pub fn verify_bundle(
    root: &Path,
    expected: &Expected,
    opts: VerifyOpts,
    need_bins: bool,
) -> Result<Verified, AppError> {
    if expected.files.is_empty() {
        return Err(AppError::new(
            codes::INSTALLER_MISSING,
            "this build has no helper installer",
        ));
    }
    let meta = std::fs::symlink_metadata(root).map_err(|_| {
        AppError::new(
            codes::INSTALLER_MISSING,
            "the helper installer is not part of this installation of Cirquora (a `cargo tauri dev` run has no \
             bundle; use an app built with scripts/build.sh)",
        )
    })?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(AppError::new(
            codes::INSTALLER_TAMPERED,
            "the installer directory is not a plain directory",
        ));
    }
    check_meta(&meta, root, opts)?;
    check_ancestors(root, opts)?;
    for (rel, h) in &expected.files {
        verify_entry(root, rel, h, opts)?;
    }
    if need_bins {
        if expected.bins.len() < REQUIRED_BINS {
            return Err(AppError::new(
                codes::INSTALLER_MISSING,
                "this build does not include the helper binaries (cirquora-netd, cirquora-restore, cirquora-gateway, \
                 cirquora-daemon, cirquora-svc-check): rebuild with scripts/build.sh, which stages them \
                 (docs/system-mode-desktop.md, \"Packaging\"), or install the helper by hand",
            ));
        }
        for (rel, h) in &expected.bins {
            verify_entry(root, rel, h, opts)?;
        }
    }
    Ok(Verified {
        root: root.to_path_buf(),
        bin_dir: root.join("bin"),
    })
}

// ------------------------------------------------------------------------------------ elevation

/// A fully specified process to run (no shell involved).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ElevationCommand {
    pub program: String,
    pub args: Vec<String>,
}

fn utf8(p: &Path) -> Result<String, AppError> {
    p.to_str().map(str::to_owned).ok_or_else(|| {
        AppError::new(
            codes::INSTALLER_TAMPERED,
            "installer path is not valid UTF-8",
        )
    })
}

/// Linux: `pkexec <script> <args...>` (polkit shows the program path; the shipped policy upgrades
/// the prompt for the installed copies).
pub fn linux_command(script: &Path, args: &[String]) -> Result<ElevationCommand, AppError> {
    let mut a = vec![utf8(script)?];
    a.extend(args.iter().cloned());
    Ok(ElevationCommand {
        program: "/usr/bin/pkexec".into(),
        args: a,
    })
}

/// macOS: AppleScript's `do shell script ... with administrator privileges`, with every element
/// passed through `quoted form of` (argv items are never concatenated into the script text).
pub fn macos_command(program: &str, args: &[String]) -> ElevationCommand {
    let mut a: Vec<String> = [
        "-e",
        "on run argv",
        "-e",
        "set cmd to quoted form of (item 1 of argv)",
        "-e",
        "repeat with i from 2 to count of argv",
        "-e",
        "set cmd to cmd & \" \" & quoted form of (item i of argv)",
        "-e",
        "end repeat",
        "-e",
        "do shell script cmd with administrator privileges",
        "-e",
        "end run",
        "--",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    a.push(program.to_owned());
    a.extend(args.iter().cloned());
    ElevationCommand {
        program: "/usr/bin/osascript".into(),
        args: a,
    }
}

/// PowerShell single-quoted literal for a value from a conservative alphabet (no quotes, `$`, backtick,
/// separators, newlines, `%`).
pub fn ps_literal(s: &str) -> Result<String, AppError> {
    let ok = !s.is_empty()
        && s.len() <= 400
        && s.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, ' ' | '_' | '.' | '-' | ':' | '\\' | '/' | '(' | ')')
        });
    if !ok {
        return Err(AppError::new(
            codes::UNSUPPORTED,
            "a path contains characters the elevated installer cannot take safely",
        ));
    }
    Ok(format!("'{s}'"))
}

/// Windows: UAC through `Start-Process -Verb RunAs` (ShellExecute `runas`), waiting for the elevated
/// child and exiting with its exit code.
pub fn windows_command(script: &Path, args: &[String]) -> Result<ElevationCommand, AppError> {
    let ps = r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe";
    let mut elevated: Vec<String> = vec![
        "'-NoProfile'".into(),
        "'-NonInteractive'".into(),
        "'-ExecutionPolicy'".into(),
        "'Bypass'".into(),
        "'-File'".into(),
        // Start-Process joins -ArgumentList without quoting: wrap the path in double quotes.
        format!("'\"{}\"'", ps_literal(&utf8(script)?)?.trim_matches('\'')),
    ];
    for a in args {
        elevated.push(format!("'\"{}\"'", ps_literal(a)?.trim_matches('\'')));
    }
    let cmd = format!(
        "$p = Start-Process -FilePath {} -Verb RunAs -Wait -PassThru -ArgumentList {}; exit $p.ExitCode",
        ps_literal(ps)?,
        elevated.join(",")
    );
    Ok(ElevationCommand {
        program: ps.into(),
        args: vec![
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-Command".into(),
            cmd,
        ],
    })
}

/// The constant elevated stagers (see the module docs). They are text inside this executable; nothing in the
/// bundle can change them.
pub const STAGER_SH: &str = include_str!("../stage-unix.sh");
pub const STAGER_PS: &str = include_str!("../stage-windows.ps1");

/// Directory the Unix stager creates its private subdirectory in (root-only, not writable by users).
pub fn stage_base(os: Os) -> &'static str {
    match os {
        Os::Linux => "/run",
        Os::Macos => "/var/run",
        Os::Windows => "",
    }
}

/// `HASH:REL` of every file the stager copies (scripts, units and, for install, the binaries).
pub fn manifest_entries(expected: &Expected, need_bins: bool) -> Vec<String> {
    let mut v: Vec<String> = expected
        .files
        .iter()
        .map(|(rel, h)| format!("{}:{}", h.to_ascii_lowercase(), rel))
        .collect();
    if need_bins {
        v.extend(
            expected
                .bins
                .iter()
                .map(|(rel, h)| format!("{}:{}", h.to_ascii_lowercase(), rel)),
        );
    }
    v
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 (padded) of UTF-16LE text, as `powershell -EncodedCommand` wants it.
pub fn encoded_command(script: &str) -> String {
    let bytes: Vec<u8> = script
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 {
            B64[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            B64[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// Windows: UAC -> an elevated PowerShell that runs `STAGER_PS` with the data literals prepended. The literals use
/// the conservative alphabet of [`ps_literal`]; the stager text is constant.
pub fn windows_staged_command(
    v: &Verified,
    expected: &Expected,
    kind: &str,
    script_rel: &str,
    user: &str,
    need_bins: bool,
) -> Result<ElevationCommand, AppError> {
    let ps = r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe";
    let entries: Result<Vec<String>, AppError> = manifest_entries(expected, need_bins)
        .iter()
        .map(|e| ps_literal(e))
        .collect();
    let header = format!(
        "$Src = {}\n$User = {}\n$Kind = {}\n$Script = {}\n$Entries = @({})\n",
        ps_literal(&utf8(&v.root)?)?,
        ps_literal(user)?,
        ps_literal(kind)?,
        ps_literal(script_rel)?,
        entries?.join(", ")
    );
    let b64 = encoded_command(&format!("{header}{STAGER_PS}"));
    let cmd = format!(
        "$p = Start-Process -FilePath {} -Verb RunAs -Wait -PassThru -ArgumentList '-NoProfile','-NonInteractive','-EncodedCommand','{b64}'; exit $p.ExitCode",
        ps_literal(ps)?,
    );
    Ok(ElevationCommand {
        program: ps.into(),
        args: vec![
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-Command".into(),
            cmd,
        ],
    })
}

/// The elevation command of an install/uninstall: ALWAYS through the constant stager, never the bundle's script in
/// place (TOCTOU; the Windows case and its Unix counterpart).
pub fn staged_command(
    os: Os,
    v: &Verified,
    expected: &Expected,
    kind: &'static str,
    user: &str,
    need_bins: bool,
) -> Result<ElevationCommand, AppError> {
    let script_rel = if kind == "install" {
        os.install_script()
    } else {
        os.uninstall_script()
    };
    safe_rel(script_rel)?;
    if os == Os::Windows {
        return windows_staged_command(v, expected, kind, script_rel, user, need_bins);
    }
    let mut args: Vec<String> = vec![
        "-c".into(),
        STAGER_SH.into(),
        "cirquora-stage".into(),
        stage_base(os).into(),
        utf8(&v.root)?,
        user.to_owned(),
        kind.to_owned(),
        script_rel.to_owned(),
        if need_bins { "bin".into() } else { "-".into() },
    ];
    args.extend(manifest_entries(expected, need_bins));
    match os {
        Os::Linux => linux_command(Path::new("/bin/sh"), &args),
        Os::Macos => Ok(macos_command("/bin/sh", &args)),
        Os::Windows => unreachable!("handled above"),
    }
}

/// Is `root` under one of the Program Files directories? Pure string logic (case-insensitive, both separators), so
/// it is testable everywhere. The elevated stager checks the real DACLs; this refuses early with a clear message.
pub fn under_program_files(root: &str, program_files: &[String]) -> bool {
    let norm = |s: &str| {
        s.replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    };
    let r = norm(root);
    program_files
        .iter()
        .filter(|p| !p.is_empty())
        .any(|p| r.starts_with(&format!("{}\\", norm(p))))
}

/// Per-user installs (NSIS `currentUser`, `%LOCALAPPDATA%`) cannot install the system helper: the app and its
/// bundle are writable by the user, so the trust anchor (the baked hashes) could be replaced by the same user.
pub fn windows_location_check(root: &Path, program_files: &[String]) -> Result<(), AppError> {
    if under_program_files(&root.to_string_lossy(), program_files) {
        Ok(())
    } else {
        Err(AppError::new(
            codes::INSTALLER_REQUIRED,
            "This copy of Cirquora is installed for the current user only, so it cannot install the whole-system \
             service (a per-user folder can be changed by any process of that user, which would let it become \
             SYSTEM). Reinstall Cirquora for all users (the per-machine installer, Program Files) and try again.",
        ))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ElevationOutcome {
    pub code: i32,
    /// Last lines of stdout+stderr (bounded), for the error message.
    pub tail: String,
}

#[async_trait]
pub trait Elevator: Send + Sync + 'static {
    async fn run(&self, cmd: &ElevationCommand) -> Result<ElevationOutcome, AppError>;
}

/// Runs the command for real (the OS shows the authorization prompt).
pub struct SystemElevator;

const ELEVATION_TIMEOUT: Duration = Duration::from_secs(600);

#[async_trait]
impl Elevator for SystemElevator {
    async fn run(&self, cmd: &ElevationCommand) -> Result<ElevationOutcome, AppError> {
        let child = tokio::process::Command::new(&cmd.program)
            .args(&cmd.args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .output();
        let out = tokio::time::timeout(ELEVATION_TIMEOUT, child)
            .await
            .map_err(|_| {
                AppError::new(codes::INSTALL_FAILED, "the authorization prompt timed out")
            })?
            .map_err(|e| {
                AppError::new(
                    codes::INSTALL_FAILED,
                    format!("cannot start {}: {e}", cmd.program),
                )
            })?;
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        Ok(ElevationOutcome {
            code: out.status.code().unwrap_or(-1),
            tail: tail_of(&text, 600),
        })
    }
}

fn tail_of(s: &str, max: usize) -> String {
    let t: String = s
        .chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .collect();
    let t = t.trim();
    let n = t.chars().count();
    if n <= max {
        t.to_owned()
    } else {
        t.chars().skip(n - max).collect()
    }
}

/// Map a finished elevated process to success or a typed error.
pub fn interpret(os: Os, o: &ElevationOutcome, what: &str) -> Result<(), AppError> {
    if o.code == 0 {
        return Ok(());
    }
    let low = o.tail.to_ascii_lowercase();
    let cancelled = match os {
        // pkexec: 126 = the user dismissed the dialog, 127 = authorization failed / not authorized.
        Os::Linux => o.code == 126 || o.code == 127,
        Os::Macos => low.contains("user canceled") || low.contains("(-128)"),
        Os::Windows => {
            low.contains("canceled by the user") || low.contains("cancelled by the user")
        }
    };
    if cancelled {
        return Err(AppError::new(
            codes::ELEVATION_CANCELLED,
            format!("{what} was not authorized; nothing was changed"),
        ));
    }
    Err(AppError::new(
        codes::INSTALL_FAILED,
        format!("{what} failed (exit {}): {}", o.code, o.tail),
    ))
}

// ------------------------------------------------------------------------------------ progress

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Verifying,
    /// The OS authorization prompt is (about to be) on screen.
    Authorizing,
    Waiting,
    Done,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HelperProgress {
    /// `install`, `uninstall` or `restore`.
    pub op: &'static str,
    pub phase: Phase,
    pub message: Option<String>,
    pub code: Option<String>,
}

pub type Emit = Arc<dyn Fn(HelperProgress) + Send + Sync>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HelperStatus {
    pub platform: Os,
    pub socket: String,
    /// The socket (pipe) exists or the helper answered.
    pub installed: bool,
    /// The helper answered `hello`.
    pub reachable: bool,
    pub protocol: Option<u32>,
    pub backend: Option<String>,
    /// The installer for this OS is part of this build and passed verification.
    pub installer_ready: bool,
    /// Why `installer_ready` is false (an error code), if it is.
    pub installer_problem: Option<String>,
    /// The background service of whole-system mode (a dedicated engine account) is installed: a
    /// trusted root-owned `service.json` exists.
    pub service_installed: bool,
    /// The service answers on its IPC socket (pinned server identity).
    pub service_reachable: bool,
    /// Windows: this is a per-user installation, which cannot install the service (needs a per-machine install).
    pub needs_machine_install: bool,
    /// The exact message of the installer check when `installer_ready` is false (what is missing and where).
    pub installer_detail: Option<String>,
    /// The same install done by hand (copy-paste into a terminal): shown when the button cannot work and next to a failure.
    pub manual_command: Option<String>,
}

/// Probe of the running helper (a trait so tests do not need a socket).
#[async_trait]
pub trait HelperProbe: Send + Sync + 'static {
    /// `Some((protocol, backend))` when the helper answered.
    async fn hello(&self, socket: &str) -> Option<(u32, String)>;
    fn socket_exists(&self, socket: &str) -> bool;
    /// `(installed, reachable)` of the whole-system background service.
    async fn service(&self) -> (bool, bool) {
        (false, false)
    }
}

pub struct NetdProbe;

#[async_trait]
impl HelperProbe for NetdProbe {
    async fn hello(&self, socket: &str) -> Option<(u32, String)> {
        let c = cirquora_netd::NetdClient::new(cirquora_netd::transport::Endpoint::system(
            socket.to_owned(),
        ));
        match tokio::time::timeout(Duration::from_secs(3), c.hello()).await {
            Ok(Ok((backend, _dry))) => Some((cirquora_netd::PROTO_VERSION, backend)),
            _ => None,
        }
    }
    fn socket_exists(&self, socket: &str) -> bool {
        std::fs::symlink_metadata(socket).is_ok()
    }
    async fn service(&self) -> (bool, bool) {
        let Ok(cfg) = cirquora_system::service::ServiceConfig::load(Path::new(
            cirquora_system::service::default_service_config_path(),
        )) else {
            return (false, false);
        };
        let ep = cirquora_ipc::Endpoint::from_path(cfg.ipc_socket());
        let policy = cirquora_ipc::ServicePolicy {
            server_uids: cfg.engine_uids.clone(),
            client_uids: vec![],
        };
        let up = matches!(
            tokio::time::timeout(
                Duration::from_secs(3),
                cirquora_ipc::IpcClient::connect_service(&ep, &policy)
            )
            .await,
            Ok(Ok(_))
        );
        (true, up)
    }
}

/// The helper socket the daemon uses: `CIRQUORA_NETD_SOCKET`, else the platform default.
pub fn helper_socket() -> String {
    std::env::var("CIRQUORA_NETD_SOCKET")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| cirquora_netd::config::default_socket().to_string())
}

/// The desktop user the helper will accept: `id -un` (trusted absolute path) on Unix, `%USERNAME%` on Windows.
#[cfg(windows)]
pub fn current_user_name() -> Result<String, AppError> {
    let name = std::env::var("USERNAME").unwrap_or_default();
    valid_user(&name)?;
    Ok(name)
}
#[cfg(not(windows))]
pub fn current_user_name() -> Result<String, AppError> {
    let out = std::process::Command::new("/usr/bin/id")
        .arg("-un")
        .output()
        .map_err(|e| {
            AppError::new(
                codes::INSTALL_FAILED,
                format!("cannot determine the user: {e}"),
            )
        })?;
    let name = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    valid_user(&name)?;
    Ok(name)
}

pub fn valid_user(name: &str) -> Result<(), AppError> {
    let ok = !name.is_empty()
        && name.len() <= 32
        && name != "root"
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    if ok {
        Ok(())
    } else {
        Err(AppError::new(
            codes::UNSUPPORTED,
            "the current user name cannot be passed to the installer",
        ))
    }
}

// ------------------------------------------------------------------------------------ manual install

/// POSIX single-quoted word (`'` becomes `'\''`).
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// The same install, typed by hand (never executed by the app; shown to the user). With the binaries in the
/// bundle (`bins_present`) it runs the bundled installer against the bundled binaries; otherwise it is the
/// from-source sequence of a repository checkout (docs/system-mode-install.md).
pub fn manual_install_command(os: Os, root: &Path, bins_present: bool, user: &str) -> String {
    let r = root.display().to_string();
    match (os, bins_present) {
        (Os::Windows, true) => format!(
            "powershell -ExecutionPolicy Bypass -File \"{r}\\{}\" -User {user} -BinDir \"{r}\\bin\"   (elevated prompt)",
            os.install_script().replace('/', "\\")
        ),
        (Os::Windows, false) => format!(
            "powershell -ExecutionPolicy Bypass -File scripts\\system\\windows\\install.ps1 -User {user} -BinDir <folder with the five .exe files and wintun.dll>   (elevated prompt, repository checkout)"
        ),
        (_, true) => format!(
            "sudo bash {} --user {user} --bin-dir {}",
            shell_quote(&format!("{r}/{}", os.install_script())),
            shell_quote(&format!("{r}/bin"))
        ),
        (_, false) => format!(
            "scripts/system/stage-helper-bins.sh && sudo bash {} --user {user} --bin-dir apps/desktop/src-tauri/helper-bin   (repository checkout)",
            os.install_script()
        ),
    }
}

// --------------------------------------------------------------------------------------- service

pub struct HelperService {
    os: Os,
    /// `<resources>/system`.
    root: PathBuf,
    expected: Expected,
    opts: VerifyOpts,
    elevator: Arc<dyn Elevator>,
    probe: Arc<dyn HelperProbe>,
    user: fn() -> Result<String, AppError>,
    socket: String,
    busy: AtomicBool,
    /// How long to wait for the helper to answer after an install.
    pub settle: Duration,
}

impl HelperService {
    pub fn new(resource_dir: &Path) -> Self {
        Self {
            os: Os::current(),
            root: resource_dir.join("system"),
            expected: Expected::baked(),
            opts: VerifyOpts::default(),
            elevator: Arc::new(SystemElevator),
            probe: Arc::new(NetdProbe),
            user: current_user_name,
            socket: helper_socket(),
            busy: AtomicBool::new(false),
            settle: Duration::from_secs(15),
        }
    }

    pub fn for_tests(
        os: Os,
        root: PathBuf,
        expected: Expected,
        opts: VerifyOpts,
        elevator: Arc<dyn Elevator>,
        probe: Arc<dyn HelperProbe>,
    ) -> Self {
        Self {
            os,
            root,
            expected,
            opts,
            elevator,
            probe,
            user: || Ok("alice".into()),
            socket: "/test/netd.sock".into(),
            busy: AtomicBool::new(false),
            settle: Duration::from_millis(200),
        }
    }

    pub async fn status(&self) -> HelperStatus {
        let hello = self.probe.hello(&self.socket).await;
        let problem = verify_bundle(&self.root, &self.expected, self.opts, true).err();
        let manual_command = (self.user)().ok().map(|u| {
            manual_install_command(
                self.os,
                &self.root,
                self.expected.bins.len() >= REQUIRED_BINS,
                &u,
            )
        });
        let (service_installed, service_reachable) = self.probe.service().await;
        let needs_machine_install = self.os == Os::Windows
            && self.opts.require_root_owner
            && self.program_files_check().is_err();
        HelperStatus {
            service_installed,
            service_reachable,
            needs_machine_install,
            platform: self.os,
            socket: self.socket.clone(),
            installed: hello.is_some() || self.probe.socket_exists(&self.socket),
            reachable: hello.is_some(),
            protocol: hello.as_ref().map(|h| h.0),
            backend: hello.map(|h| h.1),
            installer_ready: problem.is_none(),
            installer_detail: problem.as_ref().map(|e| e.message.clone()),
            installer_problem: problem.map(|e| e.code),
            manual_command,
        }
    }

    /// Windows: the bundle must live under Program Files (per-machine install). Not enforced in debug builds.
    fn program_files_check(&self) -> Result<(), AppError> {
        let pf: Vec<String> = ["ProgramFiles", "ProgramW6432"]
            .iter()
            .filter_map(|k| std::env::var(k).ok())
            .collect();
        windows_location_check(&self.root, &pf)
    }

    fn claim(&self) -> Result<BusyGuard<'_>, AppError> {
        if self.busy.swap(true, Ordering::SeqCst) {
            return Err(AppError::new(
                codes::BUSY,
                "another helper operation is already waiting for authorization",
            ));
        }
        Ok(BusyGuard(&self.busy))
    }

    /// Install (or repair) the helper. Resolves when the helper answers on its socket.
    pub async fn install(&self, emit: &Emit) -> Result<HelperStatus, AppError> {
        self.run_op("install", emit, true, |v, os, user| {
            staged_command(os, v, &self.expected, "install", user, true)
        })
        .await?;
        // The service needs a moment to create its socket.
        let deadline = tokio::time::Instant::now() + self.settle;
        loop {
            let st = self.status().await;
            if st.reachable || tokio::time::Instant::now() >= deadline {
                return if st.reachable {
                    emit_done(emit, "install", "the helper is running");
                    Ok(st)
                } else {
                    let e = AppError::new(
                        codes::INSTALL_FAILED,
                        "the installer finished but the helper does not answer yet; check the service log and try again",
                    );
                    emit_failed(emit, "install", &e);
                    Err(e)
                };
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// Uninstall: the script restores the network first and refuses to continue if that fails.
    pub async fn uninstall(&self, emit: &Emit) -> Result<HelperStatus, AppError> {
        self.run_op("uninstall", emit, false, |v, os, user| {
            staged_command(os, v, &self.expected, "uninstall", user, false)
        })
        .await?;
        emit_done(emit, "uninstall", "the helper was removed");
        Ok(self.status().await)
    }

    async fn run_op(
        &self,
        op: &'static str,
        emit: &Emit,
        need_bins: bool,
        build: impl FnOnce(&Verified, Os, &str) -> Result<ElevationCommand, AppError>,
    ) -> Result<(), AppError> {
        let _g = self.claim()?;
        let r = async {
            emit(HelperProgress {
                op,
                phase: Phase::Verifying,
                message: None,
                code: None,
            });
            if self.os == Os::Windows && self.opts.require_root_owner {
                self.program_files_check()?;
            }
            let v = verify_bundle(&self.root, &self.expected, self.opts, need_bins)?;
            let user = (self.user)()?;
            valid_user(&user)?;
            let cmd = build(&v, self.os, &user)?;
            emit(HelperProgress {
                op,
                phase: Phase::Authorizing,
                message: None,
                code: None,
            });
            let out = self.elevator.run(&cmd).await?;
            interpret(self.os, &out, op)?;
            emit(HelperProgress {
                op,
                phase: Phase::Waiting,
                message: None,
                code: None,
            });
            Ok::<(), AppError>(())
        }
        .await;
        if let Err(e) = &r {
            emit_failed(emit, op, e);
        }
        r
    }

    /// Daemonless emergency restore through the installed `cirquora-restore` (works when the daemon and
    /// the helper are gone). Linux uses the polkit action that asks for the user's own password.
    pub async fn emergency_restore(&self, emit: &Emit) -> Result<(), AppError> {
        let _g = self.claim()?;
        let tool = self.os.restore_tool();
        let r = async {
            if !Path::new(&tool).is_file() {
                return Err(AppError::new(
                    crate::sysmode::HELPER_MISSING,
                    format!(
                        "the emergency tool {tool} is not installed. Follow deploy/netd/RESTORE.txt \
                         (Safe Mode instructions) to lift the block by hand"
                    ),
                ));
            }
            emit(HelperProgress {
                op: "restore",
                phase: Phase::Authorizing,
                message: None,
                code: None,
            });
            let args = vec!["--yes".to_owned()];
            let cmd = match self.os {
                Os::Linux => linux_command(Path::new(&tool), &args)?,
                Os::Macos => macos_command(&tool, &args),
                Os::Windows => windows_command(Path::new(&tool), &args)?,
            };
            let out = self.elevator.run(&cmd).await?;
            interpret(self.os, &out, "restore")
        }
        .await;
        match &r {
            Ok(()) => emit_done(emit, "restore", "the network was restored"),
            Err(e) => emit_failed(emit, "restore", e),
        }
        r
    }
}

struct BusyGuard<'a>(&'a AtomicBool);
impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn emit_done(emit: &Emit, op: &'static str, msg: &str) {
    emit(HelperProgress {
        op,
        phase: Phase::Done,
        message: Some(msg.to_owned()),
        code: None,
    });
}
fn emit_failed(emit: &Emit, op: &'static str, e: &AppError) {
    emit(HelperProgress {
        op,
        phase: Phase::Failed,
        message: Some(e.message.clone()),
        code: Some(e.code.clone()),
    });
}

// ------------------------------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn hex(b: &[u8]) -> String {
        Sha256::digest(b)
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect()
    }

    /// A bundle laid out like `<resources>/system` with the Linux files and (optionally) binaries.
    fn bundle(with_bins: bool) -> (tempfile::TempDir, PathBuf, Expected) {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("system");
        let mut e = Expected::default();
        let put = |rel: &str, body: &[u8], bin: bool, e: &mut Expected| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, body).unwrap();
            let h = (rel.to_owned(), hex(body));
            if bin {
                e.bins.push(h)
            } else {
                e.files.push(h)
            }
        };
        put(
            "scripts/system/install-linux.sh",
            b"#!/bin/sh\necho install\n",
            false,
            &mut e,
        );
        put(
            "scripts/system/uninstall-linux.sh",
            b"#!/bin/sh\necho un\n",
            false,
            &mut e,
        );
        put(
            "deploy/netd/cirquora-netd.service",
            b"[Unit]\n",
            false,
            &mut e,
        );
        if with_bins {
            put("bin/cirquora-netd", b"ELF-netd", true, &mut e);
            put("bin/cirquora-restore", b"ELF-restore", true, &mut e);
            put("bin/cirquora-gateway", b"ELF-gateway", true, &mut e);
            put("bin/cirquora-daemon", b"ELF-daemon", true, &mut e);
            put("bin/cirquora-svc-check", b"ELF-check", true, &mut e);
        }
        (d, root, e)
    }

    const DEV: VerifyOpts = VerifyOpts {
        require_root_owner: false,
    };

    struct FakeElevator {
        calls: Mutex<Vec<ElevationCommand>>,
        outcome: ElevationOutcome,
    }
    impl FakeElevator {
        fn new(code: i32, tail: &str) -> Arc<Self> {
            Arc::new(Self {
                calls: Mutex::new(vec![]),
                outcome: ElevationOutcome {
                    code,
                    tail: tail.into(),
                },
            })
        }
    }
    #[async_trait]
    impl Elevator for FakeElevator {
        async fn run(&self, cmd: &ElevationCommand) -> Result<ElevationOutcome, AppError> {
            self.calls.lock().unwrap().push(cmd.clone());
            Ok(self.outcome.clone())
        }
    }
    struct FakeProbe {
        reachable: AtomicBool,
    }
    #[async_trait]
    impl HelperProbe for FakeProbe {
        async fn hello(&self, _: &str) -> Option<(u32, String)> {
            self.reachable
                .load(Ordering::SeqCst)
                .then(|| (1, "mock".into()))
        }
        fn socket_exists(&self, _: &str) -> bool {
            self.reachable.load(Ordering::SeqCst)
        }
    }
    fn probe(up: bool) -> Arc<FakeProbe> {
        Arc::new(FakeProbe {
            reachable: AtomicBool::new(up),
        })
    }
    fn recorder() -> (Emit, Arc<Mutex<Vec<HelperProgress>>>) {
        let log = Arc::new(Mutex::new(vec![]));
        let l = log.clone();
        (Arc::new(move |p| l.lock().unwrap().push(p)), log)
    }

    #[test]
    fn safe_rel_rejects_traversal_and_odd_paths() {
        assert!(safe_rel("scripts/system/install-linux.sh").is_ok());
        for bad in [
            "",
            "/etc/passwd",
            "../etc/passwd",
            "a/../../b",
            "a//b",
            "./a",
            "a/./b",
            "a\\b",
            "C:/x",
            "a/b\0c",
            "a/b c",
            "a/$(id)",
            "a/;rm",
        ] {
            let e = safe_rel(bad).unwrap_err();
            assert_eq!(e.code, codes::INSTALLER_TAMPERED, "{bad:?}");
        }
    }

    #[test]
    fn verify_accepts_matching_bundle_and_requires_bins_for_install() {
        let (_d, root, e) = bundle(true);
        let v = verify_bundle(&root, &e, DEV, true).unwrap();
        assert_eq!(v.bin_dir, root.join("bin"));
        let (_d2, root2, e2) = bundle(false);
        assert!(
            verify_bundle(&root2, &e2, DEV, false).is_ok(),
            "uninstall needs no binaries"
        );
        let err = verify_bundle(&root2, &e2, DEV, true).unwrap_err();
        assert_eq!(err.code, codes::INSTALLER_MISSING);
    }

    #[test]
    fn verify_rejects_wrong_hash() {
        let (_d, root, e) = bundle(true);
        std::fs::write(
            root.join("scripts/system/install-linux.sh"),
            b"#!/bin/sh\nrm -rf /\n",
        )
        .unwrap();
        let err = verify_bundle(&root, &e, DEV, true).unwrap_err();
        assert_eq!(err.code, codes::INSTALLER_TAMPERED);
        assert!(err.message.contains("install-linux.sh"));
    }

    #[test]
    fn verify_rejects_tampered_binary() {
        let (_d, root, e) = bundle(true);
        std::fs::write(root.join("bin/cirquora-netd"), b"evil").unwrap();
        assert_eq!(
            verify_bundle(&root, &e, DEV, true).unwrap_err().code,
            codes::INSTALLER_TAMPERED
        );
    }

    #[test]
    fn verify_rejects_traversal_in_the_expected_list() {
        let (_d, root, mut e) = bundle(true);
        e.files.push(("../outside".into(), "00".into()));
        assert_eq!(
            verify_bundle(&root, &e, DEV, true).unwrap_err().code,
            codes::INSTALLER_TAMPERED
        );
    }

    #[test]
    fn verify_reports_missing_files() {
        let (_d, root, e) = bundle(true);
        std::fs::remove_file(root.join("scripts/system/uninstall-linux.sh")).unwrap();
        assert_eq!(
            verify_bundle(&root, &e, DEV, true).unwrap_err().code,
            codes::INSTALLER_MISSING
        );
        assert_eq!(
            verify_bundle(&root.join("nope"), &e, DEV, true)
                .unwrap_err()
                .code,
            codes::INSTALLER_MISSING
        );
    }

    #[cfg(unix)]
    #[test]
    fn verify_rejects_symlinks_and_writable_files() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let (_d, root, e) = bundle(true);
        // A symlink standing in for a file with the right content is still refused.
        let f = root.join("scripts/system/install-linux.sh");
        let real = root.join("real.sh");
        std::fs::rename(&f, &real).unwrap();
        symlink(&real, &f).unwrap();
        assert_eq!(
            verify_bundle(&root, &e, DEV, true).unwrap_err().code,
            codes::INSTALLER_TAMPERED
        );
        std::fs::remove_file(&f).unwrap();
        std::fs::rename(&real, &f).unwrap();
        // A symlinked directory too.
        let dir = root.join("deploy");
        let moved = root.join("deploy.real");
        std::fs::rename(&dir, &moved).unwrap();
        symlink(&moved, &dir).unwrap();
        assert_eq!(
            verify_bundle(&root, &e, DEV, true).unwrap_err().code,
            codes::INSTALLER_TAMPERED
        );
        std::fs::remove_file(&dir).unwrap();
        std::fs::rename(&moved, &dir).unwrap();
        // World/group-writable file.
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o666)).unwrap();
        assert_eq!(
            verify_bundle(&root, &e, DEV, true).unwrap_err().code,
            codes::INSTALLER_TAMPERED
        );
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(verify_bundle(&root, &e, DEV, true).is_ok());
        // Release rule: owned by the current (non-root) user -> installer_required.
        let strict = VerifyOpts {
            require_root_owner: true,
        };
        if crate::single::euid() != 0 {
            assert_eq!(
                verify_bundle(&root, &e, strict, true).unwrap_err().code,
                codes::INSTALLER_REQUIRED
            );
        }
    }

    #[test]
    fn linux_command_is_an_argument_array() {
        let c = linux_command(
            Path::new("/usr/lib/Cirquora/system/scripts/system/install-linux.sh"),
            &[
                "--user".into(),
                "alice".into(),
                "--bin-dir".into(),
                "/x y/bin".into(),
            ],
        )
        .unwrap();
        assert_eq!(c.program, "/usr/bin/pkexec");
        assert_eq!(
            c.args,
            vec![
                "/usr/lib/Cirquora/system/scripts/system/install-linux.sh",
                "--user",
                "alice",
                "--bin-dir",
                "/x y/bin"
            ]
        );
    }

    #[test]
    fn macos_command_never_interpolates_values_into_the_script() {
        let nasty = "/Applications/Cirq\"; do shell script \"rm -rf ~\" -- '.app/x.sh";
        let c = macos_command(nasty, &["--user".into(), "a b".into()]);
        assert_eq!(c.program, "/usr/bin/osascript");
        let sep = c.args.iter().position(|a| a == "--").unwrap();
        // Everything before `--` is constant script text; the variable values come after it as argv.
        assert!(c.args[..sep]
            .iter()
            .all(|a| !a.contains("Applications") && !a.contains("rm -rf")));
        assert_eq!(&c.args[sep + 1..], [nasty, "--user", "a b"]);
        assert!(c.args.iter().any(|a| a.contains("quoted form of")));
    }

    #[test]
    fn windows_command_quotes_and_rejects_hostile_characters() {
        let c = windows_command(
            Path::new(r"C:\Program Files\Cirquora\system\scripts\system\windows\install.ps1"),
            &[
                "-BinDir".into(),
                r"C:\Program Files\Cirquora\system\bin".into(),
            ],
        )
        .unwrap();
        assert!(c.program.ends_with("powershell.exe"));
        let script = c.args.last().unwrap();
        assert!(script.contains("-Verb RunAs"));
        assert!(script.contains(
            "'\"C:\\Program Files\\Cirquora\\system\\scripts\\system\\windows\\install.ps1\"'"
        ));
        assert!(script.ends_with("exit $p.ExitCode"));
        for bad in [
            "a'; calc; '",
            "a\"b",
            "a$b",
            "a`b",
            "a;b",
            "a|b",
            "a&b",
            "a\nb",
            "a%PATH%",
            "",
        ] {
            assert!(ps_literal(bad).is_err(), "{bad:?}");
        }
        assert!(windows_command(Path::new(r"C:\x';calc;'\i.ps1"), &[]).is_err());
    }

    #[test]
    fn user_names_are_validated() {
        for ok in ["alice", "a_b", "a.b-c", "User1"] {
            assert!(valid_user(ok).is_ok(), "{ok}");
        }
        for bad in ["", "root", "-x", "a b", "a;b", "a\nb", &"x".repeat(40)] {
            assert!(valid_user(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn interpret_maps_cancellation_per_platform() {
        let o = |code, t: &str| ElevationOutcome {
            code,
            tail: t.into(),
        };
        assert!(interpret(Os::Linux, &o(0, ""), "install").is_ok());
        assert_eq!(
            interpret(Os::Linux, &o(126, ""), "install")
                .unwrap_err()
                .code,
            codes::ELEVATION_CANCELLED
        );
        assert_eq!(
            interpret(Os::Linux, &o(127, ""), "install")
                .unwrap_err()
                .code,
            codes::ELEVATION_CANCELLED
        );
        assert_eq!(
            interpret(Os::Linux, &o(1, "boom"), "install")
                .unwrap_err()
                .code,
            codes::INSTALL_FAILED
        );
        assert_eq!(
            interpret(
                Os::Macos,
                &o(1, "execution error: User canceled. (-128)"),
                "install"
            )
            .unwrap_err()
            .code,
            codes::ELEVATION_CANCELLED
        );
        assert_eq!(
            interpret(
                Os::Windows,
                &o(1, "The operation was canceled by the user."),
                "install"
            )
            .unwrap_err()
            .code,
            codes::ELEVATION_CANCELLED
        );
    }

    #[tokio::test]
    async fn install_runs_the_verified_script_with_fixed_arguments() {
        let (_d, root, e) = bundle(true);
        let el = FakeElevator::new(0, "");
        let svc =
            HelperService::for_tests(Os::Linux, root.clone(), e, DEV, el.clone(), probe(true));
        let (emit, log) = recorder();
        let st = svc.install(&emit).await.unwrap();
        assert!(st.reachable && st.installed);
        let calls = el.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        // Never the bundle's script in place (TOCTOU): the constant stager, with the source dir, the user, the
        // operation, the script and the HASH:REL manifest as plain argv items.
        assert_eq!(calls[0].program, "/usr/bin/pkexec");
        let a = &calls[0].args;
        assert_eq!(&a[..4], ["/bin/sh", "-c", STAGER_SH, "cirquora-stage"]);
        assert_eq!(
            &a[4..10],
            [
                "/run",
                root.to_str().unwrap(),
                "alice",
                "install",
                "scripts/system/install-linux.sh",
                "bin"
            ]
        );
        assert!(a[10..]
            .iter()
            .all(|e| e.len() > 65 && e.as_bytes()[64] == b':'));
        assert!(a[10..].iter().any(|e| e.ends_with(":bin/cirquora-netd")));
        assert!(
            !a.iter()
                .any(|x| x.ends_with("install-linux.sh") && x.starts_with('/')),
            "the script must not be elevated from the bundle path"
        );
        let phases: Vec<Phase> = log.lock().unwrap().iter().map(|p| p.phase).collect();
        assert_eq!(
            phases,
            vec![
                Phase::Verifying,
                Phase::Authorizing,
                Phase::Waiting,
                Phase::Done
            ]
        );
    }

    #[tokio::test]
    async fn install_refuses_a_tampered_script_without_prompting() {
        let (_d, root, e) = bundle(true);
        std::fs::write(
            root.join("scripts/system/install-linux.sh"),
            b"#!/bin/sh\nevil\n",
        )
        .unwrap();
        let el = FakeElevator::new(0, "");
        let svc = HelperService::for_tests(Os::Linux, root, e, DEV, el.clone(), probe(true));
        let (emit, log) = recorder();
        let err = svc.install(&emit).await.unwrap_err();
        assert_eq!(err.code, codes::INSTALLER_TAMPERED);
        assert!(
            el.calls.lock().unwrap().is_empty(),
            "nothing may be elevated"
        );
        let last = log.lock().unwrap().last().cloned().unwrap();
        assert_eq!(last.phase, Phase::Failed);
        assert_eq!(last.code.as_deref(), Some(codes::INSTALLER_TAMPERED));
    }

    #[tokio::test]
    async fn install_reports_cancellation_and_unreachable_helper() {
        let (_d, root, e) = bundle(true);
        let svc = HelperService::for_tests(
            Os::Linux,
            root.clone(),
            e.clone(),
            DEV,
            FakeElevator::new(126, ""),
            probe(false),
        );
        let (emit, _l) = recorder();
        assert_eq!(
            svc.install(&emit).await.unwrap_err().code,
            codes::ELEVATION_CANCELLED
        );
        // The script succeeded but nothing answers: not a false success.
        let svc = HelperService::for_tests(
            Os::Linux,
            root,
            e,
            DEV,
            FakeElevator::new(0, ""),
            probe(false),
        );
        assert_eq!(
            svc.install(&emit).await.unwrap_err().code,
            codes::INSTALL_FAILED
        );
    }

    #[tokio::test]
    async fn uninstall_needs_no_binaries_and_passes_yes() {
        let (_d, root, e) = bundle(false);
        let el = FakeElevator::new(0, "");
        let svc =
            HelperService::for_tests(Os::Linux, root.clone(), e, DEV, el.clone(), probe(false));
        let (emit, _l) = recorder();
        let st = svc.uninstall(&emit).await.unwrap();
        assert!(!st.installed);
        let calls = el.calls.lock().unwrap();
        let a = &calls[0].args;
        assert_eq!(&a[..4], ["/bin/sh", "-c", STAGER_SH, "cirquora-stage"]);
        assert_eq!(
            &a[4..10],
            [
                "/run",
                root.to_str().unwrap(),
                "alice",
                "uninstall",
                "scripts/system/uninstall-linux.sh",
                "-"
            ]
        );
        assert!(
            !a[10..].iter().any(|e| e.contains("bin/")),
            "no binaries for uninstall"
        );
    }

    #[tokio::test]
    async fn only_one_operation_at_a_time() {
        let (_d, root, e) = bundle(true);
        struct Slow;
        #[async_trait]
        impl Elevator for Slow {
            async fn run(&self, _: &ElevationCommand) -> Result<ElevationOutcome, AppError> {
                tokio::time::sleep(Duration::from_millis(300)).await;
                Ok(ElevationOutcome {
                    code: 0,
                    tail: String::new(),
                })
            }
        }
        let svc = Arc::new(HelperService::for_tests(
            Os::Linux,
            root,
            e,
            DEV,
            Arc::new(Slow),
            probe(true),
        ));
        let (emit, _l) = recorder();
        let s2 = svc.clone();
        let e2 = emit.clone();
        let first = tokio::spawn(async move { s2.install(&e2).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(svc.install(&emit).await.unwrap_err().code, codes::BUSY);
        first.await.unwrap().unwrap();
        assert!(svc.install(&emit).await.is_ok(), "released afterwards");
    }

    #[tokio::test]
    async fn status_reports_installer_problems_without_elevating() {
        let (_d, root, e) = bundle(false);
        let svc = HelperService::for_tests(
            Os::Linux,
            root,
            e,
            DEV,
            FakeElevator::new(0, ""),
            probe(false),
        );
        let st = svc.status().await;
        assert!(!st.installed && !st.reachable);
        assert!(!st.installer_ready);
        assert_eq!(
            st.installer_problem.as_deref(),
            Some(codes::INSTALLER_MISSING)
        );
    }

    #[test]
    fn manual_command_for_a_bundle_with_binaries_uses_the_bundled_installer() {
        let c = manual_install_command(
            Os::Macos,
            Path::new("/Applications/Cirquora.app/Contents/Resources/system"),
            true,
            "alice",
        );
        assert_eq!(
            c,
            "sudo bash '/Applications/Cirquora.app/Contents/Resources/system/scripts/system/install-macos.sh' \
             --user alice --bin-dir '/Applications/Cirquora.app/Contents/Resources/system/bin'"
        );
        let l = manual_install_command(Os::Linux, Path::new("/opt/c/system"), true, "bob");
        assert!(l.contains("install-linux.sh") && l.contains("--user bob"));
    }

    #[test]
    fn manual_command_without_binaries_is_the_from_source_sequence() {
        let c = manual_install_command(Os::Linux, Path::new("/x/system"), false, "bob");
        assert!(c.starts_with("scripts/system/stage-helper-bins.sh && sudo bash "));
        assert!(c.contains("install-linux.sh") && c.contains("helper-bin"));
        let w = manual_install_command(
            Os::Windows,
            Path::new(r"C:\Program Files\Cirquora\system"),
            true,
            "bob",
        );
        assert!(w.contains(r"system\scripts\system\windows\install.ps1") && w.contains("-BinDir"));
    }

    #[test]
    fn shell_quote_survives_single_quotes_and_spaces() {
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
    }

    #[tokio::test]
    async fn status_carries_the_real_problem_text_and_the_manual_command() {
        let (_d, root, e) = bundle(false);
        let svc = HelperService::for_tests(
            Os::Macos,
            root,
            e,
            DEV,
            FakeElevator::new(0, ""),
            probe(false),
        );
        let st = svc.status().await;
        assert!(st
            .installer_detail
            .as_deref()
            .is_some_and(|d| d.contains("scripts/build.sh")));
        let m = st.manual_command.expect("manual command");
        assert!(m.contains("stage-helper-bins.sh") && m.contains("--user alice"));
        let (_d2, root2, e2) = bundle(true);
        let ok = HelperService::for_tests(
            Os::Linux,
            root2,
            e2,
            DEV,
            FakeElevator::new(0, ""),
            probe(false),
        )
        .status()
        .await;
        assert!(ok.installer_ready && ok.installer_detail.is_none());
        assert!(ok.manual_command.unwrap().contains("--bin-dir"));
    }

    #[test]
    fn baked_manifest_covers_the_bundled_files_of_this_os() {
        let e = Expected::baked();
        assert!(!e.files.is_empty());
        assert!(e
            .files
            .iter()
            .all(|(p, h)| safe_rel(p).is_ok() && h.len() == 64));
        let os = Os::current();
        assert!(
            e.files.iter().any(|(p, _)| p == os.install_script()),
            "install script"
        );
        assert!(
            e.files.iter().any(|(p, _)| p == os.uninstall_script()),
            "uninstall script"
        );
    }

    // ---- TOCTOU: the constant stager (runs unprivileged here, in temporary directories only) ------------------

    #[cfg(unix)]
    mod stager {
        use super::*;
        use std::os::unix::fs::{symlink, PermissionsExt};
        use std::process::Command;

        /// A bundle whose install script records its arguments and where it ran from.
        fn rig() -> (tempfile::TempDir, PathBuf, PathBuf, Expected) {
            let d = tempfile::tempdir().unwrap();
            let root = d.path().join("system");
            let out = d.path().join("ran.txt");
            let mut e = Expected::default();
            let mut put = |rel: &str, body: String, bin: bool| {
                let p = root.join(rel);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(&p, body.as_bytes()).unwrap();
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
                let h = (rel.to_owned(), hex(body.as_bytes()));
                if bin {
                    e.bins.push(h)
                } else {
                    e.files.push(h)
                }
            };
            put(
                "scripts/system/install-linux.sh",
                format!("#!/bin/sh\necho \"$0|$*\" > {}\ncat \"$(dirname \"$0\")/../../deploy/netd/u.service\" >> {}\n", out.display(), out.display()),
                false,
            );
            put(
                "scripts/system/uninstall-linux.sh",
                format!("#!/bin/sh\necho \"un|$*\" > {}\n", out.display()),
                false,
            );
            put("deploy/netd/u.service", "[Unit]\n".into(), false);
            put("bin/cirquora-netd", "ELF".into(), true);
            let base = d.path().join("base");
            std::fs::create_dir(&base).unwrap();
            std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o700)).unwrap();
            (d, root, base, e)
        }

        fn run(
            base: &Path,
            root: &Path,
            kind: &str,
            script: &str,
            bindir: &str,
            entries: &[String],
        ) -> std::process::Output {
            Command::new("/bin/sh")
                .arg("-c")
                .arg(STAGER_SH)
                .arg("cirquora-stage")
                .arg(base)
                .arg(root)
                .arg("alice")
                .arg(kind)
                .arg(script)
                .arg(bindir)
                .args(entries)
                .output()
                .unwrap()
        }

        #[test]
        fn installs_from_the_verified_copy_and_cleans_up() {
            let (d, root, base, e) = rig();
            let entries = manifest_entries(&e, true);
            let o = run(
                &base,
                &root,
                "install",
                "scripts/system/install-linux.sh",
                "bin",
                &entries,
            );
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
            let ran = std::fs::read_to_string(d.path().join("ran.txt")).unwrap();
            assert!(
                ran.contains("cirquora-stage."),
                "ran from the staging copy, not the bundle: {ran}"
            );
            assert!(!ran.contains("/system/scripts"), "{ran}");
            assert!(ran.contains("--user alice --bin-dir"), "{ran}");
            assert!(
                ran.contains("[Unit]"),
                "relative lookups work inside the copy: {ran}"
            );
            assert_eq!(
                std::fs::read_dir(&base).unwrap().count(),
                0,
                "staging directory removed"
            );
        }

        #[test]
        fn a_file_changed_after_the_hash_was_recorded_is_never_run() {
            let (d, root, base, e) = rig();
            // The attacker's edit lands "between check and use": the copy no longer matches the baked hash.
            std::fs::write(
                root.join("scripts/system/install-linux.sh"),
                b"#!/bin/sh\ntouch /tmp/pwned-by-cirquora-test\n",
            )
            .unwrap();
            let entries = manifest_entries(&e, true);
            let o = run(
                &base,
                &root,
                "install",
                "scripts/system/install-linux.sh",
                "bin",
                &entries,
            );
            assert_eq!(
                o.status.code(),
                Some(67),
                "{}",
                String::from_utf8_lossy(&o.stderr)
            );
            assert!(!d.path().join("ran.txt").exists());
            assert!(!Path::new("/tmp/pwned-by-cirquora-test").exists());
            assert_eq!(
                std::fs::read_dir(&base).unwrap().count(),
                0,
                "staging directory removed on failure"
            );
        }

        #[test]
        fn symbolic_links_in_the_source_are_refused() {
            let (d, root, base, e) = rig();
            let f = root.join("deploy/netd/u.service");
            let real = d.path().join("elsewhere");
            std::fs::rename(&f, &real).unwrap();
            symlink(&real, &f).unwrap();
            let entries = manifest_entries(&e, true);
            let o = run(
                &base,
                &root,
                "install",
                "scripts/system/install-linux.sh",
                "bin",
                &entries,
            );
            assert_eq!(
                o.status.code(),
                Some(66),
                "{}",
                String::from_utf8_lossy(&o.stderr)
            );
            assert!(!d.path().join("ran.txt").exists());
        }

        #[test]
        fn hostile_arguments_are_rejected_before_anything_is_copied() {
            let (d, root, base, e) = rig();
            let good = manifest_entries(&e, true);
            let cases: Vec<(&str, &str, Vec<String>)> = vec![
                ("scripts/../../etc/passwd", "bin", good.clone()),
                ("/etc/passwd", "bin", good.clone()),
                ("scripts/system/install-linux.sh", "../bin", good.clone()),
                (
                    "scripts/system/install-linux.sh",
                    "bin",
                    vec![format!("{}:../../etc/passwd", "a".repeat(64))],
                ),
                (
                    "scripts/system/install-linux.sh",
                    "bin",
                    vec![format!("{}:a b", "a".repeat(64))],
                ),
                (
                    "scripts/system/install-linux.sh",
                    "bin",
                    vec!["zz:scripts/system/install-linux.sh".into()],
                ),
                ("scripts/system/install-linux.sh", "bin", vec![]),
            ];
            for (script, bindir, entries) in cases {
                let o = run(&base, &root, "install", script, bindir, &entries);
                assert!(!o.status.success(), "{script} {bindir} {entries:?}");
            }
            // a bad user or operation
            for (user, kind) in [("-x", "install"), ("a b", "install"), ("alice", "rm")] {
                let o = Command::new("/bin/sh")
                    .arg("-c")
                    .arg(STAGER_SH)
                    .arg("s")
                    .arg(&base)
                    .arg(&root)
                    .arg(user)
                    .arg(kind)
                    .arg("scripts/system/install-linux.sh")
                    .arg("bin")
                    .args(&good)
                    .output()
                    .unwrap();
                assert_eq!(o.status.code(), Some(64), "{user} {kind}");
            }
            assert!(!d.path().join("ran.txt").exists());
        }

        #[test]
        fn uninstall_runs_the_copy_with_yes() {
            let (d, root, base, e) = rig();
            let entries = manifest_entries(&e, false);
            let o = run(
                &base,
                &root,
                "uninstall",
                "scripts/system/uninstall-linux.sh",
                "-",
                &entries,
            );
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
            assert_eq!(
                std::fs::read_to_string(d.path().join("ran.txt"))
                    .unwrap()
                    .trim(),
                "un|--yes"
            );
        }
    }

    // ---- Windows: per-machine only, DACL-checked stager ------------------------------------------

    #[test]
    fn per_user_installs_cannot_install_the_helper() {
        let pf = vec![
            r"C:\Program Files".to_string(),
            r"C:\Program Files (x86)".to_string(),
        ];
        assert!(windows_location_check(
            Path::new(r"C:\Program Files\Cirquora\resources\system"),
            &pf
        )
        .is_ok());
        assert!(
            windows_location_check(Path::new("c:/program files/Cirquora/system"), &pf).is_ok(),
            "case and separators"
        );
        for bad in [
            r"C:\Users\alice\AppData\Local\Cirquora\resources\system",
            r"C:\Program FilesEvil\Cirquora\system",
            r"C:\Program Files\..\Users\x",
            r"D:\Program Files\Cirquora",
            "",
        ] {
            let r = windows_location_check(Path::new(bad), &pf);
            if bad.contains("..") {
                // `..` is not resolved here; the elevated stager canonicalises and checks DACLs
                continue;
            }
            let e = r.unwrap_err();
            assert_eq!(e.code, codes::INSTALLER_REQUIRED, "{bad}");
            assert!(e.message.contains("all users"), "{bad}");
        }
        assert!(
            windows_location_check(Path::new(r"C:\Program Files\x"), &[]).is_err(),
            "no Program Files known"
        );
    }

    #[test]
    fn windows_stager_is_a_constant_script_with_restricted_literals() {
        let (_d, root, e) = bundle(true);
        let v = Verified {
            root: PathBuf::from(r"C:\Program Files\Cirquora\resources\system"),
            bin_dir: root.join("bin"),
        };
        let c = staged_command(Os::Windows, &v, &e, "install", "alice", true).unwrap();
        assert!(c.program.ends_with("powershell.exe"));
        let cmd = c.args.last().unwrap();
        assert!(cmd.contains("-Verb RunAs") && cmd.contains("-EncodedCommand"));
        // Decode what is elevated and check it: data header + the constant stager text, nothing else.
        let b64 = cmd
            .split("'-EncodedCommand','")
            .nth(1)
            .unwrap()
            .split('\'')
            .next()
            .unwrap();
        let script = decode_ps(b64);
        assert!(
            script.ends_with(STAGER_PS),
            "the constant stager follows the data literals"
        );
        assert!(script.starts_with("$Src = 'C:\\Program Files\\Cirquora\\resources\\system'\n$User = 'alice'\n$Kind = 'install'"));
        assert!(script.contains("$Entries = @('"));
        assert!(
            STAGER_PS.contains("StartsWith($pf + '\\'")
                && STAGER_PS.contains("Get-FileHash")
                && STAGER_PS.contains("GetAccessRules")
        );
        // hostile values never reach the script
        assert!(staged_command(Os::Windows, &v, &e, "install", "a'; calc; '", true).is_err());
        let v2 = Verified {
            root: PathBuf::from(r"C:\Program Files\x';calc;'"),
            bin_dir: PathBuf::new(),
        };
        assert!(staged_command(Os::Windows, &v2, &e, "install", "alice", true).is_err());
    }

    fn decode_ps(b64: &str) -> String {
        let mut bytes = Vec::new();
        let val = |c: u8| B64.iter().position(|x| *x == c).unwrap() as u32;
        for ch in b64.as_bytes().chunks(4) {
            let n = (val(ch[0]) << 18)
                | (val(ch[1]) << 12)
                | if ch[2] != b'=' { val(ch[2]) << 6 } else { 0 }
                | if ch[3] != b'=' { val(ch[3]) } else { 0 };
            bytes.push((n >> 16) as u8);
            if ch[2] != b'=' {
                bytes.push((n >> 8) as u8)
            }
            if ch[3] != b'=' {
                bytes.push(n as u8)
            }
        }
        let u: Vec<u16> = bytes
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16(&u).unwrap()
    }

    #[test]
    fn encoded_command_is_utf16le_base64() {
        assert_eq!(encoded_command("A"), "QQA=");
        assert_eq!(encoded_command("Hi"), "SABpAA==");
        assert_eq!(
            decode_ps(&encoded_command("exit 0\nwrite-host 'x'")),
            "exit 0\nwrite-host 'x'"
        );
    }

    #[test]
    fn ancestors_of_the_bundle_must_be_root_only() {
        assert!(ancestor_ok(0, 0, 0o040755, false));
        assert!(!ancestor_ok(0, 0, 0o040775, false), "group writable");
        assert!(
            !ancestor_ok(0, 0, 0o041777, false),
            "world writable /tmp style"
        );
        assert!(!ancestor_ok(501, 20, 0o040755, false), "owned by a user");
        assert!(
            ancestor_ok(0, 80, 0o040775, true),
            "macOS /Applications: root:admin 0775"
        );
        assert!(
            !ancestor_ok(0, 80, 0o040775, false),
            "the admin-group exemption is macOS only"
        );
        assert!(!ancestor_ok(0, 20, 0o040775, true));
    }

    #[tokio::test]
    async fn status_reports_service_and_per_user_state() {
        let (_d, root, e) = bundle(true);
        let svc = HelperService::for_tests(
            Os::Linux,
            root,
            e,
            DEV,
            FakeElevator::new(0, ""),
            probe(false),
        );
        let st = svc.status().await;
        assert!(!st.service_installed && !st.service_reachable && !st.needs_machine_install);
    }
}
