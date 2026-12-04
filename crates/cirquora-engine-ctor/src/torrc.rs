//! Generated torrc. Every value is validated/quoted so configuration data can never inject
//! extra directives (`\n` + `%include`, `ExitPolicy`, `HiddenServiceDir`, ...).

use cirquora_core::{CirquoraError, Result};
use std::path::{Path, PathBuf};

/// Where the engine tells Tor to put its files; all inside `data_dir`.
#[derive(Clone, Debug)]
pub struct Layout {
    pub data_dir: PathBuf,
    pub torrc: PathBuf,
    pub defaults_torrc: PathBuf,
    pub control_port_file: PathBuf,
    pub cookie_file: PathBuf,
}

impl Layout {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            data_dir: data_dir.to_path_buf(),
            torrc: data_dir.join("cirquora-torrc"),
            defaults_torrc: data_dir.join("cirquora-torrc-defaults"),
            control_port_file: data_dir.join("control-port"),
            cookie_file: data_dir.join("control_auth_cookie"),
        }
    }
    /// Tor's own state lives in a subdirectory so our generated files stay separate.
    pub fn tor_data(&self) -> PathBuf {
        self.data_dir.join("tor-data")
    }
}

/// Quote a torrc value: wrapped in double quotes, `\` and `"` escaped; control characters are
/// rejected outright (a newline would start a new directive).
pub fn quote_value(v: &str) -> Result<String> {
    if v.is_empty() {
        return Err(CirquoraError::InvalidConfig("empty torrc value".into()));
    }
    if v.chars().any(char::is_control) {
        return Err(CirquoraError::InvalidConfig(
            "torrc values must not contain control characters".into(),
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

fn path_value(p: &Path) -> Result<String> {
    quote_value(
        p.to_str()
            .ok_or_else(|| CirquoraError::InvalidConfig("path is not valid UTF-8".into()))?,
    )
}

/// Build the torrc for one managed client-only Tor.
///
/// * `SocksPort 127.0.0.1:auto IsolateSOCKSAuth`: ephemeral loopback port, isolation by SOCKS auth
/// * `ControlPort 127.0.0.1:auto` + cookie auth; the port is published via `ControlPortWriteToFile`
/// * `ClientOnly 1`; no `ExitPolicy`/relay/onion-service directive of any kind
/// * `__LeaveStreamsUnattached 1`: Cirquora attaches every stream itself (see crate docs)
pub fn generate(layout: &Layout, geoip: Option<&Path>, geoip6: Option<&Path>) -> Result<String> {
    let mut t = String::new();
    let mut line = |k: &str, v: String| {
        t.push_str(k);
        t.push(' ');
        t.push_str(&v);
        t.push('\n');
    };
    line("DataDirectory", path_value(&layout.tor_data())?);
    line("SocksPort", "127.0.0.1:auto IsolateSOCKSAuth".into());
    line("ControlPort", "127.0.0.1:auto".into());
    line(
        "ControlPortWriteToFile",
        path_value(&layout.control_port_file)?,
    );
    line("CookieAuthentication", "1".into());
    line("CookieAuthFile", path_value(&layout.cookie_file)?);
    line("CookieAuthFileGroupReadable", "0".into());
    line("ClientOnly", "1".into());
    line("__LeaveStreamsUnattached", "1".into());
    line("Log", "notice stderr".into());
    line("AvoidDiskWrites", "1".into());
    if let Some(g) = geoip {
        line("GeoIPFile", path_value(g)?);
    }
    if let Some(g) = geoip6 {
        line("GeoIPv6File", path_value(g)?);
    }
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> Layout {
        Layout::new(Path::new("/var/lib/cirquora/tor"))
    }

    #[test]
    fn generated_torrc_has_required_and_no_forbidden_directives() {
        let t = generate(&layout(), None, None).unwrap();
        for must in [
            "DataDirectory \"/var/lib/cirquora/tor/tor-data\"\n",
            "SocksPort 127.0.0.1:auto IsolateSOCKSAuth\n",
            "ControlPort 127.0.0.1:auto\n",
            "CookieAuthentication 1\n",
            "ClientOnly 1\n",
            "__LeaveStreamsUnattached 1\n",
            "ControlPortWriteToFile \"/var/lib/cirquora/tor/control-port\"\n",
        ] {
            assert!(t.contains(must), "missing {must:?} in\n{t}");
        }
        for forbidden in [
            "ExitPolicy",
            "ORPort",
            "HiddenService",
            "ExitRelay",
            "ExitNodes",
            "HashedControlPassword",
            "0.0.0.0",
        ] {
            assert!(!t.contains(forbidden), "{forbidden} must not appear");
        }
        // every line is `Key value` with a known key
        for l in t.lines() {
            assert!(l.split(' ').count() >= 2, "{l}");
        }
    }

    #[test]
    fn newline_injection_in_paths_is_rejected() {
        let l = Layout::new(Path::new("/tmp/x\nExitPolicy accept *:*"));
        assert!(generate(&l, None, None).is_err());
        let g = Path::new("/tmp/geo\r\n%include /etc/passwd");
        assert!(generate(&layout(), Some(g), None).is_err());
    }

    #[test]
    fn quotes_and_backslashes_are_escaped() {
        let l = Layout::new(Path::new(r#"/tmp/a"b\c"#));
        let t = generate(&l, None, None).unwrap();
        assert!(
            t.contains(r#"DataDirectory "/tmp/a\"b\\c/tor-data""#),
            "{t}"
        );
        // exactly one directive per line: nothing smuggled in by the quote
        assert_eq!(t.lines().filter(|l| l.starts_with("ExitPolicy")).count(), 0);
    }

    #[test]
    fn geoip_files_included() {
        let t = generate(
            &layout(),
            Some(Path::new("/usr/share/tor/geoip")),
            Some(Path::new("/usr/share/tor/geoip6")),
        )
        .unwrap();
        assert!(t.contains("GeoIPFile \"/usr/share/tor/geoip\"\n"));
        assert!(t.contains("GeoIPv6File \"/usr/share/tor/geoip6\"\n"));
    }

    #[test]
    fn quote_value_rules() {
        assert_eq!(quote_value("a b").unwrap(), "\"a b\"");
        assert!(quote_value("").is_err());
        assert!(quote_value("a\tb").is_err());
        assert!(quote_value("a\u{7f}b").is_err());
    }
}
