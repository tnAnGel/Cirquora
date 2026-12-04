//! Bounded reverse map `ip -> name` fed by the answers our own DNS service gave (no fake IP pool).
//!
//! Why: an application resolves `example.com` through us, then connects to the answered IP. If the flow handler
//! asks Tor for the *name* instead of the IP, the exit resolves it itself (GeoDNS, CDN selection and SNI-less
//! IP sharing then behave as for a Tor Browser user, and the exit never sees an IP the application never asked
//! for). Trade-off, documented: several names can share one IP; the map keeps the most recent name, so an
//! application that connects to an IP learned earlier for another name may reach whatever the exit resolves
//! the newer name to. The map is bounded (capacity, TTL) and never grows without limit.

use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

struct Entry {
    name: String,
    expires: Instant,
    seq: u64,
}

struct Inner {
    map: HashMap<IpAddr, Entry>,
    by_seq: BTreeMap<u64, IpAddr>,
    next: u64,
}

pub struct NameMap {
    cap: usize,
    ttl: Duration,
    inner: Mutex<Inner>,
}

impl NameMap {
    pub fn new(capacity: usize, ttl: Duration) -> Self {
        Self {
            cap: capacity.max(1),
            ttl,
            inner: Mutex::new(Inner {
                map: HashMap::new(),
                by_seq: BTreeMap::new(),
                next: 0,
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn len(&self) -> usize {
        self.lock().map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn clear(&self) {
        let mut g = self.lock();
        g.map.clear();
        g.by_seq.clear();
    }

    /// Remember that `ip` was answered for `name` (canonical, lower-case, no trailing dot).
    pub fn record(&self, ip: IpAddr, name: &str) {
        self.record_at(ip, name, Instant::now());
    }

    pub fn record_at(&self, ip: IpAddr, name: &str, now: Instant) {
        let mut g = self.lock();
        g.next += 1;
        let seq = g.next;
        if let Some(old) = g.map.insert(
            ip,
            Entry {
                name: name.to_string(),
                expires: now + self.ttl,
                seq,
            },
        ) {
            g.by_seq.remove(&old.seq);
        }
        g.by_seq.insert(seq, ip);
        while g.map.len() > self.cap {
            let Some((&oldest, &oip)) = g.by_seq.iter().next() else {
                break;
            };
            g.by_seq.remove(&oldest);
            g.map.remove(&oip);
        }
    }

    pub fn lookup(&self, ip: IpAddr) -> Option<String> {
        self.lookup_at(ip, Instant::now())
    }

    pub fn lookup_at(&self, ip: IpAddr, now: Instant) -> Option<String> {
        let mut g = self.lock();
        match g.map.get(&ip) {
            Some(e) if e.expires > now => Some(e.name.clone()),
            Some(_) => {
                if let Some(e) = g.map.remove(&ip) {
                    g.by_seq.remove(&e.seq);
                }
                None
            }
            None => None,
        }
    }
}

/// Skip one (possibly compressed) name starting at `p`; returns the offset after it.
fn skip_name(b: &[u8], mut p: usize) -> Option<usize> {
    loop {
        let l = *b.get(p)?;
        if l == 0 {
            return Some(p + 1);
        }
        if l & 0xC0 == 0xC0 {
            b.get(p + 1)?;
            return Some(p + 2);
        }
        if l & 0xC0 != 0 {
            return None;
        }
        p += 1 + l as usize;
    }
}

/// A and AAAA records of a DNS response (class IN, RCODE 0). Never panics; malformed input yields what parsed
/// so far.
pub fn answer_addrs(resp: &[u8]) -> Vec<(IpAddr, u32)> {
    let mut out = vec![];
    if resp.len() < 12 || resp[2] & 0x80 == 0 || resp[3] & 0x0F != 0 {
        return out;
    }
    let qd = u16::from_be_bytes([resp[4], resp[5]]) as usize;
    let an = u16::from_be_bytes([resp[6], resp[7]]) as usize;
    let mut p = 12;
    for _ in 0..qd.min(16) {
        let Some(n) = skip_name(resp, p) else {
            return out;
        };
        p = n + 4;
    }
    for _ in 0..an.min(64) {
        let Some(n) = skip_name(resp, p) else {
            return out;
        };
        let Some(h) = resp.get(n..n + 10) else {
            return out;
        };
        let ty = u16::from_be_bytes([h[0], h[1]]);
        let class = u16::from_be_bytes([h[2], h[3]]);
        let ttl = u32::from_be_bytes([h[4], h[5], h[6], h[7]]);
        let rdlen = u16::from_be_bytes([h[8], h[9]]) as usize;
        let Some(rd) = resp.get(n + 10..n + 10 + rdlen) else {
            return out;
        };
        if class == 1 {
            match (ty, rd.len()) {
                (1, 4) => out.push((IpAddr::from([rd[0], rd[1], rd[2], rd[3]]), ttl)),
                (28, 16) => {
                    let mut a = [0u8; 16];
                    a.copy_from_slice(rd);
                    out.push((IpAddr::from(a), ttl));
                }
                _ => {}
            }
        }
        p = n + 10 + rdlen;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn records_looks_up_and_expires() {
        let m = NameMap::new(8, Duration::from_secs(10));
        let t0 = Instant::now();
        m.record_at(ip("1.2.3.4"), "a.example", t0);
        assert_eq!(m.lookup_at(ip("1.2.3.4"), t0).as_deref(), Some("a.example"));
        assert_eq!(
            m.lookup_at(ip("1.2.3.4"), t0 + Duration::from_secs(9))
                .as_deref(),
            Some("a.example")
        );
        assert!(m
            .lookup_at(ip("1.2.3.4"), t0 + Duration::from_secs(11))
            .is_none());
        assert_eq!(m.len(), 0, "expired entry removed on lookup");
    }

    #[test]
    fn newest_name_wins_and_capacity_is_bounded() {
        let m = NameMap::new(3, Duration::from_secs(100));
        let t = Instant::now();
        m.record_at(ip("1.1.1.1"), "old", t);
        m.record_at(ip("1.1.1.1"), "new", t);
        assert_eq!(m.lookup_at(ip("1.1.1.1"), t).as_deref(), Some("new"));
        assert_eq!(m.len(), 1);
        for i in 0..100u8 {
            m.record_at(ip(&format!("9.9.9.{i}")), "x", t);
            assert!(m.len() <= 3);
        }
        assert!(m.lookup_at(ip("9.9.9.99"), t).is_some(), "newest stays");
        assert!(m.lookup_at(ip("9.9.9.0"), t).is_none(), "oldest evicted");
    }

    fn response(answers: &[(u16, &[u8])]) -> Vec<u8> {
        let mut m = vec![
            0x12,
            0x34,
            0x81,
            0x80,
            0,
            1,
            0,
            answers.len() as u8,
            0,
            0,
            0,
            0,
        ];
        m.extend_from_slice(&[3, b'a', b'b', b'c', 0, 0, 1, 0, 1]);
        for (ty, rd) in answers {
            m.extend_from_slice(&[0xC0, 12]);
            m.extend_from_slice(&ty.to_be_bytes());
            m.extend_from_slice(&[0, 1, 0, 0, 1, 0x2c]);
            m.extend_from_slice(&(rd.len() as u16).to_be_bytes());
            m.extend_from_slice(rd);
        }
        m
    }

    #[test]
    fn parses_a_and_aaaa_skips_others() {
        let v6 = [0x20, 1, 0xd, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
        let r = response(&[(5, b"\x01x\x00"), (1, &[9, 8, 7, 6]), (28, &v6)]);
        let got = answer_addrs(&r);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0], (ip("9.8.7.6"), 300));
        assert_eq!(got[1].0, ip("2001:db8::1"));
    }

    #[test]
    fn garbage_and_errors_never_panic() {
        assert!(answer_addrs(&[]).is_empty());
        assert!(answer_addrs(&[0; 11]).is_empty());
        let mut r = response(&[(1, &[1, 2, 3, 4])]);
        r[3] |= 3; // NXDOMAIN
        assert!(answer_addrs(&r).is_empty());
        let r = response(&[(1, &[1, 2, 3, 4])]);
        for cut in 0..r.len() {
            let _ = answer_addrs(&r[..cut]);
        }
        let mut seed = 0x9e3779b97f4a7c15u64;
        for _ in 0..2000 {
            let mut b = r.clone();
            for _ in 0..4 {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let i = (seed >> 33) as usize % b.len();
                b[i] = (seed >> 20) as u8;
            }
            let _ = answer_addrs(&b);
        }
    }
}
