//! Registry of the exit IPs currently held by lanes (best-effort uniqueness).
//! One slot per lane, so its size is bounded by the lane count by construction.

use std::net::IpAddr;

#[derive(Debug)]
pub(crate) struct ExitRegistry {
    ips: Vec<Option<IpAddr>>,
}

impl ExitRegistry {
    pub fn new(lanes: usize) -> Self {
        Self {
            ips: vec![None; lanes],
        }
    }

    /// Claim `ip` for `lane` only if no *other* lane holds it.
    pub fn try_claim_unique(&mut self, lane: usize, ip: IpAddr) -> bool {
        if self
            .ips
            .iter()
            .enumerate()
            .any(|(i, v)| i != lane && *v == Some(ip))
        {
            return false;
        }
        self.ips[lane] = Some(ip);
        true
    }

    /// Claim even if shared (the duplicate is then reported, never hidden).
    pub fn force_claim(&mut self, lane: usize, ip: IpAddr) {
        self.ips[lane] = Some(ip);
    }

    pub fn release(&mut self, lane: usize) {
        self.ips[lane] = None;
    }

    /// Per lane: does another lane currently hold the same IP?
    pub fn duplicates(&self) -> Vec<bool> {
        self.ips
            .iter()
            .enumerate()
            .map(|(i, v)| {
                v.is_some_and(|ip| {
                    self.ips
                        .iter()
                        .enumerate()
                        .any(|(j, w)| j != i && *w == Some(ip))
                })
            })
            .collect()
    }

    /// Duplicated and not the lowest lane of its group (the one that should move).
    pub fn is_secondary_duplicate(&self, lane: usize) -> bool {
        match self.ips[lane] {
            Some(ip) => self.ips.iter().take(lane).any(|w| *w == Some(ip)),
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_claims_and_duplicates() {
        let a: IpAddr = "198.51.100.1".parse().unwrap();
        let b: IpAddr = "198.51.100.2".parse().unwrap();
        let mut r = ExitRegistry::new(3);
        assert!(r.try_claim_unique(0, a));
        assert!(!r.try_claim_unique(1, a));
        assert!(r.try_claim_unique(1, b));
        assert!(r.try_claim_unique(0, a), "own claim is not a conflict");
        r.force_claim(2, a);
        assert_eq!(r.duplicates(), vec![true, false, true]);
        assert!(r.is_secondary_duplicate(2));
        assert!(!r.is_secondary_duplicate(0));
        r.release(0);
        assert_eq!(r.duplicates(), vec![false, false, false]);
    }
}
