//! proptest suite: arbitrary (not mutation-guided) inputs through the same invariant-checking
//! targets, plus a few structured properties. Case counts are modest; `PROPTEST_CASES` scales them.

use cirquora_fuzzlike::targets::{self, proxy_exchange, Frag};
use proptest::prelude::*;

fn cfg(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

proptest! {
    #![proptest_config(cfg(2_000))]

    #[test]
    fn ipc_frame_arbitrary_bytes(d in proptest::collection::vec(any::<u8>(), 0..4096)) {
        targets::ipc_frame(&d);
    }

    #[test]
    fn ipc_request_arbitrary_text(s in "\\PC{0,400}") {
        targets::ipc_request(s.as_bytes());
    }

    #[test]
    fn ipc_request_json_shaped(method in "[a-z_]{0,20}", id in any::<i64>(), ver in any::<i64>(), params in "[\\[\\]{}\":,a-z0-9 ]{0,60}") {
        let s = format!("{{\"id\":{id},\"protocol_version\":{ver},\"method\":\"{method}\",\"params\":{params}}}");
        targets::ipc_request(s.as_bytes());
    }

    #[test]
    fn profile_json_arbitrary_text(s in "\\PC{0,600}") {
        targets::profile_json(s.as_bytes());
    }

    #[test]
    fn profile_toml_arbitrary_text(s in "[\\[\\]{}=\"'a-z0-9_.,\\n #-]{0,300}") {
        targets::profile_toml(s.as_bytes());
    }

    #[test]
    fn names_arbitrary(s in "\\PC{0,100}|[\\u{200b}\\u{202a}-\\u{202e}\\u{2066}-\\u{2069} a-z]{0,10}") {
        targets::validate(s.as_bytes());
    }

    #[test]
    fn paths_arbitrary(s in "[a-z./\\\\:~%\\u{0}]{0,40}") {
        targets::resolve_path(s.as_bytes());
    }
}

proptest! {
    #![proptest_config(cfg(40))]

    /// Any well-formed SOCKS5 CONNECT to a public name is forwarded verbatim and early data is
    /// echoed byte-exactly, whatever the TCP segmentation.
    #[test]
    fn socks5_valid_connect_is_forwarded(host in "[a-z][a-z0-9]{0,10}\\.(com|org|net|onion)", port in 1u16..=65535, early in proptest::collection::vec(any::<u8>(), 0..64), chunk in 1usize..50) {
        let mut d = vec![5, 1, 0, 5, 1, 0, 3, host.len() as u8];
        d.extend(host.as_bytes());
        d.extend(port.to_be_bytes());
        d.extend(&early);
        let (out, seen) = proxy_exchange(false, false, &d, Frag::Fixed(chunk), false).unwrap();
        prop_assert_eq!(seen, vec![format!("{host}:{port}")]);
        let mut exp = vec![5, 0, 5, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        exp.extend(&early);
        prop_assert_eq!(out, exp);
    }

    #[test]
    fn http_valid_connect_is_forwarded(host in "[a-z][a-z0-9]{0,10}\\.(com|org|net)", port in 1u16..=65535, hdrs in proptest::collection::vec(("[A-Za-z][A-Za-z0-9-]{0,10}", "[ -~]{0,20}"), 0..6), chunk in 1usize..60) {
        let mut s = format!("CONNECT {host}:{port} HTTP/1.1\r\n");
        for (k, v) in &hdrs {
            let kl = k.to_ascii_lowercase();
            if kl == "content-length" || kl == "transfer-encoding" || kl == "proxy-authorization" { continue; }
            s.push_str(&format!("{k}: {}\r\n", v.trim()));
        }
        s.push_str("\r\n");
        let (out, seen) = proxy_exchange(true, false, s.as_bytes(), Frag::Fixed(chunk), false).unwrap();
        prop_assert_eq!(seen, vec![format!("{host}:{port}")]);
        prop_assert_eq!(out, b"HTTP/1.1 200 Connection Established\r\n\r\n".to_vec());
    }

    /// Any bytes at all: never forwarded unless the reference model agrees it is well-formed.
    #[test]
    fn socks5_arbitrary_bytes(d in proptest::collection::vec(any::<u8>(), 0..80)) {
        targets::socks5(&d);
        targets::socks5_auth(&d);
    }

    #[test]
    fn http_arbitrary_bytes(d in proptest::collection::vec(any::<u8>(), 0..120)) {
        targets::http_connect(&d);
        targets::http_connect_auth(&d);
    }
}
