//! The Windows FFI layer behind [`Native`]: every `unsafe` of the Windows backend lives in the four submodules
//! (`wfp`, `iphlp`, `wintun`, this file's SDDL/elevation helpers), each documenting its safety model. Nothing
//! here makes a policy decision: it executes what the pure plan layer decided.
//!
//! COMPILE-VERIFIED ONLY (cargo-xwin, x86_64 and aarch64 msvc). Not run on Windows; see
//! `docs/system-mode-windows.md`.

#![allow(unsafe_code)]

mod iphlp;
mod util;
mod wfp;
mod wintun;

use super::native::*;
use super::plan::*;
use crate::cidr::Cidr;
use crate::error::{NetdError, Result};
use std::path::Path;
use std::ptr::null_mut;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use util::*;

pub struct RealNative {
    tun: Mutex<Option<Arc<wintun::TunAdapter>>>,
}

impl RealNative {
    pub fn new() -> Self {
        Self {
            tun: Mutex::new(None),
        }
    }

    fn find_adapter(&self, luid: u64) -> Result<Option<AdapterInfo>> {
        Ok(iphlp::adapters()?.into_iter().find(|a| a.luid == luid))
    }
}

impl Default for RealNative {
    fn default() -> Self {
        Self::new()
    }
}

/// `TOKEN_ELEVATION.TokenIsElevated` of the current process token.
fn is_elevated() -> Result<bool> {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let mut tok: HANDLE = null_mut();
    // SAFETY: pseudo handle of this process; valid out pointer.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) } == 0 {
        return Err(win_err("OpenProcessToken", unsafe {
            windows_sys::Win32::Foundation::GetLastError()
        }));
    }
    let mut e = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut ret = 0u32;
    // SAFETY: `e` is a valid buffer of the stated size; the token handle is closed below.
    let ok = unsafe {
        GetTokenInformation(
            tok,
            TokenElevation,
            &mut e as *mut _ as *mut _,
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret,
        )
    };
    // SAFETY: closing the handle opened above.
    unsafe { CloseHandle(tok) };
    if ok == 0 {
        return Err(win_err("GetTokenInformation", unsafe {
            windows_sys::Win32::Foundation::GetLastError()
        }));
    }
    Ok(e.TokenIsElevated != 0)
}

/// Create `dir` with the protected DACL [`STATE_DIR_SDDL`] when it does not exist yet. An existing directory is
/// left alone (the installer owns its ACL; documented).
fn create_state_dir(dir: &Path) -> Result<()> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::Storage::FileSystem::CreateDirectoryW;
    if dir.is_dir() {
        return Ok(());
    }
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let sddl = wide(STATE_DIR_SDDL);
    let mut sd = null_mut();
    // SAFETY: NUL-terminated SDDL, valid out pointer; the descriptor is LocalFree'd below.
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            null_mut(),
        )
    };
    if ok == 0 {
        return Err(win_err(
            "ConvertStringSecurityDescriptorToSecurityDescriptorW",
            unsafe { windows_sys::Win32::Foundation::GetLastError() },
        ));
    }
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd,
        bInheritHandle: 0,
    };
    let wd = wide(
        dir.to_str()
            .ok_or_else(|| NetdError::invalid("state dir is not unicode"))?,
    );
    // SAFETY: path and attributes alive for the call.
    let ok = unsafe { CreateDirectoryW(wd.as_ptr(), &sa) };
    // SAFETY: always read the error before any further call; then free the descriptor.
    let err = unsafe { windows_sys::Win32::Foundation::GetLastError() };
    unsafe { LocalFree(sd) };
    if ok == 0 && err != 183 {
        return Err(win_err("CreateDirectoryW", err));
    }
    Ok(())
}

impl Native for RealNative {
    fn elevated(&self) -> Result<bool> {
        is_elevated()
    }

    fn wintun_status(&self) -> WintunStatus {
        match wintun::lib() {
            Ok(_) => WintunStatus {
                usable: true,
                detail: "wintun.dll verified (SHA-256 pin + Authenticode) and loaded".into(),
            },
            Err(e) => WintunStatus {
                usable: false,
                detail: e,
            },
        }
    }

    fn ensure_state_dir(&self, dir: &Path) -> Result<()> {
        create_state_dir(dir)
    }

    fn app_id(&self, path: &str) -> Result<String> {
        wfp::app_id_hex(path)
    }

    fn wfp_snapshot(&self) -> Result<WfpSnapshot> {
        wfp::snapshot()
    }
    fn wfp_install(&self, meta: &WfpMeta, specs: &[FilterSpec]) -> Result<()> {
        wfp::install(meta, specs)
    }
    fn wfp_replace_group(&self, group: Group, specs: &[FilterSpec]) -> Result<()> {
        wfp::replace_group(group, specs)
    }
    fn wfp_remove_all(&self) -> Result<WfpRemoved> {
        wfp::remove_all()
    }

    fn adapters(&self) -> Result<Vec<AdapterInfo>> {
        iphlp::adapters()
    }

    fn tun_create(&self, name: &str, mtu: u16) -> Result<(AdapterInfo, bool)> {
        iphlp::check_name(name)?;
        let _ = mtu; // applied by tun_configure (interface MTU), Wintun itself has no MTU parameter
        let mut slot = self
            .tun
            .lock()
            .map_err(|_| NetdError::Io("tun state poisoned".into()))?;
        if let Some(t) = slot.as_ref() {
            if let Some(a) = self.find_adapter(t.luid())? {
                if a.name.eq_ignore_ascii_case(name) {
                    return Ok((a, false));
                }
            }
            // our handle is stale (adapter vanished): drop it and create again
            slot.take();
        }
        if iphlp::adapters()?.iter().any(|a| {
            a.guid.eq_ignore_ascii_case(&guid_string(ADAPTER_GUID))
                || a.name.eq_ignore_ascii_case(name)
        }) {
            return Err(NetdError::backend(
                "wintun",
                format!(
                    "an adapter named {name} (or with the Cirquora GUID) exists but is not owned by this helper process; \
                     remove it in Device Manager or restart the service"
                ),
            ));
        }
        let t = Arc::new(wintun::TunAdapter::create(name)?);
        // The interface shows up in IP Helper shortly after creation.
        let deadline = Instant::now() + Duration::from_secs(5);
        let info = loop {
            if let Some(a) = self.find_adapter(t.luid())? {
                break a;
            }
            if Instant::now() > deadline {
                t.close();
                return Err(NetdError::Timeout(
                    "new Wintun adapter did not appear in IP Helper".into(),
                ));
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        // Rename to the planned name if Wintun created it under the pool name (it uses `name` directly).
        *slot = Some(t);
        Ok((info, true))
    }

    fn tun_remove(&self, name: &str) -> Result<bool> {
        iphlp::check_name(name)?;
        let taken = self
            .tun
            .lock()
            .map_err(|_| NetdError::Io("tun state poisoned".into()))?
            .take();
        if let Some(t) = taken {
            t.close();
            return Ok(true);
        }
        // Not ours to close: an adapter that outlived its creator cannot be removed through Wintun's handle API.
        if iphlp::adapters()?.iter().any(|a| {
            a.guid.eq_ignore_ascii_case(&guid_string(ADAPTER_GUID))
                || a.name.eq_ignore_ascii_case(name)
        }) {
            return Err(NetdError::backend(
                "wintun",
                format!("adapter {name} exists but is owned by another process (stop the cirquora-netd service to remove it)"),
            ));
        }
        Ok(false)
    }

    fn tun_configure(&self, luid: u64, addrs: &[Cidr], mtu: u16) -> Result<bool> {
        iphlp::tun_configure(luid, addrs, mtu)
    }

    fn tun_port(&self) -> Option<Arc<dyn super::tunio::TunPort>> {
        let g = self.tun.lock().ok()?;
        g.as_ref()
            .map(|t| t.clone() as Arc<dyn super::tunio::TunPort>)
    }

    fn routes(&self) -> Result<Vec<RouteInfo>> {
        iphlp::routes()
    }
    fn route_add(&self, r: &RouteOp) -> Result<bool> {
        iphlp::route_add(r)
    }
    fn route_del(&self, r: &RouteOp) -> Result<bool> {
        iphlp::route_del(r)
    }

    fn dns_set(&self, guid: &str, family: Family, name_server: &str) -> Result<()> {
        iphlp::dns_set(guid, family, name_server)
    }
}
