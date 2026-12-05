//! The seam between the shell and the endpoint pool.
//!
//! Both implementations speak the IPC command vocabulary (`cirquora_ipc::Command`), so every
//! Tauri command is written once:
//! * [`Embedded`]: the manager runs in this process (Desktop mode); closing the GUI stops it.
//! * [`Remote`]: a client of `cirquora-daemon` over local IPC (Background mode); closing the
//!   GUI leaves the daemon running. Reconnects transparently and reports `Event::Lagged` after
//!   a reconnect so the forwarder re-syncs.

use async_trait::async_trait;
use cirquora_daemon::{IpcHandler, Manager};
use cirquora_ipc::{
    ClientError, Command, Endpoint, Event, Handler, IpcClient, IpcError, Pong, Topic, WireError,
    PROTOCOL_VERSION,
};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, Mutex};
use tokio::task::JoinHandle;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendKind {
    Embedded,
    Remote,
}

#[async_trait]
pub trait Backend: Send + Sync + 'static {
    fn kind(&self) -> BackendKind;
    async fn call(&self, cmd: Command) -> Result<Value, WireError>;
    /// Status / engine / activity / config events. May yield `Event::Lagged` (or a lagged
    /// receiver error): the consumer must re-fetch state.
    fn events(&self) -> broadcast::Receiver<Event>;
    /// Embedded: graceful manager shutdown (bounded by `deadline`). Remote: disconnect only.
    async fn shutdown(&self, deadline: Duration);
}

// ----------------------------------------------------------------------------- embedded

pub struct Embedded {
    mgr: Manager,
    handler: IpcHandler,
    recover: std::sync::Mutex<Vec<JoinHandle<()>>>,
}

impl Embedded {
    /// Wrap an opened manager. `run_recovery` starts crash recovery (auto-start endpoints) and the
    /// whole-system start-up step (what the daemon does after it starts): measure the kernel, report
    /// protection rules left by an earlier run (never silently dropped: status shows `blocking` and the
    /// Home screen offers Restore/Retry), then honour `auto_connect`.
    pub fn new(mgr: Manager, run_recovery: bool) -> Self {
        let mut tasks = Vec::new();
        if run_recovery {
            let m = mgr.clone();
            tasks.push(tokio::spawn(async move {
                m.recover().await;
            }));
            let m = mgr.clone();
            tasks.push(tokio::spawn(async move {
                m.system_init().await;
            }));
        }
        Self {
            handler: IpcHandler::new(mgr.clone()),
            mgr,
            recover: std::sync::Mutex::new(tasks),
        }
    }
}

#[async_trait]
impl Backend for Embedded {
    fn kind(&self) -> BackendKind {
        BackendKind::Embedded
    }

    async fn call(&self, cmd: Command) -> Result<Value, WireError> {
        match cmd {
            // Answered by the IPC server in daemon mode; mirror that here.
            Command::Ping => Ok(serde_json::to_value(Pong {
                protocol_version: PROTOCOL_VERSION,
            })
            .unwrap_or(Value::Null)),
            Command::Subscribe { topics } => Ok(serde_json::json!({ "subscribed": topics })),
            Command::Unsubscribe { .. } => Ok(serde_json::json!({ "subscribed": [] })),
            // There is no separate process to stop; quitting the app stops the manager.
            Command::Shutdown => Err(WireError::new(
                "unsupported",
                "no background service in this mode",
            )),
            cmd => self.handler.handle(cmd).await,
        }
    }

    fn events(&self) -> broadcast::Receiver<Event> {
        self.mgr.events()
    }

    async fn shutdown(&self, deadline: Duration) {
        for h in self
            .recover
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .drain(..)
        {
            h.abort();
        }
        if tokio::time::timeout(deadline, self.mgr.shutdown())
            .await
            .is_err()
        {
            tracing::warn!("manager shutdown exceeded {deadline:?}; exiting anyway");
        }
    }
}

// ----------------------------------------------------------------------------- remote

struct RemoteInner {
    endpoint: Endpoint,
    /// `Some`: a SERVICE endpoint (the daemon runs as the dedicated engine account; its socket and peer identity are
    /// pinned, see `cirquora_ipc::ServicePolicy`).
    service: Option<cirquora_ipc::ServicePolicy>,
    client: Mutex<Option<IpcClient>>,
    events: broadcast::Sender<Event>,
}

pub struct Remote {
    inner: Arc<RemoteInner>,
    pump: std::sync::Mutex<Option<JoinHandle<()>>>,
}

fn to_wire(e: ClientError) -> WireError {
    match e {
        ClientError::Wire(w) => w,
        other => WireError::new(other.code().to_owned(), other.to_string()),
    }
}

impl RemoteInner {
    async fn connect(&self) -> Result<IpcClient, IpcError> {
        let c = match &self.service {
            Some(p) => IpcClient::connect_service(&self.endpoint, p).await?,
            None => IpcClient::connect(&self.endpoint).await?,
        };
        let mut topics = vec![
            Topic::Status,
            Topic::Engine,
            Topic::Activity,
            Topic::Config,
            Topic::Geoip,
            Topic::Stats,
            Topic::System,
        ];
        // An older daemon does not know the newest topics (`system`, `stats`): drop them one by one.
        loop {
            match c.subscribe(topics.clone()).await {
                Ok(_) => return Ok(c),
                Err(e) if topics.len() > 4 => {
                    tracing::debug!(error = %e, "daemon rejected a topic; retrying without {:?}", topics.last());
                    topics.pop();
                }
                Err(e) => return Err(IpcError::Other(e.to_string())),
            }
        }
    }

    /// The live client, reconnecting if the previous connection closed.
    async fn client(&self) -> Result<IpcClient, IpcError> {
        let mut g = self.client.lock().await;
        if let Some(c) = g.as_ref().filter(|c| !c.is_closed()) {
            return Ok(c.clone());
        }
        let c = self.connect().await?;
        *g = Some(c.clone());
        Ok(c)
    }
}

impl Remote {
    /// Connect to a running daemon (fails if none is listening) and start the event pump.
    pub async fn connect(endpoint: Endpoint) -> Result<Remote, IpcError> {
        Self::connect_inner(endpoint, None).await
    }

    /// Connect to the installed background SERVICE (whole-system mode): the engine account's socket, with the
    /// server identity pinned to `policy.server_uids`.
    pub async fn connect_service(
        endpoint: Endpoint,
        policy: cirquora_ipc::ServicePolicy,
    ) -> Result<Remote, IpcError> {
        Self::connect_inner(endpoint, Some(policy)).await
    }

    async fn connect_inner(
        endpoint: Endpoint,
        service: Option<cirquora_ipc::ServicePolicy>,
    ) -> Result<Remote, IpcError> {
        let (tx, _) = broadcast::channel(512);
        let inner = Arc::new(RemoteInner {
            endpoint,
            service,
            client: Mutex::new(None),
            events: tx,
        });
        inner.client().await?;
        let pump = tokio::spawn(pump(inner.clone()));
        Ok(Remote {
            inner,
            pump: std::sync::Mutex::new(Some(pump)),
        })
    }
}

async fn pump(inner: Arc<RemoteInner>) {
    let mut first = true;
    let mut backoff = Duration::from_millis(500);
    loop {
        let client = match inner.client().await {
            Ok(c) => c,
            Err(e) => {
                tracing::debug!(error = %e, "daemon not reachable; retrying");
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(Duration::from_secs(10));
                continue;
            }
        };
        backoff = Duration::from_millis(500);
        if !first {
            // State may have changed while disconnected.
            let _ = inner.events.send(Event::Lagged { skipped: 0 });
        }
        first = false;
        let mut rx = client.events();
        let mut watch = tokio::time::interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                ev = rx.recv() => match ev {
                    Ok(ev) => { let _ = inner.events.send(ev); }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        let _ = inner.events.send(Event::Lagged { skipped: n });
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                },
                _ = watch.tick() => if client.is_closed() { break },
            }
        }
    }
}

#[async_trait]
impl Backend for Remote {
    fn kind(&self) -> BackendKind {
        BackendKind::Remote
    }

    async fn call(&self, cmd: Command) -> Result<Value, WireError> {
        let client = self
            .inner
            .client()
            .await
            .map_err(|e| WireError::new("ipc", e.to_string()))?;
        // "New IP" may probe through Tor several times; the daemon bounds it (50 s).
        let timeout = match cmd {
            Command::RotateIp { .. } | Command::RotateIpAll { .. } => Duration::from_secs(90),
            _ => Duration::from_secs(10),
        };
        // `overloaded` (per-connection in-flight cap) is transient: back off and retry.
        let mut delay = Duration::from_millis(50);
        for attempt in 0..8 {
            match client.request_timeout(cmd.clone(), timeout).await {
                Err(ClientError::Wire(w)) if w.code == "overloaded" && attempt < 7 => {
                    tokio::time::sleep(delay).await;
                    delay = (delay * 2).min(Duration::from_secs(2));
                }
                other => return other.map_err(to_wire),
            }
        }
        unreachable!("the last attempt returns")
    }

    fn events(&self) -> broadcast::Receiver<Event> {
        self.inner.events.subscribe()
    }

    async fn shutdown(&self, _deadline: Duration) {
        if let Some(h) = self.pump.lock().unwrap_or_else(|p| p.into_inner()).take() {
            h.abort();
        }
        // Dropping the client closes the connection; the daemon keeps running.
        self.inner.client.lock().await.take();
    }
}

// ----------------------------------------------------------------------------- split (service)

/// Where the user asks the gateway for a grant (see `cirquora_system::gateway`).
#[derive(Clone, Debug)]
pub struct GrantRoute {
    pub control_socket: std::path::PathBuf,
    pub controller_uids: Vec<u32>,
}

/// Which grant a command needs, if any: the steps that remove the kill switch are authorised by the USER on the
/// gateway's control socket BEFORE the engine service is asked (the engine cannot create grants).
pub fn grant_for(cmd: &Command) -> Option<cirquora_system::gateway::GrantKind> {
    use cirquora_system::gateway::GrantKind;
    match cmd {
        Command::SystemRestore => Some(GrantKind::Restore),
        Command::SystemDisconnect { restore_network } => Some(if *restore_network {
            GrantKind::Restore
        } else {
            GrantKind::ProtectionOff
        }),
        Command::SystemSetProtection { enabled: false, .. } => Some(GrantKind::ProtectionOff),
        // Settings that switch protection off while connected go through `set_protection` in the daemon as well.
        Command::SetSettings { .. } => None,
        _ => None,
    }
}

fn is_system_command(cmd: &Command) -> bool {
    matches!(
        cmd,
        Command::SystemStatus
            | Command::SystemConnect { .. }
            | Command::SystemDisconnect { .. }
            | Command::SystemRestore
            | Command::SystemSetProtection { .. }
            | Command::SystemRefreshLanes { .. }
    )
}

/// The desktop's two daemons: `main` (embedded or the user's own daemon: the proxy pool) and `system` (the
/// installed background service, a different account: whole-system mode). `system_*` commands go to the service,
/// after the grant where the step removes the kill switch; the `system` block of the settings is read from and
/// mirrored to the service (it is authoritative for it); everything else stays with `main`. Events of the service
/// that concern system mode are merged into one stream.
pub struct SplitBackend {
    main: Arc<dyn Backend>,
    system: Arc<dyn Backend>,
    grants: Option<GrantRoute>,
    events: broadcast::Sender<Event>,
    pumps: std::sync::Mutex<Vec<JoinHandle<()>>>,
}

impl SplitBackend {
    pub fn new(
        main: Arc<dyn Backend>,
        system: Arc<dyn Backend>,
        grants: Option<GrantRoute>,
    ) -> Arc<Self> {
        let (tx, _) = broadcast::channel(512);
        let mut pumps = Vec::new();
        // main -> everything except system events (the embedded manager has none worth showing)
        let mut rx = main.events();
        let t = tx.clone();
        pumps.push(tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(Event::System { .. } | Event::SystemBlocked { .. }) => {}
                    Ok(ev) => {
                        let _ = t.send(ev);
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        let _ = t.send(Event::Lagged { skipped: n });
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }));
        // service -> system events (and a resync marker after a lag or a reconnect)
        let mut rx = system.events();
        let t = tx.clone();
        pumps.push(tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(
                        ev @ (Event::System { .. }
                        | Event::SystemBlocked { .. }
                        | Event::Lagged { .. }),
                    ) => {
                        let _ = t.send(ev);
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        let _ = t.send(Event::Lagged { skipped: n });
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }));
        Arc::new(Self {
            main,
            system,
            grants,
            events: tx,
            pumps: std::sync::Mutex::new(pumps),
        })
    }

    async fn authorize(&self, cmd: &Command) -> Result<(), WireError> {
        let (Some(kind), Some(route)) = (grant_for(cmd), self.grants.as_ref()) else {
            return Ok(());
        };
        #[cfg(unix)]
        {
            let r = cirquora_system::gateway::unix::request_grant(
                &route.control_socket,
                &route.controller_uids,
                kind,
                // The desktop does not mint the root-confirmed off-token (an OS authentication per disconnect); the
                // installers configure the helper accordingly (docs/system-mode-install.md).
                None,
            )
            .await
            .map_err(|e| {
                WireError::new(
                    "ipc",
                    format!("cannot reach the Cirquora gateway to authorise this step: {e}"),
                )
            })?;
            if !r.ok {
                return Err(WireError::new(
                    "unauthorized",
                    format!(
                        "the Cirquora gateway refused the authorisation: {}",
                        r.error.unwrap_or_default()
                    ),
                ));
            }
        }
        #[cfg(not(unix))]
        {
            let _ = (kind, route);
        }
        Ok(())
    }
}

#[async_trait]
impl Backend for SplitBackend {
    fn kind(&self) -> BackendKind {
        self.main.kind()
    }

    async fn call(&self, cmd: Command) -> Result<Value, WireError> {
        if is_system_command(&cmd) {
            self.authorize(&cmd).await?;
            return self.system.call(cmd).await;
        }
        match cmd {
            Command::GetSettings => {
                let mut m = self.main.call(Command::GetSettings).await?;
                if let Ok(s) = self.system.call(Command::GetSettings).await {
                    if let (Some(mo), Some(sys)) = (m.as_object_mut(), s.get("system")) {
                        mo.insert("system".into(), sys.clone());
                    }
                }
                Ok(m)
            }
            Command::SetSettings { settings } => {
                // The service owns the `system` block: mirror it there first (it validates and may refuse, for
                // example "protection off" without the confirmation), then keep the user's own store in step.
                let sys_block = serde_json::to_value(&settings.system).unwrap_or(Value::Null);
                if let Ok(mut cur) = self.system.call(Command::GetSettings).await {
                    if let Some(o) = cur.as_object_mut() {
                        o.insert("system".into(), sys_block);
                    }
                    if let Ok(s) = serde_json::from_value(cur) {
                        self.system
                            .call(Command::SetSettings { settings: s })
                            .await?;
                    }
                }
                self.main.call(Command::SetSettings { settings }).await
            }
            other => self.main.call(other).await,
        }
    }

    fn events(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    async fn shutdown(&self, deadline: Duration) {
        for h in self
            .pumps
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .drain(..)
        {
            h.abort();
        }
        // The service keeps running (and the kill switch stays): only disconnect from it.
        self.system.shutdown(deadline).await;
        self.main.shutdown(deadline).await;
    }
}

#[cfg(test)]
mod split_tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    struct Fake {
        name: &'static str,
        calls: StdMutex<Vec<String>>,
        tx: broadcast::Sender<Event>,
        reply: Value,
    }
    impl Fake {
        fn new(name: &'static str, reply: Value) -> Arc<Self> {
            Arc::new(Self {
                name,
                calls: StdMutex::new(vec![]),
                tx: broadcast::channel(16).0,
                reply,
            })
        }
        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
    }
    #[async_trait]
    impl Backend for Fake {
        fn kind(&self) -> BackendKind {
            BackendKind::Embedded
        }
        async fn call(&self, cmd: Command) -> Result<Value, WireError> {
            self.calls.lock().unwrap().push(cmd.method().to_owned());
            Ok(self.reply.clone())
        }
        fn events(&self) -> broadcast::Receiver<Event> {
            let _ = self.name;
            self.tx.subscribe()
        }
        async fn shutdown(&self, _: Duration) {}
    }

    #[test]
    fn only_the_steps_that_remove_the_kill_switch_need_a_grant() {
        use cirquora_system::gateway::GrantKind::*;
        assert_eq!(grant_for(&Command::SystemRestore), Some(Restore));
        assert_eq!(
            grant_for(&Command::SystemDisconnect {
                restore_network: false
            }),
            Some(ProtectionOff)
        );
        assert_eq!(
            grant_for(&Command::SystemDisconnect {
                restore_network: true
            }),
            Some(Restore)
        );
        assert_eq!(
            grant_for(&Command::SystemSetProtection {
                enabled: false,
                confirmed: true
            }),
            Some(ProtectionOff)
        );
        for c in [
            Command::SystemStatus,
            Command::SystemConnect {
                mode: None,
                accept_incomplete_relay_list: false,
            },
            Command::SystemSetProtection {
                enabled: true,
                confirmed: false,
            },
            Command::SystemRefreshLanes { ids: vec![] },
            Command::GetSettings,
        ] {
            assert_eq!(grant_for(&c), None, "{}", c.method());
        }
    }

    #[tokio::test]
    async fn system_commands_go_to_the_service_the_rest_to_the_user_daemon() {
        let main = Fake::new("main", serde_json::json!({"ok": "main"}));
        let svc = Fake::new("svc", serde_json::json!({"ok": "svc"}));
        let split = SplitBackend::new(main.clone(), svc.clone(), None);
        split.call(Command::SystemStatus).await.unwrap();
        split
            .call(Command::SystemConnect {
                mode: None,
                accept_incomplete_relay_list: false,
            })
            .await
            .unwrap();
        split.call(Command::Ping).await.unwrap();
        assert_eq!(svc.calls(), ["system_status", "system_connect"]);
        assert_eq!(main.calls(), ["ping"]);
    }

    // The grant over the gateway's control socket exists on unix only.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_failed_authorisation_stops_the_disconnect_before_the_service_hears_of_it() {
        let main = Fake::new("main", Value::Null);
        let svc = Fake::new("svc", Value::Null);
        // control socket that does not exist: the grant cannot be made
        let route = GrantRoute {
            control_socket: "/nonexistent/cirquora-control.sock".into(),
            controller_uids: vec![1],
        };
        let split = SplitBackend::new(main, svc.clone(), Some(route));
        for c in [
            Command::SystemDisconnect {
                restore_network: false,
            },
            Command::SystemRestore,
            Command::SystemSetProtection {
                enabled: false,
                confirmed: true,
            },
        ] {
            let e = split.call(c).await.unwrap_err();
            assert_eq!(e.code, "ipc", "{e}");
        }
        assert!(
            svc.calls().is_empty(),
            "the service must not be asked without the grant"
        );
        // turning protection ON needs nothing
        split
            .call(Command::SystemSetProtection {
                enabled: true,
                confirmed: false,
            })
            .await
            .unwrap();
        assert_eq!(svc.calls(), ["system_set_protection"]);
    }

    #[tokio::test]
    async fn settings_system_block_comes_from_the_service() {
        let main = Fake::new(
            "main",
            serde_json::json!({"engine": "arti", "system": {"lanes": 8}}),
        );
        let svc = Fake::new(
            "svc",
            serde_json::json!({"engine": "arti", "system": {"lanes": 22}}),
        );
        let split = SplitBackend::new(main, svc, None);
        let v = split.call(Command::GetSettings).await.unwrap();
        assert_eq!(v["system"]["lanes"], 22);
        assert_eq!(v["engine"], "arti");
    }
}
