#![allow(dead_code)]
use cirquora_core::GeoPolicy;
use cirquora_dns::{BlockedQuery, DnsConfig, DnsService, FixedIsolation};
use cirquora_engine::{IsolationKey, MockBehavior, MockEngine, StreamOptions, TorEngine};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

pub fn opts(key: &str) -> StreamOptions {
    StreamOptions {
        isolation: IsolationKey(key.into()),
        geo: GeoPolicy::default(),
    }
}

pub fn wire_name(name: &str) -> Vec<u8> {
    let mut v = vec![];
    if !name.is_empty() && name != "." {
        for l in name.trim_end_matches('.').split('.') {
            v.push(l.len() as u8);
            v.extend_from_slice(l.as_bytes());
        }
    }
    v.push(0);
    v
}

pub struct Q {
    pub id: u16,
    pub name: String,
    pub qtype: u16,
    pub qclass: u16,
    pub flags: u16,
    /// (udp size, version, do-bit)
    pub edns: Option<(u16, u8, bool)>,
}
impl Q {
    pub fn new(name: &str, qtype: u16) -> Self {
        Q {
            id: 0x1234,
            name: name.into(),
            qtype,
            qclass: 1,
            flags: 0x0100,
            edns: None,
        }
    }
    pub fn edns(mut self, size: u16) -> Self {
        self.edns = Some((size, 0, false));
        self
    }
    pub fn bytes(&self) -> Vec<u8> {
        let mut v = vec![];
        v.extend(self.id.to_be_bytes());
        v.extend(self.flags.to_be_bytes());
        v.extend([0, 1, 0, 0, 0, 0, 0, u8::from(self.edns.is_some())]);
        v.extend(wire_name(&self.name));
        v.extend(self.qtype.to_be_bytes());
        v.extend(self.qclass.to_be_bytes());
        if let Some((size, ver, d)) = self.edns {
            v.push(0);
            v.extend(41u16.to_be_bytes());
            v.extend(size.to_be_bytes());
            v.extend([0, ver, if d { 0x80 } else { 0 }, 0]);
            v.extend([0, 0]);
        }
        v
    }
}

pub struct Env {
    pub engine: Arc<MockEngine>,
    pub dns: DnsService,
    pub blocked: Arc<Mutex<Vec<BlockedQuery>>>,
}

pub async fn env_with(tweak: impl FnOnce(&mut DnsConfig)) -> Env {
    let engine = MockEngine::new(MockBehavior::default());
    engine.start().await.unwrap();
    let blocked = Arc::new(Mutex::new(vec![]));
    let b2 = blocked.clone();
    let mut cfg = DnsConfig::new(Arc::new(FixedIsolation(opts("lane-1"))));
    cfg.blocked_hook = Some(Arc::new(move |q| b2.lock().unwrap().push(q.clone())));
    tweak(&mut cfg);
    let dns = DnsService::new(engine.clone() as Arc<dyn TorEngine>, cfg).unwrap();
    Env {
        engine,
        dns,
        blocked,
    }
}
pub async fn env() -> Env {
    env_with(|_| {}).await
}

pub fn ip(s: &str) -> IpAddr {
    s.parse().unwrap()
}

/// Header fields: (id, flags, qd, an, ns, ar)
pub fn header(b: &[u8]) -> (u16, u16, u16, u16, u16, u16) {
    let g = |i: usize| u16::from_be_bytes([b[i], b[i + 1]]);
    (g(0), g(2), g(4), g(6), g(8), g(10))
}
pub fn rcode(b: &[u8]) -> u16 {
    header(b).1 & 0xF
}

/// Parse with the independent `simple-dns` parser and return (rcode, A/AAAA/PTR answers, ttls).
pub fn oracle(b: &[u8]) -> simple_dns::Packet<'_> {
    simple_dns::Packet::parse(b).expect("response must be well-formed (independent parser)")
}
pub fn answer_ips(b: &[u8]) -> Vec<(IpAddr, u32)> {
    use simple_dns::rdata::RData;
    oracle(b)
        .answers
        .iter()
        .filter_map(|r| match &r.rdata {
            RData::A(a) => Some((IpAddr::from(a.address.to_be_bytes()), r.ttl)),
            RData::AAAA(a) => Some((IpAddr::from(a.address.to_be_bytes()), r.ttl)),
            _ => None,
        })
        .collect()
}
