//! Transports of the helper: a root-owned Unix socket with peer-credential identity, or a named pipe whose
//! DACL admits only the installing SID (+ SYSTEM). Also the client-side connectors, which verify that the
//! *server* is the privileged helper (root / SYSTEM) and not an impostor that bound the path first.

use crate::error::NetdError;
use std::io;
#[cfg(unix)]
use std::path::Path;
use tokio::io::{AsyncRead, AsyncWrite};

pub trait NetIo: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> NetIo for T {}
pub type BoxIo = Box<dyn NetIo>;

/// Pure policy: is the directory that holds the socket safe? Owner must be `expected_owner`, no group/other
/// write permission (so nobody can unlink/replace the socket). Mode bits are passed in for testability.
pub fn dir_mode_ok(owner: u32, mode: u32, expected_owner: u32) -> std::result::Result<(), String> {
    if owner != expected_owner {
        return Err(format!(
            "directory owned by uid {owner}, expected {expected_owner}"
        ));
    }
    if mode & 0o022 != 0 {
        return Err(format!(
            "directory is group/other-writable (mode {:o})",
            mode & 0o7777
        ));
    }
    Ok(())
}

pub fn unsupported_err(m: &str) -> NetdError {
    NetdError::Unsupported(m.into())
}

#[cfg(unix)]
pub mod unix {
    use super::*;
    use crate::peer::PeerIdentity;
    use crate::server::NetdServer;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::PathBuf;
    use std::sync::Arc;
    use tokio::net::{UnixListener, UnixStream};
    use tokio_util::sync::CancellationToken;

    #[cfg(target_os = "macos")]
    pub const MAX_SOCKET_PATH: usize = 103;
    #[cfg(not(target_os = "macos"))]
    pub const MAX_SOCKET_PATH: usize = 107;

    fn check_len(p: &Path) -> io::Result<()> {
        use std::os::unix::ffi::OsStrExt;
        if p.as_os_str().as_bytes().len() > MAX_SOCKET_PATH {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("socket path longer than {MAX_SOCKET_PATH} bytes"),
            ));
        }
        Ok(())
    }

    pub fn verify_dir(dir: &Path, expected_owner: u32) -> io::Result<()> {
        let m = std::fs::symlink_metadata(dir)?;
        if !m.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "socket directory is not a directory (or is a symlink)",
            ));
        }
        dir_mode_ok(m.uid(), m.mode(), expected_owner).map_err(|e| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{}: {e}", dir.display()),
            )
        })
    }

    /// Where and for whom the helper's socket is created.
    #[derive(Clone, Debug)]
    pub struct UnixListenCfg {
        pub path: PathBuf,
        /// The installing user: owner of the socket file (mode 0600). With `None` the file stays owned by the
        /// creating (root) user and mode 0600 admits nobody else.
        pub owner_uid: Option<u32>,
        /// Required owner of the parent directory (0 in production).
        pub dir_owner: u32,
    }

    /// Create the socket's directory when it is missing (`/run` and `/var/run` are rebuilt at every boot, so the
    /// installer's directory is gone by the time the helper starts): mode 0755, owned by the helper (root).
    /// An existing directory is left alone; [`verify_dir`] then judges it.
    pub fn ensure_runtime_dir(dir: &Path) -> io::Result<()> {
        use std::os::unix::fs::DirBuilderExt;
        match std::fs::symlink_metadata(dir) {
            Ok(_) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if let Some(parent) = dir.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::DirBuilder::new().mode(0o755).create(dir)?;
                // The creating process's umask (systemd UMask=0077) may have narrowed it.
                std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755))
            }
            Err(e) => Err(e),
        }
    }

    pub fn bind(cfg: &UnixListenCfg) -> io::Result<UnixListener> {
        check_len(&cfg.path)?;
        let dir = cfg.path.parent().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "socket path has no parent")
        })?;
        ensure_runtime_dir(dir)?;
        verify_dir(dir, cfg.dir_owner)?;
        match std::fs::symlink_metadata(&cfg.path) {
            Ok(m) => {
                use std::os::unix::fs::FileTypeExt;
                if !m.file_type().is_socket() {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "path exists and is not a socket",
                    ));
                }
                // Another live helper? Then refuse; else it is stale.
                if std::os::unix::net::UnixStream::connect(&cfg.path).is_ok() {
                    return Err(io::Error::new(
                        io::ErrorKind::AddrInUse,
                        "another helper is already listening",
                    ));
                }
                std::fs::remove_file(&cfg.path)?;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let l = UnixListener::bind(&cfg.path)?;
        std::fs::set_permissions(&cfg.path, std::fs::Permissions::from_mode(0o600))?;
        if let Some(uid) = cfg.owner_uid {
            std::os::unix::fs::chown(&cfg.path, Some(uid), None)?;
        }
        Ok(l)
    }

    pub fn peer_of(s: &UnixStream) -> io::Result<PeerIdentity> {
        let c = s.peer_cred()?;
        Ok(PeerIdentity::Unix {
            uid: c.uid(),
            gid: c.gid(),
            pid: c.pid(),
        })
    }

    /// Accept loop: each connection is handled in its own task with the OS-verified identity.
    pub async fn serve(server: Arc<NetdServer>, listener: UnixListener, cancel: CancellationToken) {
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                r = listener.accept() => {
                    let Ok((s, _)) = r else { continue };
                    let Ok(peer) = peer_of(&s) else { continue };
                    let srv = server.clone();
                    let side: Option<Arc<dyn crate::tunfd::FdSender>> =
                        crate::tunfd::unix::UnixSide::new(&s)
                            .ok()
                            .map(|x| Arc::new(x) as Arc<dyn crate::tunfd::FdSender>);
                    tokio::spawn(async move { srv.handle_connection_with(s, peer, side).await });
                }
            }
        }
    }

    /// Client side: connect and require that the listener runs as one of `expected_server_uids`
    /// (production: `[0]`). Refuses a directory that others can write to.
    pub async fn connect(
        path: &Path,
        expected_server_uids: &[u32],
        dir_owner: u32,
    ) -> io::Result<UnixStream> {
        check_len(path)?;
        if let Some(dir) = path.parent() {
            verify_dir(dir, dir_owner)?;
        }
        let s = UnixStream::connect(path).await?;
        let c = s.peer_cred().map_err(|e| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("cannot verify helper identity: {e}"),
            )
        })?;
        if !expected_server_uids.contains(&c.uid()) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("refusing to talk to a helper running as uid {}", c.uid()),
            ));
        }
        Ok(s)
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
pub mod windows {
    //! Named pipe `\\.\pipe\cirquora-netd`: protected DACL `D:P(A;;GA;;;<SID>)...(A;;GA;;;SY)`, first
    //! instance claims the name, remote clients rejected. The only `unsafe` of this crate: SDDL -> security
    //! descriptor, token/SID queries. Compiled for Windows targets, NOT run on a Windows host (unverified).
    use super::*;
    use crate::peer::{PeerIdentity, SYSTEM_SID};
    use crate::server::NetdServer;
    use std::ffi::{c_void, OsStr};
    use std::os::windows::io::AsRawHandle;
    use std::ptr::null_mut;
    use std::sync::Arc;
    use tokio::net::windows::named_pipe::{
        ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
    };
    use tokio_util::sync::CancellationToken;
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, HANDLE};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenUser, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    };
    use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;
    use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    const ERROR_PIPE_BUSY: i32 = 231;

    struct Handle(HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: handle from OpenProcess/OpenProcessToken, closed exactly once.
            unsafe { CloseHandle(self.0) };
        }
    }

    /// Only characters of a SID string; prevents SDDL injection.
    pub fn valid_sid(s: &str) -> bool {
        s.starts_with("S-1-")
            && s.len() <= 184
            && s.bytes()
                .all(|c| c.is_ascii_digit() || c == b'-' || c == b'S')
    }

    /// `D:P(A;;GA;;;<sid>)...(A;;GA;;;SY)` for the installing SIDs.
    pub fn sddl_for(sids: &[String]) -> io::Result<String> {
        let mut s = String::from("D:P");
        for sid in sids {
            if !valid_sid(sid) {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid SID"));
            }
            s.push_str(&format!("(A;;GA;;;{sid})"));
        }
        s.push_str("(A;;GA;;;SY)");
        Ok(s)
    }

    struct Descriptor(*mut c_void);
    impl Drop for Descriptor {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
                unsafe { LocalFree(self.0) };
            }
        }
    }

    fn create(name: &OsStr, sddl: &str, first: bool) -> io::Result<NamedPipeServer> {
        let wide: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
        let mut sd: *mut c_void = null_mut();
        // SAFETY: NUL-terminated UTF-16 outliving the call; `sd` receives a LocalAlloc'ed descriptor owned by `Descriptor`.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let sd = Descriptor(sd);
        let mut attrs = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: 0,
        };
        let mut opts = ServerOptions::new();
        opts.first_pipe_instance(first).reject_remote_clients(true);
        // SAFETY: attrs and descriptor alive for the call; the kernel copies the descriptor.
        unsafe {
            opts.create_with_security_attributes_raw(name, &mut attrs as *mut _ as *mut c_void)
        }
    }

    unsafe fn token_sid(token: HANDLE) -> io::Result<String> {
        let mut len = 0u32;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut len);
        if len == 0 {
            return Err(io::Error::last_os_error());
        }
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

    fn pipe_server_sid(pipe: HANDLE) -> io::Result<String> {
        // SAFETY: `pipe` is a live client handle for the whole call; handles are owned by `Handle`.
        unsafe {
            let mut pid = 0u32;
            if GetNamedPipeServerProcessId(pipe, &mut pid) == 0 {
                return Err(io::Error::last_os_error());
            }
            let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if p.is_null() {
                return Err(io::Error::last_os_error());
            }
            let p = Handle(p);
            let mut t: HANDLE = null_mut();
            if OpenProcessToken(p.0, TOKEN_QUERY, &mut t) == 0 {
                return Err(io::Error::last_os_error());
            }
            let t = Handle(t);
            token_sid(t.0)
        }
    }

    /// Accept loop. The DACL is the access control (only the installing SIDs and SYSTEM can open the
    /// pipe); the identity passed to the server is the DACL-verified policy anchor `SYSTEM`-or-installer,
    /// represented by the first allowed SID (the policy still rejects anything else).
    pub async fn serve(
        server: Arc<NetdServer>,
        name: &str,
        sids: Vec<String>,
        cancel: CancellationToken,
    ) -> io::Result<()> {
        let sddl = sddl_for(&sids)?;
        let name: std::ffi::OsString = name.into();
        let mut inst = create(&name, &sddl, true)?;
        let ident = sids
            .first()
            .cloned()
            .unwrap_or_else(|| SYSTEM_SID.to_string());
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return Ok(()),
                r = inst.connect() => {
                    r?;
                    let next = create(&name, &sddl, false)?;
                    let conn = std::mem::replace(&mut inst, next);
                    let srv = server.clone();
                    let peer = PeerIdentity::Windows { sid: ident.clone() };
                    tokio::spawn(async move { srv.handle_connection(conn, peer).await });
                }
            }
        }
    }

    /// Accept loop of the DATA pipe (Wintun packets, see `datapipe`): same DACL as the control pipe; the
    /// session token claimed from the server's [`crate::datapipe::DataSessions`] is the second factor.
    pub async fn serve_data(
        server: Arc<NetdServer>,
        name: &str,
        sids: Vec<String>,
        cancel: CancellationToken,
    ) -> io::Result<()> {
        let sddl = sddl_for(&sids)?;
        let name: std::ffi::OsString = name.into();
        let mut inst = create(&name, &sddl, true)?;
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return Ok(()),
                r = inst.connect() => {
                    r?;
                    let next = create(&name, &sddl, false)?;
                    let conn = std::mem::replace(&mut inst, next);
                    let sessions = server.data_sessions().clone();
                    tokio::spawn(async move {
                        let stats = Arc::new(crate::datapipe::ChannelStats::default());
                        if let Err(e) = crate::datapipe::serve_data_channel(conn, sessions, stats).await {
                            tracing::warn!("data channel ended: {e}");
                        }
                    });
                }
            }
        }
    }

    /// Client: connect and require the pipe server to run as SYSTEM (`SECURITY_IDENTIFICATION`: the server can
    /// identify but never impersonate us). Fails closed.
    pub async fn connect(name: &OsStr) -> io::Result<NamedPipeClient> {
        let mut tries = 0;
        let c = loop {
            match ClientOptions::new()
                .security_qos_flags(SECURITY_IDENTIFICATION)
                .open(name)
            {
                Ok(c) => break c,
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) && tries < 50 => {
                    tries += 1;
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
                Err(e) => return Err(e),
            }
        };
        match pipe_server_sid(c.as_raw_handle() as HANDLE) {
            Ok(s) if s == SYSTEM_SID => Ok(c),
            Ok(s) => Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("helper pipe served by {s}, not SYSTEM"),
            )),
            Err(e) => Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("cannot verify helper identity: {e}"),
            )),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn sddl_is_restricted_and_injection_safe() {
            let s = sddl_for(&["S-1-5-21-1-2-3-1001".into()]).unwrap();
            assert_eq!(s, "D:P(A;;GA;;;S-1-5-21-1-2-3-1001)(A;;GA;;;SY)");
            assert!(sddl_for(&["S-1-5-21)(A;;GA;;;WD".into()]).is_err());
        }
    }
}

/// Where a client connects. Tests inject duplex streams through `Connector` (see the client module) instead.
#[derive(Clone, Debug)]
pub struct Endpoint {
    pub path: String,
    /// Unix: uids the listener may run as (production `[0]`).
    pub expected_server_uids: Vec<u32>,
    /// Unix: required owner of the socket's directory (production `0`).
    pub dir_owner: u32,
}

impl Endpoint {
    pub fn system(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            expected_server_uids: vec![0],
            dir_owner: 0,
        }
    }
    pub async fn connect(&self) -> io::Result<BoxIo> {
        #[cfg(unix)]
        {
            let s = unix::connect(
                Path::new(&self.path),
                &self.expected_server_uids,
                self.dir_owner,
            )
            .await?;
            Ok(Box::new(s))
        }
        #[cfg(windows)]
        {
            let c = windows::connect(std::ffi::OsStr::new(&self.path)).await?;
            Ok(Box::new(c))
        }
        #[cfg(not(any(unix, windows)))]
        {
            Err(io::Error::other("unsupported platform"))
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn dir_policy() {
        assert!(dir_mode_ok(0, 0o040755, 0).is_ok());
        assert!(dir_mode_ok(0, 0o040700, 0).is_ok());
        assert!(dir_mode_ok(501, 0o040755, 0).is_err(), "not root-owned");
        assert!(dir_mode_ok(0, 0o040775, 0).is_err(), "group writable");
        assert!(dir_mode_ok(0, 0o041777, 0).is_err(), "/tmp style");
    }
}
