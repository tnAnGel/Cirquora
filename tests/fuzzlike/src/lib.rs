//! Stable-toolchain fuzz/property harness for Cirquora's untrusted-input parsers.
//! See `docs/fuzzing.md`.
pub mod gen;
pub mod model;
pub mod mutate;
pub mod rt;
pub mod targets;

use std::path::{Path, PathBuf};

pub fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Read every regular file in `dir` (non-recursive); missing dir = empty.
pub fn read_dir_files(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut v = vec![];
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_file() {
                if let Ok(b) = std::fs::read(&p) {
                    v.push((p, b));
                }
            }
        }
    }
    v.sort();
    v
}

/// Committed seed corpus for a target.
pub fn corpus(target: &str) -> Vec<(PathBuf, Vec<u8>)> {
    read_dir_files(&crate_dir().join("corpus").join(target))
}

/// Committed regression inputs (every past finding) for a target.
pub fn regressions(target: &str) -> Vec<(PathBuf, Vec<u8>)> {
    read_dir_files(&crate_dir().join("regressions").join(target))
}

/// Hand-written seeds that anchor the interesting boundaries of each grammar.
pub fn handcrafted_seeds(target: &str) -> Vec<Vec<u8>> {
    let s = |x: &str| x.as_bytes().to_vec();
    match target {
        "socks5" => vec![
            vec![5, 1, 0, 5, 1, 0, 3, 11, b'e', b'x', b'a', b'm', b'p', b'l', b'e', b'.', b'c', b'o', b'm', 0, 80],
            vec![5, 1, 0, 5, 1, 0, 1, 8, 8, 8, 8, 1, 187],
            vec![5, 1, 0, 5, 1, 0, 3, 9, b'l', b'o', b'c', b'a', b'l', b'h', b'o', b's', b't', 0, 80],
            vec![5, 255, 0],
            vec![4, 1, 0, 80, 1, 2, 3, 4, 0],
            vec![5, 1, 0, 5, 3, 0, 1, 1, 2, 3, 4, 0, 80],
            vec![5, 0],
            vec![],
        ],
        "socks5_auth" => vec![
            vec![5, 1, 2, 1, 4, b'u', b's', b'e', b'r', 2, b'p', b'w', 5, 1, 0, 1, 8, 8, 8, 8, 0, 80],
            vec![5, 1, 2, 1, 4, b'u', b's', b'e', b'r', 3, b'b', b'a', b'd', 5, 1, 0, 1, 8, 8, 8, 8, 0, 80],
            vec![5, 1, 2, 2, 0, 0],
            vec![5, 1, 0],
        ],
        "http_connect" => vec![
            s("CONNECT example.com:443 HTTP/1.1\r\nHost: example.com:443\r\n\r\n"),
            s("CONNECT [2a00:1450:4001:81b::200e]:443 HTTP/1.0\r\n\r\nearly"),
            s("CONNECT example.com:443 HTTP/1.1\r\nContent-Length: 4\r\n\r\nabcd"),
            s("CONNECT example.com:443 HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n"),
            s("GET http://example.com/ HTTP/1.1\r\nHost: example.com\r\n\r\n"),
            s("CONNECT 127.0.0.1:22 HTTP/1.1\r\n\r\n"),
            s("CONNECT example.com:443 HTTP/1.1\nHost: x\n\n"),
            s("CONNECT example.com:443 HTTP/1.1\r\nX: a\r\n folded\r\n\r\n"),
        ],
        "http_connect_auth" => vec![
            s("CONNECT example.com:443 HTTP/1.1\r\nProxy-Authorization: Basic dXNlcjpwdw==\r\n\r\n"),
            s("CONNECT example.com:443 HTTP/1.1\r\nProxy-Authorization: Basic dXNlcjp3cm9uZw==\r\n\r\n"),
            s("CONNECT example.com:443 HTTP/1.1\r\nProxy-Authorization: Basic dXNlcjpwdw==\r\nProxy-Authorization: Basic dXNlcjpwdw==\r\n\r\n"),
            s("CONNECT example.com:443 HTTP/1.1\r\n\r\n"),
        ],
        "ipc_frame" | "ipc_server" => vec![
            s("{\"id\":1,\"method\":\"ping\"}\n"),
            s("{\"id\":1,\"method\":\"ping\"}\r\n{\"id\":2,\"protocol_version\":9,\"method\":\"ping\"}\n"),
            s("{\"id\":1,\"method\":\"subscribe\",\"params\":{\"topics\":[\"engine\",\"nope\"]}}\n"),
            s("{\"id\":1,\"method\":\"ping\"}"),
            s("\n\n  \n"),
            vec![0xff, 0xfe, b'\n'],
            s(&format!("{{\"id\":1,\"method\":\"ping\",\"params\":{}}}\n", cirquora_fuzzlike_nest(300))),
        ],
        "ipc_request" => vec![
            s("{\"id\":1,\"method\":\"ping\"}"),
            s("{\"id\":1,\"protocol_version\":1,\"method\":\"rotate_ip\",\"params\":{\"ids\":[\"a\"],\"wait\":false}}"),
            s("{\"id\":1,\"method\":\"import_profile\",\"params\":{\"text\":\"{}\",\"format\":\"json\",\"dry_run\":true}}"),
            s("{\"id\":1,\"result\":null}"),
            s("{\"event\":{\"type\":\"lagged\",\"skipped\":3}}"),
            s(&format!("{{\"id\":1,\"method\":\"ping\",\"params\":{}}}", cirquora_fuzzlike_nest(200))),
        ],
        "profile_json" | "profile_import" => vec![
            s("{\"schema_version\":1,\"proxies\":[{\"id\":\"00000000-0000-4000-8000-000000000001\",\"name\":\"a\",\"listen_ip\":\"127.0.0.1\",\"listen_port\":9050,\"protocol\":\"socks5\"}]}"),
            s("{\"proxies\":[]}"),
            s("{\"schema_version\":2}"),
            s("{\"schema_version\":4294967296}"),
            s("{\"schema_version\":1,\"proxies\":[{\"name\":\"../../etc/passwd\",\"listen_port\":80}]}"),
            s("[]"),
            s("{\"schema_version\":1,\"secret\":\"hunter2\",\"proxies\":[]}"),
        ],
        "profile_toml" => vec![
            s("schema_version = 1\n[[proxies]]\nname = \"a\"\nlisten_port = 9050\nlisten_ip = \"127.0.0.1\"\nprotocol = \"socks5\"\n"),
            s("schema_version = 99\n"),
            s("schema_version = 1\nx = [[[[[[[[[[[[1]]]]]]]]]]]]\n"),
            s("[a.b.c.d.e.f.g]\nx = 1\n"),
            s("a = \"\"\"unterminated"),
        ],
        "validate" => vec![
            s("{\"name\":\"x\",\"listen_port\":9050}"),
            s("\u{200b}"),
            s("a\u{202e}b"),
            s("\u{0}"),
            s(&"n".repeat(65)),
            s("{\"name\":\"x\",\"listen_port\":9050,\"listen_ip\":\"0.0.0.0\",\"allow_external\":true}"),
        ],
        "resolve_path" => vec![s("a/b.json"), s("../x"), s("link/x.json"), s("/etc/passwd"), s("d/../../x"), s("C:\\x")],
        _ => vec![],
    }
}

fn cirquora_fuzzlike_nest(n: usize) -> String {
    gen::nest(n, false)
}
