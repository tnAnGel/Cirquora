//! Secret redaction for log/activity messages: key=value secrets, Authorization headers,
//! bearer tokens and URL userinfo. Pure and allocation-light; never panics on any UTF-8.

const MASK: &str = "[REDACTED]";

/// Keys whose value (after `=` or `:`) is masked up to the next delimiter.
const KEYS: &[&str] = &[
    "password",
    "passwd",
    "pwd",
    "passphrase",
    "secret",
    "token",
    "api_key",
    "api-key",
    "apikey",
    "private_key",
    "credentials",
    "cookie",
    "set-cookie",
    "x-auth-token",
    "auth",
];

/// Header keys whose value extends to the end of the line (e.g. `Basic dXNlcjpwYXNz`).
const LINE_KEYS: &[&str] = &["proxy-authorization", "authorization"];

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric()
}

fn is_value_end(b: u8) -> bool {
    b.is_ascii_whitespace() || matches!(b, b'&' | b',' | b';' | b'"' | b'\'' | b'}' | b')')
}

/// Find `[start, end)` value range following `key` ending at `after`, if a separator follows.
fn value_after(bytes: &[u8], after: usize, to_eol: bool) -> Option<(usize, usize)> {
    let mut i = after;
    if i < bytes.len() && matches!(bytes[i], b'"' | b'\'') {
        i += 1;
    }
    while i < bytes.len() && bytes[i] == b' ' {
        i += 1;
    }
    if i >= bytes.len() || !matches!(bytes[i], b'=' | b':') {
        return None;
    }
    i += 1;
    while i < bytes.len() && bytes[i] == b' ' {
        i += 1;
    }
    if i < bytes.len() && matches!(bytes[i], b'"' | b'\'') {
        i += 1;
    }
    let start = i;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' || b == b'\r' || (!to_eol && is_value_end(b)) {
            break;
        }
        if to_eol && matches!(b, b'"' | b'\'') {
            break;
        }
        i += 1;
    }
    (i > start).then_some((start, i))
}

fn collect(s: &str) -> Vec<(usize, usize)> {
    let lower = s.to_ascii_lowercase();
    let (b, lb) = (s.as_bytes(), lower.as_bytes());
    let mut ranges = Vec::new();

    for (keys, to_eol) in [(KEYS, false), (LINE_KEYS, true)] {
        for key in keys {
            let kb = key.as_bytes();
            let mut from = 0;
            while let Some(pos) = lower[from..].find(key) {
                let p = from + pos;
                let end = p + kb.len();
                from = p + 1;
                if p > 0 && is_word(lb[p - 1]) {
                    continue;
                }
                if let Some(r) = value_after(b, end, to_eol) {
                    ranges.push(r);
                }
            }
        }
    }

    // `Bearer <token>` / `Basic <token>` anywhere.
    for scheme in ["bearer ", "basic "] {
        let mut from = 0;
        while let Some(pos) = lower[from..].find(scheme) {
            let p = from + pos;
            from = p + 1;
            if p > 0 && is_word(lb[p - 1]) {
                continue;
            }
            let start = p + scheme.len();
            let mut i = start;
            while i < b.len() && !is_value_end(b[i]) {
                i += 1;
            }
            if i > start {
                ranges.push((start, i));
            }
        }
    }

    // URL userinfo: scheme://user:pass@host
    let mut from = 0;
    while let Some(pos) = s[from..].find("://") {
        let start = from + pos + 3;
        from = start;
        let mut i = start;
        while i < b.len() && !matches!(b[i], b'/' | b'?' | b'#') && !b[i].is_ascii_whitespace() {
            i += 1;
        }
        if let Some(at) = s[start..i].rfind('@') {
            if at > 0 {
                ranges.push((start, start + at));
            }
        }
    }
    ranges
}

/// Replace secrets in `s` with `[REDACTED]`.
pub fn redact(s: &str) -> String {
    let mut ranges = collect(s);
    if ranges.is_empty() {
        return s.to_string();
    }
    ranges.sort_unstable();
    let mut out = String::with_capacity(s.len());
    let mut pos = 0;
    for (a, e) in ranges {
        if e <= pos {
            continue;
        }
        let a = a.max(pos);
        out.push_str(&s[pos..a]);
        out.push_str(MASK);
        pos = e;
    }
    out.push_str(&s[pos..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_untouched() {
        let m = "proxy 127.0.0.1:9050 started in 120ms; tokens_per_sec=5";
        assert_eq!(redact(m), m);
    }

    #[test]
    fn authorization_header_to_end_of_line() {
        let r = redact("GET / HTTP/1.1\nAuthorization: Basic dXNlcjpwYXNz\nHost: x");
        assert!(!r.contains("dXNlcjpwYXNz"));
        assert!(r.contains("Authorization: [REDACTED]"));
        assert!(r.contains("Host: x"));
        let r = redact("proxy-authorization: Bearer abc.def.ghi");
        assert_eq!(r, "proxy-authorization: [REDACTED]");
    }

    #[test]
    fn key_value_pairs() {
        assert_eq!(
            redact("login password=hunter2 user=bob"),
            "login password=[REDACTED] user=bob"
        );
        assert_eq!(
            redact("db_password: s3cret!, ok=1"),
            "db_password: [REDACTED], ok=1"
        );
        assert_eq!(
            redact(r#"{"token":"abc123","n":1}"#),
            r#"{"token":"[REDACTED]","n":1}"#
        );
        assert_eq!(
            redact("https://x/?api_key=KEY123&q=1"),
            "https://x/?api_key=[REDACTED]&q=1"
        );
        assert_eq!(redact("ACCESS_TOKEN=zzz"), "ACCESS_TOKEN=[REDACTED]");
    }

    #[test]
    fn bearer_anywhere() {
        let r = redact("sent header Bearer eyJhbGciOi.payload.sig to server");
        assert_eq!(r, "sent header Bearer [REDACTED] to server");
    }

    #[test]
    fn url_userinfo() {
        assert_eq!(
            redact("connecting socks5://user:pa55@127.0.0.1:9050/x"),
            "connecting socks5://[REDACTED]@127.0.0.1:9050/x"
        );
        assert_eq!(redact("http://example.com/a@b"), "http://example.com/a@b");
    }

    #[test]
    fn idempotent() {
        let once = redact("password=abc Authorization: Bearer xyz");
        assert_eq!(redact(&once), once);
    }

    #[test]
    fn unicode_safe() {
        let r = redact("пароль password=секрет🔑 конец");
        assert_eq!(r, "пароль password=[REDACTED] конец");
        let _ = redact("token=é");
        let _ = redact("://@");
        let _ = redact("");
    }

    #[test]
    fn key_without_separator_not_masked() {
        assert_eq!(redact("the secret sauce"), "the secret sauce");
        assert_eq!(redact("authority=x"), "authority=x");
    }

    #[test]
    fn overlapping_matches_merge() {
        let r = redact("Authorization: Bearer token=abc");
        assert!(!r.contains("abc"));
    }
}
