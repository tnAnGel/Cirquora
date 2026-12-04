//! Named, deterministic hostile-input tests: the shapes fuzzing is expected to find, pinned
//! explicitly (oversize, truncation, nesting bombs, smuggling, boundary lengths, traversal).

use cirquora_fuzzlike::model::{self, Verdict};
use cirquora_fuzzlike::targets::{self, proxy_exchange, Frag};
use cirquora_storage::{parse_profile, ProfileFormat};
use std::time::{Duration, Instant};

fn on_small_stack<F: FnOnce() + Send + 'static>(f: F) {
    // Same stack size as a tokio worker / default test thread.
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(f)
        .unwrap()
        .join()
        .expect("panicked or overflowed");
}

// ----------------------------------------------------------------- HTTP CONNECT

fn connect_with_pad(pad: usize) -> Vec<u8> {
    // Head (before the final CRLFCRLF) is exactly `pad` bytes longer than the base head.
    let mut s = String::from("CONNECT a.example.com:443 HTTP/1.1\r\nHost: a.example.com:443");
    if pad > 0 {
        assert!(pad > 6, "pad too small");
        s.push_str("\r\nX-P: ");
        s.push_str(&"a".repeat(pad - "\r\nX-P: ".len()));
    }
    s.push_str("\r\n\r\n");
    s.into_bytes()
}

#[test]
fn http_head_size_boundary_is_independent_of_segmentation() {
    // The accepted/rejected decision for a head must depend only on its size, never on how TCP
    // happens to segment it (regression: limit applied to the buffer incl. a partial terminator).
    let base = connect_with_pad(0).len() - 4;
    for target_len in 8180..=8200usize {
        let data = connect_with_pad(target_len - base);
        let head_len = data.len() - 4;
        assert_eq!(head_len, target_len);
        let expect_ok = matches!(model::http_connect(&data, false), Verdict::Accept { .. });
        assert_eq!(
            expect_ok,
            head_len <= model::MAX_HEAD,
            "model sanity at {head_len}"
        );
        for frag in [
            Frag::Fixed(1),
            Frag::Fixed(3),
            Frag::Fixed(1024),
            Frag::Fixed(100_000),
            Frag::SplitAt(8193),
            Frag::SplitAt(8192),
            Frag::SplitAt(8194),
            Frag::SplitAt(8195),
        ] {
            let (out, seen) = proxy_exchange(true, false, &data, frag, false).unwrap();
            assert_eq!(
                !seen.is_empty(),
                expect_ok,
                "head_len={head_len} frag={frag:?} out={:?}",
                String::from_utf8_lossy(&out)
            );
        }
    }
}

#[test]
fn http_oversized_head_is_cut_off_early() {
    let mut d = b"CONNECT a.example.com:443 HTTP/1.1\r\nX: ".to_vec();
    d.extend(std::iter::repeat(b'A').take(10 * 1024 * 1024));
    d.extend(b"\r\n\r\n");
    let t = Instant::now();
    let (out, seen) = proxy_exchange(true, false, &d, Frag::Fixed(65536), false).unwrap();
    assert!(seen.is_empty());
    assert!(
        String::from_utf8_lossy(&out).starts_with("HTTP/1.1 431"),
        "{:?}",
        String::from_utf8_lossy(&out)
    );
    assert!(t.elapsed() < Duration::from_secs(5));
}

#[test]
fn http_smuggling_and_malformed_matrix_never_forwards() {
    let ok = "CONNECT a.example.com:443 HTTP/1.1\r\n";
    let cases: Vec<Vec<u8>> = vec![
        format!("{ok}Content-Length: 5\r\n\r\nhello").into_bytes(),
        format!("{ok}Content-Length: 0\r\nContent-Length: 0\r\n\r\n").into_bytes(),
        format!("{ok}Transfer-Encoding: chunked\r\n\r\n0\r\n\r\n").into_bytes(),
        format!("{ok}Transfer-Encoding : chunked\r\n\r\n").into_bytes(),
        format!("{ok}Content-Length:\t5\r\n\r\n").into_bytes(),
        format!("{ok}X: a\r\n b\r\n\r\n").into_bytes(), // obs-fold
        format!("{ok}X: a\nContent-Length: 5\r\n\r\n").into_bytes(), // bare LF header injection
        format!("{ok}X: a\rContent-Length: 5\r\n\r\n").into_bytes(), // bare CR
        b"CONNECT a.example.com:443 HTTP/1.1\nHost: x\n\n".to_vec(), // LF-only terminators
        b"CONNECT  a.example.com:443 HTTP/1.1\r\n\r\n".to_vec(), // double space
        b"connect a.example.com:443 HTTP/1.1\r\n\r\n".to_vec(), // lowercase method
        b"CONNECT a.example.com:443 HTTP/2.0\r\n\r\n".to_vec(),
        b"CONNECT a.example.com:443\r\n\r\n".to_vec(), // HTTP/0.9 style
        b"CONNECT http://a.example.com:443/ HTTP/1.1\r\n\r\n".to_vec(),
        b"GET http://a.example.com/ HTTP/1.1\r\nHost: a.example.com\r\n\r\n".to_vec(),
        b"CONNECT a.example.com:0 HTTP/1.1\r\n\r\n".to_vec(),
        b"CONNECT a.example.com:65536 HTTP/1.1\r\n\r\n".to_vec(),
        b"CONNECT a.example.com:+80 HTTP/1.1\r\n\r\n".to_vec(),
        b"CONNECT a.example.com HTTP/1.1\r\n\r\n".to_vec(),
        b"CONNECT a.example.com:80:80 HTTP/1.1\r\n\r\n".to_vec(),
        b"CONNECT [::1:80 HTTP/1.1\r\n\r\n".to_vec(),
        b"CONNECT a@b.example.com:80 HTTP/1.1\r\n\r\n".to_vec(),
        b"CONNECT a.example.com\x00:80 HTTP/1.1\r\n\r\n".to_vec(),
        b"CONNECT a.example.com:80 HTTP/1.1\r\nBad Header: x\r\n\r\n".to_vec(),
        b"CONNECT a.example.com:80 HTTP/1.1\r\n: empty-name\r\n\r\n".to_vec(),
        "CONNECT \u{e9}.example.com:80 HTTP/1.1\r\n\r\n"
            .as_bytes()
            .to_vec(),
        b"\r\n\r\n".to_vec(),
        b"".to_vec(),
    ];
    for c in cases {
        for frag in [Frag::Fixed(1), Frag::Fixed(100_000)] {
            let (out, seen) = proxy_exchange(true, false, &c, frag, false).unwrap();
            assert!(
                seen.is_empty(),
                "forwarded {:?} -> {seen:?}",
                String::from_utf8_lossy(&c)
            );
            let o = String::from_utf8_lossy(&out);
            assert!(
                !o.starts_with("HTTP/1.1 200"),
                "{:?}",
                String::from_utf8_lossy(&c)
            );
        }
    }
    // Private/loopback/local targets must be refused in the proxy layer (engine never called).
    for t in [
        "127.0.0.1:80",
        "localhost:80",
        "10.1.2.3:443",
        "[::1]:80",
        "[::ffff:127.0.0.1]:80",
        "2130706433:80",
        "0x7f.1:80",
        "a.internal:80",
        "169.254.169.254:80",
    ] {
        let d = format!("CONNECT {t} HTTP/1.1\r\n\r\n").into_bytes();
        let (out, seen) = proxy_exchange(true, false, &d, Frag::Fixed(100_000), false).unwrap();
        assert!(seen.is_empty(), "{t} reached the engine");
        assert!(
            String::from_utf8_lossy(&out).starts_with("HTTP/1.1 403"),
            "{t}: {:?}",
            String::from_utf8_lossy(&out)
        );
    }
}

#[test]
fn http_valid_connect_forwards_and_echoes_early_data_exactly() {
    let mut d = b"CONNECT a.example.com:443 HTTP/1.1\r\nHost: a.example.com:443\r\n\r\n".to_vec();
    d.extend(b"EARLY-DATA-\x00\xff\r\n\r\n");
    for frag in [Frag::Fixed(1), Frag::Fixed(7), Frag::Fixed(100_000)] {
        let (out, seen) = proxy_exchange(true, false, &d, frag, false).unwrap();
        assert_eq!(seen, vec!["a.example.com:443".to_string()]);
        let mut exp = b"HTTP/1.1 200 Connection Established\r\n\r\n".to_vec();
        exp.extend(b"EARLY-DATA-\x00\xff\r\n\r\n");
        assert_eq!(out, exp);
    }
}

#[test]
fn http_slowloris_is_closed_by_handshake_timeout() {
    let (out, seen) = proxy_exchange(
        true,
        false,
        b"CONNECT a.example.com:443 HT",
        Frag::Fixed(1),
        true,
    )
    .unwrap();
    assert!(seen.is_empty() && out.is_empty());
}

// ----------------------------------------------------------------- SOCKS5

#[test]
fn socks5_truncations_never_forward_and_never_hang() {
    let full: Vec<u8> = [
        &[5u8, 1, 0][..],
        &[5, 1, 0, 3, 11],
        b"example.com",
        &[0, 80],
    ]
    .concat();
    for cut in 0..full.len() {
        let (out, seen) =
            proxy_exchange(false, false, &full[..cut], Frag::Fixed(100_000), false).unwrap();
        assert!(seen.is_empty(), "cut={cut} forwarded");
        assert!(out.len() <= 12);
        // and without FIN: the handshake timeout must close it
        let (_, seen) =
            proxy_exchange(false, false, &full[..cut], Frag::Fixed(100_000), true).unwrap();
        assert!(seen.is_empty());
    }
    let (out, seen) = proxy_exchange(false, false, &full, Frag::Fixed(1), false).unwrap();
    assert_eq!(seen, vec!["example.com:80".to_string()]);
    assert_eq!(out, [5, 0, 5, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
}

#[test]
fn socks5_hostile_requests_are_refused() {
    let hello = [5u8, 1, 0];
    let reqs: Vec<Vec<u8>> = vec![
        vec![5, 1, 0, 3, 0, 0, 80],                             // empty domain
        vec![5, 1, 0, 3, 255],                                  // domain length 255, no data
        [&[5u8, 1, 0, 3, 5][..], b"a\0b.c", &[0, 80]].concat(), // NUL in domain
        [&[5u8, 1, 0, 3, 9][..], b"a.b/../c\n", &[0, 80]].concat(),
        [&[5u8, 1, 0, 3, 9][..], b"localhost", &[0, 80]].concat(),
        [&[5u8, 1, 0, 3, 11][..], b"x.localhost", &[0, 80]].concat(),
        [&[5u8, 1, 0, 3, 10][..], b"2130706433", &[0, 80]].concat(),
        vec![5, 1, 0, 1, 127, 0, 0, 1, 0, 80],
        vec![5, 1, 0, 1, 0, 0, 0, 0, 0, 80],
        vec![5, 1, 0, 1, 169, 254, 169, 254, 0, 80],
        vec![5, 1, 0, 1, 8, 8, 8, 8, 0, 0],  // port 0
        vec![5, 1, 1, 1, 8, 8, 8, 8, 0, 80], // reserved byte set
        vec![5, 2, 0, 1, 8, 8, 8, 8, 0, 80], // BIND
        vec![5, 3, 0, 1, 8, 8, 8, 8, 0, 80], // UDP ASSOCIATE
        vec![4, 1, 0, 80, 8, 8, 8, 8, 0],    // SOCKS4
        vec![5, 1, 0, 9, 1, 2, 3],           // bad ATYP
        vec![
            5, 1, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 80,
        ], // ::1
        vec![
            5, 1, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 127, 0, 0, 1, 0, 80,
        ], // ::ffff:127.0.0.1
    ];
    for r in reqs {
        let d = [&hello[..], &r[..]].concat();
        let (out, seen) = proxy_exchange(false, false, &d, Frag::Fixed(100_000), false).unwrap();
        assert!(seen.is_empty(), "forwarded {r:02x?}");
        assert!(out.len() <= 12, "{out:02x?}");
        if out.len() == 12 {
            assert_ne!(out[3], 0, "success reply for {r:02x?}");
        }
    }
    // No acceptable auth method offered.
    let (out, seen) = proxy_exchange(
        false,
        false,
        &[5, 2, 1, 2, 5, 1, 0, 1, 8, 8, 8, 8, 0, 80],
        Frag::Fixed(100_000),
        false,
    )
    .unwrap();
    assert!(seen.is_empty());
    assert_eq!(out, [5, 0xff]);
}

#[test]
fn socks5_auth_boundaries() {
    let mk = |u: &[u8], p: &[u8]| -> Vec<u8> {
        let mut v = vec![5, 1, 2, 1, u.len() as u8];
        v.extend(u);
        v.push(p.len() as u8);
        v.extend(p);
        v.extend([5, 1, 0, 1, 8, 8, 8, 8, 0, 80]);
        v
    };
    for (u, p, ok) in [
        (&b"user"[..], &b"pw"[..], true),
        (b"user", b"pw\0", false),
        (b"user\0", b"pw", false),
        (b"", b"", false),
        (b"user", b"", false),
        (b"USER", b"pw", false),
        (&[b'u'; 255][..], &[b'p'; 255][..], false),
    ] {
        let (_, seen) =
            proxy_exchange(false, true, &mk(u, p), Frag::Fixed(100_000), false).unwrap();
        assert_eq!(!seen.is_empty(), ok, "{u:?}/{p:?}");
    }
}

#[test]
fn auth_throttle_never_locks_out_loopback_and_is_isolated() {
    targets::throttle_loopback_never_locks_out().unwrap();
}

// ----------------------------------------------------------------- IPC

#[test]
fn ipc_frame_limits_and_truncation() {
    // ipc_frame derives its own max/capacity from the input; these assert it never panics and
    // keeps matching the reference on adversarial shapes.
    for d in [
        vec![],
        vec![b'\n'],
        b"\r\n".to_vec(),
        b"\r".to_vec(),
        vec![b'a'; 70_000],
        [vec![b'a'; 70_000], b"\n".to_vec()].concat(),
        b"{\"id\":1}\n{\"id\":2}".to_vec(),
        vec![0xff; 5000],
        b"\n\n\n\n\n".to_vec(),
    ] {
        targets::ipc_frame(&d);
    }
}

#[test]
fn ipc_json_nesting_bomb_does_not_overflow_the_stack() {
    on_small_stack(|| {
        for depth in [100, 127, 128, 129, 1000, 100_000, 1_000_000] {
            for obj in [false, true] {
                let n = cirquora_fuzzlike::gen::nest(depth, obj);
                let a = format!("{{\"id\":1,\"method\":\"ping\",\"params\":{n}}}");
                targets::ipc_request(a.as_bytes());
                let b =
                    format!("{{\"id\":1,\"method\":\"subscribe\",\"params\":{{\"topics\":{n}}}}}");
                targets::ipc_request(b.as_bytes());
                targets::ipc_request(n.as_bytes());
            }
        }
    });
}

#[test]
fn ipc_huge_array_parses_in_bounded_time() {
    on_small_stack(|| {
        let n = 1_000_000;
        let s = format!(
            "{{\"id\":1,\"method\":\"subscribe\",\"params\":{{\"topics\":[{}]}}}}",
            vec!["\"engine\""; n].join(",")
        );
        let t = Instant::now();
        targets::ipc_request(s.as_bytes());
        assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
    });
}

#[test]
fn ipc_protocol_version_confusion_and_type_confusion() {
    let lines: &[&str] = &[
        r#"{"id":1,"protocol_version":2,"method":"ping"}"#,
        r#"{"id":1,"protocol_version":0,"method":"ping"}"#,
        r#"{"id":1,"protocol_version":4294967295,"method":"ping"}"#,
        r#"{"id":1,"protocol_version":4294967296,"method":"ping"}"#,
        r#"{"id":1,"protocol_version":-1,"method":"ping"}"#,
        r#"{"id":1,"protocol_version":"1","method":"ping"}"#,
        r#"{"id":1,"protocol_version":1.5,"method":"ping"}"#,
        r#"{"id":18446744073709551615,"method":"ping"}"#,
        r#"{"id":18446744073709551616,"method":"ping"}"#,
        r#"{"id":-1,"method":"ping"}"#,
        r#"{"id":"1","method":"ping"}"#,
        r#"{"id":1,"id":2,"method":"ping"}"#,
        r#"{"id":1,"method":"ping","method":"shutdown"}"#,
        r#"{"id":1,"method":"Shutdown"}"#,
        r#"{"id":1,"method":"ping\u0000"}"#,
        r#"{"id":1,"method":["ping"]}"#,
        r#"{"id":1,"method":"subscribe","params":{"topics":"engine"}}"#,
        r#"{"id":1,"method":"subscribe","params":[["engine"]]}"#,
        r#"[{"id":1,"method":"ping"}]"#,
        r#"null"#,
        r#"{"id":1,"method":"import_profile","params":{"text":"x"}}"#,
    ];
    let mut stream = String::new();
    for l in lines {
        stream.push_str(l);
        stream.push('\n');
        targets::ipc_request(l.as_bytes());
    }
    targets::ipc_server(stream.as_bytes());
    targets::ipc_server(b"\xff\xfe{\"id\":1}\n{\"id\":1,\"method\":\"ping\"}\n");
    // oversized frame: server must answer frame_too_large then close
    let mut big = vec![b'a'; 200_000];
    big.push(b'\n');
    targets::ipc_server(&big);
    // truncated frame without newline (partial-frame timeout path is covered by Eof here)
    targets::ipc_server(b"{\"id\":1,\"method\":\"pi");
}

// ----------------------------------------------------------------- profile import

#[test]
fn profile_nesting_bombs_error_cleanly() {
    on_small_stack(|| {
        for depth in [10, 127, 128, 129, 5_000, 200_000] {
            let j = format!(
                "{{\"schema_version\":1,\"proxies\":{}}}",
                cirquora_fuzzlike::gen::nest(depth, false)
            );
            targets::profile_json(j.as_bytes());
            let j = format!(
                "{{\"schema_version\":1,\"settings\":{}}}",
                cirquora_fuzzlike::gen::nest(depth, true)
            );
            targets::profile_json(j.as_bytes());
            let t = format!(
                "schema_version = 1\nx = {}\n",
                "[".repeat(depth) + &"]".repeat(depth)
            );
            targets::profile_toml(t.as_bytes());
            let t = format!(
                "schema_version = 1\nx = {}1{}\n",
                "{a=".repeat(depth),
                "}".repeat(depth)
            );
            targets::profile_toml(t.as_bytes());
            let t = format!(
                "[{}]\n",
                (0..depth.min(20_000))
                    .map(|i| format!("k{i}"))
                    .collect::<Vec<_>>()
                    .join(".")
            );
            targets::profile_toml(t.as_bytes());
        }
    });
}

#[test]
fn profile_size_limit_and_complexity() {
    on_small_stack(|| {
        // just over the 8 MiB cap
        let big = format!(
            "{{\"schema_version\":1,\"x\":\"{}\"}}",
            "a".repeat(8 * 1024 * 1024 + 1)
        );
        assert!(parse_profile(&big, ProfileFormat::Json).is_err());
        // many entries under the cap: parse + validate must stay fast
        let one = r#"{"id":"00000000-0000-4000-8000-000000000000","name":"n","listen_ip":"127.0.0.1","listen_port":9050,"protocol":"socks5"}"#;
        let t = Instant::now();
        let many = format!(
            "{{\"schema_version\":1,\"proxies\":[{}]}}",
            vec![one; 40_000].join(",")
        );
        targets::profile_json(many.as_bytes());
        assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
    });
}

#[test]
fn profile_schema_version_tricks() {
    for v in [
        "0",
        "1",
        "2",
        "4294967295",
        "4294967296",
        "-1",
        "1.0",
        "1.5",
        "\"1\"",
        "null",
        "true",
        "[1]",
        "{}",
        "18446744073709551616",
        "1e0",
    ] {
        let j = format!("{{\"schema_version\":{v},\"proxies\":[]}}");
        let r = parse_profile(&j, ProfileFormat::Json);
        match v {
            "0" | "1" | "1e0" => {} // current/legacy versions may be accepted; 1e0 depends on JSON number handling
            _ => assert!(r.is_err(), "schema_version={v} was accepted: {r:?}"),
        }
        targets::profile_json(j.as_bytes());
        targets::profile_import(j.as_bytes());
    }
    // missing version means legacy v0 and must migrate, not be misread as current.
    targets::profile_import(br#"{"proxies":[]}"#);
    targets::profile_toml(b"schema_version = 99999999999\n");
    targets::profile_toml(b"schema_version = -1\n");
    targets::profile_toml(b"schema_version = 1.0\n");
}

#[test]
fn profile_names_with_path_traversal_and_controls_are_inert() {
    let one = |name: &str, port: u16| serde_json::json!({"id": format!("00000000-0000-4000-8000-{port:012}"), "name": name, "listen_ip": "127.0.0.1", "listen_port": port, "protocol": "socks5"});
    for (i, name) in [
        "../../etc/passwd",
        "..\\..\\x",
        "a\nb",
        "a\u{0}b",
        "\u{202e}fdp.exe",
        "\u{200b}",
        &"x".repeat(10_000),
        "C:\\Windows",
        "/abs/path",
        "%2e%2e%2f",
        "😀",
    ]
    .iter()
    .enumerate()
    {
        let doc = serde_json::json!({"schema_version": 1, "proxies": [one(name, 9100 + i as u16)]});
        targets::profile_import(doc.to_string().as_bytes());
    }
}

#[test]
fn resolve_path_traversal_matrix() {
    for p in [
        "..",
        "../x",
        "a/../../x",
        "/etc/passwd",
        "a\\..\\b",
        "C:/x",
        "c:x",
        "link/x.json",
        "link/../x.json",
        "d/../../x",
        "./d/x.json",
        "d//x.json",
        "d/x.json\0",
        "",
        ".",
        "./",
        "link",
        "\u{ff0e}\u{ff0e}/x",
        "d/\u{0}/x",
    ] {
        targets::resolve_path(p.as_bytes());
    }
}

// ----------------------------------------------------------------- core validation

#[test]
fn names_that_are_invisible_or_reorder_text_are_rejected() {
    use cirquora_core::validate::validate_name;
    for n in [
        "\u{200b}",
        "\u{200b}\u{200b}",
        "a\u{202e}b",
        "\u{2066}x",
        "\u{feff}",
        "\u{2060}",
        "\u{00ad}\u{200b}",
    ] {
        // U+00AD (soft hyphen) is deliberately not asserted: only the zero-width/bidi set is.
        if n.chars().any(targets::is_spoofing_char) {
            assert!(validate_name(n).is_err(), "{n:?} accepted");
        }
    }
    assert!(validate_name("Büro-Proxy 名前 🦀").is_ok());
    assert!(validate_name("a b").is_ok());
}

#[cfg(unix)]
#[test]
fn ipc_half_closing_client_still_gets_every_inline_response() {
    // Regression: the writer task could observe cancellation (client EOF) before it saw the
    // last queued frame and silently drop answers to `echo '{...}' | nc -U`-style clients.
    let req = "{\"id\":1,\"protocol_version\":2,\"method\":\"ping\"}\n{\"id\":2,\"method\":\"ping\"}\nnot json\n";
    for i in 0..400 {
        let out = targets::ipc_raw_session(req.as_bytes());
        let lines = String::from_utf8_lossy(&out).lines().count();
        assert_eq!(
            lines,
            3,
            "iteration {i}: lost responses: {:?}",
            String::from_utf8_lossy(&out)
        );
    }
}
