//! In-memory model of the Windows APIs behind [`Native`], and the backend tests that run on every host.
//! The model is deliberately simple (it is not a WFP emulator): it stores what the backend asked for, so the
//! tests check the backend's decisions (order, idempotency, exact restore, measurement), not Windows.

use super::native::*;
use super::plan::*;
use crate::cidr::Cidr;
use crate::error::{NetdError, Result};
use std::path::Path;
use std::sync::Mutex;

pub const PHYS_GUID: &str = "{AAAAAAAA-0000-4000-8000-000000000001}";

pub struct Fake {
    pub elevated: bool,
    pub provider: bool,
    pub provider_persistent: bool,
    pub sublayer: bool,
    pub meta: Option<WfpMeta>,
    pub filters: Vec<ObservedFilter>,
    pub adapters: Vec<AdapterInfo>,
    pub routes: Vec<RouteInfo>,
    pub next_id: u64,
    pub transactions: usize,
    /// Fail the named native call once (`"wfp_install"`, `"dns_set"`, ...).
    pub fail: Vec<String>,
    pub events: Vec<String>,
}

pub struct FakeNative {
    pub st: Mutex<Fake>,
}

impl FakeNative {
    pub fn new() -> Self {
        let phys = AdapterInfo {
            name: "Ethernet".into(),
            guid: PHYS_GUID.into(),
            luid: 100,
            index: 12,
            up: true,
            addrs: vec!["192.168.1.20/24".parse().unwrap()],
            dns_v4: "".into(),
            dns_v6: "2001:db8::53".into(),
            if_metric_v4: 25,
            mtu: 1500,
        };
        let def = RouteInfo {
            dest: "0.0.0.0/0".parse().unwrap(),
            next_hop: Some("192.168.1.1".parse().unwrap()),
            if_luid: 100,
            if_index: 12,
            metric: 0,
        };
        Self {
            st: Mutex::new(Fake {
                elevated: true,
                provider: false,
                provider_persistent: true,
                sublayer: false,
                meta: None,
                filters: vec![],
                adapters: vec![phys],
                routes: vec![def],
                next_id: 1,
                transactions: 0,
                fail: vec![],
                events: vec![],
            }),
        }
    }
    pub fn fail_once(&self, what: &str) {
        self.st.lock().unwrap().fail.push(what.into());
    }
    fn check(&self, what: &str) -> Result<()> {
        let mut s = self.st.lock().unwrap();
        if let Some(i) = s.fail.iter().position(|f| f == what) {
            s.fail.remove(i);
            return Err(NetdError::backend(what, "injected failure"));
        }
        Ok(())
    }
}

fn hex(s: &str) -> String {
    s.to_lowercase()
        .bytes()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn to_observed(id: u64, s: &FilterSpec) -> Result<ObservedFilter> {
    let conds = s
        .conds
        .iter()
        .map(|c| match c {
            Cond::App(p) => Ok(Cond::App(format!("appid:{}", hex(p)))),
            Cond::Interface(IfRef::Name(n)) => Err(NetdError::backend(
                "wfp",
                format!("interface {n} not resolved to a LUID"),
            )),
            o => Ok(o.clone()),
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(ObservedFilter {
        name: s.name(),
        id,
        layer: Some(s.layer),
        action: Some(s.action()),
        weight: s.weight(),
        persistent: true,
        disabled: false,
        conds,
    })
}

impl Native for FakeNative {
    fn elevated(&self) -> Result<bool> {
        Ok(self.st.lock().unwrap().elevated)
    }
    fn wintun_status(&self) -> WintunStatus {
        WintunStatus {
            usable: true,
            detail: "fake".into(),
        }
    }
    fn ensure_state_dir(&self, dir: &Path) -> Result<()> {
        std::fs::create_dir_all(dir)?;
        Ok(())
    }
    fn app_id(&self, path: &str) -> Result<String> {
        Ok(format!("appid:{}", hex(path)))
    }
    fn wfp_snapshot(&self) -> Result<WfpSnapshot> {
        let s = self.st.lock().unwrap();
        Ok(WfpSnapshot {
            provider: s.provider,
            provider_persistent: s.provider_persistent,
            sublayer: s.sublayer,
            sublayer_persistent: s.sublayer,
            meta: s.meta.clone(),
            filters: s.filters.clone(),
        })
    }
    fn wfp_install(&self, meta: &WfpMeta, specs: &[FilterSpec]) -> Result<()> {
        self.check("wfp_install")?;
        let mut s = self.st.lock().unwrap();
        let mut new = vec![];
        for sp in specs {
            let id = s.next_id;
            s.next_id += 1;
            new.push(to_observed(id, sp)?); // all-or-nothing: error leaves the old set
        }
        s.transactions += 1;
        s.provider = true;
        s.sublayer = true;
        s.meta = Some(meta.clone());
        s.filters = new;
        Ok(())
    }
    fn wfp_replace_group(&self, group: Group, specs: &[FilterSpec]) -> Result<()> {
        self.check("wfp_replace_group")?;
        let mut s = self.st.lock().unwrap();
        if !s.provider {
            return Err(NetdError::Order("provider missing".into()));
        }
        let mut new = vec![];
        for sp in specs {
            let id = s.next_id;
            s.next_id += 1;
            new.push(to_observed(id, sp)?);
        }
        s.transactions += 1;
        s.filters
            .retain(|f| parse_filter_name(&f.name).map(|(g, _)| g) != Some(group));
        s.filters.extend(new);
        Ok(())
    }
    fn wfp_remove_all(&self) -> Result<WfpRemoved> {
        self.check("wfp_remove_all")?;
        let mut s = self.st.lock().unwrap();
        let r = WfpRemoved {
            filters: s.filters.len(),
            sublayer: s.sublayer,
            provider: s.provider,
        };
        s.transactions += 1;
        s.filters.clear();
        s.sublayer = false;
        s.provider = false;
        s.meta = None;
        Ok(r)
    }
    fn adapters(&self) -> Result<Vec<AdapterInfo>> {
        Ok(self.st.lock().unwrap().adapters.clone())
    }
    fn tun_create(&self, name: &str, mtu: u16) -> Result<(AdapterInfo, bool)> {
        self.check("tun_create")?;
        let mut s = self.st.lock().unwrap();
        if let Some(a) = s.adapters.iter().find(|a| a.name == name) {
            return Ok((a.clone(), false));
        }
        let a = AdapterInfo {
            name: name.into(),
            guid: guid_string(ADAPTER_GUID),
            luid: 200,
            index: 40,
            up: true,
            addrs: vec![],
            dns_v4: "".into(),
            dns_v6: "".into(),
            if_metric_v4: 5,
            mtu: mtu as u32,
        };
        s.adapters.push(a.clone());
        Ok((a, true))
    }
    fn tun_remove(&self, name: &str) -> Result<bool> {
        self.check("tun_remove")?;
        let mut s = self.st.lock().unwrap();
        let Some(i) = s.adapters.iter().position(|a| a.name == name) else {
            return Ok(false);
        };
        let luid = s.adapters.remove(i).luid;
        s.routes.retain(|r| r.if_luid != luid);
        Ok(true)
    }
    fn tun_configure(&self, luid: u64, addrs: &[Cidr], _mtu: u16) -> Result<bool> {
        let mut s = self.st.lock().unwrap();
        let a = s
            .adapters
            .iter_mut()
            .find(|a| a.luid == luid)
            .ok_or_else(|| NetdError::backend("tun_configure", "no such adapter"))?;
        let mut ch = false;
        for c in addrs {
            if !a.addrs.contains(c) {
                a.addrs.push(*c);
                ch = true;
            }
        }
        Ok(ch)
    }
    fn routes(&self) -> Result<Vec<RouteInfo>> {
        Ok(self.st.lock().unwrap().routes.clone())
    }
    fn route_add(&self, r: &RouteOp) -> Result<bool> {
        self.check("route_add")?;
        let mut s = self.st.lock().unwrap();
        let ri = RouteInfo {
            dest: r.dest,
            next_hop: r.next_hop,
            if_luid: r.if_luid,
            if_index: r.if_index,
            metric: r.metric,
        };
        if s.routes
            .iter()
            .any(|x| x.dest == ri.dest && x.next_hop == ri.next_hop && x.if_luid == ri.if_luid)
        {
            return Ok(false);
        }
        s.events.push(format!("route add {}", r.dest));
        s.routes.push(ri);
        Ok(true)
    }
    fn route_del(&self, r: &RouteOp) -> Result<bool> {
        let mut s = self.st.lock().unwrap();
        let n = s.routes.len();
        s.routes
            .retain(|x| !(x.dest == r.dest && x.next_hop == r.next_hop && x.if_luid == r.if_luid));
        Ok(s.routes.len() != n)
    }
    fn dns_set(&self, guid: &str, family: Family, name_server: &str) -> Result<()> {
        self.check("dns_set")?;
        let mut s = self.st.lock().unwrap();
        let a = s
            .adapters
            .iter_mut()
            .find(|a| a.guid == guid)
            .ok_or_else(|| NetdError::backend("dns_set", "no such adapter"))?;
        match family {
            Family::V4 => a.dns_v4 = name_server.into(),
            Family::V6 => a.dns_v6 = name_server.into(),
        }
        s.events.push(format!("dns {guid} {name_server:?}"));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::*;
    use crate::backend::NetBackend;
    use crate::exec::OpCtx;
    use crate::proto::*;
    use cirquora_core::Ipv6Policy;
    use std::sync::Arc;

    const APP: &str = r"C:\Program Files\Cirquora\cirquora-daemon.exe";

    fn protection(permit: bool, v6: Ipv6Policy) -> ProtectionPlan {
        ProtectionPlan {
            tun_name: "cirquora0".into(),
            lan_exempt: true,
            lan_ranges: vec![
                "192.168.0.0/16".parse().unwrap(),
                "fe80::/10".parse().unwrap(),
            ],
            ipv6: v6,
            relay_allowlist: vec![RelayAddr::new("203.0.113.7".parse().unwrap(), 9001)],
            identity: ProcessIdentity {
                app_path: Some(APP.into()),
                ..Default::default()
            },
            permit_tunnel: permit,
        }
    }

    fn net() -> NetPlan {
        NetPlan {
            tun_name: "cirquora0".into(),
            tun_addr_v4: "10.250.0.1/24".parse().unwrap(),
            tun_addr_v6: None,
            mtu: 1400,
            default_route_via_tun: true,
            dns_redirect: true,
            dns_server: Some("10.250.0.2".parse().unwrap()),
            ipv6: Ipv6Policy::Block,
            lan_exempt: true,
            lan_ranges: vec![
                "192.168.0.0/16".parse().unwrap(),
                "fe80::/10".parse().unwrap(),
            ],
            relay_allowlist: vec![RelayAddr::new("203.0.113.7".parse().unwrap(), 9001)],
            identity: ProcessIdentity {
                app_path: Some(APP.into()),
                ..Default::default()
            },
            ip_protection: true,
        }
    }

    fn backend() -> (WindowsBackend, Arc<FakeNative>, tempfile::TempDir) {
        let f = Arc::new(FakeNative::new());
        let d = tempfile::tempdir().unwrap();
        (WindowsBackend::with_native(f.clone(), d.path()), f, d)
    }

    fn real() -> OpCtx {
        OpCtx::real()
    }

    #[tokio::test]
    async fn full_lifecycle_follows_the_contract() {
        let (b, f, _d) = backend();
        let c = real();
        // connect: arm -> prepare -> verify -> unblock
        assert!(
            b.arm_protection(&protection(false, Ipv6Policy::Block), &c)
                .await
                .unwrap()
                .changed
        );
        let r = b.verify(&c).await.unwrap();
        assert!(r.measured && r.rules_present && r.rules_active && r.default_deny && r.udp_blocked);
        assert_eq!(r.posture, Posture::Blocking);
        assert!(r.ipv6_blocked);
        assert_eq!(r.relay_rules, 1);
        assert!(r.leaks.is_empty(), "{:?}", r.leaks);
        // unblock needs the adapter
        assert!(matches!(b.unblock(&c).await, Err(NetdError::Order(_))));
        let before_dns = f.st.lock().unwrap().adapters[0].dns_v4.clone();
        assert!(b.prepare(&net(), &c).await.unwrap().changed);
        assert!(b.unblock(&c).await.unwrap().changed);
        let r = b.verify(&c).await.unwrap();
        assert_eq!(r.posture, Posture::Armed);
        let exp = Expectation::for_plan(&net(), Some(Posture::Armed));
        assert!(r.satisfies(&exp), "{:?}", r.why_not(&exp));
        {
            let s = f.st.lock().unwrap();
            // exception routes were created BEFORE the default halves
            let ev: Vec<_> = s
                .events
                .iter()
                .filter(|e| e.starts_with("route add"))
                .cloned()
                .collect();
            let exc = ev
                .iter()
                .position(|e| e.contains("203.0.113.7/32"))
                .unwrap();
            let half = ev.iter().position(|e| e.contains("0.0.0.0/1")).unwrap();
            assert!(exc < half, "{ev:?}");
            // DNS pointed at the in-tunnel server on the physical adapter
            assert_eq!(s.adapters[0].dns_v4, "10.250.0.2");
        }
        // disconnect: block -> teardown -> disarm
        assert!(b.block(&c).await.unwrap().changed);
        assert_eq!(b.verify(&c).await.unwrap().posture, Posture::Blocking);
        assert!(b.teardown(&c).await.unwrap().changed);
        {
            let s = f.st.lock().unwrap();
            assert_eq!(s.adapters.len(), 1, "tun adapter removed");
            assert_eq!(
                s.adapters[0].dns_v4, before_dns,
                "exact original DNS (automatic) restored"
            );
            assert_eq!(s.adapters[0].dns_v6, "2001:db8::53", "v6 DNS untouched");
            assert_eq!(s.routes.len(), 1, "only the original default route remains");
        }
        assert_eq!(
            b.verify(&c).await.unwrap().posture,
            Posture::Blocking,
            "teardown keeps the kill switch"
        );
        assert!(b.disarm(&c).await.unwrap().changed);
        let st = b.status(&c).await.unwrap();
        assert!(st.clean(), "{st:?}");
    }

    #[tokio::test]
    async fn everything_is_idempotent() {
        let (b, f, _d) = backend();
        let c = real();
        let p = protection(false, Ipv6Policy::Block);
        assert!(b.arm_protection(&p, &c).await.unwrap().changed);
        let tx = f.st.lock().unwrap().transactions;
        assert!(
            !b.arm_protection(&p, &c).await.unwrap().changed,
            "same plan: no transaction"
        );
        assert_eq!(f.st.lock().unwrap().transactions, tx);
        assert!(b.prepare(&net(), &c).await.unwrap().changed);
        let ev = f.st.lock().unwrap().events.len();
        assert!(
            !b.prepare(&net(), &c).await.unwrap().changed,
            "second prepare changes nothing"
        );
        assert_eq!(f.st.lock().unwrap().events.len(), ev);
        // saved originals are not overwritten by a second prepare (they would then be OUR dns server)
        assert!(b.unblock(&c).await.unwrap().changed);
        assert!(!b.unblock(&c).await.unwrap().changed);
        assert!(b.block(&c).await.unwrap().changed);
        assert!(!b.block(&c).await.unwrap().changed);
        assert!(b.teardown(&c).await.unwrap().changed);
        assert_eq!(f.st.lock().unwrap().adapters[0].dns_v4, "");
        assert!(!b.teardown(&c).await.unwrap().changed);
        assert!(b.disarm(&c).await.unwrap().changed);
        assert!(!b.disarm(&c).await.unwrap().changed);
    }

    #[tokio::test]
    async fn arm_with_permit_tunnel_requires_adapter_and_replace_is_one_transaction() {
        let (b, f, _d) = backend();
        let c = real();
        assert!(matches!(
            b.arm_protection(&protection(true, Ipv6Policy::Block), &c)
                .await,
            Err(NetdError::Order(_))
        ));
        assert_eq!(f.st.lock().unwrap().transactions, 0);
        b.arm_protection(&protection(false, Ipv6Policy::Block), &c)
            .await
            .unwrap();
        b.prepare(&net(), &c).await.unwrap();
        let tx = f.st.lock().unwrap().transactions;
        b.arm_protection(&protection(true, Ipv6Policy::Block), &c)
            .await
            .unwrap();
        assert_eq!(f.st.lock().unwrap().transactions, tx + 1, "ONE transaction");
        assert_eq!(b.verify(&c).await.unwrap().posture, Posture::Armed);
    }

    #[tokio::test]
    async fn failed_install_keeps_previous_rules() {
        let (b, f, _d) = backend();
        let c = real();
        b.arm_protection(&protection(false, Ipv6Policy::Block), &c)
            .await
            .unwrap();
        f.fail_once("wfp_install");
        let mut p = protection(false, Ipv6Policy::Route);
        p.relay_allowlist.clear();
        assert!(b.arm_protection(&p, &c).await.is_err());
        let r = b.verify(&c).await.unwrap();
        assert!(r.rules_present && r.default_deny, "old rule set intact");
        assert_eq!(r.relay_rules, 1);
    }

    #[tokio::test]
    async fn relay_update_is_atomic_and_syncs_exception_routes() {
        let (b, f, _d) = backend();
        let c = real();
        b.arm_protection(&protection(false, Ipv6Policy::Block), &c)
            .await
            .unwrap();
        b.prepare(&net(), &c).await.unwrap();
        let tx = f.st.lock().unwrap().transactions;
        let new = vec![
            RelayAddr::new("198.51.100.9".parse().unwrap(), 443),
            RelayAddr::new("198.51.100.9".parse().unwrap(), 9001),
        ];
        assert!(b.update_relay_allowlist(&new, &c).await.unwrap().changed);
        assert_eq!(f.st.lock().unwrap().transactions, tx + 1);
        {
            let s = f.st.lock().unwrap();
            assert!(s
                .routes
                .iter()
                .any(|r| r.dest.to_string() == "198.51.100.9/32"));
            assert!(
                !s.routes
                    .iter()
                    .any(|r| r.dest.to_string() == "203.0.113.7/32"),
                "obsolete exception removed"
            );
        }
        assert!(!b.update_relay_allowlist(&new, &c).await.unwrap().changed);
        assert_eq!(b.verify(&c).await.unwrap().relay_rules, 2);
        let (b2, _f2, _d2) = backend();
        assert!(matches!(
            b2.update_relay_allowlist(&new, &c).await,
            Err(NetdError::Order(_))
        ));
    }

    #[tokio::test]
    async fn restore_is_stateless_complete_and_idempotent() {
        let (b, f, d) = backend();
        let c = real();
        b.arm_protection(&protection(false, Ipv6Policy::Block), &c)
            .await
            .unwrap();
        b.prepare(&net(), &c).await.unwrap();
        b.unblock(&c).await.unwrap();
        // a fresh backend instance (helper restarted, no memory) with the same state dir
        let b2 = WindowsBackend::with_native(f.clone(), d.path());
        let r = b2.restore(&c).await.unwrap();
        assert!(!r.already_clean && r.errors.is_empty(), "{r:?}");
        {
            let s = f.st.lock().unwrap();
            assert!(!s.provider && s.filters.is_empty());
            assert_eq!(s.adapters.len(), 1);
            assert_eq!(s.adapters[0].dns_v4, "");
            assert_eq!(s.routes.len(), 1);
        }
        let again = b2.restore(&c).await.unwrap();
        assert!(again.already_clean && again.errors.is_empty(), "{again:?}");
        // and with NO state file at all (deleted by a user): the kill switch and the adapter still go
        let (b3, f3, _d3) = backend();
        b3.arm_protection(&protection(false, Ipv6Policy::Block), &c)
            .await
            .unwrap();
        b3.prepare(&net(), &c).await.unwrap();
        std::fs::remove_dir_all(_d3.path()).unwrap();
        std::fs::create_dir_all(_d3.path()).unwrap();
        let r = b3.restore(&c).await.unwrap();
        assert!(r.errors.is_empty());
        let s = f3.st.lock().unwrap();
        assert!(!s.provider && s.adapters.len() == 1);
    }

    #[tokio::test]
    async fn restore_continues_after_an_error() {
        let (b, f, _d) = backend();
        let c = real();
        b.arm_protection(&protection(false, Ipv6Policy::Block), &c)
            .await
            .unwrap();
        b.prepare(&net(), &c).await.unwrap();
        f.fail_once("tun_remove");
        let r = b.restore(&c).await.unwrap();
        assert_eq!(r.errors.len(), 1, "{r:?}");
        assert!(!f.st.lock().unwrap().provider, "kill switch still removed");
    }

    #[tokio::test]
    async fn teardown_failure_keeps_session_for_retry() {
        let (b, f, _d) = backend();
        let c = real();
        b.arm_protection(&protection(false, Ipv6Policy::Block), &c)
            .await
            .unwrap();
        b.prepare(&net(), &c).await.unwrap();
        f.fail_once("dns_set");
        assert!(b.teardown(&c).await.is_err());
        assert_eq!(
            f.st.lock().unwrap().adapters[0].dns_v4,
            "10.250.0.2",
            "not restored yet"
        );
        assert!(b.teardown(&c).await.unwrap().changed);
        assert_eq!(f.st.lock().unwrap().adapters[0].dns_v4, "");
    }

    #[tokio::test]
    async fn non_cirquora_adapter_names_are_refused() {
        let (b, _f, _d) = backend();
        let mut n = net();
        n.tun_name = "Ethernet".into();
        assert!(matches!(
            b.prepare(&n, &real()).await,
            Err(NetdError::Invalid(_))
        ));
        let mut p = protection(false, Ipv6Policy::Block);
        p.tun_name = "Wi-Fi".into();
        assert!(matches!(
            b.arm_protection(&p, &real()).await,
            Err(NetdError::Invalid(_))
        ));
    }

    #[tokio::test]
    async fn capabilities_need_elevation() {
        let (b, f, _d) = backend();
        assert!(b.capabilities(&real()).await.unwrap().can_arm);
        f.st.lock().unwrap().elevated = false;
        assert!(matches!(
            b.capabilities(&real()).await,
            Err(NetdError::Permission(_))
        ));
    }

    // ---- measurement against tampered states (synthetic fixtures) -------------------------------------

    async fn armed() -> (WindowsBackend, Arc<FakeNative>, tempfile::TempDir) {
        let (b, f, d) = backend();
        let c = real();
        b.arm_protection(&protection(false, Ipv6Policy::Block), &c)
            .await
            .unwrap();
        b.prepare(&net(), &c).await.unwrap();
        b.unblock(&c).await.unwrap();
        (b, f, d)
    }

    #[tokio::test]
    async fn verify_flags_a_deleted_block_all() {
        let (b, f, _d) = armed().await;
        f.st.lock()
            .unwrap()
            .filters
            .retain(|f| !f.name.starts_with("cirquora:blockall:connect4"));
        let r = b.verify(&real()).await.unwrap();
        assert!(!r.default_deny && !r.rules_active);
        assert!(r.leaks.iter().any(|l| l.kind == LeakKind::DirectTcp));
        assert!(!r.satisfies(&Expectation::for_plan(&net(), Some(Posture::Armed))));
    }

    #[tokio::test]
    async fn verify_flags_a_foreign_wide_permit_and_a_lan_superset() {
        let (b, f, _d) = armed().await;
        {
            let mut s = f.st.lock().unwrap();
            s.filters.push(ObservedFilter {
                name: "cirquora:lan:connect4:evil".into(),
                id: 99,
                layer: Some(Layer::ConnectV4),
                action: Some(Action::Permit),
                weight: 9,
                persistent: true,
                disabled: false,
                conds: vec![Cond::RemoteAddr("0.0.0.0/0".parse().unwrap())],
            });
            s.filters.push(ObservedFilter {
                name: "cirquora:own:connect4:evil".into(),
                id: 100,
                layer: Some(Layer::ConnectV4),
                action: Some(Action::Permit),
                weight: 13,
                persistent: true,
                disabled: false,
                conds: vec![],
            });
        }
        let r = b.verify(&real()).await.unwrap();
        assert_eq!(
            r.leaks.iter().filter(|l| l.kind == LeakKind::Other).count(),
            2,
            "{:?}",
            r.leaks
        );
    }

    #[tokio::test]
    async fn verify_flags_non_persistent_disabled_and_dns() {
        let (b, f, _d) = armed().await;
        {
            let mut s = f.st.lock().unwrap();
            s.filters[0].persistent = false;
            s.filters[1].disabled = true;
            s.adapters[0].dns_v4 = "192.168.1.1".into();
        }
        let r = b.verify(&real()).await.unwrap();
        assert!(r.leaks.iter().any(|l| l.detail.contains("not persistent")));
        assert!(r.leaks.iter().any(|l| l.detail.contains("disabled")));
        assert!(r.leaks.iter().any(|l| l.kind == LeakKind::Dns));
        assert!(!r.dns_ok);
    }

    #[tokio::test]
    async fn verify_flags_route_bypass_and_missing_routes_and_stale_tun_permit() {
        let (b, f, _d) = armed().await;
        {
            let mut s = f.st.lock().unwrap();
            s.routes.push(RouteInfo {
                dest: "0.0.0.0/1".parse().unwrap(),
                next_hop: Some("10.8.0.1".parse().unwrap()),
                if_luid: 100,
                if_index: 12,
                metric: 1,
            });
            s.routes
                .retain(|r| !(r.dest.to_string() == "128.0.0.0/1" && r.if_luid == 200));
        }
        let r = b.verify(&real()).await.unwrap();
        assert!(!r.routes_ok);
        assert!(r.leaks.iter().any(|l| l.kind == LeakKind::RouteBypass));
        // adapter re-created with another LUID: the permit no longer matches
        f.st.lock()
            .unwrap()
            .adapters
            .iter_mut()
            .find(|a| a.name == "cirquora0")
            .unwrap()
            .luid = 300;
        let r = b.verify(&real()).await.unwrap();
        assert_eq!(r.posture, Posture::Blocking);
        assert!(r.leaks.iter().any(|l| l.detail.contains("stale")));
    }

    #[tokio::test]
    async fn ipv6_route_policy_is_measured_not_blocked() {
        let (b, _f, _d) = backend();
        let c = real();
        b.arm_protection(&protection(false, Ipv6Policy::Route), &c)
            .await
            .unwrap();
        let r = b.verify(&c).await.unwrap();
        assert!(!r.ipv6_blocked);
        assert!(r.leaks.is_empty(), "{:?}", r.leaks);
    }

    // ---- dry-run: golden plans ------------------------------------------------------------------------

    #[tokio::test]
    async fn dry_run_touches_nothing_and_records_the_plan() {
        let f = Arc::new(FakeNative::new());
        let d = tempfile::tempdir().unwrap();
        let b = WindowsBackend::with_native(f.clone(), d.path());
        let ctx = OpCtx::dry_run();
        b.arm_protection(&protection(false, Ipv6Policy::Block), &ctx)
            .await
            .unwrap();
        b.prepare(&net(), &ctx).await.unwrap();
        b.unblock(&ctx).await.unwrap();
        b.block(&ctx).await.unwrap();
        b.teardown(&ctx).await.unwrap();
        b.disarm(&ctx).await.unwrap();
        let rep = b.restore(&ctx).await.unwrap();
        assert!(rep.dry_run);
        assert!(!b.verify(&ctx).await.unwrap().measured);
        assert!(!b.status(&ctx).await.unwrap().measured);
        let log = ctx.take_log();
        assert!(!log.is_empty());
        let s = f.st.lock().unwrap();
        assert_eq!(s.transactions, 0);
        assert!(!s.provider && s.filters.is_empty() && s.events.is_empty());
        assert_eq!(s.adapters.len(), 1);
        drop(s);
        assert!(
            std::fs::read_dir(d.path()).unwrap().next().is_none(),
            "no state written in dry-run"
        );
        // the order of the plan
        let joined = log.join("\n");
        let i = |needle: &str| {
            joined
                .find(needle)
                .unwrap_or_else(|| panic!("{needle} missing in\n{joined}"))
        };
        assert!(i("+ wfp transaction") < i("+ wintun create"));
        assert!(i("+ wintun create") < i("+ iphlp address add"));
        assert!(i("+ iphlp address add") < i("route add 203.0.113.7/32"));
        assert!(i("route add 203.0.113.7/32") < i("route add 0.0.0.0/1"));
        assert!(i("route add 0.0.0.0/1") < i("dns set-servers"));
    }

    #[tokio::test]
    async fn golden_dry_run_prepare() {
        let ctx = OpCtx::dry_run();
        let b = WindowsBackend::with_native(Arc::new(NoNative), r"C:\ProgramData\Cirquora\netd");
        b.prepare(&net(), &ctx).await.unwrap();
        let got = ctx.take_log().join("\n");
        let want = r#"+ wintun create cirquora0 'guid={0ACCDABE-ED1F-4952-B6C7-57B9DE304AE5}' tunnel-type=Cirquora mtu=1400
+ iphlp interface-metric cirquora0 5
+ iphlp address add 10.250.0.1/24 if=cirquora0
+ iphlp route add 203.0.113.7/32 via '<original-gateway>' 'if=<original-interface>' metric=1
+ iphlp route add 192.168.0.0/16 via '<original-gateway>' 'if=<original-interface>' metric=1
+ iphlp route add 0.0.0.0/1 on-link if=cirquora0 metric=1
+ iphlp route add 128.0.0.0/1 on-link if=cirquora0 metric=1
+ state save-dns-originals 'C:\ProgramData\Cirquora\netd'
+ iphlp dns set-servers 10.250.0.2 adapters=all-physical,cirquora0"#;
        assert_eq!(got, want);
    }

    #[tokio::test]
    async fn golden_dry_run_arm_script_is_one_transaction() {
        let ctx = OpCtx::dry_run();
        let b = WindowsBackend::with_native(Arc::new(NoNative), "x");
        b.arm_protection(&protection(false, Ipv6Policy::Block), &ctx)
            .await
            .unwrap();
        let log = ctx.take_log();
        assert_eq!(log.len(), 1, "one command = one transaction");
        let l = &log[0];
        assert!(l.starts_with("+ wfp transaction\n| provider ensure {3760630E-14DD-41E3-9B86-4490690DA083} persistent meta="));
        assert!(l.contains(
            "\n| sublayer ensure {3A723FD7-E9F8-4DA0-B53B-104BBD1E17C6} persistent weight=0xffff\n"
        ));
        assert!(l.contains("\n| filter delete-all provider="));
        assert!(l.contains("| filter add persistent block FWPM_LAYER_ALE_AUTH_CONNECT_V4 w0 cirquora:blockall:connect4:all"));
        assert!(
            !l.contains("cirquora:tun:"),
            "Blocking posture has no TUN permit"
        );
    }

    #[tokio::test]
    async fn dry_run_restore_command_order() {
        let ctx = OpCtx::dry_run();
        let b = WindowsBackend::with_native(Arc::new(NoNative), "x");
        b.restore(&ctx).await.unwrap();
        let log = ctx.take_log();
        let first: Vec<&str> = log.iter().map(|l| l.lines().next().unwrap()).collect();
        assert_eq!(first.len(), 5);
        assert!(first[3].starts_with("+ wfp transaction"));
    }

    #[tokio::test]
    async fn no_native_never_pretends() {
        let b = WindowsBackend::with_native(Arc::new(NoNative), "x");
        let c = real();
        assert!(matches!(
            b.capabilities(&c).await,
            Err(NetdError::Unsupported(_))
        ));
        assert!(b
            .arm_protection(&protection(false, Ipv6Policy::Block), &c)
            .await
            .is_err());
        assert!(b.verify(&c).await.is_err());
        assert!(b.status(&c).await.is_err());
    }

    #[test]
    fn gateway_selection() {
        let adapters = vec![
            AdapterInfo {
                name: "A".into(),
                guid: "a".into(),
                luid: 1,
                index: 1,
                up: true,
                addrs: vec![],
                dns_v4: "".into(),
                dns_v6: "".into(),
                if_metric_v4: 25,
                mtu: 1500,
            },
            AdapterInfo {
                name: "B".into(),
                guid: "b".into(),
                luid: 2,
                index: 2,
                up: true,
                addrs: vec![],
                dns_v4: "".into(),
                dns_v6: "".into(),
                if_metric_v4: 50,
                mtu: 1500,
            },
            AdapterInfo {
                name: "T".into(),
                guid: "t".into(),
                luid: 3,
                index: 3,
                up: true,
                addrs: vec![],
                dns_v4: "".into(),
                dns_v6: "".into(),
                if_metric_v4: 5,
                mtu: 1400,
            },
        ];
        let r = |l: u64, nh: &str, m: u32| RouteInfo {
            dest: "0.0.0.0/0".parse().unwrap(),
            next_hop: Some(nh.parse().unwrap()),
            if_luid: l,
            if_index: l as u32,
            metric: m,
        };
        let routes = vec![
            r(2, "10.0.0.1", 0),
            r(1, "192.168.1.1", 0),
            r(3, "10.250.0.9", 0),
        ];
        let g = pick_gateway(&routes, &adapters, Some(3), false).unwrap();
        assert_eq!(g.if_luid, 1, "lowest total metric, never the TUN");
        assert!(pick_gateway(&routes, &adapters, Some(3), true).is_none());
        assert!(pick_gateway(&[], &adapters, None, false).is_none());
    }
}
