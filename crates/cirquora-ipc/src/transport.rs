//! Platform transport.
//!
//! * Unix: domain socket (0600) in a directory that must be owned by the current user with mode
//!   0700 (sticky/shared directories such as `/tmp` are rejected, on both the server and the
//!   client side); stale-socket handling; peer-credential (uid) check on accept AND on connect.
//! * Windows: named pipe `\\.\pipe\cirquora-<user SID>` created with a protected DACL that grants
//!   access only to the current user and SYSTEM; remote clients rejected.

#[cfg(unix)]
use crate::error::IpcError;
use std::path::{Path, PathBuf};
use tokio::io::{AsyncRead, AsyncWrite};

pub trait IpcIo: AsyncRead + AsyncWrite + Unpin + Send + 'static {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + 'static> IpcIo for T {}
pub type BoxIo = Box<dyn IpcIo>;

/// Where the daemon listens: a socket path (Unix) or a pipe name (`\\.\pipe\..`, Windows).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint(pub PathBuf);

/// Identity policy of a SERVICE endpoint (privilege separation, `docs/system-mode-architecture.md` section 13): the
/// daemon runs as a dedicated non-interactive account and the interactive user talks to it over a socket that
/// belongs to that account.
///
/// * Server side (`IpcServer::bind_service`): the socket directory must be owned by the server's own uid, a real
///   directory, with no group/other WRITE and no other access (`0750` or tighter); the socket gets mode `0660`
///   (group access for the dedicated group). `client_uids` are the only users admitted on accept (plus root);
///   everyone else is dropped after `SO_PEERCRED`. The server never admits itself.
/// * Client side (`IpcClient::connect_service`): the directory and the peer must be owned by one of
///   `server_uids` (a socket planted by the user or anyone else is refused), and the directory must not be
///   group/other writable.
///
/// Unix only. On Windows a service endpoint is refused (the pipe DACL work is not implemented, see the docs).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServicePolicy {
    /// Client side: uids the daemon may run as (the pinned engine account). Server side: ignored.
    pub server_uids: Vec<u32>,
    /// Server side: uids of the interactive users that may connect (from the root-owned `service.json`).
    pub client_uids: Vec<u32>,
}

impl Endpoint {
    pub fn from_path(p: impl Into<PathBuf>) -> Self {
        Self(p.into())
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
    pub fn display(&self) -> String {
        self.0.display().to_string()
    }

    /// Per-user default. Unix: `$XDG_RUNTIME_DIR/cirquora/cirquora.sock`, else
    /// `/run/user/<uid>/cirquora/` when that private directory exists, else
    /// `<tmp>/cirquora-<uid>/cirquora.sock` (the directory itself must then be verified as
    /// owned by you with mode 0700 at bind/connect time; a pre-planted foreign directory is
    /// refused, never used). Windows: `\\.\pipe\cirquora-<user SID>` (falls back to the sanitised
    /// `%USERNAME%` only if the SID cannot be read).
    pub fn default_for_user() -> Self {
        #[cfg(unix)]
        {
            unix::default_endpoint()
        }
        #[cfg(windows)]
        {
            let id = windows::current_user_sid().unwrap_or_else(|_| {
                let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".into());
                user.chars()
                    .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                    .collect()
            });
            Endpoint(PathBuf::from(format!(r"\\.\pipe\cirquora-{id}")))
        }
    }
}

#[cfg(unix)]
pub(crate) mod unix {
    use super::*;
    use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
    use std::sync::OnceLock;
    use tokio::net::{UnixListener, UnixStream};

    /// The effective uid of this process, learned from the owner of a freshly created file.
    /// (No `unsafe`/libc needed.)
    pub fn own_uid() -> std::io::Result<u32> {
        static UID: OnceLock<u32> = OnceLock::new();
        if let Some(u) = UID.get() {
            return Ok(*u);
        }
        let dir = std::env::temp_dir();
        for i in 0..8u32 {
            let name = dir.join(format!(
                ".cirquora-uid-{}-{}-{}",
                std::process::id(),
                i,
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.subsec_nanos())
                    .unwrap_or(0)
            ));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode_0600()
                .open(&name)
            {
                Ok(f) => {
                    let uid = f.metadata().map(|m| m.uid());
                    drop(f);
                    let _ = std::fs::remove_file(&name);
                    let uid = uid?;
                    return Ok(*UID.get_or_init(|| uid));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                // Read-only or unwritable temp dir (e.g. `docker run --read-only`): fall back to /proc.
                Err(e) => return proc_euid().map(|u| *UID.get_or_init(|| u)).ok_or(e),
            }
        }
        proc_euid()
            .map(|u| *UID.get_or_init(|| u))
            .ok_or_else(|| std::io::Error::other("cannot determine current uid"))
    }

    /// Effective uid from `/proc/self/status` (`Uid: real effective saved fs`); Linux only.
    fn proc_euid() -> Option<u32> {
        let text = std::fs::read_to_string("/proc/self/status").ok()?;
        let line = text.lines().find(|l| l.starts_with("Uid:"))?;
        line.split_whitespace().nth(2)?.parse().ok()
    }

    trait Mode0600 {
        fn mode_0600(&mut self) -> &mut Self;
    }
    impl Mode0600 for std::fs::OpenOptions {
        fn mode_0600(&mut self) -> &mut Self {
            use std::os::unix::fs::OpenOptionsExt;
            self.mode(0o600)
        }
    }

    pub fn default_endpoint() -> Endpoint {
        if let Some(x) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
            return Endpoint(PathBuf::from(x).join("cirquora").join("cirquora.sock"));
        }
        let uid = own_uid();
        // systemd-style per-user runtime dir, when it is really private to us.
        if let Ok(uid) = uid {
            let run = PathBuf::from(format!("/run/user/{uid}"));
            if verify_private_dir(&run).is_ok() {
                return Endpoint(run.join("cirquora").join("cirquora.sock"));
            }
        }
        // Last resort: a per-uid subdirectory of the temp dir. Never used unless
        // `ensure_private_dir`/`verify_private_dir` proves it is ours with mode 0700.
        let uid = uid.map(|u| u.to_string()).unwrap_or_else(|_| "user".into());
        Endpoint(
            std::env::temp_dir()
                .join(format!("cirquora-{uid}"))
                .join("cirquora.sock"),
        )
    }

    /// Accept only the owner of this process (and root, who can read everything anyway).
    pub fn peer_allowed(peer_uid: u32, own: u32) -> bool {
        peer_uid == own || peer_uid == 0
    }

    /// Pure policy for the directory of a service socket (server side): ours, a real directory, no
    /// group/other write, no other access.
    pub fn service_dir_ok(
        is_symlink: bool,
        is_dir: bool,
        owner: u32,
        mode: u32,
        own: u32,
    ) -> std::result::Result<(), String> {
        if is_symlink {
            return Err("is a symlink".into());
        }
        if !is_dir {
            return Err("is not a directory".into());
        }
        if owner != own {
            return Err(format!(
                "is owned by uid {owner}, not by the service (uid {own})"
            ));
        }
        if mode & 0o027 != 0 {
            return Err(format!(
                "must be 0750 or tighter (is {:o}): no group write, no other access",
                mode & 0o7777
            ));
        }
        Ok(())
    }

    /// Client side: the directory must belong to one of the pinned server uids and not be writable by
    /// group/other (so nobody else can replace the socket).
    pub fn service_client_dir_ok(
        is_symlink: bool,
        is_dir: bool,
        owner: u32,
        mode: u32,
        server_uids: &[u32],
    ) -> std::result::Result<(), String> {
        if is_symlink {
            return Err("is a symlink".into());
        }
        if !is_dir {
            return Err("is not a directory".into());
        }
        if !server_uids.contains(&owner) {
            return Err(format!(
                "is owned by uid {owner}, which is not the Cirquora service account"
            ));
        }
        if mode & 0o022 != 0 {
            return Err(format!(
                "is group/other-writable (mode {:o})",
                mode & 0o7777
            ));
        }
        Ok(())
    }

    /// Server side accept rule: a listed interactive user, or root. Never the server itself.
    pub fn peer_allowed_service(peer_uid: u32, client_uids: &[u32]) -> bool {
        peer_uid == 0 || client_uids.contains(&peer_uid)
    }

    /// Bind a service socket (see [`ServicePolicy`]): verified directory, stale-socket handling as in [`bind`],
    /// mode `0660`.
    pub async fn bind_service(path: &Path) -> Result<UnixListener, IpcError> {
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .ok_or_else(|| IpcError::Insecure("socket path has no directory".into()))?;
        check_path_len(path)?;
        let own = own_uid()?;
        let m = std::fs::symlink_metadata(&dir)?;
        service_dir_ok(
            m.file_type().is_symlink(),
            m.is_dir(),
            m.uid(),
            m.permissions().mode(),
            own,
        )
        .map_err(|why| IpcError::Insecure(format!("directory {} {why}", dir.display())))?;
        match std::fs::symlink_metadata(path) {
            Ok(m) => {
                if !m.file_type().is_socket() || m.uid() != own {
                    return Err(IpcError::Insecure(format!(
                        "{} exists and is not our socket",
                        path.display()
                    )));
                }
                match tokio::time::timeout(
                    std::time::Duration::from_secs(2),
                    UnixStream::connect(path),
                )
                .await
                {
                    Ok(Ok(_)) => return Err(IpcError::AlreadyRunning(path.display().to_string())),
                    _ => std::fs::remove_file(path)?,
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        let l = UnixListener::bind(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660))?;
        Ok(l)
    }

    /// Connect to a service socket: pinned server uid for the directory and for the peer.
    pub async fn connect_service(path: &Path, server_uids: &[u32]) -> std::io::Result<UnixStream> {
        use std::io::{Error, ErrorKind};
        check_path_len(path).map_err(|e| Error::new(ErrorKind::InvalidInput, e.to_string()))?;
        if server_uids.is_empty() {
            return Err(Error::new(
                ErrorKind::PermissionDenied,
                "no service account is configured (service.json)",
            ));
        }
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let m = std::fs::symlink_metadata(&dir)?;
        service_client_dir_ok(
            m.file_type().is_symlink(),
            m.is_dir(),
            m.uid(),
            m.permissions().mode(),
            server_uids,
        )
        .map_err(|why| {
            Error::new(
                ErrorKind::PermissionDenied,
                format!("directory {} {why}", dir.display()),
            )
        })?;
        let stream = UnixStream::connect(path).await?;
        match stream.peer_cred() {
            Ok(c) if server_uids.contains(&c.uid()) => Ok(stream),
            Ok(c) => Err(Error::new(
                ErrorKind::PermissionDenied,
                format!("refusing to talk to a daemon running as uid {}", c.uid()),
            )),
            Err(e) => Err(Error::new(
                ErrorKind::PermissionDenied,
                format!("cannot verify the daemon's identity: {e}"),
            )),
        }
    }

    /// Longest usable `sun_path` (bytes, excluding the terminating NUL).
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    pub const MAX_SOCKET_PATH: usize = 103;
    #[cfg(not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    )))]
    pub const MAX_SOCKET_PATH: usize = 107;

    pub fn check_path_len(path: &Path) -> Result<(), IpcError> {
        use std::os::unix::ffi::OsStrExt;
        let n = path.as_os_str().as_bytes().len();
        if n > MAX_SOCKET_PATH {
            return Err(IpcError::Insecure(format!(
                "socket path is {n} bytes, the OS limit is {MAX_SOCKET_PATH}: {}. \
                 Use a shorter --socket path or a shorter XDG_RUNTIME_DIR/TMPDIR",
                path.display()
            )));
        }
        Ok(())
    }

    /// Pure policy: a directory is acceptable only if it is a real directory (not a symlink),
    /// owned by `own`, with no group/other permission bits. The sticky bit is NOT an exemption:
    /// a sticky 1777 directory owned by someone else lets its owner replace our socket.
    pub fn dir_ok(
        is_symlink: bool,
        is_dir: bool,
        owner: u32,
        mode: u32,
        own: u32,
    ) -> std::result::Result<(), String> {
        if is_symlink {
            return Err("is a symlink".into());
        }
        if !is_dir {
            return Err("is not a directory".into());
        }
        if owner != own {
            return Err(format!(
                "is owned by uid {owner}, not by you (uid {own}); shared directories such as /tmp are not accepted"
            ));
        }
        if mode & 0o077 != 0 {
            return Err(format!(
                "must have mode 0700 (is {:o}); group/other access is not allowed",
                mode & 0o7777
            ));
        }
        Ok(())
    }

    /// Verify (never create) that `dir` is a private directory of the current user.
    pub fn verify_private_dir(dir: &Path) -> Result<(), IpcError> {
        let own = own_uid()?;
        let m = std::fs::symlink_metadata(dir)?;
        dir_ok(
            m.file_type().is_symlink(),
            m.is_dir(),
            m.uid(),
            m.permissions().mode(),
            own,
        )
        .map_err(|why| IpcError::Insecure(format!("directory {} {why}", dir.display())))
    }

    /// Create the directory with mode 0700 if missing, then verify it.
    fn ensure_private_dir(dir: &Path) -> Result<(), IpcError> {
        match std::fs::symlink_metadata(dir) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                use std::os::unix::fs::DirBuilderExt;
                if let Some(parent) = dir.parent() {
                    if !parent.exists() {
                        std::fs::create_dir_all(parent)?;
                    }
                }
                match std::fs::DirBuilder::new().mode(0o700).create(dir) {
                    Ok(()) => {}
                    // Lost a race with someone else creating it: fall through to verification.
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e.into()),
                }
            }
            Err(e) => return Err(e.into()),
        }
        verify_private_dir(dir)
    }

    /// Bind with stale-socket detection: a live listener => `AlreadyRunning`; a dead socket we
    /// own is removed; anything that is not a socket is never touched.
    pub async fn bind(path: &Path) -> Result<UnixListener, IpcError> {
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        check_path_len(path)?;
        ensure_private_dir(&dir)?;
        match std::fs::symlink_metadata(path) {
            Ok(m) => {
                if !m.file_type().is_socket() {
                    return Err(IpcError::Insecure(format!(
                        "{} exists and is not a socket",
                        path.display()
                    )));
                }
                if m.uid() != own_uid()? {
                    return Err(IpcError::Insecure(format!(
                        "{} is a socket owned by another user",
                        path.display()
                    )));
                }
                match tokio::time::timeout(
                    std::time::Duration::from_secs(2),
                    UnixStream::connect(path),
                )
                .await
                {
                    Ok(Ok(_)) => return Err(IpcError::AlreadyRunning(path.display().to_string())),
                    // Refused / timed out / any error: nobody serves it. Remove the stale file.
                    _ => {
                        tracing::info!(path = %path.display(), "removing stale socket");
                        std::fs::remove_file(path)?;
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        let l = UnixListener::bind(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        Ok(l)
    }

    /// Connect only to a socket inside a private directory of ours, and only if the peer is
    /// really us (or root). A foreign process that bound the path first is refused.
    pub async fn connect(path: &Path) -> std::io::Result<UnixStream> {
        use std::io::{Error, ErrorKind};
        check_path_len(path).map_err(|e| Error::new(ErrorKind::InvalidInput, e.to_string()))?;
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        match std::fs::symlink_metadata(&dir) {
            // A missing directory just means "not running": keep the plain connect error.
            Err(e) if e.kind() == ErrorKind::NotFound => return Err(e),
            _ => verify_private_dir(&dir)
                .map_err(|e| Error::new(ErrorKind::PermissionDenied, e.to_string()))?,
        }
        let stream = UnixStream::connect(path).await?;
        let own = own_uid()?;
        match stream.peer_cred() {
            Ok(c) if peer_allowed(c.uid(), own) => Ok(stream),
            Ok(c) => Err(Error::new(
                ErrorKind::PermissionDenied,
                format!(
                    "refusing to talk to a daemon running as uid {} (you are uid {own})",
                    c.uid()
                ),
            )),
            Err(e) => Err(Error::new(
                ErrorKind::PermissionDenied,
                format!("cannot verify the daemon's identity: {e}"),
            )),
        }
    }
}

/// Client-side policy for the identity of the pipe server: it must run as the current user, or
/// as SYSTEM (a service installed for this account may legitimately be hosted that way).
#[cfg(any(windows, test))]
fn server_sid_allowed(server_sid: &str, own_sid: &str) -> bool {
    server_sid.eq_ignore_ascii_case(own_sid) || server_sid == "S-1-5-18"
}

#[cfg(windows)]
#[allow(unsafe_code)] // see the module docs: a handful of Win32 calls, each justified inline
pub(crate) mod windows {
    //! Named pipe with a protected DACL (current user + SYSTEM only).
    //!
    //! The only `unsafe` code of the IPC crate lives here and is limited to Win32 calls for:
    //! reading a token's user SID (`OpenProcessToken`/`GetTokenInformation`/
    //! `ConvertSidToStringSidW`), turning an SDDL string into a security descriptor
    //! (`ConvertStringSecurityDescriptorToSecurityDescriptorW`) handed to tokio's
    //! `create_with_security_attributes_raw`, and resolving the process behind a connected pipe
    //! (`GetNamedPipeServerProcessId`/`OpenProcess`). Every buffer is owned by Rust or freed with
    //! `LocalFree`; every handle is closed.
    //!
    //! Compiled (not run) for the Windows targets; behaviour is unverified on a Windows host.
    use std::ffi::{c_void, OsStr};
    use std::io;
    use std::os::windows::io::AsRawHandle;
    use std::ptr::null_mut;
    use std::time::Duration;
    use tokio::net::windows::named_pipe::{
        ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
    };
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, HANDLE};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::{
        GetSecurityDescriptorDacl, GetTokenInformation, TokenUser, ACL, DACL_SECURITY_INFORMATION,
        PROTECTED_DACL_SECURITY_INFORMATION, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    };
    use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;
    use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    const ERROR_PIPE_BUSY: i32 = 231;

    struct Handle(HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: the handle was returned by OpenProcess/OpenProcessToken and is closed
            // exactly once.
            unsafe { CloseHandle(self.0) };
        }
    }

    /// SID string (`S-1-5-21-...`) of the user the given token belongs to.
    ///
    /// SAFETY contract: `token` must be a valid token handle with `TOKEN_QUERY` access.
    unsafe fn token_user_sid(token: HANDLE) -> io::Result<String> {
        let mut len = 0u32;
        // First call only reports the required size (ERROR_INSUFFICIENT_BUFFER).
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut len);
        if len == 0 {
            return Err(io::Error::last_os_error());
        }
        // `Vec<u64>`: 8-byte aligned, as `TOKEN_USER` requires.
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        if GetTokenInformation(
            token,
            TokenUser,
            buf.as_mut_ptr() as *mut c_void,
            len,
            &mut len,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut wide: *mut u16 = null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut wide) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut n = 0usize;
        while *wide.add(n) != 0 {
            n += 1;
        }
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(wide, n));
        LocalFree(wide as *mut c_void);
        Ok(sid)
    }

    /// String form (`S-1-5-21-...`) of the SID of the user running this process.
    pub fn current_user_sid() -> io::Result<String> {
        // SAFETY: `GetCurrentProcess` is a pseudo-handle (never closed); the token handle is
        // owned by `Handle` and valid with TOKEN_QUERY for `token_user_sid`.
        unsafe {
            let mut token: HANDLE = null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(io::Error::last_os_error());
            }
            let token = Handle(token);
            token_user_sid(token.0)
        }
    }

    /// SID string of the user that owns the process serving the other end of `pipe`.
    fn pipe_server_sid(pipe: HANDLE) -> io::Result<String> {
        // SAFETY: `pipe` is a live named-pipe client handle owned by the caller for the whole
        // call; `pid` is a valid out-parameter; process/token handles are owned by `Handle`.
        unsafe {
            let mut pid = 0u32;
            if GetNamedPipeServerProcessId(pipe, &mut pid) == 0 {
                return Err(io::Error::last_os_error());
            }
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return Err(io::Error::last_os_error());
            }
            let process = Handle(process);
            let mut token: HANDLE = null_mut();
            if OpenProcessToken(process.0, TOKEN_QUERY, &mut token) == 0 {
                return Err(io::Error::last_os_error());
            }
            let token = Handle(token);
            token_user_sid(token.0)
        }
    }

    /// Owned security descriptor (freed with `LocalFree`).
    struct Descriptor(*mut c_void);
    impl Drop for Descriptor {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
                unsafe { LocalFree(self.0) };
            }
        }
    }

    /// `D:P(A;;GA;;;<user SID>)(A;;GA;;;SY)`: protected DACL (no inheritance), full access for
    /// the current user and SYSTEM only. Everyone/Anonymous/Administrators/other users: no access.
    fn restricted_descriptor() -> io::Result<Descriptor> {
        let sid = current_user_sid()?;
        let sddl: Vec<u16> = format!("D:P(A;;GA;;;{sid})(A;;GA;;;SY)")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut sd: *mut c_void = null_mut();
        // SAFETY: `sddl` is NUL-terminated UTF-16 that outlives the call; `sd` receives a
        // LocalAlloc'ed descriptor owned by `Descriptor`.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Descriptor(sd))
    }

    /// Replace the DACL of a file or directory with a *protected* one (no inherited entries)
    /// granting full control to the current user and SYSTEM only (the `icacls /inheritance:r
    /// /grant:r` equivalent). For directories the entries are inherited by new children.
    /// Administrators lose implicit access (they can still take ownership); that is intended
    /// for the data dir and the API token. Errors are returned so the caller can warn.
    pub fn restrict_to_current_user(path: &std::path::Path, is_dir: bool) -> io::Result<()> {
        use std::os::windows::ffi::OsStrExt;
        let sid = current_user_sid()?;
        let inherit = if is_dir { "OICI" } else { "" };
        let sddl: Vec<u16> = format!("D:P(A;{inherit};FA;;;{sid})(A;{inherit};FA;;;SY)")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        if wide.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "path contains a NUL character",
            ));
        }
        wide.push(0);
        let mut sd: *mut c_void = null_mut();
        // SAFETY: `sddl` is NUL-terminated UTF-16 outliving the call; `sd` is owned by
        // `Descriptor` (LocalFree). `dacl` points into `sd`, which stays alive until the end of
        // the function. `wide` is a NUL-terminated mutable buffer (the API takes PWSTR but does
        // not modify it) that outlives the call.
        unsafe {
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                null_mut(),
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            let sd = Descriptor(sd);
            let (mut present, mut defaulted) = (0i32, 0i32);
            let mut dacl: *mut ACL = null_mut();
            if GetSecurityDescriptorDacl(sd.0, &mut present, &mut dacl, &mut defaulted) == 0 {
                return Err(io::Error::last_os_error());
            }
            if present == 0 || dacl.is_null() {
                return Err(io::Error::other("security descriptor has no DACL"));
            }
            let rc = SetNamedSecurityInfoW(
                wide.as_mut_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                dacl,
                null_mut(),
            );
            if rc != 0 {
                return Err(io::Error::from_raw_os_error(rc as i32));
            }
        }
        Ok(())
    }

    fn create(name: &OsStr, first: bool) -> io::Result<NamedPipeServer> {
        let sd = restricted_descriptor()?;
        let mut attrs = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: 0,
        };
        let mut opts = ServerOptions::new();
        opts.first_pipe_instance(first).reject_remote_clients(true);
        // SAFETY: `attrs` and the descriptor it points to are alive for the whole call; the
        // kernel copies the descriptor into the pipe object, so nothing is retained afterwards.
        unsafe {
            opts.create_with_security_attributes_raw(name, &mut attrs as *mut _ as *mut c_void)
        }
    }

    /// First instance claims the name (`first_pipe_instance`), so a squatter that created the
    /// pipe earlier makes us fail instead of talking to it. Remote clients are rejected and the
    /// DACL admits only the current user and SYSTEM.
    pub fn create_first(name: &OsStr) -> io::Result<NamedPipeServer> {
        create(name, true)
    }

    pub fn create_next(name: &OsStr) -> io::Result<NamedPipeServer> {
        create(name, false)
    }

    /// Connect and verify the server: the process behind the pipe must run as the current user
    /// (or SYSTEM). The pipe is opened with `SECURITY_IDENTIFICATION`, so even a hostile server
    /// can only identify the client, never impersonate it. A same-name squatter owned by another
    /// account is refused with `PermissionDenied`; if the identity cannot be established the
    /// connection is refused too (fail closed).
    pub async fn connect(name: &OsStr) -> io::Result<NamedPipeClient> {
        let mut tries = 0;
        let client = loop {
            match ClientOptions::new()
                .security_qos_flags(SECURITY_IDENTIFICATION)
                .open(name)
            {
                Ok(c) => break c,
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) && tries < 50 => {
                    tries += 1;
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(e) => return Err(e),
            }
        };
        let own = current_user_sid().map_err(|e| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("cannot determine the current user: {e}"),
            )
        })?;
        match pipe_server_sid(client.as_raw_handle() as HANDLE) {
            Ok(server) if super::server_sid_allowed(&server, &own) => Ok(client),
            Ok(server) => Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("refusing to talk to a daemon running as {server} (you are {own})"),
            )),
            Err(e) => Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("cannot verify the daemon's identity: {e}"),
            )),
        }
    }
}

#[cfg(test)]
mod sid_tests {
    use super::server_sid_allowed;

    #[test]
    fn sec_server_sid_policy() {
        let me = "S-1-5-21-1-2-3-1001";
        assert!(server_sid_allowed(me, me));
        assert!(server_sid_allowed("S-1-5-18", me));
        assert!(!server_sid_allowed("S-1-5-21-1-2-3-1002", me));
        assert!(!server_sid_allowed("S-1-1-0", me));
        assert!(!server_sid_allowed("", me));
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::unix::*;

    #[test]
    fn service_policies() {
        // server dir: ours, 0750 or tighter
        assert!(service_dir_ok(false, true, 7, 0o040750, 7).is_ok());
        assert!(service_dir_ok(false, true, 7, 0o040700, 7).is_ok());
        assert!(
            service_dir_ok(false, true, 7, 0o040770, 7).is_err(),
            "group write"
        );
        assert!(
            service_dir_ok(false, true, 7, 0o040755, 7).is_err(),
            "other access"
        );
        assert!(
            service_dir_ok(false, true, 8, 0o040750, 7).is_err(),
            "not ours"
        );
        assert!(
            service_dir_ok(true, true, 7, 0o040750, 7).is_err(),
            "symlink"
        );
        // client dir: pinned owner, not group/other writable
        assert!(service_client_dir_ok(false, true, 7, 0o040750, &[7]).is_ok());
        assert!(
            service_client_dir_ok(false, true, 501, 0o040700, &[7]).is_err(),
            "the user's own dir"
        );
        assert!(service_client_dir_ok(false, true, 7, 0o040770, &[7]).is_err());
        assert!(service_client_dir_ok(false, true, 7, 0o040750, &[]).is_err());
        // accept rule: listed users and root only, never an unlisted uid or the empty list
        assert!(peer_allowed_service(1000, &[1000]));
        assert!(peer_allowed_service(0, &[]));
        assert!(!peer_allowed_service(1001, &[1000]));
        assert!(
            !peer_allowed_service(7, &[1000]),
            "the service itself is not a client"
        );
    }

    #[test]
    fn sec_peer_policy_allows_only_owner_and_root() {
        assert!(peer_allowed(501, 501));
        assert!(peer_allowed(0, 501));
        assert!(!peer_allowed(502, 501));
        assert!(!peer_allowed(65534, 501));
    }

    #[test]
    fn sec_dir_policy_rejects_shared_and_foreign_dirs() {
        // Own 0700 directory: fine.
        assert!(dir_ok(false, true, 501, 0o040700, 501).is_ok());
        // /tmp-style: root-owned sticky 1777 (the old code accepted anything sticky).
        assert!(dir_ok(false, true, 0, 0o041777, 501).is_err());
        // Attacker pre-created "our" directory with 1777: owned by them -> refused.
        assert!(dir_ok(false, true, 502, 0o041777, 501).is_err());
        // Foreign owner even with 0700.
        assert!(dir_ok(false, true, 502, 0o040700, 501).is_err());
        // Ours but group/other accessible, sticky or not.
        assert!(dir_ok(false, true, 501, 0o041755, 501).is_err());
        assert!(dir_ok(false, true, 501, 0o040750, 501).is_err());
        assert!(dir_ok(true, true, 501, 0o040700, 501).is_err(), "symlink");
        assert!(dir_ok(false, false, 501, 0o100600, 501).is_err(), "file");
    }

    #[test]
    fn sec_real_directories_are_verified() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let good = d.path().join("good");
        std::fs::create_dir(&good).unwrap();
        std::fs::set_permissions(&good, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(verify_private_dir(&good).is_ok());
        let open = d.path().join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o1777)).unwrap();
        assert!(verify_private_dir(&open).is_err());
        // The shared system temp root is never acceptable on its own.
        if let Ok(m) = std::fs::metadata("/tmp") {
            if m.permissions().mode() & 0o077 != 0 {
                assert!(verify_private_dir(std::path::Path::new("/tmp")).is_err());
            }
        }
    }

    #[test]
    fn sec_socket_path_length_is_checked() {
        let ok = std::path::PathBuf::from("/tmp/x.sock");
        assert!(check_path_len(&ok).is_ok());
        let long = std::path::PathBuf::from(format!("/tmp/{}", "a".repeat(200)));
        let e = check_path_len(&long).unwrap_err().to_string();
        assert!(e.contains("shorter"), "{e}");
    }

    #[tokio::test]
    async fn sec_client_refuses_socket_in_unsafe_directory() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("s");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let sock = dir.join("a.sock");
        let _l = tokio::net::UnixListener::bind(&sock).unwrap();
        let e = connect(&sock).await.unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied, "{e}");
        // Same socket in a private dir connects and passes the peer-uid check.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(connect(&sock).await.is_ok());
    }

    #[test]
    fn own_uid_is_stable() {
        assert_eq!(own_uid().unwrap(), own_uid().unwrap());
    }
}
