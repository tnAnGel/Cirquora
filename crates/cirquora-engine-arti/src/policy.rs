use cirquora_core::{CirquoraError, CountryCode, GeoPolicy, Result};
use std::collections::BTreeSet;
use std::hash::{Hash, Hasher};

/// Result of translating a [`GeoPolicy`] into what Arti can express.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExitSelection {
    /// No restriction on exit country.
    Any,
    /// Arti `StreamPrefs::exit_country` with exactly this country.
    Country(CountryCode),
}

/// Translate a policy to a single-country Arti restriction.
///
/// Arti supports exactly ONE exit country per stream and no exclusion lists. Multi-country
/// `allow` and `exclude` are therefore *emulated*: the candidate set is
/// `(allow or known_exit_countries) - exclude` (restricted to countries that really have exits
/// in the current netdir when `known` is non-empty) and one candidate is picked
/// deterministically from `isolation_seed`, so an endpoint keeps a stable country.
/// Any pick satisfies the policy; only the choice among allowed countries is narrowed.
///
/// Unsatisfiable or inexpressible policies: `strict` => error (never relaxed);
/// non-strict => `Any` (documented best-effort, logged by the caller).
pub fn select_exit_country(
    policy: &GeoPolicy,
    known_exit_countries: &BTreeSet<CountryCode>,
    isolation_seed: &str,
) -> Result<ExitSelection> {
    if policy.is_unrestricted() {
        return Ok(ExitSelection::Any);
    }
    let relax_or = |e: CirquoraError| {
        if policy.strict {
            Err(e)
        } else {
            Ok(ExitSelection::Any)
        }
    };

    let mut candidates: Vec<CountryCode> = if policy.allow.is_empty() {
        if known_exit_countries.is_empty() {
            return relax_or(CirquoraError::Engine(
                "exclude-only geo policy needs the relay list (GeoIP) which is not available yet"
                    .into(),
            ));
        }
        known_exit_countries.iter().cloned().collect()
    } else {
        policy.allow.clone()
    };
    candidates.retain(|c| !policy.exclude.contains(c));
    candidates.sort();
    candidates.dedup();
    if !known_exit_countries.is_empty() {
        candidates.retain(|c| known_exit_countries.contains(c));
    }
    if candidates.is_empty() {
        return relax_or(CirquoraError::NoExitForPolicy(format!(
            "no exit relays match allow={:?} exclude={:?}",
            policy.allow.iter().map(|c| c.as_str()).collect::<Vec<_>>(),
            policy
                .exclude
                .iter()
                .map(|c| c.as_str())
                .collect::<Vec<_>>(),
        )));
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    isolation_seed.hash(&mut h);
    let idx = (h.finish() % candidates.len() as u64) as usize;
    Ok(ExitSelection::Country(candidates.swap_remove(idx)))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cc(s: &str) -> CountryCode {
        CountryCode::new(s).unwrap()
    }
    fn set(v: &[&str]) -> BTreeSet<CountryCode> {
        v.iter().map(|s| cc(s)).collect()
    }
    fn pol(allow: &[&str], exclude: &[&str], strict: bool) -> GeoPolicy {
        GeoPolicy {
            allow: allow.iter().map(|s| cc(s)).collect(),
            exclude: exclude.iter().map(|s| cc(s)).collect(),
            strict,
        }
    }

    #[test]
    fn unrestricted_is_any() {
        assert_eq!(
            select_exit_country(&pol(&[], &[], true), &set(&[]), "k").unwrap(),
            ExitSelection::Any
        );
    }

    #[test]
    fn single_allow() {
        assert_eq!(
            select_exit_country(&pol(&["DE"], &[], true), &set(&["DE", "NL"]), "k").unwrap(),
            ExitSelection::Country(cc("DE"))
        );
    }

    #[test]
    fn multi_allow_is_stable_and_within_set() {
        let p = pol(&["DE", "NL", "FR"], &["FR"], true);
        let a = select_exit_country(&p, &set(&[]), "key1").unwrap();
        let b = select_exit_country(&p, &set(&[]), "key1").unwrap();
        assert_eq!(a, b);
        match a {
            ExitSelection::Country(c) => assert!(c == cc("DE") || c == cc("NL")),
            _ => panic!(),
        }
    }

    #[test]
    fn strict_unsatisfiable_errors() {
        let e = select_exit_country(&pol(&["DE"], &["DE"], true), &set(&["DE"]), "k").unwrap_err();
        assert_eq!(e.code(), "no_exit_for_policy");
        let e = select_exit_country(&pol(&["JP"], &[], true), &set(&["DE"]), "k").unwrap_err();
        assert_eq!(e.code(), "no_exit_for_policy");
    }

    #[test]
    fn strict_exclude_only_without_netdir_errors() {
        let e = select_exit_country(&pol(&[], &["RU"], true), &set(&[]), "k").unwrap_err();
        assert_eq!(e.code(), "engine");
    }

    #[test]
    fn exclude_only_uses_known_exit_countries() {
        let r = select_exit_country(&pol(&[], &["RU"], true), &set(&["RU", "SE"]), "k").unwrap();
        assert_eq!(r, ExitSelection::Country(cc("SE")));
    }

    #[test]
    fn non_strict_relaxes_to_any() {
        assert_eq!(
            select_exit_country(&pol(&["JP"], &[], false), &set(&["DE"]), "k").unwrap(),
            ExitSelection::Any
        );
    }
}
