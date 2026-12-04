//! Bounded bidirectional relay with byte counters and idle timeout.

use std::io;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

const MIN_BUF: usize = 2 * 1024;
const MAX_BUF: usize = 16 * 1024;

struct Activity {
    start: Instant,
    last_ms: AtomicU64,
}
impl Activity {
    fn touch(&self) {
        self.last_ms
            .store(self.start.elapsed().as_millis() as u64, Relaxed);
    }
}

async fn pump<R, W>(mut r: R, mut w: W, ctr: &AtomicU64, act: &Activity) -> io::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    // Adaptive buffer: interactive/idle tunnels (the common case at 1000 endpoints) keep 2 KiB
    // per direction; a read that fills the buffer doubles it up to `MAX_BUF` for bulk transfer.
    let mut buf = vec![0u8; MIN_BUF];
    loop {
        let n = r.read(&mut buf).await?;
        if n == buf.len() && buf.len() < MAX_BUF {
            buf.resize((buf.len() * 2).min(MAX_BUF), 0);
        }
        if n == 0 {
            let _ = w.shutdown().await;
            return Ok(());
        }
        w.write_all(&buf[..n]).await?;
        // Arti's DataStream buffers writes until flushed; without this no byte ever leaves.
        w.flush().await?;
        ctr.fetch_add(n as u64, Relaxed);
        act.touch();
    }
}

/// Relay until both directions finish, an error occurs, idle timeout elapses or `cancel` fires.
pub(crate) async fn relay<C, U>(
    client: C,
    upstream: U,
    bytes_out: &AtomicU64,
    bytes_in: &AtomicU64,
    idle: Duration,
    cancel: &CancellationToken,
) where
    C: AsyncRead + AsyncWrite + Unpin,
    U: AsyncRead + AsyncWrite + Unpin,
{
    let (cr, cw) = tokio::io::split(client);
    let (ur, uw) = tokio::io::split(upstream);
    let act = Activity {
        start: Instant::now(),
        last_ms: AtomicU64::new(0),
    };
    let watcher = async {
        loop {
            let last = act.last_ms.load(Relaxed);
            tokio::time::sleep_until(act.start + Duration::from_millis(last) + idle).await;
            if act.last_ms.load(Relaxed) == last {
                return;
            }
        }
    };
    let both =
        async { tokio::try_join!(pump(cr, uw, bytes_out, &act), pump(ur, cw, bytes_in, &act)) };
    tokio::select! {
        _ = both => {}
        _ = watcher => {}
        _ = cancel.cancelled() => {}
    }
}
