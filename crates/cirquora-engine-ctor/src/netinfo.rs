//! Parsers for network information from the control port (consensus, circuits, streams) and the
//! translation of a [`GeoPolicy`] into Tor options.

use crate::proto::{kv, tokenize};
use cirquora_core::{CirquoraError, CountryCode, GeoPolicy, Result};
use std::net::{IpAddr, SocketAddr};

/// One router status entry from `GETINFO ns/all`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NsRelay {
    pub ip: IpAddr,
    pub flags: Vec<String>,
    /// `p` exit-policy summary, when present.
    pub policy: Option<String>,
}

impl NsRelay {
    pub fn has_flag(&self, f: &str) -> bool {
        self.flags.iter().any(|x| x == f)
    }
    /// Usable as an exit: Exit+Running+Valid, not BadExit, and the policy summary (if any)
    /// does not reject everything.
    pub fn is_usable_exit(&self) -> bool {
        self.has_flag("Exit")
            && self.has_flag("Running")
            && self.has_flag("Valid")
            && !self.has_flag("BadExit")
            && self.policy.as_deref().map(str::trim) != Some("reject 1-65535")
    }
}

/// Parse the `ns/all` data block.
pub fn parse_ns(text: &str) -> Vec<NsRelay> {
    let mut out: Vec<NsRelay> = Vec::new();
    let mut cur: Option<NsRelay> = None;
    for line in text.lines() {
        let mut it = line.splitn(2, ' ');
        match (it.next(), it.next()) {
            (Some("r"), Some(rest)) => {
                if let Some(c) = cur.take() {
                    out.push(c);
                }
                // r nick identity digest date time IP orport dirport
                let f: Vec<&str> = rest.split_whitespace().collect();
                cur = f
                    .get(5)
                    .and_then(|ip| ip.parse::<IpAddr>().ok())
                    .map(|ip| NsRelay {
                        ip,
                        flags: Vec::new(),
                        policy: None,
                    });
            }
            (Some("s"), Some(rest)) => {
                if let Some(c) = cur.as_mut() {
                    c.flags = rest.split_whitespace().map(str::to_string).collect();
                }
            }
            (Some("p"), Some(rest)) => {
                if let Some(c) = cur.as_mut() {
                    c.policy = Some(rest.to_string());
                }
            }
            _ => {}
        }
    }
    if let Some(c) = cur {
        out.push(c);
    }
    out
}

/// IPv4 addresses of usable exits (IPv4 only: `ip-to-country/<v4>` is the common case; v6-only
/// relays are not counted, documented limit).
pub fn exit_ips(relays: &[NsRelay]) -> Vec<IpAddr> {
    let mut v: Vec<IpAddr> = relays
        .iter()
        .filter(|r| r.is_usable_exit() && r.ip.is_ipv4())
        .map(|r| r.ip)
        .collect();
    v.sort();
    v.dedup();
    v
}

/// Relay counts of a consensus: `(all relays, usable exits)`. Pure; fed by `parse_ns`.
pub fn relay_counts(relays: &[NsRelay]) -> (u64, u64) {
    (
        relays.len() as u64,
        relays.iter().filter(|r| r.is_usable_exit()).count() as u64,
    )
}

/// `ip-to-country` value (`de`, `??`, ...) -> country code.
pub fn parse_country(v: &str) -> Option<CountryCode> {
    let v = v.trim();
    if v == "??" || v.is_empty() {
        return None;
    }
    CountryCode::new(v)
}

/// First router line of `GETINFO ns/id/<fp>` -> its IP.
pub fn parse_ns_ip(text: &str) -> Option<IpAddr> {
    parse_ns(text).into_iter().next().map(|r| r.ip)
}

/// `GETINFO net/listeners/socks` value: `"127.0.0.1:9050" "[::1]:9050"` -> first loopback addr.
/// Non-loopback listeners are refused (we asked for 127.0.0.1; anything else is a surprise).
pub fn parse_listener(v: &str) -> Result<SocketAddr> {
    let toks = tokenize(v);
    for t in toks {
        if let Ok(a) = t.value.parse::<SocketAddr>() {
            if a.ip().is_loopback() {
                return Ok(a);
            }
        }
    }
    Err(CirquoraError::Engine(format!(
        "no loopback SOCKS listener reported by tor: {v:?}"
    )))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hop {
    pub fingerprint: String,
    pub nick: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Circuit {
    pub id: String,
    pub status: String,
    pub path: Vec<Hop>,
    pub reason: Option<String>,
}

fn parse_path(s: &str) -> Vec<Hop> {
    s.split(',')
        .filter_map(|h| {
            let h = h.strip_prefix('$')?;
            let (fp, nick) = match h.find(['~', '=']) {
                Some(i) => (&h[..i], Some(h[i + 1..].to_string())),
                None => (h, None),
            };
            if fp.len() == 40 && fp.chars().all(|c| c.is_ascii_hexdigit()) {
                Some(Hop {
                    fingerprint: fp.to_ascii_uppercase(),
                    nick,
                })
            } else {
                None
            }
        })
        .collect()
}

/// `ID STATUS [$FP~nick,...] KEY=VAL...` (CIRC event body or one `circuit-status` line).
pub fn parse_circuit(line: &str) -> Option<Circuit> {
    let t = tokenize(line);
    let id = t.first()?;
    let status = t.get(1)?;
    if id.key.is_some() || status.key.is_some() {
        return None;
    }
    let path = t
        .get(2)
        .filter(|x| x.key.is_none() && x.value.starts_with('$'))
        .map(|x| parse_path(&x.value))
        .unwrap_or_default();
    Some(Circuit {
        id: id.value.clone(),
        status: status.value.clone(),
        path,
        reason: kv(&t, "REASON").map(str::to_string),
    })
}

pub fn parse_circuit_status(text: &str) -> Vec<Circuit> {
    text.lines().filter_map(parse_circuit).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamEvent {
    pub id: String,
    pub status: String,
    pub circuit: String,
    pub target: String,
    pub username: Option<String>,
    pub password: Option<String>,
}

/// `STREAM` event body: `ID STATUS CIRC TARGET [KEY=VAL ...]`.
pub fn parse_stream(line: &str) -> Option<StreamEvent> {
    let t = tokenize(line);
    let pos: Vec<&str> = t
        .iter()
        .take_while(|x| x.key.is_none())
        .map(|x| x.value.as_str())
        .collect();
    if pos.len() < 4 {
        return None;
    }
    Some(StreamEvent {
        id: pos[0].to_string(),
        status: pos[1].to_string(),
        circuit: pos[2].to_string(),
        target: pos[3].to_string(),
        username: kv(&t, "SOCKS_USERNAME").map(str::to_string),
        password: kv(&t, "SOCKS_PASSWORD").map(str::to_string),
    })
}

/// IDs Tor hands out are decimal numbers; refuse anything else before putting it in a command.
pub fn valid_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 20 && s.chars().all(|c| c.is_ascii_digit())
}

pub fn valid_fingerprint(s: &str) -> bool {
    s.len() == 40 && s.chars().all(|c| c.is_ascii_hexdigit())
}

/// Does `country` satisfy `policy` for the purposes of post-build verification?
///
/// * unknown country + non-empty allow list: cannot be confirmed -> NOT acceptable (fail closed)
/// * unknown country + exclude-only: cannot be shown to be excluded -> acceptable
pub fn exit_satisfies(policy: &GeoPolicy, country: Option<&CountryCode>) -> bool {
    match country {
        Some(c) => policy.permits(c),
        None => policy.allow.is_empty(),
    }
}

/// Tor options that express `policy`: `(ExitNodes, ExcludeExitNodes, StrictNodes)` values;
/// `None` = reset to default (empty).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeoOptions {
    pub exit_nodes: Option<String>,
    pub exclude_exit_nodes: Option<String>,
    pub strict: bool,
}

fn node_set(v: &[CountryCode]) -> Option<String> {
    if v.is_empty() {
        return None;
    }
    let mut c: Vec<&str> = v.iter().map(|c| c.as_str()).collect();
    c.sort_unstable();
    c.dedup();
    // `CountryCode` guarantees two ASCII letters, so this cannot carry separators or quotes.
    Some(
        c.iter()
            .map(|c| format!("{{{}}}", c.to_ascii_lowercase()))
            .collect::<Vec<_>>()
            .join(","),
    )
}

pub fn geo_options(p: &GeoPolicy) -> GeoOptions {
    GeoOptions {
        exit_nodes: node_set(&p.allow),
        exclude_exit_nodes: node_set(&p.exclude),
        // StrictNodes is only meaningful (and only set) when something is restricted.
        strict: p.strict && !p.is_unrestricted(),
    }
}

impl GeoOptions {
    /// The atomic `SETCONF` command applying these options (unset keys are reset).
    pub fn setconf(&self) -> String {
        let mut s = String::from("SETCONF");
        match &self.exit_nodes {
            Some(v) => s.push_str(&format!(" ExitNodes=\"{v}\"")),
            None => s.push_str(" ExitNodes"),
        }
        match &self.exclude_exit_nodes {
            Some(v) => s.push_str(&format!(" ExcludeExitNodes=\"{v}\"")),
            None => s.push_str(" ExcludeExitNodes"),
        }
        s.push_str(if self.strict {
            " StrictNodes=1"
        } else {
            " StrictNodes=0"
        });
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cc(s: &str) -> CountryCode {
        CountryCode::new(s).unwrap()
    }

    const NS: &str = "\
r relayA AAAAAAAAAAAAAAAAAAAAAAAAAAA BBBBBBBBBBBBBBBBBBBBBBBBBBB 2026-01-01 00:00:00 192.0.2.1 9001 0
s Exit Fast Running Stable Valid
w Bandwidth=100
p accept 80,443
r relayB AAAAAAAAAAAAAAAAAAAAAAAAAAA BBBBBBBBBBBBBBBBBBBBBBBBBBB 2026-01-01 00:00:00 192.0.2.2 9001 0
s Exit BadExit Running Valid
p accept 80
r relayC AAAAAAAAAAAAAAAAAAAAAAAAAAA BBBBBBBBBBBBBBBBBBBBBBBBBBB 2026-01-01 00:00:00 192.0.2.3 9001 0
s Fast Running Valid
r relayD AAAAAAAAAAAAAAAAAAAAAAAAAAA BBBBBBBBBBBBBBBBBBBBBBBBBBB 2026-01-01 00:00:00 192.0.2.4 9001 0
s Exit Running Valid
p reject 1-65535
r relayE AAAAAAAAAAAAAAAAAAAAAAAAAAA BBBBBBBBBBBBBBBBBBBBBBBBBBB 2026-01-01 00:00:00 192.0.2.5 9001 0
s Exit Running Valid
r relayF AAAAAAAAAAAAAAAAAAAAAAAAAAA BBBBBBBBBBBBBBBBBBBBBBBBBBB 2026-01-01 00:00:00 notanip 9001 0
s Exit Running Valid
";

    #[test]
    fn relay_counts_from_fixture() {
        // A, B(BadExit), C, D(reject all), E: 5 parsed relays; usable exits: A and E.
        assert_eq!(relay_counts(&parse_ns(NS)), (5, 2));
        assert_eq!(relay_counts(&[]), (0, 0));
    }

    #[test]
    fn ns_parsing_and_exit_selection() {
        let r = parse_ns(NS);
        assert_eq!(r.len(), 5); // bad IP entry dropped
        assert_eq!(r[0].policy.as_deref(), Some("accept 80,443"));
        let ips: Vec<String> = exit_ips(&r).iter().map(|i| i.to_string()).collect();
        // A (ok), B (BadExit) no, C (no Exit flag) no, D (reject all) no, E (no p line) ok
        assert_eq!(ips, vec!["192.0.2.1", "192.0.2.5"]);
    }

    #[test]
    fn country_values() {
        assert_eq!(parse_country("de"), Some(cc("DE")));
        assert_eq!(parse_country("??"), None);
        assert_eq!(parse_country(""), None);
        assert_eq!(parse_country("xyz"), None);
    }

    #[test]
    fn listener_parsing() {
        assert_eq!(
            parse_listener(r#""127.0.0.1:41231""#).unwrap(),
            "127.0.0.1:41231".parse().unwrap()
        );
        assert_eq!(
            parse_listener(r#""[::1]:9050" "127.0.0.1:9050""#)
                .unwrap()
                .port(),
            9050
        );
        assert!(parse_listener(r#""0.0.0.0:9050""#).is_err());
        assert!(parse_listener("").is_err());
    }

    #[test]
    fn circuit_parsing() {
        let fp1 = "A".repeat(40);
        let fp2 = "b".repeat(40);
        let line = format!("12 BUILT ${fp1}~guard,${fp2}=exitnick PURPOSE=GENERAL REASON=NONE");
        let c = parse_circuit(&line).unwrap();
        assert_eq!(c.id, "12");
        assert_eq!(c.status, "BUILT");
        assert_eq!(c.path.len(), 2);
        assert_eq!(c.path[1].fingerprint, fp2.to_ascii_uppercase());
        assert_eq!(c.path[1].nick.as_deref(), Some("exitnick"));
        let c = parse_circuit("13 LAUNCHED PURPOSE=GENERAL").unwrap();
        assert!(c.path.is_empty());
        let c = parse_circuit("14 FAILED PURPOSE=GENERAL REASON=TIMEOUT").unwrap();
        assert_eq!(c.reason.as_deref(), Some("TIMEOUT"));
        assert!(parse_circuit("").is_none());
        assert_eq!(
            parse_circuit_status(&format!("1 BUILT ${fp1}\n2 EXTENDED\n")).len(),
            2
        );
    }

    #[test]
    fn bad_fingerprints_dropped() {
        let c =
            parse_circuit("1 BUILT $short~x,$ZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZ~y").unwrap();
        assert!(c.path.is_empty());
    }

    #[test]
    fn stream_event_parsing() {
        let s = parse_stream(
            r#"77 NEW 0 example.com:443 SOURCE_ADDR=127.0.0.1:5000 PURPOSE=USER SOCKS_USERNAME="cq-abc" SOCKS_PASSWORD="x" CLIENT_PROTOCOL=SOCKS5"#,
        )
        .unwrap();
        assert_eq!(s.id, "77");
        assert_eq!(s.status, "NEW");
        assert_eq!(s.circuit, "0");
        assert_eq!(s.target, "example.com:443");
        assert_eq!(s.username.as_deref(), Some("cq-abc"));
        let s = parse_stream("78 NEWRESOLVE 0 a.b:0 PURPOSE=DNS_REQUEST").unwrap();
        assert_eq!(s.username, None);
        assert!(parse_stream("78 NEW").is_none());
    }

    #[test]
    fn id_validation() {
        assert!(valid_id("123"));
        for bad in ["", "1 2", "1\r\n", "a", &"1".repeat(21)] {
            assert!(!valid_id(bad), "{bad:?}");
        }
        assert!(valid_fingerprint(&"a".repeat(40)));
        assert!(!valid_fingerprint("zz"));
    }

    #[test]
    fn geo_options_and_setconf() {
        let p = GeoPolicy {
            allow: vec![cc("nl"), cc("DE")],
            exclude: vec![cc("RU")],
            strict: true,
        };
        let o = geo_options(&p);
        assert_eq!(o.exit_nodes.as_deref(), Some("{de},{nl}"));
        assert_eq!(
            o.setconf(),
            r#"SETCONF ExitNodes="{de},{nl}" ExcludeExitNodes="{ru}" StrictNodes=1"#
        );
        let o = geo_options(&GeoPolicy::default());
        assert_eq!(
            o.setconf(),
            "SETCONF ExitNodes ExcludeExitNodes StrictNodes=0"
        );
        // strict flag alone on an unrestricted policy does not set StrictNodes
        let o = geo_options(&GeoPolicy {
            strict: true,
            ..Default::default()
        });
        assert!(!o.strict);
        // non-strict restricted: best effort
        let o = geo_options(&GeoPolicy {
            allow: vec![cc("FR")],
            exclude: vec![],
            strict: false,
        });
        assert_eq!(
            o.setconf(),
            r#"SETCONF ExitNodes="{fr}" ExcludeExitNodes StrictNodes=0"#
        );
    }

    #[test]
    fn exit_verification_fails_closed() {
        let allow_de = GeoPolicy {
            allow: vec![cc("DE")],
            exclude: vec![],
            strict: true,
        };
        assert!(exit_satisfies(&allow_de, Some(&cc("DE"))));
        assert!(!exit_satisfies(&allow_de, Some(&cc("NL"))));
        assert!(!exit_satisfies(&allow_de, None));
        let excl = GeoPolicy {
            allow: vec![],
            exclude: vec![cc("RU")],
            strict: true,
        };
        assert!(!exit_satisfies(&excl, Some(&cc("RU"))));
        assert!(exit_satisfies(&excl, Some(&cc("SE"))));
        assert!(exit_satisfies(&excl, None));
    }
}
