//! Defensive redaction of exported text. The manager's diagnostics are already secret-free; this
//! is a second line of defence (key=value secrets and the user's home directory).

const KEYS: [&str; 6] = ["password", "passwd", "secret", "token", "api_key", "apikey"];

/// Replace values following `password|secret|token|...` (`key=v`, `key: v`, `"key": "v"`) with
/// `[redacted]` and the home directory prefix with `~`.
pub fn redact(text: &str) -> String {
    redact_keys(&redact_home(text))
}

fn redact_home(text: &str) -> String {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_default();
    if home.len() > 3 {
        text.replace(&home, "~")
    } else {
        text.to_owned()
    }
}

fn redact_keys(text: &str) -> String {
    let lower = text.to_ascii_lowercase(); // ASCII-only lowering keeps byte offsets identical
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let hit = KEYS.iter().find(|k| lower[i..].starts_with(**k));
        if let Some(k) = hit {
            let mut j = i + k.len();
            // optional closing quote of the key, spaces, then the separator
            while j < bytes.len() && matches!(bytes[j], b'"' | b'\'') {
                j += 1;
            }
            while j < bytes.len() && bytes[j] == b' ' {
                j += 1;
            }
            if j < bytes.len() && matches!(bytes[j], b':' | b'=') {
                j += 1;
                while j < bytes.len() && bytes[j] == b' ' {
                    j += 1;
                }
                let quoted = j < bytes.len() && matches!(bytes[j], b'"' | b'\'');
                if quoted {
                    j += 1;
                }
                let start = j;
                while j < bytes.len() {
                    let b = bytes[j];
                    let end = if quoted {
                        matches!(b, b'"' | b'\'' | b'\n')
                    } else {
                        matches!(b, b' ' | b',' | b'}' | b'\n' | b'\r' | b'"' | b'\'')
                    };
                    if end {
                        break;
                    }
                    j += 1;
                }
                if j > start {
                    out.push_str(&text[i..start]);
                    out.push_str("[redacted]");
                    i = j;
                    continue;
                }
            }
        }
        let ch = text[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_forms() {
        assert_eq!(redact_keys("password=hunter2 ok"), "password=[redacted] ok");
        assert_eq!(redact_keys("Token: abc.def,x"), "Token: [redacted],x");
        assert_eq!(
            redact_keys(r#"{"secret": "p w", "n": 1}"#),
            r#"{"secret": "[redacted]", "n": 1}"#
        );
        assert_eq!(redact_keys("no secrets here"), "no secrets here");
        assert_eq!(redact_keys("secret_ref only"), "secret_ref only");
    }

    #[test]
    fn keeps_unicode_intact() {
        assert_eq!(
            redact_keys("Привет password=x мир"),
            "Привет password=[redacted] мир"
        );
    }
}
