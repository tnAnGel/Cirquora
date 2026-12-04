//! Aggregated lane status for the UI / orchestrator.

use cirquora_core::{CountryCode, LaneStatus, SystemStatus};

/// Aggregate of all lanes at one instant. Every number is measured.
#[derive(Clone, Debug, PartialEq)]
pub struct LanesSnapshot {
    pub lanes_total: u8,
    /// Lanes that serve flows (`Ready`, `Healthy`, `Degraded`).
    pub lanes_alive: u8,
    pub lanes: Vec<LaneStatus>,
    /// Distinct exit countries among live lanes (sorted).
    pub exit_countries: Vec<CountryCode>,
    /// Median liveness-probe latency over live lanes.
    pub median_latency_ms: Option<u32>,
    pub active_flows: u32,
    pub bytes_in: u64,
    pub bytes_out: u64,
    /// Live lanes that share an exit IP with another live lane.
    pub duplicate_exits: u8,
    /// Most recent error of a lane that is not serving.
    pub last_error: Option<String>,
    /// No lane serves and every lane has finished its first start attempt: the signal the
    /// orchestrator turns into "blocked" (kill switch).
    pub all_dead: bool,
}

impl LanesSnapshot {
    pub(crate) fn build(lanes: Vec<LaneStatus>, all_started: bool) -> Self {
        let alive: Vec<&LaneStatus> = lanes.iter().filter(|l| l.state.is_serving()).collect();
        let mut lat: Vec<u32> = alive.iter().filter_map(|l| l.latency_ms).collect();
        lat.sort_unstable();
        let median_latency_ms = match lat.len() {
            0 => None,
            n if n % 2 == 1 => Some(lat[n / 2]),
            n => Some(((lat[n / 2 - 1] as u64 + lat[n / 2] as u64) / 2) as u32),
        };
        let mut countries: Vec<CountryCode> = alive
            .iter()
            .filter_map(|l| l.exit.as_ref().and_then(|e| e.country.clone()))
            .collect();
        countries.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        countries.dedup();
        let last_error = lanes
            .iter()
            .filter(|l| !l.state.is_serving())
            .find_map(|l| l.last_error.clone());
        Self {
            lanes_total: lanes.len() as u8,
            lanes_alive: alive.len() as u8,
            exit_countries: countries,
            median_latency_ms,
            active_flows: lanes.iter().map(|l| l.active_flows).sum(),
            bytes_in: lanes.iter().map(|l| l.bytes_in).sum(),
            bytes_out: lanes.iter().map(|l| l.bytes_out).sum(),
            duplicate_exits: lanes.iter().filter(|l| l.duplicate_exit).count() as u8,
            last_error,
            all_dead: alive.is_empty() && all_started,
            lanes,
        }
    }

    /// Merge this fragment into the orchestrator's `SystemStatus` (lane fields only; mode,
    /// state and protection belong to the orchestrator).
    pub fn apply_to(&self, s: &mut SystemStatus) {
        s.lanes_total = self.lanes_total;
        s.lanes_alive = self.lanes_alive;
        s.lanes = self.lanes.clone();
        s.exit_countries = self.exit_countries.clone();
        s.median_latency_ms = self.median_latency_ms;
        s.active_flows = self.active_flows;
        s.bytes_in = self.bytes_in;
        s.bytes_out = self.bytes_out;
        s.last_error = self.last_error.clone();
    }
}
