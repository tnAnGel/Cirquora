//! Redaction pass applied to everything written to the activity log.

const KEYS: &[&str] = &[
    "password",
    "passwd",
    "passphrase",
    "pwd",
    "secret",
    "token",
    "apikey",
    "api_key",
    "api-key",
    "authorization",
    "cookie",
    "private_key",
    "private-key",
    "credential",
];
const MASK: &str = "[REDACTED]";
const MAX_LEN: usize = 2048;

/// Mask values that follow secret-looking keys (`password=..`, `token: ..`, `Bearer ..`) and
/// URL userinfo (`scheme://user:pass@host`). Truncates to a bounded length.
pub fn redact(input: &str) -> String {
    let mut s: String = input
        .chars()
        .filter(|c| !c.is_control() || *c == '\t')
        .collect();
    if s.len() > MAX_LEN {
        let mut cut = MAX_LEN;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
        s.push('…');
    }
    s = mask_userinfo(&s);
    s = mask_bearer(&s);
    mask_keys(&s)
}

fn is_value_end(c: char) -> bool {
    c.is_whitespace() || matches!(c, ',' | ';' | '&' | '"' | '\'' | ')' | '}' | ']')
}

fn mask_userinfo(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("://") {
        let (head, tail) = rest.split_at(i + 3);
        out.push_str(head);
        let end = tail
            .find(|c: char| c == '/' || c.is_whitespace())
            .unwrap_or(tail.len());
        if let Some(at) = tail[..end].rfind('@') {
            out.push_str(MASK);
            out.push_str(&tail[at..end]);
        } else {
            out.push_str(&tail[..end]);
        }
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

fn mask_bearer(s: &str) -> String {
    mask_after(s, &["bearer ", "basic "], false)
}

fn mask_keys(s: &str) -> String {
    mask_after(s, KEYS, true)
}

/// For each case-insensitive occurrence of a needle, mask the value that follows.
/// With `kv`, the needle (plus the rest of the key word) must be followed by `=` or `:`.
fn mask_after(s: &str, needles: &[&str], kv: bool) -> String {
    let lower = s.to_ascii_lowercase();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut pos = 0;
    while pos < s.len() {
        let next = needles
            .iter()
            .filter_map(|n| lower[pos..].find(n).map(|i| (pos + i, n.len())))
            .min_by_key(|(i, _)| *i);
        let Some((start, nlen)) = next else { break };
        let mut j = start + nlen;
        if kv {
            while j < s.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            let sep_start = j;
            while j < s.len() && matches!(bytes[j], b'=' | b':' | b' ' | b'"' | b'\'') {
                j += 1;
            }
            if !s[sep_start..j].contains(['=', ':']) {
                out.push_str(&s[pos..sep_start]);
                pos = sep_start;
                continue;
            }
        }
        out.push_str(&s[pos..j]);
        let vend = s[j..].find(is_value_end).map_or(s.len(), |i| j + i);
        if vend > j {
            out.push_str(MASK);
        }
        pos = vend;
    }
    out.push_str(&s[pos..]);
    out
}
