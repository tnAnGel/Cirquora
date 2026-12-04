//! Wintun: verified loading of `wintun.dll`, adapter + ring-buffer session lifecycle, packet I/O.
//!
//! WHY NOT the `wintun` crate: it calls `LoadLibrary` on a path without checking the file. This process is SYSTEM;
//! the DLL is therefore hash-pinned and signature-checked first, on a file handle that denies writers and deleters
//! (see [`load_verified`] and `windows/pin.rs`), and only then loaded by absolute path.
//!
//! SAFETY MODEL:
//! * [`WintunLib`] holds function pointers resolved from the verified module; the module is never unloaded
//!   (process lifetime) so the pointers stay valid. The pinned file handle is kept open for the same duration.
//! * [`TunAdapter`] owns the adapter handle and the session handle behind an `RwLock<Option<Handles>>`. Packet
//!   I/O takes the read lock (Wintun documents send/receive as thread-safe), `close` takes the write lock, ends
//!   the session and closes the adapter (which REMOVES an adapter created with `WintunCreateAdapter`). After
//!   `close`, every call returns an error: no use-after-free through a clone of the `Arc`.
//! * Packet memory returned by `WintunReceivePacket` is copied out and released before returning.

use super::util::*;
use crate::error::{NetdError, Result};
use crate::windows::pin::{check_digest, hex, target_arch, WINTUN_PINS};
use crate::windows::plan::{ADAPTER_GUID, TUNNEL_TYPE};
use crate::windows::tunio::TunPort;
use sha2::{Digest, Sha256};
use std::ffi::c_void;
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::{OnceLock, RwLock};
use std::time::Duration;
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{GetLastError, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::NetworkManagement::Ndis::NET_LUID_LH;
use windows_sys::Win32::Security::WinTrust::*;
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows_sys::Win32::System::Threading::WaitForSingleObject;

const FILE_SHARE_READ: u32 = 1;
const MAX_DLL_BYTES: u64 = 4 * 1024 * 1024;
/// 4 MiB ring (power of two within Wintun's 128 KiB .. 64 MiB bounds).
const RING_CAPACITY: u32 = 0x40_0000;
const ERROR_NO_MORE_ITEMS: u32 = 259;
const ERROR_HANDLE_EOF: u32 = 38;
const WAIT_OBJECT_0: u32 = 0;
const MAX_RECV_WAIT: Duration = Duration::from_secs(2);

type CreateFn = unsafe extern "system" fn(*const u16, *const u16, *const GUID) -> *mut c_void;
type CloseFn = unsafe extern "system" fn(*mut c_void);
type LuidFn = unsafe extern "system" fn(*mut c_void, *mut NET_LUID_LH);
type StartFn = unsafe extern "system" fn(*mut c_void, u32) -> *mut c_void;
type EndFn = unsafe extern "system" fn(*mut c_void);
type EventFn = unsafe extern "system" fn(*mut c_void) -> HANDLE;
type RecvFn = unsafe extern "system" fn(*mut c_void, *mut u32) -> *mut u8;
type ReleaseFn = unsafe extern "system" fn(*mut c_void, *const u8);
type AllocFn = unsafe extern "system" fn(*mut c_void, u32) -> *mut u8;
type SendFn = unsafe extern "system" fn(*mut c_void, *const u8);

pub struct WintunLib {
    create: CreateFn,
    close: CloseFn,
    luid: LuidFn,
    start: StartFn,
    end: EndFn,
    event: EventFn,
    recv: RecvFn,
    release: ReleaseFn,
    alloc: AllocFn,
    send: SendFn,
    /// Keeps writers/deleters out for the life of the process.
    _pin: std::fs::File,
}

// SAFETY: function pointers into a module that is never unloaded; the File is only held, never used.
unsafe impl Send for WintunLib {}
unsafe impl Sync for WintunLib {}

pub fn dll_path() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    Ok(exe
        .parent()
        .ok_or_else(|| NetdError::Io("helper executable has no parent directory".into()))?
        .join("wintun.dll"))
}

/// Authenticode check of a file that is held open (no writers possible).
fn verify_signature(path: &Path) -> std::result::Result<(), String> {
    let p = path
        .to_str()
        .ok_or_else(|| "wintun.dll path is not valid unicode".to_string())?;
    let wp = wide(p);
    // SAFETY: plain data structs, zero is valid before the fields below are set.
    let mut fi: WINTRUST_FILE_INFO = unsafe { std::mem::zeroed() };
    fi.cbStruct = std::mem::size_of::<WINTRUST_FILE_INFO>() as u32;
    fi.pcwszFilePath = wp.as_ptr();
    let mut data: WINTRUST_DATA = unsafe { std::mem::zeroed() };
    data.cbStruct = std::mem::size_of::<WINTRUST_DATA>() as u32;
    data.dwUIChoice = WTD_UI_NONE;
    data.fdwRevocationChecks = WTD_REVOKE_NONE;
    data.dwUnionChoice = WTD_CHOICE_FILE;
    data.Anonymous.pFile = &mut fi;
    data.dwStateAction = WTD_STATEACTION_VERIFY;
    // Offline machine friendly: no revocation or network retrieval (the exact bytes are pinned by hash anyway).
    data.dwProvFlags = WTD_REVOCATION_CHECK_NONE | WTD_CACHE_ONLY_URL_RETRIEVAL;
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: `data`, `fi` and `wp` are alive for both calls; INVALID_HANDLE_VALUE = "no window / no UI".
    let rc = unsafe {
        WinVerifyTrust(
            INVALID_HANDLE_VALUE,
            &mut action,
            &mut data as *mut _ as *mut c_void,
        )
    };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: releases the state opened above.
    unsafe {
        WinVerifyTrust(
            INVALID_HANDLE_VALUE,
            &mut action,
            &mut data as *mut _ as *mut c_void,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(format!(
            "WinVerifyTrust rejected wintun.dll (status {rc:#010x})"
        ))
    }
}

fn proc<T: Copy>(
    m: windows_sys::Win32::Foundation::HMODULE,
    name: &'static [u8],
) -> std::result::Result<T, String> {
    // SAFETY: `name` is a NUL-terminated ASCII literal; `m` is a valid loaded module.
    let p = unsafe { GetProcAddress(m, name.as_ptr()) };
    match p {
        // SAFETY: the exported symbol has the signature declared by the type alias `T` (wintun.h, 0.14.x);
        // pointer-sized function pointer to pointer-sized function pointer.
        Some(f) => Ok(unsafe { std::mem::transmute_copy::<_, T>(&f) }),
        None => Err(format!(
            "wintun.dll lacks export {}",
            String::from_utf8_lossy(&name[..name.len() - 1])
        )),
    }
}

/// Verify, then load. Order matters: open (deny write/delete) -> hash == pin -> signature -> `LoadLibraryExW` by
/// absolute path restricted to the DLL's directory and System32.
pub fn load_verified(path: &Path) -> std::result::Result<WintunLib, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_DLL_BYTES {
        return Err("wintun.dll is not a plain file of sane size".into());
    }
    let mut f = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .map_err(|e| format!("open {}: {e}", path.display()))?;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    f.by_ref()
        .take(MAX_DLL_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("read wintun.dll: {e}"))?;
    let digest = hex(&Sha256::digest(&bytes));
    check_digest(WINTUN_PINS, target_arch(), &digest)?;
    verify_signature(path)?;
    let wp = wide(
        path.to_str()
            .ok_or("wintun.dll path is not valid unicode")?,
    );
    // SAFETY: absolute, NUL-terminated path; flags restrict the search for the DLL's own dependencies.
    let m = unsafe {
        LoadLibraryExW(
            wp.as_ptr(),
            null_mut(),
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    };
    if m.is_null() {
        // SAFETY: trivially safe thread-local read.
        return Err(format!("LoadLibraryExW failed ({:#010x})", unsafe {
            GetLastError()
        }));
    }
    Ok(WintunLib {
        create: proc(m, b"WintunCreateAdapter\0")?,
        close: proc(m, b"WintunCloseAdapter\0")?,
        luid: proc(m, b"WintunGetAdapterLUID\0")?,
        start: proc(m, b"WintunStartSession\0")?,
        end: proc(m, b"WintunEndSession\0")?,
        event: proc(m, b"WintunGetReadWaitEvent\0")?,
        recv: proc(m, b"WintunReceivePacket\0")?,
        release: proc(m, b"WintunReleaseReceivePacket\0")?,
        alloc: proc(m, b"WintunAllocateSendPacket\0")?,
        send: proc(m, b"WintunSendPacket\0")?,
        _pin: f,
    })
}

static LIB: OnceLock<std::result::Result<WintunLib, String>> = OnceLock::new();

/// The verified library, loaded once per process.
pub fn lib() -> std::result::Result<&'static WintunLib, String> {
    LIB.get_or_init(|| {
        dll_path()
            .map_err(|e| e.to_string())
            .and_then(|p| load_verified(&p))
    })
    .as_ref()
    .map_err(Clone::clone)
}

struct Handles {
    adapter: *mut c_void,
    session: *mut c_void,
    read_event: HANDLE,
}

/// One created adapter with its running session.
pub struct TunAdapter {
    lib: &'static WintunLib,
    h: RwLock<Option<Handles>>,
    luid: u64,
}

// SAFETY: raw handles are only used under the RwLock as described in the module docs; Wintun documents its
// send/receive functions as safe to call concurrently.
unsafe impl Send for TunAdapter {}
unsafe impl Sync for TunAdapter {}

impl TunAdapter {
    pub fn create(name: &str) -> Result<Self> {
        let lib = lib().map_err(|e| NetdError::Unsupported(format!("wintun unavailable: {e}")))?;
        let wname = wide(name);
        let wtype = wide(TUNNEL_TYPE);
        let guid = guid_from_u128(ADAPTER_GUID);
        // SAFETY: NUL-terminated strings and a GUID alive for the call.
        let adapter = unsafe { (lib.create)(wname.as_ptr(), wtype.as_ptr(), &guid) };
        if adapter.is_null() {
            // SAFETY: thread-local read right after the failing call.
            return Err(win_err("WintunCreateAdapter", unsafe { GetLastError() }));
        }
        // SAFETY: valid adapter handle.
        let session = unsafe { (lib.start)(adapter, RING_CAPACITY) };
        if session.is_null() {
            // SAFETY: read the error first, then close (which removes the adapter we just created).
            let e = unsafe { GetLastError() };
            unsafe { (lib.close)(adapter) };
            return Err(win_err("WintunStartSession", e));
        }
        let mut l = NET_LUID_LH { Value: 0 };
        // SAFETY: valid handle and out pointer.
        unsafe { (lib.luid)(adapter, &mut l) };
        // SAFETY: reading the integer view of the union.
        let luid = unsafe { l.Value };
        // SAFETY: valid session handle.
        let read_event = unsafe { (lib.event)(session) };
        Ok(Self {
            lib,
            h: RwLock::new(Some(Handles {
                adapter,
                session,
                read_event,
            })),
            luid,
        })
    }

    pub fn luid(&self) -> u64 {
        self.luid
    }

    /// End the session and close (= remove) the adapter. Idempotent.
    pub fn close(&self) {
        let taken = self.h.write().ok().and_then(|mut g| g.take());
        if let Some(h) = taken {
            // SAFETY: handles are exclusively ours here (taken out of the lock); session ends before the adapter.
            unsafe {
                (self.lib.end)(h.session);
                (self.lib.close)(h.adapter);
            }
        }
    }
}

impl Drop for TunAdapter {
    fn drop(&mut self) {
        self.close();
    }
}

impl TunPort for TunAdapter {
    fn recv(&self, timeout: Duration) -> Result<Option<Vec<u8>>> {
        let deadline = std::time::Instant::now() + timeout.min(MAX_RECV_WAIT);
        loop {
            let g = self
                .h
                .read()
                .map_err(|_| NetdError::Io("tun lock poisoned".into()))?;
            let h = g
                .as_ref()
                .ok_or_else(|| NetdError::Io("tun adapter is closed".into()))?;
            let mut size = 0u32;
            // SAFETY: valid session handle under the read lock; out pointer valid.
            let p = unsafe { (self.lib.recv)(h.session, &mut size) };
            if !p.is_null() {
                // SAFETY: Wintun returned `size` readable bytes at `p`; copied before release.
                let v = unsafe { std::slice::from_raw_parts(p, size as usize).to_vec() };
                // SAFETY: releases exactly the packet received above.
                unsafe { (self.lib.release)(h.session, p) };
                return Ok(Some(v));
            }
            // SAFETY: thread-local read right after the failing call.
            let e = unsafe { GetLastError() };
            if e == ERROR_HANDLE_EOF {
                return Err(NetdError::Io("tun session ended".into()));
            }
            if e != ERROR_NO_MORE_ITEMS {
                return Err(win_err("WintunReceivePacket", e));
            }
            let now = std::time::Instant::now();
            if now >= deadline {
                return Ok(None);
            }
            let ms = (deadline - now).as_millis().min(u32::MAX as u128) as u32;
            // SAFETY: event handle owned by the session, valid under the read lock.
            let w = unsafe { WaitForSingleObject(h.read_event, ms) };
            if w != WAIT_OBJECT_0 && std::time::Instant::now() >= deadline {
                return Ok(None);
            }
        }
    }

    fn send(&self, packet: &[u8]) -> Result<()> {
        if packet.is_empty() || packet.len() > 65_535 {
            return Err(NetdError::invalid("tun packet size must be 1..=65535"));
        }
        let g = self
            .h
            .read()
            .map_err(|_| NetdError::Io("tun lock poisoned".into()))?;
        let h = g
            .as_ref()
            .ok_or_else(|| NetdError::Io("tun adapter is closed".into()))?;
        // SAFETY: valid session handle under the read lock.
        let p = unsafe { (self.lib.alloc)(h.session, packet.len() as u32) };
        if p.is_null() {
            // SAFETY: thread-local read right after the failing call.
            return Err(NetdError::Io(format!(
                "tun send ring is full or closed (status {:#x})",
                unsafe { GetLastError() }
            )));
        }
        // SAFETY: Wintun reserved `packet.len()` writable bytes at `p`; the packet is handed back exactly once.
        unsafe {
            std::ptr::copy_nonoverlapping(packet.as_ptr(), p, packet.len());
            (self.lib.send)(h.session, p);
        }
        Ok(())
    }
}
