mod common;

use async_trait::async_trait;
#[cfg(unix)]
use cirquora_netd::NetPlan;
use cirquora_netd::{Engine, MockBackend};
#[cfg(unix)]
use cirquora_system::TunProvider;
use cirquora_system::{LanForwarder, MemTunProvider, SystemConfig, SystemController};
use cirquora_tunstack::TunDevice;
use common::*;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

struct Lan(AtomicUsize);

#[async_trait]
impl LanForwarder for Lan {
    async fn forward(&self, query: &[u8]) -> Option<Vec<u8>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        let mut a = query.to_vec();
        a[2] = 0x81;
        a[3] = 0x80;
        Some(a)
    }
}

async fn ask(raw: &mut cirquora_tunstack::MemTun, name: &str, id: u16) -> Vec<u8> {
    let me = SocketAddrV4::new(Ipv4Addr::new(198, 18, 0, 2), 41000 + id);
    raw.write_packet(&udp_packet(
        me,
        SocketAddrV4::new(Ipv4Addr::new(192, 168, 1, 1), 53),
        &dns_query(name, id, 1),
    ))
    .await
    .unwrap();
    let mut buf = vec![0u8; 2048];
    let n = tokio::time::timeout(Duration::from_secs(5), raw.read_packet(&mut buf))
        .await
        .expect("reply")
        .unwrap();
    parse_udp(&buf[..n]).expect("udp").2
}

fn rig_with_lan(lan_exempt: bool) -> (Rig, Arc<Lan>) {
    let mock = MockBackend::shared();
    let netd = Arc::new(Engine::new(mock.clone()));
    let tor = RecEngine::new();
    let tun = MemTunProvider::new(1500);
    let lan = Arc::new(Lan(AtomicUsize::new(0)));
    let mut s = settings(true);
    s.lan_exempt = lan_exempt;
    let ctl = SystemController::builder(netd.clone(), tor.clone(), tun.clone())
        .config(SystemConfig::for_tests())
        .settings(s)
        .lan_forwarder(lan.clone())
        .build()
        .unwrap();
    let events = collect(&ctl);
    (
        Rig {
            ctl,
            mock,
            netd,
            tor,
            tun,
            events,
        },
        lan,
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lan_names_go_to_the_lan_resolver_only_when_lan_exempt() {
    let (rig, lan) = rig_with_lan(true);
    rig.up().await;
    let mut raw = rig.tun.next_peer(Duration::from_secs(5)).await.unwrap();
    let a = ask(&mut raw, "printer.lan", 1).await;
    assert_eq!(&a[..2], &[0, 1]);
    assert_eq!(
        lan.0.load(Ordering::SeqCst),
        1,
        "forwarded to the LAN resolver"
    );
    // A public name never goes to the LAN resolver.
    let _ = ask(&mut raw, "example.org", 2).await;
    assert_eq!(lan.0.load(Ordering::SeqCst), 1);
    assert!(rig.tor.fault.inner.resolves.load(Ordering::SeqCst) >= 1);

    let (rig, lan) = rig_with_lan(false);
    rig.up().await;
    let mut raw = rig.tun.next_peer(Duration::from_secs(5)).await.unwrap();
    let a = ask(&mut raw, "printer.lan", 1).await;
    assert_eq!(
        a[3] & 0x0f,
        3,
        "NXDOMAIN from the DNS service, nothing leaves"
    );
    assert_eq!(lan.0.load(Ordering::SeqCst), 0);
}

#[cfg(unix)]
#[tokio::test]
async fn fd_provider_wraps_a_handed_over_descriptor() {
    use cirquora_system::{FdSource, FdTunProvider};
    use cirquora_tunstack::FdFraming;
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixDatagram;

    struct Src(std::sync::Mutex<Option<OwnedFd>>);
    #[async_trait]
    impl FdSource for Src {
        async fn take_fd(&self, _p: &NetPlan) -> std::io::Result<(OwnedFd, FdFraming)> {
            self.0
                .lock()
                .unwrap()
                .take()
                .map(|fd| (fd, FdFraming::Raw))
                .ok_or_else(|| std::io::Error::other("already taken"))
        }
    }
    let (a, b) = UnixDatagram::pair().unwrap();
    let prov = FdTunProvider::new(Arc::new(Src(std::sync::Mutex::new(Some(OwnedFd::from(a))))));
    let plan = cirquora_netd::validate::sample_plan();
    let mut dev = prov.acquire(&plan).await.unwrap();
    assert_eq!(dev.mtu(), plan.mtu as usize);
    dev.write_packet(&[0x45, 1, 2, 3]).await.unwrap();
    let mut buf = [0u8; 16];
    let n = b.recv(&mut buf).unwrap();
    assert_eq!(&buf[..n], &[0x45, 1, 2, 3]);
    // Second acquisition fails with a typed tun error.
    assert_eq!(prov.acquire(&plan).await.err().unwrap().code(), "tun");
}
