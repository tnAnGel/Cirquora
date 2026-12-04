//! Windows Filtering Platform: provider, sublayer, persistent filters, transactions, enumeration.
//!
//! SAFETY MODEL (the only `unsafe` for WFP in the crate):
//! * [`Engine`] owns the engine handle and closes it in `Drop`; [`Txn`] aborts in `Drop` unless committed, so
//!   an early return or panic can never leave a transaction open or half applied.
//! * Every structure handed to `FwpmFilterAdd0`/`FwpmProviderAdd0`/`FwpmSubLayerAdd0` lives in a [`Built`]
//!   value (Vecs and Boxes that are never moved after their pointer is taken) that outlives the call; WFP copies
//!   the data during the call.
//! * Memory returned by the engine (`FwpmFilterEnum0`, `*GetByKey0`, `FwpmGetAppIdFromFileName0`) is read
//!   immediately into owned Rust values and released with `FwpmFreeMemory0` in an RAII guard.
//! * Pointers read from engine-owned structures are checked for null and sizes are bounded before slicing.

use super::util::*;
use crate::cidr::Cidr;
use crate::error::{NetdError, Result};
use crate::windows::native::{ObservedFilter, WfpRemoved, WfpSnapshot};
use crate::windows::plan::*;
use std::ffi::c_void;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::NetworkManagement::WindowsFilteringPlatform as w;

const TXN_READ_ONLY: u32 = 1;
const ENUM_BATCH: u32 = 128;
/// Upper bound on enumerated filters (a defensive limit; a normal machine has a few thousand).
const ENUM_MAX: usize = 200_000;
const MAX_BLOB: u32 = 4 * 1024 * 1024;

fn provider_guid() -> windows_sys::core::GUID {
    guid_from_u128(PROVIDER_KEY)
}
fn sublayer_guid() -> windows_sys::core::GUID {
    guid_from_u128(SUBLAYER_KEY)
}

fn layer_guid(l: Layer) -> windows_sys::core::GUID {
    match l {
        Layer::ConnectV4 => w::FWPM_LAYER_ALE_AUTH_CONNECT_V4,
        Layer::ConnectV6 => w::FWPM_LAYER_ALE_AUTH_CONNECT_V6,
        Layer::RecvAcceptV4 => w::FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4,
        Layer::RecvAcceptV6 => w::FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V6,
    }
}

fn layer_of(g: &windows_sys::core::GUID) -> Option<Layer> {
    let k = guid_to_u128(g);
    Layer::ALL
        .into_iter()
        .find(|l| guid_to_u128(&layer_guid(*l)) == k)
}

/// RAII engine handle (non-dynamic session: everything added through it persists after close).
pub struct Engine(HANDLE);

impl Engine {
    pub fn open() -> Result<Self> {
        // SAFETY: FWPM_SESSION0 is plain data; all-zero is a valid "default session" apart from the timeout.
        let mut session: w::FWPM_SESSION0 = unsafe { std::mem::zeroed() };
        session.txnWaitTimeoutInMSec = 15_000;
        let mut h: HANDLE = null_mut();
        // SAFETY: out-pointer is a valid local; session outlives the call; null server = local machine.
        let rc = unsafe {
            w::FwpmEngineOpen0(
                null(),
                windows_sys::Win32::System::Rpc::RPC_C_AUTHN_DEFAULT as u32,
                null(),
                &session,
                &mut h,
            )
        };
        check("FwpmEngineOpen0", rc)?;
        Ok(Self(h))
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // SAFETY: handle came from FwpmEngineOpen0 and is closed exactly once.
        unsafe {
            w::FwpmEngineClose0(self.0);
        }
    }
}

/// RAII transaction.
pub struct Txn<'a> {
    e: &'a Engine,
    done: bool,
}

impl<'a> Txn<'a> {
    pub fn begin(e: &'a Engine, read_only: bool) -> Result<Self> {
        // SAFETY: valid engine handle.
        let rc =
            unsafe { w::FwpmTransactionBegin0(e.0, if read_only { TXN_READ_ONLY } else { 0 }) };
        check("FwpmTransactionBegin0", rc)?;
        Ok(Self { e, done: false })
    }
    pub fn commit(mut self) -> Result<()> {
        // SAFETY: valid engine handle with an open transaction.
        let rc = unsafe { w::FwpmTransactionCommit0(self.e.0) };
        self.done = rc == 0;
        check("FwpmTransactionCommit0", rc)
    }
}

impl Drop for Txn<'_> {
    fn drop(&mut self) {
        if !self.done {
            // SAFETY: aborts the still-open transaction of this engine handle.
            unsafe {
                w::FwpmTransactionAbort0(self.e.0);
            }
        }
    }
}

/// Memory block allocated by the engine, freed in `Drop`.
struct EngineMem(*mut c_void);

impl Drop for EngineMem {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: pointer was returned by an Fwpm* API documented to be freed with FwpmFreeMemory0.
            unsafe { w::FwpmFreeMemory0(&mut self.0) };
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// Building filters
// ---------------------------------------------------------------------------------------------------------

/// Owns everything a filter's raw pointers refer to. The payloads are never read back: they exist to keep the
/// pointed-to memory alive until the filter has been added.
#[allow(dead_code)]
enum Aux {
    V4(Box<w::FWP_V4_ADDR_AND_MASK>),
    V6(Box<w::FWP_V6_ADDR_AND_MASK>),
    U64(Box<u64>),
    Range(Box<w::FWP_RANGE0>),
    AppId(AppIdBlob),
}

/// `FwpmGetAppIdFromFileName0` result.
struct AppIdBlob(*mut w::FWP_BYTE_BLOB);

impl AppIdBlob {
    fn from_path(path: &str) -> Result<Self> {
        let wp = wide(path);
        let mut b: *mut w::FWP_BYTE_BLOB = null_mut();
        // SAFETY: wide string is NUL terminated and alive; out pointer valid.
        let rc = unsafe { w::FwpmGetAppIdFromFileName0(wp.as_ptr(), &mut b) };
        if rc != 0 {
            if is_not_found(rc) || rc == 2 || rc == 3 {
                return Err(NetdError::backend(
                    "FwpmGetAppIdFromFileName0",
                    format!("application file not found: {path}"),
                ));
            }
            return Err(win_err("FwpmGetAppIdFromFileName0", rc));
        }
        Ok(Self(b))
    }
    fn bytes(&self) -> Vec<u8> {
        // SAFETY: non-null blob returned by the API; size is bounded before the slice is made.
        unsafe { blob_bytes(self.0) }
    }
}

impl Drop for AppIdBlob {
    fn drop(&mut self) {
        if !self.0.is_null() {
            let mut p = self.0 as *mut c_void;
            // SAFETY: freed with the documented function, once.
            unsafe { w::FwpmFreeMemory0(&mut p) };
        }
    }
}

/// # Safety
/// `b` must be null or point to a valid `FWP_BYTE_BLOB` whose `data` covers `size` bytes.
unsafe fn blob_bytes(b: *const w::FWP_BYTE_BLOB) -> Vec<u8> {
    if b.is_null() {
        return vec![];
    }
    let b = &*b;
    if b.data.is_null() || b.size == 0 || b.size > MAX_BLOB {
        return vec![];
    }
    std::slice::from_raw_parts(b.data, b.size as usize).to_vec()
}

pub fn app_id_hex(path: &str) -> Result<String> {
    let b = AppIdBlob::from_path(path)?;
    Ok(format!("appid:{}", crate::windows::pin::hex(&b.bytes())))
}

fn mask_v4(prefix: u8) -> u32 {
    if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix as u32)
    }
}

struct Built {
    name: Vec<u16>,
    desc: Vec<u16>,
    conds: Vec<w::FWPM_FILTER_CONDITION0>,
    _aux: Vec<Aux>,
    spec: FilterSpec,
}

fn cond_value_empty() -> w::FWP_CONDITION_VALUE0 {
    // SAFETY: plain-old-data union/struct, all-zero is valid (type FWP_EMPTY).
    unsafe { std::mem::zeroed() }
}

fn mk_cond(field: windows_sys::core::GUID, m: i32, ty: i32) -> w::FWPM_FILTER_CONDITION0 {
    let mut v = cond_value_empty();
    v.r#type = ty;
    w::FWPM_FILTER_CONDITION0 {
        fieldKey: field,
        matchType: m,
        conditionValue: v,
    }
}

fn build(spec: &FilterSpec) -> Result<Built> {
    let mut conds = vec![];
    let mut aux: Vec<Aux> = vec![];
    for c in &spec.conds {
        match c {
            Cond::Loopback => {
                let mut fc = mk_cond(
                    w::FWPM_CONDITION_FLAGS,
                    w::FWP_MATCH_FLAGS_ALL_SET,
                    w::FWP_UINT32,
                );
                fc.conditionValue.Anonymous.uint32 = w::FWP_CONDITION_FLAG_IS_LOOPBACK;
                conds.push(fc);
            }
            Cond::RemoteAddr(cidr) => match cidr.addr() {
                IpAddr::V4(a) => {
                    let b = Box::new(w::FWP_V4_ADDR_AND_MASK {
                        addr: u32::from(a) & mask_v4(cidr.prefix()),
                        mask: mask_v4(cidr.prefix()),
                    });
                    let mut fc = mk_cond(
                        w::FWPM_CONDITION_IP_REMOTE_ADDRESS,
                        w::FWP_MATCH_EQUAL,
                        w::FWP_V4_ADDR_MASK,
                    );
                    fc.conditionValue.Anonymous.v4AddrMask = &*b as *const _ as *mut _;
                    aux.push(Aux::V4(b));
                    conds.push(fc);
                }
                IpAddr::V6(a) => {
                    let b = Box::new(w::FWP_V6_ADDR_AND_MASK {
                        addr: a.octets(),
                        prefixLength: cidr.prefix(),
                    });
                    let mut fc = mk_cond(
                        w::FWPM_CONDITION_IP_REMOTE_ADDRESS,
                        w::FWP_MATCH_EQUAL,
                        w::FWP_V6_ADDR_MASK,
                    );
                    fc.conditionValue.Anonymous.v6AddrMask = &*b as *const _ as *mut _;
                    aux.push(Aux::V6(b));
                    conds.push(fc);
                }
            },
            Cond::RemotePort(p) => {
                let mut fc = mk_cond(
                    w::FWPM_CONDITION_IP_REMOTE_PORT,
                    w::FWP_MATCH_EQUAL,
                    w::FWP_UINT16,
                );
                fc.conditionValue.Anonymous.uint16 = *p;
                conds.push(fc);
            }
            Cond::LocalPort(p) => {
                let mut fc = mk_cond(
                    w::FWPM_CONDITION_IP_LOCAL_PORT,
                    w::FWP_MATCH_EQUAL,
                    w::FWP_UINT16,
                );
                fc.conditionValue.Anonymous.uint16 = *p;
                conds.push(fc);
            }
            Cond::Protocol(p) => {
                let mut fc = mk_cond(
                    w::FWPM_CONDITION_IP_PROTOCOL,
                    w::FWP_MATCH_EQUAL,
                    w::FWP_UINT8,
                );
                fc.conditionValue.Anonymous.uint8 = *p;
                conds.push(fc);
            }
            Cond::IcmpTypeRange(lo, hi) => {
                // SAFETY: plain data, zero is valid before the fields are set.
                let mut r: Box<w::FWP_RANGE0> = Box::new(unsafe { std::mem::zeroed() });
                r.valueLow.r#type = w::FWP_UINT8;
                r.valueLow.Anonymous.uint8 = *lo;
                r.valueHigh.r#type = w::FWP_UINT8;
                r.valueHigh.Anonymous.uint8 = *hi;
                // ICMP type travels in the local-port field at the ALE layers (FWPM_CONDITION_ICMP_TYPE alias).
                let mut fc = mk_cond(
                    w::FWPM_CONDITION_IP_LOCAL_PORT,
                    w::FWP_MATCH_RANGE,
                    w::FWP_RANGE_TYPE,
                );
                fc.conditionValue.Anonymous.rangeValue = &mut *r as *mut _;
                aux.push(Aux::Range(r));
                conds.push(fc);
            }
            Cond::App(path) => {
                let app = AppIdBlob::from_path(path)?;
                let mut fc = mk_cond(
                    w::FWPM_CONDITION_ALE_APP_ID,
                    w::FWP_MATCH_EQUAL,
                    w::FWP_BYTE_BLOB_TYPE,
                );
                fc.conditionValue.Anonymous.byteBlob = app.0;
                aux.push(Aux::AppId(app));
                conds.push(fc);
            }
            Cond::Interface(IfRef::Luid(l)) => {
                let b = Box::new(*l);
                let mut fc = mk_cond(
                    w::FWPM_CONDITION_IP_LOCAL_INTERFACE,
                    w::FWP_MATCH_EQUAL,
                    w::FWP_UINT64,
                );
                fc.conditionValue.Anonymous.uint64 = &*b as *const u64 as *mut u64;
                aux.push(Aux::U64(b));
                conds.push(fc);
            }
            Cond::Interface(IfRef::Name(n)) => {
                return Err(NetdError::backend(
                    "wfp",
                    format!("interface {n} was not resolved to a LUID before installation"),
                ))
            }
            Cond::Other(o) => {
                return Err(NetdError::backend(
                    "wfp",
                    format!("cannot install condition {o}"),
                ))
            }
        }
    }
    Ok(Built {
        name: wide(&spec.name()),
        desc: wide(&spec.render()),
        conds,
        _aux: aux,
        spec: spec.clone(),
    })
}

fn add_filter(e: &Engine, b: &mut Built) -> Result<()> {
    let mut provider = provider_guid();
    // SAFETY: FWPM_FILTER0 is plain data; zero is the documented "unset" state for the fields not set below.
    let mut f: w::FWPM_FILTER0 = unsafe { std::mem::zeroed() };
    f.displayData.name = b.name.as_mut_ptr();
    f.displayData.description = b.desc.as_mut_ptr();
    f.flags = w::FWPM_FILTER_FLAG_PERSISTENT;
    f.providerKey = &mut provider;
    f.layerKey = layer_guid(b.spec.layer);
    f.subLayerKey = sublayer_guid();
    f.weight.r#type = w::FWP_UINT8;
    f.weight.Anonymous.uint8 = b.spec.weight();
    f.numFilterConditions = b.conds.len() as u32;
    f.filterCondition = if b.conds.is_empty() {
        null_mut()
    } else {
        b.conds.as_mut_ptr()
    };
    f.action.r#type = match b.spec.action() {
        Action::Permit => w::FWP_ACTION_PERMIT,
        Action::Block => w::FWP_ACTION_BLOCK,
    };
    let mut id = 0u64;
    // SAFETY: `f` and everything it points to (names, conditions, boxed values, app id blob, provider guid)
    // is alive until this call returns; the engine copies it.
    let rc = unsafe { w::FwpmFilterAdd0(e.0, &f, null_mut(), &mut id) };
    check("FwpmFilterAdd0", rc).map_err(|er| match er {
        NetdError::Backend { op, message } => {
            NetdError::backend(&op, format!("{message} while adding {}", b.spec.name()))
        }
        o => o,
    })
}

// ---------------------------------------------------------------------------------------------------------
// Enumeration
// ---------------------------------------------------------------------------------------------------------

fn decode_cond(c: &w::FWPM_FILTER_CONDITION0) -> Cond {
    let field = guid_to_u128(&c.fieldKey);
    let v = &c.conditionValue;
    let is = |g: windows_sys::core::GUID| guid_to_u128(&g) == field;
    // SAFETY (all union reads below): the active union member is selected by `v.r#type`, which the engine
    // sets from what was installed; each pointer member is null-checked before it is dereferenced.
    unsafe {
        if is(w::FWPM_CONDITION_FLAGS) {
            if v.r#type == w::FWP_UINT32
                && v.Anonymous.uint32 & w::FWP_CONDITION_FLAG_IS_LOOPBACK != 0
            {
                return Cond::Loopback;
            }
        } else if is(w::FWPM_CONDITION_IP_REMOTE_ADDRESS) {
            if v.r#type == w::FWP_V4_ADDR_MASK && !v.Anonymous.v4AddrMask.is_null() {
                let m = *v.Anonymous.v4AddrMask;
                if let Ok(c) = Cidr::new(
                    IpAddr::V4(Ipv4Addr::from(m.addr)),
                    m.mask.count_ones() as u8,
                ) {
                    return Cond::RemoteAddr(c);
                }
            } else if v.r#type == w::FWP_V6_ADDR_MASK && !v.Anonymous.v6AddrMask.is_null() {
                let m = *v.Anonymous.v6AddrMask;
                if let Ok(c) = Cidr::new(IpAddr::V6(Ipv6Addr::from(m.addr)), m.prefixLength) {
                    return Cond::RemoteAddr(c);
                }
            }
        } else if is(w::FWPM_CONDITION_IP_REMOTE_PORT) {
            if v.r#type == w::FWP_UINT16 {
                return Cond::RemotePort(v.Anonymous.uint16);
            }
        } else if is(w::FWPM_CONDITION_IP_LOCAL_PORT) {
            if v.r#type == w::FWP_UINT16 {
                return Cond::LocalPort(v.Anonymous.uint16);
            }
            if v.r#type == w::FWP_RANGE_TYPE && !v.Anonymous.rangeValue.is_null() {
                let r = &*v.Anonymous.rangeValue;
                if r.valueLow.r#type == w::FWP_UINT8 && r.valueHigh.r#type == w::FWP_UINT8 {
                    return Cond::IcmpTypeRange(
                        r.valueLow.Anonymous.uint8,
                        r.valueHigh.Anonymous.uint8,
                    );
                }
            }
        } else if is(w::FWPM_CONDITION_IP_PROTOCOL) {
            if v.r#type == w::FWP_UINT8 {
                return Cond::Protocol(v.Anonymous.uint8);
            }
        } else if is(w::FWPM_CONDITION_ALE_APP_ID) {
            if v.r#type == w::FWP_BYTE_BLOB_TYPE {
                let b = blob_bytes(v.Anonymous.byteBlob);
                return Cond::App(format!("appid:{}", crate::windows::pin::hex(&b)));
            }
        } else if is(w::FWPM_CONDITION_IP_LOCAL_INTERFACE)
            && v.r#type == w::FWP_UINT64
            && !v.Anonymous.uint64.is_null()
        {
            return Cond::Interface(IfRef::Luid(*v.Anonymous.uint64));
        }
    }
    Cond::Other(guid_text(&c.fieldKey))
}

/// # Safety
/// `f` must point to a valid, engine-owned `FWPM_FILTER0`.
unsafe fn decode_filter(f: &w::FWPM_FILTER0) -> ObservedFilter {
    let conds = if f.filterCondition.is_null() || f.numFilterConditions > 64 {
        vec![]
    } else {
        std::slice::from_raw_parts(f.filterCondition, f.numFilterConditions as usize)
            .iter()
            .map(decode_cond)
            .collect()
    };
    ObservedFilter {
        name: from_pwstr(f.displayData.name),
        id: f.filterId,
        layer: layer_of(&f.layerKey),
        action: match f.action.r#type {
            w::FWP_ACTION_PERMIT => Some(Action::Permit),
            w::FWP_ACTION_BLOCK => Some(Action::Block),
            _ => None,
        },
        weight: if f.weight.r#type == w::FWP_UINT8 {
            f.weight.Anonymous.uint8
        } else {
            0
        },
        persistent: f.flags & w::FWPM_FILTER_FLAG_PERSISTENT != 0,
        disabled: f.flags & w::FWPM_FILTER_FLAG_DISABLED != 0,
        conds,
    }
}

/// Every filter whose provider key is ours (enumerated engine-wide, filtered here: a template with a provider
/// key but no layer is rejected by some builds, the unfiltered enumeration is always valid).
pub fn enum_ours(e: &Engine) -> Result<Vec<ObservedFilter>> {
    let mut h: HANDLE = null_mut();
    // SAFETY: null template enumerates everything; out handle valid.
    check("FwpmFilterCreateEnumHandle0", unsafe {
        w::FwpmFilterCreateEnumHandle0(e.0, null(), &mut h)
    })?;
    struct EnumGuard<'a>(&'a Engine, HANDLE);
    impl Drop for EnumGuard<'_> {
        fn drop(&mut self) {
            // SAFETY: handle from FwpmFilterCreateEnumHandle0, destroyed once.
            unsafe {
                w::FwpmFilterDestroyEnumHandle0(self.0 .0, self.1);
            }
        }
    }
    let _g = EnumGuard(e, h);
    let ours = guid_to_u128(&provider_guid());
    let mut out = vec![];
    let mut total = 0usize;
    loop {
        let mut entries: *mut *mut w::FWPM_FILTER0 = null_mut();
        let mut n = 0u32;
        // SAFETY: valid handles; entries/n are out parameters.
        check("FwpmFilterEnum0", unsafe {
            w::FwpmFilterEnum0(e.0, h, ENUM_BATCH, &mut entries, &mut n)
        })?;
        let mem = EngineMem(entries as *mut c_void);
        if n == 0 || entries.is_null() {
            break;
        }
        // SAFETY: the engine returned `n` valid filter pointers in `entries`, alive until `mem` drops.
        let list = unsafe { std::slice::from_raw_parts(entries, n as usize) };
        for &fp in list {
            if fp.is_null() {
                continue;
            }
            // SAFETY: non-null engine-owned filter; provider key pointer checked for null.
            let f = unsafe { &*fp };
            if !f.providerKey.is_null() && guid_to_u128(unsafe { &*f.providerKey }) == ours {
                out.push(unsafe { decode_filter(f) });
            }
        }
        total += n as usize;
        drop(mem);
        if n < ENUM_BATCH || total > ENUM_MAX {
            break;
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------------------
// Provider / sublayer
// ---------------------------------------------------------------------------------------------------------

fn get_provider(e: &Engine) -> Result<Option<(bool, Option<WfpMeta>)>> {
    let key = provider_guid();
    let mut p: *mut w::FWPM_PROVIDER0 = null_mut();
    // SAFETY: valid engine handle, key pointer, out pointer.
    let rc = unsafe { w::FwpmProviderGetByKey0(e.0, &key, &mut p) };
    if is_not_found(rc) {
        return Ok(None);
    }
    check("FwpmProviderGetByKey0", rc)?;
    let _mem = EngineMem(p as *mut c_void);
    // SAFETY: non-null provider returned by the engine, alive until `_mem` drops.
    let (persistent, bytes) = unsafe {
        let pr = &*p;
        (
            pr.flags & w::FWPM_PROVIDER_FLAG_PERSISTENT != 0,
            blob_bytes(&pr.providerData),
        )
    };
    let meta = serde_json::from_slice::<WfpMeta>(&bytes).ok();
    Ok(Some((persistent, meta)))
}

fn get_sublayer(e: &Engine) -> Result<Option<bool>> {
    let key = sublayer_guid();
    let mut p: *mut w::FWPM_SUBLAYER0 = null_mut();
    // SAFETY: as above.
    let rc = unsafe { w::FwpmSubLayerGetByKey0(e.0, &key, &mut p) };
    if is_not_found(rc) {
        return Ok(None);
    }
    check("FwpmSubLayerGetByKey0", rc)?;
    let _mem = EngineMem(p as *mut c_void);
    // SAFETY: non-null sublayer from the engine.
    Ok(Some(unsafe {
        (*p).flags & w::FWPM_SUBLAYER_FLAG_PERSISTENT != 0
    }))
}

pub fn snapshot() -> Result<WfpSnapshot> {
    let e = Engine::open()?;
    let t = Txn::begin(&e, true)?;
    let provider = get_provider(&e)?;
    let sublayer = get_sublayer(&e)?;
    let filters = enum_ours(&e)?;
    t.commit()?;
    Ok(WfpSnapshot {
        provider: provider.is_some(),
        provider_persistent: provider.as_ref().map(|p| p.0).unwrap_or(false),
        sublayer: sublayer.is_some(),
        sublayer_persistent: sublayer.unwrap_or(false),
        meta: provider.and_then(|p| p.1),
        filters,
    })
}

fn delete_all_in_txn(e: &Engine) -> Result<WfpRemoved> {
    let mut rem = WfpRemoved::default();
    for f in enum_ours(e)? {
        // SAFETY: valid engine; id from enumeration.
        let rc = unsafe { w::FwpmFilterDeleteById0(e.0, f.id) };
        if rc != 0 && !is_not_found(rc) {
            return Err(win_err("FwpmFilterDeleteById0", rc));
        }
        rem.filters += 1;
    }
    let sk = sublayer_guid();
    // SAFETY: valid engine and key.
    let rc = unsafe { w::FwpmSubLayerDeleteByKey0(e.0, &sk) };
    if rc == 0 {
        rem.sublayer = true;
    } else if !is_not_found(rc) {
        return Err(win_err("FwpmSubLayerDeleteByKey0", rc));
    }
    let pk = provider_guid();
    // SAFETY: valid engine and key.
    let rc = unsafe { w::FwpmProviderDeleteByKey0(e.0, &pk) };
    if rc == 0 {
        rem.provider = true;
    } else if !is_not_found(rc) {
        return Err(win_err("FwpmProviderDeleteByKey0", rc));
    }
    Ok(rem)
}

fn add_provider_and_sublayer(e: &Engine, meta: &WfpMeta) -> Result<()> {
    let mut name = wide(PROVIDER_NAME);
    let mut data =
        serde_json::to_vec(meta).map_err(|er| NetdError::backend("wfp", er.to_string()))?;
    // SAFETY: plain data, zero valid.
    let mut p: w::FWPM_PROVIDER0 = unsafe { std::mem::zeroed() };
    p.providerKey = provider_guid();
    p.displayData.name = name.as_mut_ptr();
    p.flags = w::FWPM_PROVIDER_FLAG_PERSISTENT;
    p.providerData.size = data.len() as u32;
    p.providerData.data = data.as_mut_ptr();
    // SAFETY: name/data alive for the call; the engine copies them.
    check("FwpmProviderAdd0", unsafe {
        w::FwpmProviderAdd0(e.0, &p, null_mut())
    })?;

    let mut sname = wide(SUBLAYER_NAME);
    let mut pk = provider_guid();
    // SAFETY: plain data, zero valid.
    let mut s: w::FWPM_SUBLAYER0 = unsafe { std::mem::zeroed() };
    s.subLayerKey = sublayer_guid();
    s.displayData.name = sname.as_mut_ptr();
    s.flags = w::FWPM_SUBLAYER_FLAG_PERSISTENT;
    s.providerKey = &mut pk;
    s.weight = SUBLAYER_WEIGHT;
    // SAFETY: as above.
    check("FwpmSubLayerAdd0", unsafe {
        w::FwpmSubLayerAdd0(e.0, &s, null_mut())
    })
}

/// ONE transaction: remove our objects, add provider + sublayer + every filter.
pub fn install(meta: &WfpMeta, specs: &[FilterSpec]) -> Result<()> {
    // Build (and resolve app ids) BEFORE opening the transaction: a missing app file fails with nothing touched.
    let mut built = specs.iter().map(build).collect::<Result<Vec<_>>>()?;
    let e = Engine::open()?;
    let t = Txn::begin(&e, false)?;
    delete_all_in_txn(&e)?;
    add_provider_and_sublayer(&e, meta)?;
    for b in built.iter_mut() {
        add_filter(&e, b)?;
    }
    t.commit()
}

/// ONE transaction: replace the filters of `group`.
pub fn replace_group(group: Group, specs: &[FilterSpec]) -> Result<()> {
    let mut built = specs.iter().map(build).collect::<Result<Vec<_>>>()?;
    let e = Engine::open()?;
    let t = Txn::begin(&e, false)?;
    if get_provider(&e)?.is_none() {
        return Err(NetdError::Order("kill switch provider is missing".into()));
    }
    for f in enum_ours(&e)? {
        if parse_filter_name(&f.name).map(|(g, _)| g) == Some(group) {
            // SAFETY: valid engine; id from enumeration.
            let rc = unsafe { w::FwpmFilterDeleteById0(e.0, f.id) };
            if rc != 0 && !is_not_found(rc) {
                return Err(win_err("FwpmFilterDeleteById0", rc));
            }
        }
    }
    for b in built.iter_mut() {
        add_filter(&e, b)?;
    }
    t.commit()
}

pub fn remove_all() -> Result<WfpRemoved> {
    let e = Engine::open()?;
    let t = Txn::begin(&e, false)?;
    let r = delete_all_in_txn(&e)?;
    t.commit()?;
    Ok(r)
}
