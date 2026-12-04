//! Secret-free exports. Only the columns of the statistics tables; no destinations, no clients.

use crate::store::StatsStore;
use cirquora_core::{CirquoraError, ExitIpStat, Result};
use serde_json::json;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    Json,
    Csv,
}

pub(crate) const CSV_HEADER: &str =
    "ip,country,asn,asn_org,city,first_seen,last_seen,times_used,seconds_used,bytes_in,bytes_out,connections\n";
const CHUNK: u32 = 5000;

/// Quote a CSV field; neutralise spreadsheet formula injection (`=`, `+`, `-`, `@`, tab, CR).
pub(crate) fn csv_field(s: &str) -> String {
    let danger = s.starts_with(['=', '+', '-', '@', '\t', '\r']);
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    if danger {
        o.push('\'');
    }
    for ch in s.chars() {
        if ch == '"' {
            o.push('"');
        }
        o.push(ch);
    }
    o.push('"');
    o
}

fn csv_row(e: &ExitIpStat) -> String {
    format!(
        "{},{},{},{},{},{},{},{},{},{},{},{}\n",
        e.ip,
        e.country.as_ref().map(|c| c.as_str()).unwrap_or(""),
        e.asn.map(|a| a.to_string()).unwrap_or_default(),
        csv_field(e.asn_org.as_deref().unwrap_or("")),
        csv_field(e.city.as_deref().unwrap_or("")),
        e.first_seen,
        e.last_seen,
        e.times_used,
        e.seconds_used,
        e.bytes_in,
        e.bytes_out,
        e.connections
    )
}

impl StatsStore {
    /// Stream an export to `sink` in chunks (bounded memory regardless of table size).
    pub async fn export_with(
        &self,
        format: ExportFormat,
        mut sink: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        let storage = self.storage();
        let mut after: Option<String> = None;
        match format {
            ExportFormat::Csv => {
                sink(CSV_HEADER.as_bytes())?;
                loop {
                    let chunk = storage.stats_exit_chunk(after.as_deref(), CHUNK).await?;
                    let Some(last) = chunk.last() else { break };
                    after = Some(last.ip.to_string());
                    let mut buf = String::new();
                    for e in &chunk {
                        buf.push_str(&csv_row(e));
                    }
                    sink(buf.as_bytes())?;
                }
            }
            ExportFormat::Json => {
                let ov = self.overview().await?;
                let (ui, uo, uc) = storage.stats_unattributed().await?;
                let hourly = storage.stats_hourly_rows().await?;
                let head = json!({
                    "format": "cirquora-stats",
                    "version": 1,
                    "generated_at": crate::store::now_secs(),
                    "since": ov.since,
                    "totals": ov.totals,
                    "network": ov.network,
                    "unattributed": { "bytes_in": ui, "bytes_out": uo, "connections": uc },
                    "hourly": hourly.iter().map(|h| json!({
                        "hour_start": h.bucket_hour * 3600, "bytes_in": h.bytes_in, "bytes_out": h.bytes_out,
                        "connections": h.connections, "identity_changes": h.identity_changes,
                        "new_exit_ips": h.new_exit_ips, "probes_ok": h.probes_ok,
                        "probes_failed": h.probes_failed, "duplicate_unresolved": h.duplicate_unresolved,
                    })).collect::<Vec<_>>(),
                });
                let mut head = serde_json::to_string(&head)
                    .map_err(|e| CirquoraError::Storage(e.to_string()))?;
                // Re-open the object to append the streamed array.
                head.pop();
                head.push_str(",\"exit_ips\":[");
                sink(head.as_bytes())?;
                let mut first = true;
                loop {
                    let chunk = storage.stats_exit_chunk(after.as_deref(), CHUNK).await?;
                    let Some(last) = chunk.last() else { break };
                    after = Some(last.ip.to_string());
                    let mut buf = String::new();
                    for e in &chunk {
                        if !first {
                            buf.push(',');
                        }
                        first = false;
                        buf.push_str(
                            &serde_json::to_string(e)
                                .map_err(|e| CirquoraError::Storage(e.to_string()))?,
                        );
                    }
                    sink(buf.as_bytes())?;
                }
                sink(b"]}")?;
            }
        }
        Ok(())
    }

    /// Whole export in memory (use [`StatsStore::export_with`] to stream).
    pub async fn export(&self, format: ExportFormat) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        self.export_with(format, |b| {
            out.extend_from_slice(b);
            Ok(())
        })
        .await?;
        Ok(out)
    }
}
