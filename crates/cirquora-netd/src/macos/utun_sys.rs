//! The `TunProvider` that creates a macOS `utun` device: the ONLY `unsafe` of the macOS backend (a `libc`
//! `socket/ioctl/connect/getsockopt` sequence on the kernel control `com.apple.net.utun_control`). It is part of
//! the library (`#[allow(unsafe_code)]` on this module alone) and registered by
//! `MacosBackend::with_platform_tun_provider()` in the helper.
//!
//! STATUS: compiled into the library (macOS targets); NEVER RUN. Running it creates a network
//! interface, which must not happen on a development machine. Reviewed by reasoning against
//! `<sys/kern_control.h>`, `<sys/sys_domain.h>` and `<net/if_utun.h>`.
//!
//! Safety argument, per unsafe block: every `libc` call receives pointers to stack values that outlive the
//! call; every returned fd is wrapped in `OwnedFd` immediately so it cannot leak on an early return; the
//! `ctl_info`/`sockaddr_ctl` structs are plain-old-data for which all-zero is a valid initial value.

use super::tun::{TunHandle, TunProvider};
use crate::error::{NetdError, Result};
use std::io;
use std::mem;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

const UTUN_CONTROL_NAME: &str = "com.apple.net.utun_control";
/// `UTUN_OPT_IFNAME` from `<net/if_utun.h>`.
const UTUN_OPT_IFNAME: libc::c_int = 2;

pub struct UtunSys;

fn os_err(what: &str) -> NetdError {
    NetdError::backend("utun", format!("{what}: {}", io::Error::last_os_error()))
}

impl TunProvider for UtunSys {
    fn available(&self) -> bool {
        true
    }

    fn create(&self, unit: u32) -> Result<TunHandle> {
        // SAFETY: plain syscall, result checked; ownership taken right away.
        let raw =
            unsafe { libc::socket(libc::PF_SYSTEM, libc::SOCK_DGRAM, libc::SYSPROTO_CONTROL) };
        if raw < 0 {
            return Err(os_err("socket(PF_SYSTEM)"));
        }
        // SAFETY: `raw` is a freshly created, valid, exclusively owned descriptor.
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };

        // SAFETY: all-zero is a valid `ctl_info`.
        let mut info: libc::ctl_info = unsafe { mem::zeroed() };
        for (d, s) in info.ctl_name.iter_mut().zip(UTUN_CONTROL_NAME.bytes()) {
            *d = s as libc::c_char;
        }
        // SAFETY: `info` is a valid, writable `ctl_info`; CTLIOCGINFO fills ctl_id.
        if unsafe { libc::ioctl(fd.as_raw_fd(), libc::CTLIOCGINFO, &mut info) } < 0 {
            return Err(os_err("ioctl(CTLIOCGINFO)"));
        }

        // SAFETY: all-zero is a valid `sockaddr_ctl`.
        let mut addr: libc::sockaddr_ctl = unsafe { mem::zeroed() };
        addr.sc_len = mem::size_of::<libc::sockaddr_ctl>() as u8;
        addr.sc_family = libc::AF_SYSTEM as u8;
        addr.ss_sysaddr = libc::AF_SYS_CONTROL as u16;
        addr.sc_id = info.ctl_id;
        addr.sc_unit = unit + 1; // utunN <-> control unit N+1
                                 // SAFETY: `addr` outlives the call and the length matches its type.
        let rc = unsafe {
            libc::connect(
                fd.as_raw_fd(),
                &addr as *const libc::sockaddr_ctl as *const libc::sockaddr,
                mem::size_of::<libc::sockaddr_ctl>() as libc::socklen_t,
            )
        };
        if rc < 0 {
            return Err(os_err(&format!("connect(utun{unit})")));
        }

        // Do not leak the descriptor into child processes (the helper spawns pfctl/route/...).
        // SAFETY: plain fcntl on an owned descriptor.
        if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
            return Err(os_err("fcntl(FD_CLOEXEC)"));
        }

        // The kernel tells us the interface name it created.
        let mut name = [0u8; 32];
        let mut len = name.len() as libc::socklen_t;
        // SAFETY: `name`/`len` are valid for writes and `len` is the buffer size.
        let rc = unsafe {
            libc::getsockopt(
                fd.as_raw_fd(),
                libc::SYSPROTO_CONTROL,
                UTUN_OPT_IFNAME,
                name.as_mut_ptr() as *mut libc::c_void,
                &mut len,
            )
        };
        if rc < 0 {
            return Err(os_err("getsockopt(UTUN_OPT_IFNAME)"));
        }
        let n = &name[..(len as usize).min(name.len())];
        let end = n.iter().position(|b| *b == 0).unwrap_or(n.len());
        let ifname = String::from_utf8_lossy(&n[..end]).into_owned();
        Ok(TunHandle {
            name: ifname,
            keepalive: Box::new(fd),
        })
    }
}
