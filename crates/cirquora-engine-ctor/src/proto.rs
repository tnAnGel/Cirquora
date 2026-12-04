//! Tor control protocol (control-spec) parsing: replies, events, quoted strings, key=value lists.
//!
//! Pure functions and state machines only (no I/O) so everything is unit-testable offline.

use cirquora_core::{CirquoraError, Result};

/// Upper bound for one protocol line (a hostile or broken peer must not exhaust memory).
pub const MAX_LINE: usize = 1 << 20;
/// Upper bound for one reply including data sections (`GETINFO ns/all` is a few MiB).
pub const MAX_REPLY: usize = 64 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    /// `250-text` (more lines follow)
    Mid,
    /// `250+text` followed by a dot-terminated data block
    Data,
    /// `250 text` (last line)
    End,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplyLine {
    pub kind: LineKind,
    pub text: String,
    /// Data block (dot-unstuffed, lines joined with `\n`) for [`LineKind::Data`] lines.
    pub data: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub lines: Vec<ReplyLine>,
}

impl Reply {
    pub fn is_ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
    pub fn is_event(&self) -> bool {
        (600..700).contains(&self.status)
    }
    /// All line texts joined with `\n` (data blocks appended after their header line).
    pub fn text(&self) -> String {
        let mut out = String::new();
        for l in &self.lines {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&l.text);
            if let Some(d) = &l.data {
                out.push('\n');
                out.push_str(d);
            }
        }
        out
    }
    /// First line text (the interesting one for single-line replies).
    pub fn first(&self) -> &str {
        self.lines.first().map(|l| l.text.as_str()).unwrap_or("")
    }

    /// Turn a non-2xx reply into an error carrying the code and Tor's message.
    pub fn into_ok(self) -> Result<Reply> {
        if self.is_ok() {
            Ok(self)
        } else {
            Err(CirquoraError::Engine(format!(
                "tor control error {}: {}",
                self.status,
                self.first()
            )))
        }
    }

    /// `GETINFO` reply -> `(key, value)` pairs (`250-key=value`, or `250+key=` + data block).
    /// The trailing `250 OK` line is skipped.
    pub fn getinfo(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for l in &self.lines {
            if let Some((k, v)) = l.text.split_once('=') {
                let value = match &l.data {
                    Some(d) => d.clone(),
                    None => v.to_string(),
                };
                out.push((k.to_string(), value));
            }
        }
        out
    }
}

/// Incremental reply parser: feed it lines (CRLF already stripped).
#[derive(Default)]
pub struct ReplyReader {
    status: Option<u16>,
    lines: Vec<ReplyLine>,
    data: Option<(String, Vec<String>)>,
    size: usize,
}

impl ReplyReader {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `Ok(Some(reply))` when a full reply has been assembled.
    pub fn feed(&mut self, line: &str) -> Result<Option<Reply>> {
        self.size += line.len() + 1;
        if self.size > MAX_REPLY {
            return Err(CirquoraError::Engine("control reply too large".into()));
        }
        if let Some((_, buf)) = self.data.as_mut() {
            if line == "." {
                let (text, buf) = self.data.take().unwrap_or_default();
                self.lines.push(ReplyLine {
                    kind: LineKind::Data,
                    text,
                    data: Some(buf.join("\n")),
                });
            } else {
                // dot-unstuffing
                buf.push(line.strip_prefix('.').unwrap_or(line).to_string());
            }
            return Ok(None);
        }
        let b = line.as_bytes();
        if b.len() < 4 || !b[..3].iter().all(u8::is_ascii_digit) || !line.is_char_boundary(4) {
            return Err(CirquoraError::Engine(format!(
                "malformed control reply line: {}",
                truncate(line)
            )));
        }
        let status: u16 = line[..3].parse().unwrap_or(0);
        match self.status {
            None => self.status = Some(status),
            Some(s) if s != status => {
                return Err(CirquoraError::Engine(format!(
                    "control reply status changed mid-reply ({s} -> {status})"
                )))
            }
            _ => {}
        }
        let text = line[4..].to_string();
        match b[3] {
            b'-' => self.lines.push(ReplyLine {
                kind: LineKind::Mid,
                text,
                data: None,
            }),
            b'+' => self.data = Some((text, Vec::new())),
            b' ' => {
                self.lines.push(ReplyLine {
                    kind: LineKind::End,
                    text,
                    data: None,
                });
                let reply = Reply {
                    status,
                    lines: std::mem::take(&mut self.lines),
                };
                self.status = None;
                self.size = 0;
                return Ok(Some(reply));
            }
            _ => {
                return Err(CirquoraError::Engine(format!(
                    "malformed control reply separator: {}",
                    truncate(line)
                )))
            }
        }
        Ok(None)
    }
}

fn truncate(s: &str) -> String {
    s.chars().take(80).collect()
}

/// Asynchronous event (`650 ...`): keyword plus the rest of the first line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub kind: String,
    pub rest: String,
}

impl Event {
    pub fn from_reply(r: &Reply) -> Option<Event> {
        if !r.is_event() {
            return None;
        }
        let first = r.first();
        let (kind, rest) = first.split_once(' ').unwrap_or((first, ""));
        let mut rest = rest.to_string();
        // Multi-line events: append the remaining lines so callers can still look at them.
        for l in r.lines.iter().skip(1) {
            if !l.text.is_empty() {
                rest.push('\n');
                rest.push_str(&l.text);
            }
        }
        Some(Event {
            kind: kind.to_string(),
            rest,
        })
    }
}

/// Parse a control-protocol QuotedString starting at `s[0] == '"'`. Returns the decoded
/// value and the remainder after the closing quote.
pub fn parse_quoted(s: &str) -> Option<(String, &str)> {
    let mut it = s.char_indices();
    if it.next()?.1 != '"' {
        return None;
    }
    let mut out: Vec<u8> = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 1;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                return Some((String::from_utf8_lossy(&out).into_owned(), &s[i + 1..]));
            }
            b'\\' => {
                i += 1;
                let c = *bytes.get(i)?;
                match c {
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'0'..=b'7' => {
                        let mut v = 0u32;
                        let mut n = 0;
                        while n < 3 && i < bytes.len() && (b'0'..=b'7').contains(&bytes[i]) {
                            v = v * 8 + u32::from(bytes[i] - b'0');
                            i += 1;
                            n += 1;
                        }
                        out.push((v & 0xff) as u8);
                        continue;
                    }
                    other => out.push(other),
                }
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    None // unterminated
}

/// One token of an event/reply body: `KEY=value` (value possibly quoted) or a bare word.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub key: Option<String>,
    pub value: String,
}

/// Split a line into tokens separated by spaces, honouring quoted values.
pub fn tokenize(line: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut rest = line.trim_start();
    while !rest.is_empty() {
        // A KEY is `[A-Za-z0-9_/.-]+` immediately followed by '='.
        let key_len = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || "_-./".contains(c)))
            .unwrap_or(rest.len());
        if key_len > 0 && rest[key_len..].starts_with('=') {
            let key = rest[..key_len].to_string();
            let after = &rest[key_len + 1..];
            if after.starts_with('"') {
                match parse_quoted(after) {
                    Some((v, r)) => {
                        out.push(Token {
                            key: Some(key),
                            value: v,
                        });
                        rest = r.trim_start();
                        continue;
                    }
                    None => {
                        out.push(Token {
                            key: Some(key),
                            value: after.to_string(),
                        });
                        break;
                    }
                }
            }
            let end = after.find(' ').unwrap_or(after.len());
            out.push(Token {
                key: Some(key),
                value: after[..end].to_string(),
            });
            rest = after[end..].trim_start();
        } else if rest.starts_with('"') {
            match parse_quoted(rest) {
                Some((v, r)) => {
                    out.push(Token {
                        key: None,
                        value: v,
                    });
                    rest = r.trim_start();
                }
                None => {
                    out.push(Token {
                        key: None,
                        value: rest.to_string(),
                    });
                    break;
                }
            }
        } else {
            let end = rest.find(' ').unwrap_or(rest.len());
            out.push(Token {
                key: None,
                value: rest[..end].to_string(),
            });
            rest = rest[end..].trim_start();
        }
    }
    out
}

/// Look up `KEY=` among tokens.
pub fn kv<'a>(tokens: &'a [Token], key: &str) -> Option<&'a str> {
    tokens
        .iter()
        .find(|t| t.key.as_deref() == Some(key))
        .map(|t| t.value.as_str())
}

/// Quote a value for use in a control command (`SETCONF Key="value"`). Control characters are
/// rejected, never escaped: they have no business in anything we send.
pub fn quote_arg(v: &str) -> Result<String> {
    if v.chars().any(|c| c.is_control()) {
        return Err(CirquoraError::InvalidConfig(
            "control characters are not allowed in control-port arguments".into(),
        ));
    }
    let mut s = String::with_capacity(v.len() + 2);
    s.push('"');
    for c in v.chars() {
        if c == '"' || c == '\\' {
            s.push('\\');
        }
        s.push(c);
    }
    s.push('"');
    Ok(s)
}

/// Reject commands that could smuggle a second command (CR/LF/NUL).
pub fn check_command(cmd: &str) -> Result<()> {
    if cmd.is_empty() || cmd.chars().any(|c| matches!(c, '\r' | '\n' | '\0')) {
        return Err(CirquoraError::InvalidConfig(
            "invalid control command (empty or contains CR/LF/NUL)".into(),
        ));
    }
    Ok(())
}

pub fn hex_encode(b: &[u8]) -> String {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        s.push(H[(x >> 4) as usize] as char);
        s.push(H[(x & 15) as usize] as char);
    }
    s
}

pub fn hex_decode(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    if b.len() & 1 == 1 {
        return None;
    }
    let nib = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    };
    b.chunks(2)
        .map(|p| Some(nib(p[0])? << 4 | nib(p[1])?))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed_all(lines: &[&str]) -> Vec<Reply> {
        let mut r = ReplyReader::new();
        lines
            .iter()
            .filter_map(|l| r.feed(l).unwrap())
            .collect::<Vec<_>>()
    }

    #[test]
    fn single_line_reply() {
        let v = feed_all(&["250 OK"]);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].status, 250);
        assert!(v[0].is_ok());
        assert_eq!(v[0].first(), "OK");
    }

    #[test]
    fn multi_line_getinfo_with_data_and_dot_unstuffing() {
        let v = feed_all(&[
            "250-version=0.4.8.12",
            "250+ns/all=",
            "r a b c d e 1.2.3.4 9001 0",
            "..dotted",
            "s Exit Running",
            ".",
            "250 OK",
        ]);
        assert_eq!(v.len(), 1);
        let gi = v[0].getinfo();
        assert_eq!(gi[0], ("version".into(), "0.4.8.12".into()));
        assert_eq!(gi[1].0, "ns/all");
        assert_eq!(
            gi[1].1,
            "r a b c d e 1.2.3.4 9001 0\n.dotted\ns Exit Running"
        );
        assert_eq!(gi.len(), 2); // "OK" line has no '='
    }

    #[test]
    fn event_and_reply_are_separate() {
        let v = feed_all(&["650 CIRC 1 BUILT", "250 OK"]);
        assert_eq!(v.len(), 2);
        assert!(v[0].is_event());
        let e = Event::from_reply(&v[0]).unwrap();
        assert_eq!((e.kind.as_str(), e.rest.as_str()), ("CIRC", "1 BUILT"));
        assert!(Event::from_reply(&v[1]).is_none());
    }

    #[test]
    fn error_replies() {
        let v = feed_all(&["551 Couldn't start circuit"]);
        assert!(!v[0].is_ok());
        let e = v[0].clone().into_ok().unwrap_err();
        assert!(e.to_string().contains("551"));
        assert!(e.to_string().contains("Couldn't start circuit"));
    }

    #[test]
    fn malformed_lines_rejected() {
        let mut r = ReplyReader::new();
        assert!(r.feed("hello").is_err());
        assert!(r.feed("25").is_err());
        assert!(r.feed("250?x").is_err());
        let mut r = ReplyReader::new();
        r.feed("250-a").unwrap();
        assert!(r.feed("251 b").is_err());
    }

    #[test]
    fn non_ascii_after_code_does_not_panic() {
        let mut r = ReplyReader::new();
        assert!(r.feed("250é").is_err());
    }

    #[test]
    fn quoted_strings() {
        let (v, rest) = parse_quoted(r#""a \"b\" \\ \n \101" tail"#).unwrap();
        assert_eq!(v, "a \"b\" \\ \n A");
        assert_eq!(rest, " tail");
        assert!(parse_quoted(r#""unterminated"#).is_none());
        assert!(parse_quoted("noquote").is_none());
        assert!(parse_quoted(r#""trailing backslash\"#).is_none());
    }

    #[test]
    fn tokenizing_status_client_line() {
        let t = tokenize(
            r#"NOTICE BOOTSTRAP PROGRESS=45 TAG=loading_descriptors SUMMARY="Loading relay descriptors""#,
        );
        assert_eq!(t[0].value, "NOTICE");
        assert_eq!(t[1].value, "BOOTSTRAP");
        assert_eq!(kv(&t, "PROGRESS"), Some("45"));
        assert_eq!(kv(&t, "SUMMARY"), Some("Loading relay descriptors"));
        assert_eq!(kv(&t, "NOPE"), None);
    }

    #[test]
    fn tokenizing_quoted_values_with_spaces_and_equals() {
        let t = tokenize(r#"1 NEW 0 a.b:80 SOCKS_USERNAME="u x=y" SOCKS_PASSWORD="p\"q" X=1"#);
        assert_eq!(kv(&t, "SOCKS_USERNAME"), Some("u x=y"));
        assert_eq!(kv(&t, "SOCKS_PASSWORD"), Some("p\"q"));
        assert_eq!(kv(&t, "X"), Some("1"));
        assert_eq!(t[3].value, "a.b:80");
    }

    #[test]
    fn quote_arg_escapes_and_rejects_control() {
        assert_eq!(quote_arg(r#"a"b\c"#).unwrap(), r#""a\"b\\c""#);
        assert!(quote_arg("a\nb").is_err());
        assert!(quote_arg("a\0b").is_err());
    }

    #[test]
    fn command_injection_rejected() {
        assert!(check_command("GETINFO version").is_ok());
        assert!(check_command("GETINFO version\r\nSIGNAL HALT").is_err());
        assert!(check_command("A\nB").is_err());
        assert!(check_command("").is_err());
    }

    #[test]
    fn hex_roundtrip() {
        assert_eq!(hex_encode(&[0, 15, 255]), "000fff");
        assert_eq!(hex_decode("000FfF"), Some(vec![0, 15, 255]));
        assert_eq!(hex_decode("0"), None);
        assert_eq!(hex_decode("zz"), None);
    }
}
