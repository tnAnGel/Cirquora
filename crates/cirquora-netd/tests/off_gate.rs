//! Turning protection off is a server-side, authenticated step; plus the controller-identity guard.
mod common;
use cirquora_netd::peer::{PeerIdentity, PeerPolicy};
use cirquora_netd::server::{NetdServer, ServerConfig};
use cirquora_netd::*;
use common::*;
use std::sync::Arc;

const ROOT: PeerIdentity = PeerIdentity::Unix {
    uid: 0,
    gid: 0,
    pid: Some(1),
};

fn gated() -> (Arc<NetdServer>, Arc<MockBackend>) {
    let mock = MockBackend::shared();
    let engine = Arc::new(Engine::new(mock.clone()));
    let mut c = ServerConfig::new(PeerPolicy {
        allowed_uids: vec![USER_UID],
        allowed_sids: vec![],
        allow_root: true,
    });
    c.off_confirmation = true;
    c.reject_self_identity = true;
    (NetdServer::new(engine, c), mock)
}

fn as_user(s: &Arc<NetdServer>) -> NetdClient {
    NetdClient::with_connector(duplex_connector(s.clone(), user()), ClientConfig::default())
}
fn as_root(s: &Arc<NetdServer>) -> NetdClient {
    NetdClient::with_connector(duplex_connector(s.clone(), ROOT), ClientConfig::default())
}

async fn armed() -> (Arc<NetdServer>, Arc<MockBackend>, NetdClient) {
    let (s, m) = gated();
    let c = as_user(&s);
    c.arm_protection(&sample_plan().protection_plan(false))
        .await
        .unwrap();
    (s, m, c)
}

#[tokio::test]
async fn controller_cannot_disarm_or_restore_without_a_token() {
    let (_s, m, c) = armed().await;
    assert!(matches!(
        c.disarm(true).await,
        Err(NetdError::Unauthorized(_))
    ));
    assert!(matches!(c.restore().await, Err(NetdError::Unauthorized(_))));
    assert_eq!(m.state().fw, Posture::Blocking, "still armed");
    // a made-up token is not a token
    c.set_off_token(Some("00".repeat(16)));
    assert!(matches!(
        c.disarm(true).await,
        Err(NetdError::Unauthorized(_))
    ));
    assert_eq!(m.state().fw, Posture::Blocking);
}

#[tokio::test]
async fn controller_cannot_mint_its_own_token() {
    let (s, _m, c) = armed().await;
    assert!(matches!(
        c.issue_off_token().await,
        Err(NetdError::Unauthorized(_))
    ));
    drop(s);
}

#[tokio::test]
async fn root_token_authorises_exactly_one_off_operation() {
    let (s, m, c) = armed().await;
    let (tok, ttl) = as_root(&s).issue_off_token().await.unwrap();
    assert_eq!(tok.len(), 32);
    assert!(ttl > 0 && ttl <= 300);
    c.set_off_token(Some(tok.clone()));
    c.disarm(true).await.unwrap();
    assert_eq!(m.state().fw, Posture::Disarmed);
    // single use: the same token does not authorise a second operation
    c.arm_protection(&sample_plan().protection_plan(false))
        .await
        .unwrap();
    c.set_off_token(Some(tok));
    assert!(matches!(c.restore().await, Err(NetdError::Unauthorized(_))));
    assert_eq!(m.state().fw, Posture::Blocking);
    // a fresh token authorises restore
    let (tok2, _) = as_root(&s).issue_off_token().await.unwrap();
    c.set_off_token(Some(tok2));
    c.restore().await.unwrap();
    assert_eq!(m.state().fw, Posture::Disarmed);
}

#[tokio::test]
async fn token_expires() {
    let mock = MockBackend::shared();
    let engine = Arc::new(Engine::new(mock.clone()));
    let mut cfg = ServerConfig::new(PeerPolicy {
        allowed_uids: vec![USER_UID],
        allowed_sids: vec![],
        allow_root: true,
    });
    cfg.off_confirmation = true;
    cfg.off_token_ttl = std::time::Duration::from_millis(50);
    let s = NetdServer::new(engine, cfg);
    let c = as_user(&s);
    c.arm_protection(&sample_plan().protection_plan(false))
        .await
        .unwrap();
    let (tok, _) = as_root(&s).issue_off_token().await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(120)).await;
    c.set_off_token(Some(tok));
    assert!(matches!(
        c.disarm(true).await,
        Err(NetdError::Unauthorized(_))
    ));
    assert_eq!(mock.state().fw, Posture::Blocking);
}

#[tokio::test]
async fn root_is_never_gated_and_block_stays_open_to_the_controller() {
    let (s, m, c) = armed().await;
    // the emergency exits that must keep working: block (more protection) for the controller, restore for root
    c.unblock().await.unwrap();
    c.block().await.unwrap();
    as_root(&s).restore().await.unwrap();
    assert_eq!(m.state().fw, Posture::Disarmed);
}

#[tokio::test]
async fn controller_may_not_name_itself_as_the_engine() {
    let (s, m) = gated();
    let c = as_user(&s);
    let mut p = sample_plan().protection_plan(false);
    p.identity.uid = Some(USER_UID);
    assert!(matches!(
        c.arm_protection(&p).await,
        Err(NetdError::Invalid(_))
    ));
    let mut n = sample_plan();
    n.identity.uid = Some(USER_UID);
    assert!(matches!(c.prepare(&n).await, Err(NetdError::Invalid(_))));
    let mut p = sample_plan().protection_plan(false);
    p.identity.uid = None;
    p.identity.gid = Some(20); // the controller's primary group in `user()`
    assert!(matches!(
        c.arm_protection(&p).await,
        Err(NetdError::Invalid(_))
    ));
    assert_eq!(m.state().fw, Posture::Disarmed);
}

#[tokio::test]
async fn gate_is_off_by_default_for_mock_peers() {
    let (srv, m) = mock_server(|_| {});
    let c = client_for(srv);
    c.arm_protection(&sample_plan().protection_plan(false))
        .await
        .unwrap();
    c.disarm(true).await.unwrap();
    assert_eq!(m.state().fw, Posture::Disarmed);
}
