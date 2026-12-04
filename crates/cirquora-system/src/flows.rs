//! Data-path glue: the stack's `FlowHandler` (TCP flow -> lane -> Tor stream) and the shared gate.

use async_trait::async_trait;
use cirquora_core::{CirquoraError, Result};
use cirquora_dns::is_private_ip;
use cirquora_engine::{BoxStream, TargetAddr};
use cirquora_lanes::{FlowKey, LanePool};
use cirquora_tunstack::{FlowHandler, TcpFlowInfo};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use crate::names::NameMap;

/// The lane pool currently serving flows. Swapped atomically for live lane-count changes (make before break).
#[derive(Default)]
pub struct PoolSlot {
    cur: RwLock<Option<Arc<LanePool>>>,
}

impl PoolSlot {
    pub fn get(&self) -> Option<Arc<LanePool>> {
        self.cur.read().unwrap_or_else(|p| p.into_inner()).clone()
    }
    pub fn set(&self, p: Option<Arc<LanePool>>) -> Option<Arc<LanePool>> {
        std::mem::replace(&mut *self.cur.write().unwrap_or_else(|p| p.into_inner()), p)
    }
}

/// "May flows be carried?" Closed whenever Tor is unusable (closed BEFORE the helper is asked to block) and
/// whenever the tunnel is not permitted. Flows arriving while closed are refused (RST), never forwarded.
#[derive(Default)]
pub struct Gate(AtomicBool);

impl Gate {
    pub fn is_open(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
    pub fn open(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn close(&self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

#[derive(Default)]
pub struct FlowCounters {
    pub accepted: AtomicU64,
    pub refused_gate: AtomicU64,
    pub refused_lan: AtomicU64,
    pub refused_no_lane: AtomicU64,
    pub by_name: AtomicU64,
    pub by_ip: AtomicU64,
    pub connect_errors: AtomicU64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlowStats {
    pub accepted: u64,
    pub refused_gate: u64,
    pub refused_lan: u64,
    pub refused_no_lane: u64,
    pub by_name: u64,
    pub by_ip: u64,
    pub connect_errors: u64,
}

impl FlowCounters {
    pub fn snapshot(&self) -> FlowStats {
        let g = |a: &AtomicU64| a.load(Ordering::Relaxed);
        FlowStats {
            accepted: g(&self.accepted),
            refused_gate: g(&self.refused_gate),
            refused_lan: g(&self.refused_lan),
            refused_no_lane: g(&self.refused_no_lane),
            by_name: g(&self.by_name),
            by_ip: g(&self.by_ip),
            connect_errors: g(&self.connect_errors),
        }
    }
}

pub struct SystemFlowHandler {
    pub(crate) slot: Arc<PoolSlot>,
    pub(crate) gate: Arc<Gate>,
    pub(crate) names: Arc<NameMap>,
    pub(crate) counters: Arc<FlowCounters>,
}

fn bump(c: &AtomicU64) {
    c.fetch_add(1, Ordering::Relaxed);
}

#[async_trait]
impl FlowHandler for SystemFlowHandler {
    async fn on_tcp(&self, flow: TcpFlowInfo) -> Result<BoxStream> {
        if !self.gate.is_open() {
            bump(&self.counters.refused_gate);
            return Err(CirquoraError::Engine(
                "tunnel is closed (Tor not usable): flow refused".into(),
            ));
        }
        let ip = flow.dst.ip();
        // Private, loopback, link-local, multicast destinations never go to a Tor exit (exits refuse them and
        // sending them would be a fingerprint). LAN traffic is exempted by the firewall/routes, not carried here.
        if is_private_ip(ip) {
            bump(&self.counters.refused_lan);
            return Err(CirquoraError::Engine(
                "destination is a local/private address: not carried through Tor".into(),
            ));
        }
        let port = flow.dst.port();
        let (host, target) = match self.names.lookup(ip) {
            Some(n) => {
                bump(&self.counters.by_name);
                (n.clone(), TargetAddr::Domain(n, port))
            }
            None => {
                bump(&self.counters.by_ip);
                (ip.to_string(), TargetAddr::Ip(flow.dst))
            }
        };
        let Some(pool) = self.slot.get() else {
            bump(&self.counters.refused_no_lane);
            return Err(CirquoraError::Engine("lanes are not running".into()));
        };
        let lane = match pool.pick(&FlowKey::new(host, port)) {
            Ok(l) => l,
            Err(_) => {
                bump(&self.counters.refused_no_lane);
                return Err(CirquoraError::Engine("no live Tor lane".into()));
            }
        };
        match lane.connect(&target).await {
            Ok(s) => {
                bump(&self.counters.accepted);
                Ok(s)
            }
            Err(e) => {
                bump(&self.counters.connect_errors);
                Err(e)
            }
        }
    }
}
