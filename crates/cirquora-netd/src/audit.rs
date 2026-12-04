//! Secret-free audit log of every request handled by the helper. Plans are summarised by counts and
//! the interface name; relay addresses, paths and tokens are never written.

use crate::proto::Request;
use serde::Serialize;
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AuditEvent {
    pub ts_ms: i64,
    pub peer: String,
    pub op: String,
    /// `ok`, `denied`, or the error code.
    pub outcome: String,
    pub detail: String,
}

impl AuditEvent {
    pub fn new(peer: &str, op: &str, outcome: &str, detail: String) -> Self {
        let ts_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        Self {
            ts_ms,
            peer: peer.into(),
            op: op.into(),
            outcome: outcome.into(),
            detail,
        }
    }
}

/// One-line summary of a request without any address material.
pub fn summarize(r: &Request) -> String {
    match r {
        Request::Prepare { plan } => format!(
            "tun={} relays={} lan={} ip_protection={} dns_redirect={}",
            plan.tun_name,
            plan.relay_allowlist.len(),
            plan.lan_ranges.len(),
            plan.ip_protection,
            plan.dns_redirect
        ),
        Request::ArmProtection { plan } => format!(
            "tun={} relays={} lan={} permit_tunnel={}",
            plan.tun_name,
            plan.relay_allowlist.len(),
            plan.lan_ranges.len(),
            plan.permit_tunnel
        ),
        Request::UpdateRelayAllowlist { relays } => format!("relays={}", relays.len()),
        Request::Disarm {
            allow_tunnel_up, ..
        } => format!("allow_tunnel_up={allow_tunnel_up}"),
        Request::Hello { version } => format!("version={version}"),
        _ => String::new(),
    }
}

pub trait AuditSink: Send + Sync {
    fn record(&self, e: &AuditEvent);
}

pub struct TracingAudit;
impl AuditSink for TracingAudit {
    fn record(&self, e: &AuditEvent) {
        tracing::info!(target: "cirquora_netd::audit", peer = %e.peer, op = %e.op, outcome = %e.outcome, detail = %e.detail, "audit");
    }
}

/// Append-only JSON lines file (mode 0600).
pub struct FileAudit(Mutex<std::fs::File>);
impl FileAudit {
    pub fn open(path: &Path) -> std::io::Result<Self> {
        let mut o = std::fs::OpenOptions::new();
        o.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        Ok(Self(Mutex::new(o.open(path)?)))
    }
}
impl AuditSink for FileAudit {
    fn record(&self, e: &AuditEvent) {
        if let Ok(mut l) = serde_json::to_string(e) {
            l.push('\n');
            let _ = self.0.lock().unwrap().write_all(l.as_bytes());
        }
    }
}

#[derive(Default)]
pub struct MemAudit(pub Mutex<Vec<AuditEvent>>);
impl AuditSink for MemAudit {
    fn record(&self, e: &AuditEvent) {
        self.0.lock().unwrap().push(e.clone());
    }
}
