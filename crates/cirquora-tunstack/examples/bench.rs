//! Throughput / flow-rate micro-benchmark with an in-memory host and an echo handler.
//!
//! `cargo run --release -p cirquora-tunstack --example bench [-- <MiB>]`
//!
//! Path measured: host smoltcp -> MemTun -> classify -> stack smoltcp -> pump -> echo (duplex) -> and back.
//! Both the host stack and the stack under test run on the same machine, so the numbers are a lower bound
//! per side and do NOT include a real TUN device or Tor.

use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use cirquora_core::Result as CResult;
use cirquora_engine::BoxStream;
use cirquora_tunstack::testkit::ClientHost;
use cirquora_tunstack::{DnsHandler, FlowHandler, MemTun, Stack, StackLimits, TcpFlowInfo};
use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

struct Echo;
#[async_trait]
impl FlowHandler for Echo {
    async fn on_tcp(&self, _f: TcpFlowInfo) -> CResult<BoxStream> {
        let (a, b) = duplex(256 * 1024);
        tokio::spawn(async move {
            let (mut r, mut w) = tokio::io::split(b);
            let _ = tokio::io::copy(&mut r, &mut w).await;
            let _ = w.shutdown().await;
        });
        Ok(Box::new(a))
    }
}
struct NoDns;
#[async_trait]
impl DnsHandler for NoDns {
    async fn answer(&self, _q: Vec<u8>) -> Option<Vec<u8>> {
        None
    }
}

fn rig(limits: StackLimits, host_buf: usize) -> (ClientHost, CancellationToken, Arc<Stack>) {
    let (a, b) = MemTun::pair(limits.mtu, 4096);
    let stack = Arc::new(Stack::new(Arc::new(Echo), Arc::new(NoDns), limits).unwrap());
    let cancel = CancellationToken::new();
    let (s, c) = (stack.clone(), cancel.clone());
    tokio::spawn(async move {
        let _ = s.run(a, c).await;
    });
    (ClientHost::start(b, host_buf), cancel, stack)
}

async fn throughput(mib: usize, buf: usize) {
    let limits = StackLimits {
        tcp_rx_buf: buf,
        tcp_tx_buf: buf,
        ..StackLimits::default()
    };
    let host_buf: usize = std::env::var("HOST_BUF")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(buf);
    let (host, cancel, stack) = rig(limits, host_buf);
    let s = host
        .connect("93.184.216.34:443".parse().unwrap())
        .await
        .unwrap();
    let total = mib * 1024 * 1024;
    let (mut r, mut w) = tokio::io::split(s);
    let t = Instant::now();
    let writer = tokio::spawn(async move {
        let chunk = vec![0x5Au8; 64 * 1024];
        let mut sent = 0;
        while sent < total {
            w.write_all(&chunk).await.unwrap();
            sent += chunk.len();
        }
        w.shutdown().await.unwrap();
    });
    let mut got = 0usize;
    let mut b = vec![0u8; 64 * 1024];
    loop {
        let n = r.read(&mut b).await.unwrap();
        if n == 0 {
            break;
        }
        got += n;
    }
    writer.await.unwrap();
    let secs = t.elapsed().as_secs_f64();
    println!(
        "throughput  buf={:>4} KiB  {} MiB up + {} MiB echoed down in {:.2}s = {:.0} MB/s per direction ({:.0} MB/s total payload)",
        buf / 1024,
        mib,
        got / 1024 / 1024,
        secs,
        got as f64 / 1e6 / secs,
        2.0 * got as f64 / 1e6 / secs
    );
    if std::env::var("BENCH_DEBUG").is_ok() {
        println!("   {:?}", stack.stats().snapshot());
    }
    cancel.cancel();
}

async fn flow_rate(conc: usize, total: usize) {
    let limits = StackLimits {
        max_flows: 4096,
        max_half_open: 2048,
        tcp_rx_buf: 8192,
        tcp_tx_buf: 8192,
        ..StackLimits::default()
    };
    let (host, cancel, stack) = rig(limits, 8192);
    let host = Arc::new(host);
    let t = Instant::now();
    let per = total / conc;
    let mut tasks = Vec::new();
    for c in 0..conc {
        let h = host.clone();
        let st = stack.stats();
        tasks.push(tokio::spawn(async move {
            for i in 0..per {
                let dst = format!("10.{}.{}.1:80", c % 250, i % 250);
                let mut s = match h.connect(dst.parse().unwrap()).await {
                    Ok(s) => s,
                    Err(e) => panic!(
                        "connect {dst} (c={c} i={i}) failed: {e}; stack: {:?}",
                        st.snapshot()
                    ),
                };
                s.write_all(&[1u8; 100]).await.unwrap();
                s.shutdown().await.unwrap();
                let mut v = Vec::new();
                s.read_to_end(&mut v).await.unwrap();
                assert_eq!(v.len(), 100);
            }
        }));
    }
    for t in tasks {
        t.await.unwrap();
    }
    let secs = t.elapsed().as_secs_f64();
    let n = per * conc;
    println!(
        "flow rate   concurrency={:>3}  {} flows (connect+100B echo+close) in {:.2}s = {:.0} flows/s  (accepted={})",
        conc,
        n,
        secs,
        n as f64 / secs,
        stack.stats().snapshot().flows_accepted
    );
    println!(
        "   flows_active right after: {}",
        stack.stats().snapshot().flows_active
    );
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    println!(
        "   flows_active after 600ms: {}  client sockets: {}",
        stack.stats().snapshot().flows_active,
        host.open_sockets()
    );
    cancel.cancel();
}

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
async fn main() {
    let mib: usize = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(256);
    println!(
        "cirquora-tunstack bench ({} cpus)",
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
    );
    for buf in [32 * 1024, 64 * 1024, 256 * 1024] {
        throughput(mib, buf).await;
    }
    flow_rate(1, 500).await;
    flow_rate(64, 6400).await;
}
