//! Adapter exposing a [`Manager`] as an IPC [`Handler`].

use crate::Manager;
use async_trait::async_trait;
use cirquora_ipc::{
    Command, Event, Handler, StatsExitIpsPage, StatsExportResult, SuggestPortResult, WireError,
};
use serde::Serialize;
use serde_json::Value;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct IpcHandler {
    mgr: Manager,
    stop: CancellationToken,
}

impl IpcHandler {
    pub fn new(mgr: Manager) -> Self {
        Self {
            mgr,
            stop: CancellationToken::new(),
        }
    }

    /// Cancelled when a client sends the `shutdown` command; the host (daemon binary) stops
    /// when it fires, like on SIGTERM.
    pub fn shutdown_requested(&self) -> CancellationToken {
        self.stop.clone()
    }
}

fn v<T: Serialize>(x: T) -> Result<Value, WireError> {
    serde_json::to_value(x).map_err(|e| WireError::internal(e.to_string()))
}

#[async_trait]
impl Handler for IpcHandler {
    async fn handle(&self, cmd: Command) -> Result<Value, WireError> {
        let m = &self.mgr;
        if m.is_shutting_down() {
            return Err(WireError::new("cancelled", "daemon is shutting down"));
        }
        match cmd {
            // Answered by the server; never reach the handler.
            Command::Ping | Command::Subscribe { .. } | Command::Unsubscribe { .. } => {
                Err(WireError::internal("unexpected command"))
            }
            Command::Shutdown => {
                // Let the response reach the client before the server starts closing.
                let stop = self.stop.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    stop.cancel();
                });
                Ok(serde_json::json!({ "stopping": true }))
            }
            Command::Version => v(m.version_info()),
            Command::EngineStatus => v(m.engine_status()),
            Command::EngineStart => v(m.engine_start().await?),
            Command::EngineStop => v(m.engine_stop().await?),
            Command::EngineRefreshCircuits => {
                m.refresh_circuits().await?;
                Ok(Value::Null)
            }
            Command::RotateIp { ids, wait } => v(m.rotate_ip(&ids, wait).await?),
            Command::RotateIpAll { wait } => v(m.rotate_ip_all(wait).await?),
            Command::Overview => v(m.overview()),
            Command::ListProxies => v(m.list_proxies().await?),
            Command::GetProxy { id } => v(m.get_proxy(&id)?),
            Command::CreateProxy { config } => v(m.create_proxy(config).await?),
            Command::UpdateProxy { config } => v(m.update_proxy(config).await?),
            Command::DeleteProxy { id } => {
                m.delete_proxy(&id).await?;
                Ok(Value::Null)
            }
            Command::StartProxy { id, wait } => v(m.start_proxy_opts(&id, wait).await?),
            Command::StopProxy { id, force } => v(m.stop_proxy(&id, force).await?),
            Command::RestartProxy { id } => v(m.restart_proxy(&id).await?),
            Command::SuggestPort { preferred } => v(SuggestPortResult {
                port: m.suggest_port(preferred).await?,
            }),
            Command::ListGroups => v(m.list_groups().await?),
            Command::UpsertGroup { group } => v(m.upsert_group(group).await?),
            Command::DeleteGroup { id } => {
                let n = m.delete_group(&id).await?;
                Ok(serde_json::json!({ "ungrouped": n }))
            }
            Command::ListCountries => v(m.list_countries().await?),
            Command::ListGeoProfiles => v(m.list_geo_profiles().await?),
            Command::UpsertGeoProfile { profile } => v(m.upsert_geo_profile(profile).await?),
            Command::DeleteGeoProfile { id } => {
                m.delete_geo_profile(&id).await?;
                Ok(Value::Null)
            }
            Command::GeoipStatus => v(m.geoip_status()),
            Command::GeoipCheckNow => v(m.geoip_check_now()),
            Command::GetSettings => v(m.settings()),
            Command::SetSettings { settings } => v(m.set_settings(settings).await?),
            Command::ActivityQuery(q) => v(m.activity_query(&q)),
            Command::ExportDiagnostics => {
                Ok(serde_json::json!({ "text": m.export_diagnostics().await? }))
            }
            Command::ExportProfile { format } => v(m.export_profile(format).await?),
            Command::ImportProfile {
                text,
                format,
                dry_run,
                replace,
            } => v(m.import_profile(&text, format, dry_run, replace).await?),
            Command::StatsReport {
                range,
                exit_sort,
                limit,
                tz_offset_minutes,
            } => v(m
                .stats_report(
                    range,
                    exit_sort,
                    limit,
                    crate::stats::tz_offset_secs(tz_offset_minutes)?,
                )
                .await?),
            Command::StatsOverview => v(m.stats_overview().await?),
            Command::StatsExitIps {
                sort,
                limit,
                offset,
                search,
            } => {
                let (rows, total) = m
                    .stats_exit_ips(sort, limit, offset, search.as_deref())
                    .await?;
                v(StatsExitIpsPage { rows, total })
            }
            Command::StatsExport { format } => v(StatsExportResult {
                format,
                text: m.stats_export(format).await?,
            }),
            Command::StatsReset => {
                m.stats_reset().await?;
                Ok(Value::Null)
            }
            Command::SystemStatus => v(m.system_status()),
            Command::SystemConnect {
                mode,
                accept_incomplete_relay_list,
            } => v(m
                .system_connect_with(
                    mode,
                    crate::system::SystemConnectOptions {
                        accept_incomplete_relay_list,
                    },
                )
                .await?),
            Command::SystemDisconnect { restore_network } => {
                v(m.system_disconnect(restore_network).await?)
            }
            Command::SystemRestore => v(m.system_restore().await?),
            Command::SystemSetProtection { enabled, confirmed } => {
                v(m.system_set_protection(enabled, confirmed).await?)
            }
            Command::SystemRefreshLanes { ids } => v(m.system_refresh_lanes(&ids)?),
        }
    }

    fn events(&self) -> broadcast::Receiver<Event> {
        self.mgr.events()
    }
}
