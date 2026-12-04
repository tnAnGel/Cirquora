//! Optional local HTTP API (core subset of `docs/openapi.yaml`): status, proxies list/start/stop/
//! rotate (new exit IP), groups list/create, read-only statistics (`/v1/stats/overview`, `/v1/stats/report`).
//!
//! Security: loopback bind only; every request needs `Authorization: Bearer <token>`
//! (constant-time comparison); the `Host` header must be a loopback authority (DNS-rebinding
//! defence); no CORS headers; request bodies are size-limited and go through the same
//! validators as IPC; bodies are never logged.

use crate::Manager;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Path, RawQuery, State};
use axum::http::{header, Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use cirquora_core::{CirquoraError, EngineState, GroupConfig, GroupId, Overridable, ProxyId};
use cirquora_ipc::ProxyView;
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path as FsPath;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

const MAX_BODY: usize = 64 * 1024;

#[derive(Clone)]
struct Api {
    mgr: Manager,
    token: Arc<String>,
    port: u16,
}

pub struct ApiHandle {
    pub addr: SocketAddr,
    cancel: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}

impl ApiHandle {
    pub async fn stop(self) {
        self.cancel.cancel();
        let _ = tokio::time::timeout(std::time::Duration::from_secs(3), self.task).await;
    }
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    // Constant-time for equal lengths; length leak is acceptable (token length is public).
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

struct ApiError(CirquoraError);
impl From<CirquoraError> for ApiError {
    fn from(e: CirquoraError) -> Self {
        Self(e)
    }
}
fn status_of(code: &str) -> StatusCode {
    match code {
        "invalid_config" => StatusCode::BAD_REQUEST,
        "not_found" => StatusCode::NOT_FOUND,
        "port_in_use" => StatusCode::CONFLICT,
        "no_exit_for_policy" => StatusCode::UNPROCESSABLE_ENTITY,
        "limit_exceeded" => StatusCode::TOO_MANY_REQUESTS,
        "timeout" => StatusCode::GATEWAY_TIMEOUT,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}
fn err_body(code: &str, message: String) -> Value {
    json!({ "code": code, "message": message })
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let c = self.0.code();
        (status_of(c), Json(err_body(c, self.0.to_string()))).into_response()
    }
}

async fn guard(State(api): State<Api>, req: Request<Body>, next: Next) -> Response {
    let unauthorized = || {
        (
            StatusCode::UNAUTHORIZED,
            Json(err_body("unauthorized", "missing or invalid token".into())),
        )
            .into_response()
    };
    // DNS-rebinding defence: only loopback authorities with our port.
    let host_ok = req
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .map(|h| {
            let p = api.port;
            [
                format!("127.0.0.1:{p}"),
                format!("localhost:{p}"),
                format!("[::1]:{p}"),
            ]
            .iter()
            .any(|a| a.eq_ignore_ascii_case(h))
        })
        .unwrap_or(false);
    if !host_ok {
        return (
            StatusCode::FORBIDDEN,
            Json(err_body("unauthorized", "unexpected Host header".into())),
        )
            .into_response();
    }
    let ok = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .map(|t| ct_eq(t.as_bytes(), api.token.as_bytes()))
        .unwrap_or(false);
    if !ok {
        return unauthorized();
    }
    next.run(req).await
}

fn flat(v: &ProxyView) -> Value {
    json!({
        "id": v.config.id,
        "name": v.config.name,
        "group": v.config.group,
        "listen_ip": v.config.listen_ip,
        "listen_port": v.config.listen_port,
        "protocol": v.config.protocol,
        "state": v.status.state,
        "exit": v.status.exit.as_ref().map(|e| json!({"country": e.country, "ip": e.ip})),
        "latency_ms": v.status.latency_ms,
        "uptime_secs": v.status.uptime_secs,
        "active_connections": v.status.active_connections,
        "bytes_in": v.status.bytes_in,
        "bytes_out": v.status.bytes_out,
        "last_error": v.status.last_error,
        "last_check": v.status.last_check,
        "ip_changed_at": v.status.ip_changed_at,
        "exit_unique": v.status.exit_unique,
        "unique_exit": v.config.unique_exit,
        "auto_recover": v.effective.recovery.auto_recover,
        "next_retry_at": v.status.next_retry_at,
    })
}

async fn status(State(api): State<Api>) -> Json<Value> {
    let o = api.mgr.overview();
    let (state, percent, reason) = match &o.engine.state {
        EngineState::Stopped => ("stopped", None, None),
        EngineState::Bootstrapping { percent, .. } => ("bootstrapping", Some(*percent), None),
        EngineState::Ready => ("ready", None, None),
        EngineState::Failed { reason } => ("failed", None, Some(reason.clone())),
        EngineState::Stopping => ("stopping", None, None),
    };
    Json(json!({
        "engine": { "kind": o.engine.kind, "state": state, "percent": percent, "reason": reason },
        "endpoints": o.by_state,
        "active_connections": o.active_connections,
    }))
}

async fn list_proxies(State(api): State<Api>) -> Result<Json<Value>, ApiError> {
    let v = api.mgr.list_proxies().await?;
    Ok(Json(Value::Array(v.iter().map(flat).collect())))
}

async fn start(State(api): State<Api>, Path(id): Path<String>) -> Result<Json<Value>, ApiError> {
    Ok(Json(flat(&api.mgr.start_proxy(&ProxyId(id)).await?)))
}

async fn stop(State(api): State<Api>, Path(id): Path<String>) -> Result<Json<Value>, ApiError> {
    Ok(Json(flat(&api.mgr.stop_proxy(&ProxyId(id), false).await?)))
}

/// `POST /v1/proxies/{id}/rotate`: new identity for this endpoint only. Waits (bounded) for
/// the new exit; honors `unique_exit`.
async fn rotate(State(api): State<Api>, Path(id): Path<String>) -> Result<Json<Value>, ApiError> {
    let id = ProxyId(id);
    let res = api.mgr.rotate_ip(std::slice::from_ref(&id), true).await?;
    let r = res.into_iter().next();
    let view = api.mgr.get_proxy(&id)?;
    Ok(Json(json!({
        "proxy": flat(&view),
        "rotation": r.map(|r| json!({
            "ok": r.ok,
            "old_ip": r.old_ip,
            "new_ip": r.new_ip,
            "attempts": r.attempts,
            "unique": r.unique,
            "pending": r.pending,
            "error": r.error,
        })),
    })))
}

/// Read-only status of the local GeoIP database.
async fn geoip_status(State(api): State<Api>) -> Json<cirquora_core::GeoipStatus> {
    Json(api.mgr.geoip_status())
}

/// `GET /v1/system/status`: whole-system mode status (read-only; measured). Connecting, disconnecting and
/// the kill switch are deliberately not exposed over HTTP (local IPC/CLI only).
async fn system_status(State(api): State<Api>) -> Json<cirquora_core::SystemStatus> {
    Json(api.mgr.system_status())
}

/// `GET /v1/stats/overview`: lifetime statistics overview (read-only; measured facts only).
async fn stats_overview(State(api): State<Api>) -> Result<Json<Value>, ApiError> {
    let o = api.mgr.stats_overview().await?;
    Ok(Json(serde_json::to_value(o).unwrap_or(Value::Null)))
}

/// `GET /v1/stats/report?range=day|week|month|year|all[&exit_sort=traffic|times_used|seconds_used|last_seen][&limit=N]`.
async fn stats_report(
    State(api): State<Api>,
    RawQuery(q): RawQuery,
) -> Result<Json<Value>, ApiError> {
    let bad = |m: String| ApiError(CirquoraError::InvalidConfig(m));
    let (mut range, mut sort, mut limit) = (
        cirquora_core::StatsRange::default(),
        cirquora_core::ExitSort::default(),
        None,
    );
    for pair in q
        .as_deref()
        .unwrap_or("")
        .split('&')
        .filter(|p| !p.is_empty())
    {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let quoted = || serde_json::Value::String(v.to_owned());
        match k {
            "range" => {
                range = serde_json::from_value(quoted())
                    .map_err(|_| bad("range must be day, week, month, year or all".into()))?
            }
            "exit_sort" => {
                sort = serde_json::from_value(quoted()).map_err(|_| {
                    bad("exit_sort must be traffic, times_used, seconds_used or last_seen".into())
                })?
            }
            "limit" => {
                limit = Some(
                    v.parse::<u32>()
                        .ok()
                        .filter(|n| (1..=1000).contains(n))
                        .ok_or_else(|| bad("limit must be 1-1000".into()))?,
                )
            }
            _ => return Err(bad(format!("unknown query parameter '{k}'"))),
        }
    }
    let r = api.mgr.stats_report(range, sort, limit, 0).await?;
    Ok(Json(serde_json::to_value(r).unwrap_or(Value::Null)))
}

async fn list_groups(State(api): State<Api>) -> Result<Json<Value>, ApiError> {
    let groups = api.mgr.list_groups().await?;
    let proxies = api.mgr.list_proxies().await?;
    let out: Vec<Value> = groups
        .iter()
        .map(|g| {
            let mut summary = std::collections::BTreeMap::<String, u32>::new();
            let mut n = 0;
            for p in proxies
                .iter()
                .filter(|p| p.config.group.as_ref() == Some(&g.id))
            {
                n += 1;
                let k = serde_json::to_value(p.status.state)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default();
                *summary.entry(k).or_default() += 1;
            }
            json!({ "id": g.id, "name": g.name, "proxy_count": n, "state_summary": summary })
        })
        .collect();
    Ok(Json(Value::Array(out)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupInput {
    name: String,
}

async fn create_group(
    State(api): State<Api>,
    Json(i): Json<GroupInput>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let g = api
        .mgr
        .upsert_group(GroupConfig {
            id: GroupId::new(),
            name: i.name,
            defaults: Overridable::default(),
        })
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "id": g.id, "name": g.name, "proxy_count": 0, "state_summary": {} })),
    ))
}

pub fn router(mgr: Manager, token: String, port: u16) -> Router {
    let api = Api {
        mgr,
        token: Arc::new(token),
        port,
    };
    Router::new()
        .route("/v1/status", get(status))
        .route("/v1/proxies", get(list_proxies))
        .route("/v1/proxies/:id/start", post(start))
        .route("/v1/proxies/:id/stop", post(stop))
        .route("/v1/proxies/:id/rotate", post(rotate))
        .route("/v1/geoip", get(geoip_status))
        .route("/v1/system/status", get(system_status))
        .route("/v1/stats/overview", get(stats_overview))
        .route("/v1/stats/report", get(stats_report))
        .route("/v1/groups", get(list_groups).post(create_group))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(middleware::from_fn_with_state(api.clone(), guard))
        .with_state(api)
}

/// Bind `127.0.0.1:port` (never anything else) and serve until stopped. `port` 0 picks one.
pub async fn serve(mgr: Manager, token: String, port: u16) -> std::io::Result<ApiHandle> {
    let listener = tokio::net::TcpListener::bind((IpAddr::V4(Ipv4Addr::LOCALHOST), port)).await?;
    let addr = listener.local_addr()?;
    let app = router(mgr, token, addr.port());
    let cancel = CancellationToken::new();
    let c = cancel.clone();
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move { c.cancelled().await })
            .await;
    });
    Ok(ApiHandle { addr, cancel, task })
}

/// an existing `api-token` must be a regular file (not a symlink) owned like the data
/// directory (which startup verified is ours); group/other bits are removed (`0600`). Anything
/// else is refused instead of trusting a file somebody else may have planted or can read.
#[cfg(unix)]
fn check_existing_token_file(data_dir: &FsPath, p: &FsPath) -> std::io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let m = match std::fs::symlink_metadata(p) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let bad = |why: &str| {
        std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!(
                "{} {why}; remove it to let Cirquora create a new token",
                p.display()
            ),
        )
    };
    if !m.file_type().is_file() {
        return Err(bad("is not a regular file (symlink or special file)"));
    }
    if m.uid() != std::fs::metadata(data_dir)?.uid() {
        return Err(bad("is not owned by the owner of the data directory"));
    }
    if m.mode() & 0o077 != 0 {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Token source: `CIRQUORA_API_TOKEN`, else `<data_dir>/api-token` (generated, 0600).
pub fn load_or_create_token(data_dir: &FsPath) -> std::io::Result<String> {
    if let Ok(t) = std::env::var("CIRQUORA_API_TOKEN") {
        if t.len() >= 16 {
            return Ok(t);
        }
    }
    let p = data_dir.join("api-token");
    #[cfg(unix)]
    check_existing_token_file(data_dir, &p)?;
    if let Ok(t) = std::fs::read_to_string(&p) {
        let t = t.trim().to_string();
        if t.len() >= 32 {
            return Ok(t);
        }
    }
    let t = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&p)?;
        f.write_all(t.as_bytes())?;
    }
    #[cfg(not(unix))]
    {
        // Windows: create the (empty) file, give it a protected DACL (current user + SYSTEM
        // only, the 0600 equivalent) and only then write the secret, so it is never readable by
        // others, not even briefly. On failure the file is removed and the error returned.
        std::fs::write(&p, b"")?;
        #[cfg(windows)]
        if let Err(e) = cirquora_ipc::restrict_to_current_user(&p, false) {
            let _ = std::fs::remove_file(&p);
            return Err(e);
        }
        std::fs::write(&p, &t)?;
    }
    Ok(t)
}

/// Start the API when `settings.api_enabled`; otherwise do nothing (disabled by default).
pub async fn spawn_if_enabled(
    mgr: &Manager,
    data_dir: &FsPath,
) -> anyhow::Result<Option<ApiHandle>> {
    let s = mgr.settings();
    if !s.api_enabled {
        return Ok(None);
    }
    let token = load_or_create_token(data_dir)?;
    let h = serve(mgr.clone(), token, s.api_port).await?;
    tracing::info!(addr = %h.addr, "local HTTP API enabled (loopback only)");
    Ok(Some(h))
}
