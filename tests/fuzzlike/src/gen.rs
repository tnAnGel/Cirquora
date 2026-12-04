//! Structure-aware generators: grammar-valid (and deliberately nasty) inputs per target.

use crate::model::{PASS, USER};
use rand::rngs::StdRng;
use rand::seq::SliceRandom;
use rand::Rng;
use serde_json::{json, Value};

const TLDS: &[&str] = &["com", "org", "net", "onion", "io", "de", "xyz", "info"];

pub fn label(rng: &mut StdRng) -> String {
    let n = rng.gen_range(1..=12);
    let mut s: String = (0..n)
        .map(|_| {
            let c = b"abcdefghijklmnopqrstuvwxyz0123456789-_";
            c[rng.gen_range(0..c.len())] as char
        })
        .collect();
    if s.starts_with('-') {
        s.insert(0, 'a');
    }
    s
}

pub fn public_domain(rng: &mut StdRng) -> String {
    let mut parts: Vec<String> = (0..rng.gen_range(1..=3)).map(|_| label(rng)).collect();
    parts.push(TLDS.choose(rng).unwrap().to_string());
    parts.join(".")
}

pub fn public_v4(rng: &mut StdRng) -> [u8; 4] {
    loop {
        let o: [u8; 4] = rng.gen();
        if crate::model::class_v4(o.into()) == crate::model::Class::Public {
            return o;
        }
    }
}

pub fn port(rng: &mut StdRng) -> u16 {
    if rng.gen_bool(0.4) {
        *[80u16, 443, 8080, 9001, 1, 65535, 22].choose(rng).unwrap()
    } else {
        rng.gen_range(1..=65535)
    }
}

/// A SOCKS5 client stream. `auth` selects username/password mode.
pub fn socks5(rng: &mut StdRng, auth: bool) -> Vec<u8> {
    let mut v = vec![5];
    let want: u8 = if auth { 2 } else { 0 };
    let mut methods: Vec<u8> = (0..rng.gen_range(0..4))
        .map(|_| rng.gen_range(0..=3u8))
        .collect();
    methods.insert(rng.gen_range(0..=methods.len()), want);
    v.push(methods.len() as u8);
    v.extend(&methods);
    if auth {
        let (u, p) = if rng.gen_bool(0.9) {
            (USER.as_bytes().to_vec(), PASS.as_bytes().to_vec())
        } else {
            (
                vec![b'u'; rng.gen_range(0..=3)],
                vec![b'x'; rng.gen_range(0..=3)],
            )
        };
        v.push(1);
        v.push(u.len() as u8);
        v.extend(&u);
        v.push(p.len() as u8);
        v.extend(&p);
    }
    v.extend([5, 1, 0]);
    match rng.gen_range(0..3) {
        0 => {
            v.push(1);
            v.extend(public_v4(rng));
        }
        1 => {
            v.push(4);
            let mut a = [0u8; 16];
            rng.fill(&mut a);
            a[0] = 0x2a; // 2a00::/12 global unicast
            a[1] = 0x00;
            v.extend(a);
        }
        _ => {
            let d = public_domain(rng);
            v.push(3);
            v.push(d.len() as u8);
            v.extend(d.as_bytes());
        }
    }
    v.extend(port(rng).to_be_bytes());
    if rng.gen_bool(0.4) {
        // early tunnel data
        let n = rng.gen_range(1..200);
        v.extend((0..n).map(|_| rng.gen::<u8>()));
    }
    v
}

fn b64(data: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        o.push(A[(n >> 18) as usize & 63] as char);
        o.push(A[(n >> 12) as usize & 63] as char);
        o.push(if c.len() > 1 {
            A[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        o.push(if c.len() > 2 {
            A[n as usize & 63] as char
        } else {
            '='
        });
    }
    o
}

pub fn http_connect(rng: &mut StdRng, auth: bool) -> Vec<u8> {
    let host = match rng.gen_range(0..3) {
        0 => {
            let o = public_v4(rng);
            format!("{}.{}.{}.{}", o[0], o[1], o[2], o[3])
        }
        1 => "[2a00:1450:4001:81b::200e]".to_string(),
        _ => public_domain(rng),
    };
    let ver = if rng.gen_bool(0.8) {
        "HTTP/1.1"
    } else {
        "HTTP/1.0"
    };
    let mut s = format!("CONNECT {host}:{} {ver}\r\n", port(rng));
    let mut hdrs: Vec<String> = vec![format!("Host: {host}")];
    if rng.gen_bool(0.5) {
        hdrs.push("User-Agent: curl/8.0".into());
    }
    if rng.gen_bool(0.3) {
        hdrs.push("Proxy-Connection: keep-alive".into());
    }
    if auth {
        let cred = if rng.gen_bool(0.9) {
            format!("{USER}:{PASS}")
        } else {
            "user:wrong".to_string()
        };
        let scheme = *["Basic", "basic", "BASIC"].choose(rng).unwrap();
        hdrs.insert(
            rng.gen_range(0..=hdrs.len()),
            format!("Proxy-Authorization: {scheme} {}", b64(cred.as_bytes())),
        );
    }
    hdrs.shuffle(rng);
    for h in hdrs {
        s.push_str(&h);
        s.push_str("\r\n");
    }
    s.push_str("\r\n");
    let mut v = s.into_bytes();
    if rng.gen_bool(0.4) {
        let n = rng.gen_range(1..300);
        v.extend((0..n).map(|_| rng.gen::<u8>()));
    }
    v
}

// ------------------------------------------------------------------ JSON (IPC / profiles)

fn rand_str(rng: &mut StdRng) -> String {
    match rng.gen_range(0..8) {
        0 => String::new(),
        1 => "../../etc/passwd".into(),
        2 => "a\u{0}b".into(),
        3 => "\u{202e}evil\u{200b}".into(),
        4 => "x".repeat(rng.gen_range(60..70)),
        5 => "名前-🦀".into(),
        6 => "line\nbreak\r\n".into(),
        _ => label(rng),
    }
}

/// Arbitrary (mostly type-confused) JSON value with a bounded size.
pub fn json_value(rng: &mut StdRng, depth: u32) -> Value {
    match if depth == 0 {
        rng.gen_range(0..5)
    } else {
        rng.gen_range(0..7)
    } {
        0 => Value::Null,
        1 => Value::Bool(rng.gen()),
        2 => json!(*[
            0i64,
            -1,
            1,
            255,
            65535,
            65536,
            i64::MAX,
            i64::MIN,
            u32::MAX as i64
        ]
        .choose(rng)
        .unwrap()),
        3 => json!(*[0.0f64, -0.5, 1e308, 1.5e-320].choose(rng).unwrap()),
        4 => Value::String(rand_str(rng)),
        5 => Value::Array(
            (0..rng.gen_range(0..4))
                .map(|_| json_value(rng, depth - 1))
                .collect(),
        ),
        _ => Value::Object(
            (0..rng.gen_range(0..4))
                .map(|_| (rand_str(rng), json_value(rng, depth - 1)))
                .collect(),
        ),
    }
}

fn proxy_json(rng: &mut StdRng) -> Value {
    let mut v = serde_json::to_value(cirquora_core::ProxyConfig::new(
        rand_str(rng),
        rng.gen_range(1000..65535),
        if rng.gen_bool(0.5) {
            cirquora_core::Protocol::Socks5
        } else {
            cirquora_core::Protocol::HttpConnect
        },
    ))
    .unwrap();
    let o = v.as_object_mut().unwrap();
    if rng.gen_bool(0.3) {
        o.insert(
            "listen_port".into(),
            json!(*[0, 1, 80, 1023, 1024, 65535, 65536, -1]
                .choose(rng)
                .unwrap()),
        );
    }
    if rng.gen_bool(0.3) {
        o.insert(
            "listen_ip".into(),
            json!(*[
                "0.0.0.0",
                "::",
                "::1",
                "127.0.0.2",
                "10.0.0.1",
                "::ffff:127.0.0.1",
                "bad",
                "::ffff:0.0.0.0"
            ]
            .choose(rng)
            .unwrap()),
        );
    }
    if rng.gen_bool(0.3) {
        o.insert("allow_external".into(), json!(rng.gen::<bool>()));
    }
    if rng.gen_bool(0.3) {
        o.insert(
            "auth".into(),
            json!({"username": rand_str(rng), "secret_ref": rand_str(rng)}),
        );
    }
    if rng.gen_bool(0.2) {
        o.insert(rand_str(rng), json_value(rng, 2));
    }
    if rng.gen_bool(0.2) {
        o.insert("rotation".into(), json_value(rng, 2));
    }
    v
}

pub fn command_json(rng: &mut StdRng) -> Value {
    let methods = [
        "ping",
        "shutdown",
        "version",
        "subscribe",
        "unsubscribe",
        "engine_status",
        "engine_start",
        "engine_stop",
        "engine_refresh_circuits",
        "overview",
        "rotate_ip",
        "rotate_ip_all",
        "list_proxies",
        "get_proxy",
        "create_proxy",
        "update_proxy",
        "delete_proxy",
        "start_proxy",
        "stop_proxy",
        "restart_proxy",
        "suggest_port",
        "list_groups",
        "upsert_group",
        "delete_group",
        "list_countries",
        "list_geo_profiles",
        "upsert_geo_profile",
        "delete_geo_profile",
        "geoip_status",
        "geoip_check_now",
        "get_settings",
        "set_settings",
        "activity_query",
        "export_diagnostics",
        "export_profile",
        "import_profile",
        "PING",
        "",
        "__proto__",
        "ping ",
        "Ping",
    ];
    let m = *methods.choose(rng).unwrap();
    let id = [
        json!(1),
        json!(0),
        json!(u64::MAX),
        json!(-1),
        json!(1.5),
        json!("7"),
        json!(null),
    ]
    .choose(rng)
    .unwrap()
    .clone();
    let ver = [
        json!(1),
        json!(1),
        json!(1),
        json!(0),
        json!(2),
        json!(u32::MAX),
        json!(u64::MAX),
        json!(-1),
        json!("1"),
        json!(null),
    ]
    .choose(rng)
    .unwrap()
    .clone();
    let uid = "00000000-0000-4000-8000-000000000000";
    let params = match m {
        "subscribe" | "unsubscribe" => json!({"topics": json_value(rng, 2)}),
        "rotate_ip" => json!({"ids": [uid, rand_str(rng)], "wait": rng.gen::<bool>()}),
        "get_proxy" | "delete_proxy" | "restart_proxy" | "delete_group" | "delete_geo_profile" => {
            json!({"id": if rng.gen_bool(0.7) { json!(uid) } else { json_value(rng, 1) }})
        }
        "create_proxy" | "update_proxy" => json!({"config": proxy_json(rng)}),
        "import_profile" => json!({
            "text": if rng.gen_bool(0.5) { profile_json_text(rng) } else { rand_str(rng) },
            "dry_run": rng.gen::<bool>(),
            "replace": rng.gen::<bool>(),
            "format": *[json!("json"), json!("toml"), json!(null), json!("xml")].choose(rng).unwrap(),
        }),
        "activity_query" => {
            json!({"limit": *[json!(10), json!(u32::MAX), json!(-1), json!(null)].choose(rng).unwrap(), "since_ms": json_value(rng, 0)})
        }
        "export_profile" => {
            json!({"format": *[json!("json"), json!("toml"), json!("yaml")].choose(rng).unwrap()})
        }
        "set_settings" | "upsert_group" | "upsert_geo_profile" => json_value(rng, 3),
        _ => match rng.gen_range(0..4) {
            0 => Value::Null,
            1 => json!({}),
            2 => json_value(rng, 2),
            _ => json!([]),
        },
    };
    let mut o = serde_json::Map::new();
    o.insert("id".into(), id);
    if rng.gen_bool(0.85) {
        o.insert("protocol_version".into(), ver);
    }
    o.insert("method".into(), json!(m));
    if rng.gen_bool(0.9) {
        o.insert("params".into(), params);
    }
    if rng.gen_bool(0.1) {
        o.insert(rand_str(rng), json_value(rng, 2));
    }
    Value::Object(o)
}

/// Nested array/object bomb of `depth` levels.
pub fn nest(depth: usize, obj: bool) -> String {
    let mut s = String::with_capacity(depth * 6 + 8);
    for _ in 0..depth {
        s.push_str(if obj { "{\"a\":" } else { "[" });
    }
    s.push('1');
    for _ in 0..depth {
        s.push(if obj { '}' } else { ']' });
    }
    s
}

/// A newline-framed IPC byte stream: valid requests mixed with hostile lines.
pub fn ipc_stream(rng: &mut StdRng) -> Vec<u8> {
    let mut out = vec![];
    for _ in 0..rng.gen_range(1..=6) {
        let line: Vec<u8> = match rng.gen_range(0..12) {
            0 => nest(rng.gen_range(1..400), rng.gen_bool(0.5)).into_bytes(),
            1 => {
                let n = rng.gen_range(1000..30000);
                format!(
                    "{{\"id\":1,\"method\":\"subscribe\",\"params\":{{\"topics\":[{}]}}}}",
                    vec!["\"engine\""; n % 3000].join(",")
                )
                .into_bytes()
            }
            2 => {
                let mut b = serde_json::to_vec(&command_json(rng)).unwrap();
                let at = rng.gen_range(0..=b.len());
                b.insert(at, *[0xff, 0xc0, 0x80, 0xed].choose(rng).unwrap());
                b
            }
            3 => vec![b' '; rng.gen_range(0..50)],
            4 => b"{\"id\":1,\"method\":\"ping\"}\r".to_vec(),
            5 => {
                let n = rng.gen_range(3000..9000);
                let mut b = br#"{"id":2,"method":"ping","x":""#.to_vec();
                b.extend(std::iter::repeat(b'a').take(n));
                b.extend(br#""}"#);
                b
            }
            _ => serde_json::to_vec(&command_json(rng)).unwrap(),
        };
        out.extend(line);
        match rng.gen_range(0..10) {
            0 => {}
            1 => out.extend(b"\r\n"),
            _ => out.push(b'\n'),
        }
    }
    out
}

fn profile_value(rng: &mut StdRng) -> Value {
    let n = rng.gen_range(0..4);
    let proxies: Vec<Value> = (0..n).map(|_| proxy_json(rng)).collect();
    let sv = [
        json!(1),
        json!(1),
        json!(1),
        json!(0),
        json!(2),
        json!(u32::MAX),
        json!(-1),
        json!(4294967297u64),
        json!("1"),
        json!(null),
        json!(1.0),
    ]
    .choose(rng)
    .unwrap()
    .clone();
    let mut o = serde_json::Map::new();
    if rng.gen_bool(0.95) {
        o.insert("schema_version".into(), sv);
    }
    o.insert("proxies".into(), Value::Array(proxies));
    if rng.gen_bool(0.3) {
        o.insert("groups".into(), json_value(rng, 2));
    }
    if rng.gen_bool(0.3) {
        o.insert("settings".into(), json_value(rng, 2));
    }
    if rng.gen_bool(0.2) {
        o.insert("geo_profiles".into(), json_value(rng, 2));
    }
    if rng.gen_bool(0.2) {
        o.insert(rand_str(rng), json_value(rng, 3));
    }
    Value::Object(o)
}

pub fn profile_json_text(rng: &mut StdRng) -> String {
    serde_json::to_string(&profile_value(rng)).unwrap()
}

pub fn profile_toml_text(rng: &mut StdRng) -> String {
    // Round-trip through the real renderer when possible so the TOML is structurally rich.
    let mut v = profile_value(rng);
    strip_nulls(&mut v);
    toml::to_string(&v).unwrap_or_default()
}

fn strip_nulls(v: &mut Value) {
    match v {
        Value::Object(m) => {
            m.retain(|_, x| !x.is_null());
            m.values_mut().for_each(strip_nulls);
        }
        Value::Array(a) => {
            a.retain(|x| !x.is_null());
            a.iter_mut().for_each(strip_nulls)
        }
        _ => {}
    }
}

pub fn path_string(rng: &mut StdRng) -> String {
    let parts = [
        "..", ".", "a", "d", "link", "", "%2e%2e", "..\\x", "C:", "/", "x.json", "x.toml", "\u{0}",
        "~", "link/..",
    ];
    let n = rng.gen_range(1..6);
    (0..n)
        .map(|_| *parts.choose(rng).unwrap())
        .collect::<Vec<_>>()
        .join("/")
}
