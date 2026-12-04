//! Relay endpoints of a C Tor client (system-mode kill switch input).
//!
//! C Tor offers no pre-dial hook: it picks and dials guards, fallbacks and directory caches
//! itself, and a control-port event (`ORCONN LAUNCHED`, `GUARD`) arrives only when the connect is
//! already under way. A superset policy does not work either: measured live (fresh state, public
//! network) tor dials random non-guard directory caches (`V2Dir` only) while bootstrapping, and the
//! guard superset alone is already ~5300 relays, above the helper's 2048-relay plan limit. So the
//! list is a bounded *best-effort* set and `complete` is ALWAYS `false`:
//!
//! * hard-coded bootstrap sources (authority DirPorts, fallback ORPorts; `data/bootstrap_dirs.txt`)
//! * Authority-flagged relays and the sampled guards (`GETINFO entry-guards`) resolved through
//!   `ns/all`, refreshed on `NEWCONSENSUS` / `GUARD`
//! * every relay tor reports in an `ORCONN` event (bounded LRU of the most recent ones): they stay
//!   permitted while their connections live, so an existing channel is not cut
//!
//! The caller must not rely on this list alone; process identity is the primary rule. See
//! `docs/relay-allowlist.md`.

use crate::control::ControlConn;
use crate::proto::Event;
use cirquora_core::{CirquoraError, Result};
use cirquora_engine::RelayRegistry;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;

const BOOTSTRAP_DIRS: &str = include_str!("../data/bootstrap_dirs.txt");

/// Authority DirPorts and fallback-cache ORPorts a client may contact without a consensus.
pub fn bootstrap_endpoints() -> Vec<SocketAddr> {
    parse_endpoint_list(BOOTSTRAP_DIRS)
}

/// One `ip:port` per line; `#` comments and blank lines ignored; invalid lines skipped.
pub fn parse_endpoint_list(text: &str) -> Vec<SocketAddr> {
    let mut v: Vec<SocketAddr> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.parse().ok())
        .collect();
    v.sort();
    v.dedup();
    v
}

/// A router status entry as far as the allow-list needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NsEntry {
    /// Identity fingerprint, upper-case hex (decoded from the base64 of the `r` line).
    pub fingerprint: String,
    pub ip: IpAddr,
    pub orport: u16,
    pub flags: Vec<String>,
}

impl NsEntry {
    fn has(&self, f: &str) -> bool {
        self.flags.iter().any(|x| x == f)
    }
    pub fn endpoint(&self) -> Option<SocketAddr> {
        (self.orport != 0 && self.ip.is_ipv4()).then(|| SocketAddr::new(self.ip, self.orport))
    }
}

/// Decode unpadded/padded standard base64 (identity digests in `r` lines are 27 chars = 20 bytes).
fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.trim_end_matches('=').bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

fn hex_upper(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect()
}

/// Parse the `ns/all` data block: `r nick id digest date time IP orport dirport` + `s flags`.
/// Entries with an unparseable address or identity are skipped.
pub fn parse_ns_entries(text: &str) -> Vec<NsEntry> {
    let mut out: Vec<NsEntry> = Vec::new();
    let mut cur: Option<NsEntry> = None;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("r ") {
            if let Some(c) = cur.take() {
                out.push(c);
            }
            let f: Vec<&str> = rest.split_whitespace().collect();
            cur = (|| {
                let id = b64_decode(f.get(1)?)?;
                if id.len() != 20 {
                    return None;
                }
                Some(NsEntry {
                    fingerprint: hex_upper(&id),
                    ip: f.get(5)?.parse().ok()?,
                    orport: f.get(6)?.parse().ok()?,
                    flags: Vec::new(),
                })
            })();
        } else if let Some(rest) = line.strip_prefix("s ") {
            if let Some(c) = cur.as_mut() {
                c.flags = rest.split_whitespace().map(str::to_string).collect();
            }
        }
    }
    if let Some(c) = cur {
        out.push(c);
    }
    out
}

/// Fingerprints named by `GETINFO entry-guards` (`$FP~nick status` / `$FP status` lines).
pub fn parse_entry_guards(text: &str) -> Vec<String> {
    let mut v: Vec<String> = text
        .lines()
        .filter_map(|l| {
            let t = l.trim().strip_prefix('$')?;
            let fp = t.split(['~', '=', ' ']).next()?;
            (fp.len() == 40 && fp.bytes().all(|c| c.is_ascii_hexdigit()))
                .then(|| fp.to_ascii_uppercase())
        })
        .collect();
    v.sort();
    v.dedup();
    v
}

/// Bootstrap sources + Authority-flagged relays + sampled guards (`entry_guards` are fingerprints)
/// resolved through the consensus.
pub fn narrow_set(entries: &[NsEntry], entry_guards: &[String]) -> Vec<SocketAddr> {
    let by_fp: HashMap<&str, &NsEntry> = entries
        .iter()
        .map(|e| (e.fingerprint.as_str(), e))
        .collect();
    let mut v: Vec<SocketAddr> = entries
        .iter()
        .filter(|e| e.has("Running") && e.has("Authority"))
        .filter_map(NsEntry::endpoint)
        .collect();
    v.extend(
        entry_guards
            .iter()
            .filter_map(|fp| by_fp.get(fp.as_str()))
            .filter_map(|e| e.endpoint()),
    );
    v.extend(bootstrap_endpoints());
    v.sort();
    v.dedup();
    v
}

/// Target of an `ORCONN` event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OrTarget {
    Addr(SocketAddr),
    Fingerprint(String),
}

/// `ORCONN` event body: `<ServerID|ip:port> <status> [KEY=VALUE ...]`. Only statuses that mean a
/// connection exists or is being made are returned (not `CLOSED`/`FAILED`).
pub fn parse_orconn(rest: &str) -> Option<OrTarget> {
    let mut it = rest.split_whitespace();
    let target = it.next()?;
    let status = it.next()?;
    if !matches!(status, "NEW" | "LAUNCHED" | "CONNECTED") {
        return None;
    }
    if let Some(t) = target.strip_prefix('$') {
        let fp = t.split(['~', '=']).next()?;
        return (fp.len() == 40 && fp.bytes().all(|c| c.is_ascii_hexdigit()))
            .then(|| OrTarget::Fingerprint(fp.to_ascii_uppercase()));
    }
    target.parse().ok().map(OrTarget::Addr)
}

/// Upper bound of remembered `ORCONN` relays.
pub const MAX_RECENT: usize = 256;

/// What the tracker knows; turns into the published set.
#[derive(Default)]
pub struct TrackerState {
    base: Vec<SocketAddr>,
    by_fp: HashMap<String, SocketAddr>,
    recent: Vec<SocketAddr>, // oldest first, bounded
    /// Fingerprints seen in `ORCONN` before the consensus could resolve them (bounded).
    pending: Vec<String>,
}

impl TrackerState {
    pub fn new() -> Self {
        Self {
            base: bootstrap_endpoints(),
            ..Default::default()
        }
    }

    pub fn set_consensus(&mut self, entries: &[NsEntry], entry_guards: &[String]) {
        self.base = narrow_set(entries, entry_guards);
        self.by_fp = entries
            .iter()
            .filter_map(|e| e.endpoint().map(|a| (e.fingerprint.clone(), a)))
            .collect();
        for fp in std::mem::take(&mut self.pending) {
            self.note_orconn(OrTarget::Fingerprint(fp));
        }
    }

    /// Returns whether the recent list changed.
    pub fn note_orconn(&mut self, t: OrTarget) -> bool {
        let addr = match t {
            OrTarget::Addr(a) => a,
            OrTarget::Fingerprint(fp) => match self.by_fp.get(&fp) {
                Some(a) => *a,
                None => {
                    // no consensus yet (or a relay it does not list): remember, resolve later
                    if self.pending.len() < MAX_RECENT && !self.pending.contains(&fp) {
                        self.pending.push(fp);
                    }
                    return false;
                }
            },
        };
        if !addr.is_ipv4() {
            return false;
        }
        if let Some(i) = self.recent.iter().position(|a| *a == addr) {
            if i + 1 == self.recent.len() {
                return false;
            }
            self.recent.remove(i);
        } else if self.recent.len() >= MAX_RECENT {
            self.recent.remove(0);
        }
        self.recent.push(addr);
        true
    }

    pub fn publish(&self, reg: &RelayRegistry) {
        // never complete: see the module docs
        reg.replace(self.base.iter().chain(&self.recent).copied(), false);
    }
}

/// Re-read the consensus once. Errors (no consensus yet) leave the state untouched.
async fn refresh_once(ctl: &ControlConn, st: &mut TrackerState) -> Result<()> {
    let ns = ctl.getinfo_one("ns/all").await?;
    let entries = parse_ns_entries(&ns);
    if entries.is_empty() {
        return Err(CirquoraError::Engine(
            "ns/all carried no usable router entries".into(),
        ));
    }
    // Sampled guards; a failure only narrows the set.
    let eg = ctl
        .getinfo_one("entry-guards")
        .await
        .map(|t| parse_entry_guards(&t))
        .unwrap_or_default();
    st.set_consensus(&entries, &eg);
    // Connections that exist right now (events may have been missed or arrived before the
    // consensus could resolve them).
    if let Ok(t) = ctl.getinfo_one("orconn-status").await {
        for l in t.lines() {
            if let Some(t) = parse_orconn(l.trim()) {
                st.note_orconn(t);
            }
        }
    }
    Ok(())
}

/// Keep the registry current: poll quickly until the first consensus is readable, then refresh
/// on `NEWCONSENSUS`/`GUARD` events (coalesced) and on a slow timer; `ORCONN` events add the
/// relays tor actually connects to. Ends when the control connection is gone.
pub async fn track(
    ctl: Arc<ControlConn>,
    reg: Arc<RelayRegistry>,
    mut events: mpsc::UnboundedReceiver<Event>,
    interval: Duration,
) {
    const BOOT_POLL: Duration = Duration::from_secs(2);
    const COALESCE: Duration = Duration::from_millis(200);
    let mut st = TrackerState::new();
    st.publish(&reg);
    let mut have = false;
    let mut next = Instant::now();
    loop {
        let mut refresh = false;
        tokio::select! {
            _ = tokio::time::sleep_until(next) => refresh = true,
            ev = events.recv() => match ev {
                None => return,
                Some(e) if e.kind == "NEWCONSENSUS" || e.kind == "GUARD" => {
                    // coalesce a burst (several GUARD lines, consensus + guard update)
                    tokio::time::sleep(COALESCE).await;
                    let mut orconn = vec![];
                    while let Ok(x) = events.try_recv() {
                        if x.kind == "ORCONN" {
                            orconn.push(x.rest);
                        }
                    }
                    for r in orconn {
                        if let Some(t) = parse_orconn(&r) {
                            st.note_orconn(t);
                        }
                    }
                    refresh = true;
                }
                Some(e) if e.kind == "ORCONN" => {
                    if parse_orconn(&e.rest).is_some_and(|t| st.note_orconn(t)) {
                        st.publish(&reg);
                    }
                }
                Some(_) => {}
            },
        }
        if refresh {
            match refresh_once(&ctl, &mut st).await {
                Ok(()) => have = true,
                Err(e) => tracing::debug!("relay set refresh: {e}"),
            }
            st.publish(&reg);
            next = Instant::now() + if have { interval } else { BOOT_POLL };
        }
        if ctl.is_closed() {
            reg.set_complete(false);
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// base64 of 20 bytes of `n`
    fn id(n: u8) -> String {
        let bytes = [n; 20];
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut s = String::new();
        for c in bytes.chunks(3) {
            let b = [c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)];
            let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
            for i in 0..4 {
                s.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            }
        }
        s.truncate(27);
        s
    }

    fn ns() -> String {
        format!(
            "r guardA {} d 2026-12-01 10:00:00 203.0.113.10 9001 0\ns Fast Guard Running Stable V2Dir Valid\n\
             r middleB {} d 2026-12-01 10:00:00 203.0.113.11 9001 0\ns Fast Running Stable V2Dir Valid\n\
             r exitC {} d 2026-12-01 10:00:00 203.0.113.12 443 0\ns Exit Fast Running Valid\np accept 80,443\n\
             r downD {} d 2026-12-01 10:00:00 203.0.113.13 9001 0\ns Guard Valid\n\
             r v6E {} d 2026-12-01 10:00:00 2001:db8::5 9001 0\ns Guard Running Valid\n\
             r authF {} d 2026-12-01 10:00:00 203.0.113.14 443 80\ns Authority Running V2Dir Valid\n\
             r flagLost {} d 2026-12-01 10:00:00 203.0.113.15 9001 0\ns Running Valid\n\
             r bad !!!! d 2026-12-01 10:00:00 203.0.113.16 9001 0\ns Guard Running\n",
            id(1),
            id(2),
            id(3),
            id(4),
            id(5),
            id(6),
            id(7)
        )
    }

    #[test]
    fn bootstrap_list_is_embedded_and_sane() {
        let b = bootstrap_endpoints();
        assert!(b.len() > 150 && b.len() < 600, "{}", b.len());
        assert!(b.iter().all(|a| a.is_ipv4() && a.port() != 0));
        // authorities present
        assert!(b.contains(&"128.31.0.39:9231".parse().unwrap()));
    }

    #[test]
    fn endpoint_list_parser_skips_noise() {
        let v = parse_endpoint_list(
            "# c\n\n1.2.3.4:5\n1.2.3.4:5\nnope\n9.9.9.9:443 \n[2001:db8::1]:9001\n",
        );
        assert_eq!(v.len(), 3);
    }

    #[test]
    fn base64_identity_decodes_to_hex_fingerprint() {
        let e = parse_ns_entries(&ns());
        assert_eq!(e[0].fingerprint, "01".repeat(20));
        assert_eq!(e[1].fingerprint, "02".repeat(20));
        assert!(b64_decode("A*").is_none());
    }

    #[test]
    fn ns_parser_skips_bad_entries_and_keeps_flags() {
        let e = parse_ns_entries(&ns());
        assert_eq!(e.len(), 7, "the entry with an invalid identity is skipped");
        assert_eq!(
            e[0].flags,
            ["Fast", "Guard", "Running", "Stable", "V2Dir", "Valid"]
        );
        assert_eq!(e[0].endpoint(), Some("203.0.113.10:9001".parse().unwrap()));
        assert_eq!(
            e[4].endpoint(),
            None,
            "IPv6 relays are not listed (ClientUseIPv6 0)"
        );
    }

    #[test]
    fn narrow_set_has_authorities_bootstrap_and_sampled_guards_only() {
        let e = parse_ns_entries(&ns());
        let s = narrow_set(&e, &[]);
        let a = |x: &str| x.parse::<SocketAddr>().unwrap();
        assert!(s.contains(&a("203.0.113.14:443"))); // Authority flag
        assert!(
            s.contains(&a("128.31.0.39:9231")),
            "bootstrap sources always included"
        );
        // guards that are not sampled are NOT listed (they would be thousands)
        for not in [
            "203.0.113.10:9001",
            "203.0.113.11:9001",
            "203.0.113.12:443",
            "203.0.113.13:9001",
            "203.0.113.15:9001",
        ] {
            assert!(!s.contains(&a(not)), "{not}");
        }
    }

    #[test]
    fn sampled_entry_guards_are_added_even_without_the_guard_flag() {
        let eg = format!(
            "${}~flagLost up\n${} unusable\n$ZZ bad\nnoise\n",
            "07".repeat(20),
            "99".repeat(20)
        );
        let g = parse_entry_guards(&eg);
        assert_eq!(g, vec!["07".repeat(20), "99".repeat(20)]);
        let s = narrow_set(&parse_ns_entries(&ns()), &g);
        assert!(s.contains(&"203.0.113.15:9001".parse().unwrap()));
        // unknown fingerprint: nothing to add
        assert!(!s.iter().any(|a| a.ip().to_string() == "0.0.0.0"));
    }

    #[test]
    fn orconn_targets_parse() {
        let fp = "AB".repeat(20);
        assert_eq!(
            parse_orconn(&format!("${fp}~nick CONNECTED")),
            Some(OrTarget::Fingerprint(fp.clone()))
        );
        assert_eq!(
            parse_orconn(&format!("${fp} LAUNCHED")),
            Some(OrTarget::Fingerprint(fp.clone()))
        );
        assert_eq!(
            parse_orconn("203.0.113.9:9001 LAUNCHED ID=5"),
            Some(OrTarget::Addr("203.0.113.9:9001".parse().unwrap()))
        );
        assert_eq!(parse_orconn(&format!("${fp} CLOSED REASON=DONE")), None);
        assert_eq!(parse_orconn(&format!("${fp} FAILED")), None);
        assert_eq!(parse_orconn("nick CONNECTED"), None);
        assert_eq!(parse_orconn("$XY~n CONNECTED"), None);
        assert_eq!(parse_orconn(""), None);
    }

    #[test]
    fn tracker_state_publishes_base_plus_bounded_recent_and_never_complete() {
        let reg = RelayRegistry::new(cirquora_engine::MAX_RELAY_ENDPOINTS);
        let mut st = TrackerState::new();
        st.publish(&reg);
        let base = reg.len();
        assert!(base > 150);
        assert!(!reg.snapshot().complete);
        st.set_consensus(&parse_ns_entries(&ns()), &[]);
        // fingerprint targets resolve through the consensus; unknown ones are ignored
        assert!(st.note_orconn(OrTarget::Fingerprint("02".repeat(20))));
        assert!(!st.note_orconn(OrTarget::Fingerprint("EE".repeat(20))));
        assert!(
            !st.note_orconn(OrTarget::Fingerprint("02".repeat(20))),
            "repeat of the newest"
        );
        st.publish(&reg);
        assert!(reg
            .snapshot()
            .endpoints
            .contains(&"203.0.113.11:9001".parse().unwrap()));
        // bound
        for i in 0..(MAX_RECENT as u32 + 50) {
            let o = i.to_be_bytes();
            st.note_orconn(OrTarget::Addr(SocketAddr::from((
                [100, o[1], o[2], o[3]],
                9001,
            ))));
        }
        assert_eq!(st.recent.len(), MAX_RECENT);
        st.publish(&reg);
        assert!(!reg.snapshot().complete);
        assert!(reg.len() <= base.max(300) + MAX_RECENT + 20);
        // a fingerprint seen before any consensus is resolved when the consensus arrives
        let mut st = TrackerState::new();
        assert!(!st.note_orconn(OrTarget::Fingerprint("02".repeat(20))));
        st.set_consensus(&parse_ns_entries(&ns()), &[]);
        assert_eq!(
            st.recent,
            vec!["203.0.113.11:9001".parse::<SocketAddr>().unwrap()]
        );
        // IPv6 relays are not tracked
        assert!(!st.note_orconn(OrTarget::Addr("[2001:db8::1]:9001".parse().unwrap())));
    }
}
