#![allow(dead_code)]
use cirquora_netd::client::{ClientConfig, Connector, NetdClient};
use cirquora_netd::peer::{PeerIdentity, PeerPolicy};
use cirquora_netd::server::{NetdServer, ServerConfig};
use cirquora_netd::{Engine, MockBackend};
use std::sync::Arc;

pub use cirquora_netd::validate::sample_plan;

pub const USER_UID: u32 = 501;

pub fn user() -> PeerIdentity {
    PeerIdentity::Unix {
        uid: USER_UID,
        gid: 20,
        pid: Some(42),
    }
}

pub fn policy() -> PeerPolicy {
    PeerPolicy {
        allowed_uids: vec![USER_UID],
        allowed_sids: vec![],
        allow_root: false,
    }
}

pub fn mock_server(cfg: impl FnOnce(&mut ServerConfig)) -> (Arc<NetdServer>, Arc<MockBackend>) {
    let mock = MockBackend::shared();
    let engine = Arc::new(Engine::new(mock.clone()));
    let mut c = ServerConfig::new(policy());
    cfg(&mut c);
    (NetdServer::new(engine, c), mock)
}

/// A connector whose every connection is served by `server` as `peer`.
pub fn duplex_connector(server: Arc<NetdServer>, peer: PeerIdentity) -> Connector {
    Arc::new(move || {
        let (a, b) = tokio::io::duplex(1 << 20);
        let s = server.clone();
        let p = peer.clone();
        tokio::spawn(async move { s.handle_connection(b, p).await });
        Box::pin(async move { Ok(Box::new(a) as cirquora_netd::transport::BoxIo) })
    })
}

pub fn client_for(server: Arc<NetdServer>) -> NetdClient {
    NetdClient::with_connector(duplex_connector(server, user()), ClientConfig::default())
}
