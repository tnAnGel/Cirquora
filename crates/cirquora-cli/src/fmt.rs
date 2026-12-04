//! Human formatting helpers (no external dependencies).

use cirquora_core::HealthState;

pub fn state_name(s: HealthState) -> &'static str {
    match s {
        HealthState::Stopped => "stopped",
        HealthState::Starting => "starting",
        HealthState::Bootstrapping => "bootstrapping",
        HealthState::Ready => "ready",
        HealthState::Healthy => "healthy",
        HealthState::Degraded => "degraded",
        HealthState::Recovering => "recovering",
        HealthState::Failed => "failed",
        HealthState::Stopping => "stopping",
    }
}

pub fn parse_state(s: &str) -> Option<HealthState> {
    use HealthState::*;
    [
        Stopped,
        Starting,
        Bootstrapping,
        Ready,
        Healthy,
        Degraded,
        Recovering,
        Failed,
        Stopping,
    ]
    .into_iter()
    .find(|h| state_name(*h).eq_ignore_ascii_case(s))
}

pub fn colorize(s: &str, state: HealthState, color: bool) -> String {
    if !color {
        return s.to_string();
    }
    let code = match state {
        HealthState::Healthy | HealthState::Ready => "32",
        HealthState::Degraded
        | HealthState::Recovering
        | HealthState::Starting
        | HealthState::Bootstrapping
        | HealthState::Stopping => "33",
        HealthState::Failed => "31",
        HealthState::Stopped => "2",
    };
    format!("\x1b[{code}m{s}\x1b[0m")
}

pub fn duration(secs: u64) -> String {
    if secs == 0 {
        return "-".into();
    }
    let (d, h, m, s) = (secs / 86_400, secs / 3600 % 24, secs / 60 % 60, secs % 60);
    if d > 0 {
        format!("{d}d{h:02}h")
    } else if h > 0 {
        format!("{h}h{m:02}m")
    } else if m > 0 {
        format!("{m}m{s:02}s")
    } else {
        format!("{s}s")
    }
}

pub fn bytes(n: u64) -> String {
    const U: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", U[i])
    }
}

pub fn rate(bps: f64) -> String {
    format!("{}/s", bytes(bps.max(0.0) as u64))
}

/// UTC `YYYY-MM-DD HH:MM:SS` from unix milliseconds.
pub fn timestamp(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Howard Hinnant's civil-from-days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

/// `30s`, `10m`, `2h`, `1d`, a unix timestamp in seconds, or `YYYY-MM-DDTHH:MM:SSZ`.
/// Returns an absolute unix-ms timestamp.
pub fn parse_since(s: &str, now_ms: i64) -> Option<i64> {
    let s = s.trim();
    if let Some(last) = s.chars().last() {
        let mult = match last {
            's' => Some(1_000),
            'm' => Some(60_000),
            'h' => Some(3_600_000),
            'd' => Some(86_400_000),
            _ => None,
        };
        if let (Some(m), Ok(n)) = (mult, s[..s.len() - 1].parse::<i64>()) {
            return Some(now_ms - n.checked_mul(m)?);
        }
    }
    if let Ok(n) = s.parse::<i64>() {
        return Some(if n > 10_000_000_000 { n } else { n * 1000 });
    }
    // RFC 3339 UTC subset.
    let b = s.as_bytes();
    if s.len() >= 20
        && s.ends_with('Z')
        && b[4] == b'-'
        && b[7] == b'-'
        && (b[10] == b'T' || b[10] == b' ')
    {
        let n = |a: usize, z: usize| s.get(a..z)?.parse::<i64>().ok();
        let (y, mo, d, h, mi, se) = (
            n(0, 4)?,
            n(5, 7)?,
            n(8, 10)?,
            n(11, 13)?,
            n(14, 16)?,
            n(17, 19)?,
        );
        let y2 = if mo <= 2 { y - 1 } else { y };
        let era = y2.div_euclid(400);
        let yoe = y2.rem_euclid(400);
        let mp = if mo > 2 { mo - 3 } else { mo + 9 };
        let doy = (153 * mp + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        let days = era * 146_097 + doe - 719_468;
        return Some(((days * 86_400) + h * 3600 + mi * 60 + se) * 1000);
    }
    None
}

/// Render rows as an aligned table. Cells may contain ANSI codes; widths use `plain`.
pub fn table(header: Option<&[&str]>, rows: &[Vec<(String, String)>]) -> String {
    // each cell = (display, plain)
    let cols = header
        .map(|h| h.len())
        .or_else(|| rows.first().map(|r| r.len()))
        .unwrap_or(0);
    let mut w = vec![0usize; cols];
    if let Some(h) = header {
        for (i, c) in h.iter().enumerate() {
            w[i] = c.chars().count();
        }
    }
    for r in rows {
        for (i, (_, p)) in r.iter().enumerate().take(cols) {
            w[i] = w[i].max(p.chars().count());
        }
    }
    let mut out = String::new();
    let line = |cells: Vec<(&str, usize)>, out: &mut String| {
        let n = cells.len();
        for (i, (disp, plain_len)) in cells.into_iter().enumerate() {
            out.push_str(disp);
            if i + 1 < n {
                out.push_str(&" ".repeat(w[i].saturating_sub(plain_len) + 2));
            }
        }
        out.push('\n');
    };
    if let Some(h) = header {
        line(
            h.iter().map(|c| (*c, c.chars().count())).collect(),
            &mut out,
        );
    }
    for r in rows {
        line(
            r.iter()
                .map(|(d, p)| (d.as_str(), p.chars().count()))
                .collect(),
            &mut out,
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps() {
        assert_eq!(timestamp(0), "1970-01-01 00:00:00");
        assert_eq!(timestamp(1_700_000_000_000), "2023-11-14 22:13:20");
    }

    #[test]
    fn since_parsing() {
        assert_eq!(parse_since("10m", 1_000_000), Some(1_000_000 - 600_000));
        assert_eq!(parse_since("1700000000", 0), Some(1_700_000_000_000));
        assert_eq!(
            parse_since("2023-11-14T22:13:20Z", 0),
            Some(1_700_000_000_000)
        );
        assert_eq!(parse_since("garbage", 0), None);
    }

    #[test]
    fn durations_and_bytes() {
        assert_eq!(duration(0), "-");
        assert_eq!(duration(75), "1m15s");
        assert_eq!(duration(3 * 3600 + 120), "3h02m");
        assert_eq!(bytes(1536), "1.5 KiB");
    }

    #[test]
    fn table_aligns_by_plain_width() {
        let t = table(
            Some(&["A", "B"]),
            &[vec![
                ("\x1b[31mxx\x1b[0m".into(), "xx".into()),
                ("y".into(), "y".into()),
            ]],
        );
        assert!(t.lines().nth(1).unwrap().ends_with("  y"));
    }
}
