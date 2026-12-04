//! Async control-port connection: ordered request/reply plus an event fan-out.
//!
//! Replies arrive strictly in command order; `650` events are interleaved at any time. A reader
//! task splits them: events go to subscribers (unbounded channels, nothing is ever dropped),
//! replies complete the oldest pending command. Dropping the connection aborts the reader.

use crate::proto::{check_command, Event, Reply, ReplyReader, MAX_LINE};
use cirquora_core::{CirquoraError, Result};
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot, watch, Mutex};
use tokio::task::JoinHandle;

type Pending = VecDeque<oneshot::Sender<Result<Reply>>>;

struct Shared {
    pending: StdMutex<Pending>,
    subscribers: StdMutex<Vec<mpsc::UnboundedSender<Event>>>,
}

fn lock<T>(m: &StdMutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

pub struct ControlConn {
    writer: Mutex<Box<dyn AsyncWrite + Unpin + Send>>,
    shared: Arc<Shared>,
    closed_rx: watch::Receiver<bool>,
    reader: JoinHandle<()>,
    command_timeout: Duration,
}

impl Drop for ControlConn {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

impl ControlConn {
    /// Connect to a loopback control port. Non-loopback addresses are refused (fail closed).
    pub async fn connect(addr: SocketAddr, command_timeout: Duration) -> Result<Arc<Self>> {
        if !addr.ip().is_loopback() {
            return Err(CirquoraError::Engine(format!(
                "refusing non-loopback control address {addr}"
            )));
        }
        let s = tokio::time::timeout(command_timeout, TcpStream::connect(addr))
            .await
            .map_err(|_| CirquoraError::Timeout("connect to tor control port".into()))??;
        let (r, w) = s.into_split();
        Ok(Self::from_halves(r, w, command_timeout))
    }

    /// Build a connection from any reader/writer pair (used with in-memory pipes in tests).
    pub fn from_halves<R, W>(r: R, w: W, command_timeout: Duration) -> Arc<Self>
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let shared = Arc::new(Shared {
            pending: StdMutex::new(VecDeque::new()),
            subscribers: StdMutex::new(Vec::new()),
        });
        let (closed_tx, closed_rx) = watch::channel(false);
        let reader = tokio::spawn(read_loop(r, shared.clone(), closed_tx));
        Arc::new(Self {
            writer: Mutex::new(Box::new(w)),
            shared,
            closed_rx,
            reader,
            command_timeout,
        })
    }

    /// Resolves to `true` once the connection is gone (EOF / protocol error).
    pub fn closed(&self) -> watch::Receiver<bool> {
        self.closed_rx.clone()
    }

    pub fn is_closed(&self) -> bool {
        *self.closed_rx.borrow()
    }

    /// Subscribe to asynchronous events. Which kinds arrive depends on `SETEVENTS`.
    pub fn subscribe(&self) -> mpsc::UnboundedReceiver<Event> {
        let (tx, rx) = mpsc::unbounded_channel();
        lock(&self.shared.subscribers).push(tx);
        rx
    }

    /// Send one command and wait for its reply (any status; see [`Reply::into_ok`]).
    pub async fn command(&self, cmd: &str) -> Result<Reply> {
        check_command(cmd)?;
        if self.is_closed() {
            return Err(CirquoraError::Engine(
                "tor control connection closed".into(),
            ));
        }
        let (tx, rx) = oneshot::channel();
        {
            let mut w = self.writer.lock().await;
            // Queue before writing, under the writer lock: queue order == wire order.
            lock(&self.shared.pending).push_back(tx);
            let mut line = Vec::with_capacity(cmd.len() + 2);
            line.extend_from_slice(cmd.as_bytes());
            line.extend_from_slice(b"\r\n");
            if let Err(e) = w.write_all(&line).await {
                lock(&self.shared.pending).pop_back();
                return Err(e.into());
            }
            w.flush().await?;
        }
        match tokio::time::timeout(self.command_timeout, rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err(CirquoraError::Engine(
                "tor control connection closed".into(),
            )),
            Err(_) => Err(CirquoraError::Timeout(format!(
                "tor control command {}",
                cmd.split(' ').next().unwrap_or("")
            ))),
        }
    }

    /// Like [`command`](Self::command) but turns non-2xx into an error.
    pub async fn command_ok(&self, cmd: &str) -> Result<Reply> {
        self.command(cmd).await?.into_ok()
    }

    /// `GETINFO <keys...>` -> `(key, value)` pairs.
    pub async fn getinfo(&self, keys: &[&str]) -> Result<Vec<(String, String)>> {
        let r = self
            .command_ok(&format!("GETINFO {}", keys.join(" ")))
            .await?;
        Ok(r.getinfo())
    }

    /// `GETINFO` of one key.
    pub async fn getinfo_one(&self, key: &str) -> Result<String> {
        self.getinfo(&[key])
            .await?
            .into_iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
            .ok_or_else(|| CirquoraError::Engine(format!("GETINFO {key}: missing in reply")))
    }
}

/// Read one line (without terminator) with a hard size cap. `Ok(None)` on clean EOF.
async fn read_line<R: AsyncBufReadExt + Unpin>(r: &mut R) -> std::io::Result<Option<String>> {
    let mut buf = Vec::new();
    let n = (&mut *r)
        .take(MAX_LINE as u64 + 1)
        .read_until(b'\n', &mut buf)
        .await?;
    if n == 0 {
        return Ok(None);
    }
    if buf.len() > MAX_LINE {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "control line too long",
        ));
    }
    while matches!(buf.last(), Some(b'\n' | b'\r')) {
        buf.pop();
    }
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}

async fn read_loop<R: AsyncRead + Unpin>(r: R, shared: Arc<Shared>, closed: watch::Sender<bool>) {
    let mut r = BufReader::new(r);
    let mut parser = ReplyReader::new();
    let why = loop {
        let line = match read_line(&mut r).await {
            Ok(Some(l)) => l,
            Ok(None) => break "eof".to_string(),
            Err(e) => break e.to_string(),
        };
        match parser.feed(&line) {
            Ok(None) => {}
            Ok(Some(reply)) => {
                if reply.is_event() {
                    if let Some(ev) = Event::from_reply(&reply) {
                        let mut subs = lock(&shared.subscribers);
                        subs.retain(|s| s.send(ev.clone()).is_ok());
                    }
                } else if let Some(tx) = lock(&shared.pending).pop_front() {
                    let _ = tx.send(Ok(reply));
                } else {
                    tracing::warn!("unsolicited control reply {}", reply.status);
                }
            }
            Err(e) => break e.to_string(),
        }
    };
    tracing::debug!("tor control connection closed: {why}");
    let _ = closed.send(true);
    let drained: Vec<_> = lock(&shared.pending).drain(..).collect();
    for tx in drained {
        let _ = tx.send(Err(CirquoraError::Engine(format!(
            "tor control connection closed ({why})"
        ))));
    }
    // Wake event consumers: dropping the senders ends their `recv()`.
    lock(&shared.subscribers).clear();
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{duplex, split};

    fn pair() -> (Arc<ControlConn>, tokio::io::DuplexStream) {
        let (a, b) = duplex(1 << 16);
        let (r, w) = split(a);
        (ControlConn::from_halves(r, w, Duration::from_secs(2)), b)
    }

    async fn read_cmd(s: &mut tokio::io::DuplexStream) -> String {
        let mut buf = vec![0u8; 256];
        let n = s.read(&mut buf).await.unwrap();
        String::from_utf8_lossy(&buf[..n]).into_owned()
    }

    #[tokio::test]
    async fn command_reply_and_events_interleaved() {
        let (c, mut srv) = pair();
        let mut ev = c.subscribe();
        let c2 = c.clone();
        let t = tokio::spawn(async move { c2.command("GETINFO version").await });
        assert_eq!(read_cmd(&mut srv).await, "GETINFO version\r\n");
        // event first, then the reply
        srv.write_all(
            b"650 STATUS_CLIENT NOTICE BOOTSTRAP PROGRESS=5\r\n250-version=0.4.8.12\r\n250 OK\r\n",
        )
        .await
        .unwrap();
        let r = t.await.unwrap().unwrap();
        assert_eq!(
            r.getinfo(),
            vec![("version".to_string(), "0.4.8.12".to_string())]
        );
        let e = ev.recv().await.unwrap();
        assert_eq!(e.kind, "STATUS_CLIENT");
    }

    #[tokio::test]
    async fn pipelined_commands_complete_in_order() {
        let (c, mut srv) = pair();
        let (a, b) = (c.clone(), c.clone());
        let t1 = tokio::spawn(async move { a.command("GETINFO a").await });
        // make sure t1 is queued first
        let first = read_cmd(&mut srv).await;
        let t2 = tokio::spawn(async move { b.command("GETINFO b").await });
        let second = read_cmd(&mut srv).await;
        assert!(first.starts_with("GETINFO a"));
        assert!(second.starts_with("GETINFO b"));
        srv.write_all(b"250-a=1\r\n250 OK\r\n250-b=2\r\n250 OK\r\n")
            .await
            .unwrap();
        assert_eq!(t1.await.unwrap().unwrap().getinfo()[0].1, "1");
        assert_eq!(t2.await.unwrap().unwrap().getinfo()[0].1, "2");
    }

    #[tokio::test]
    async fn injected_newlines_never_reach_the_wire() {
        let (c, _srv) = pair();
        assert!(c.command("GETINFO a\r\nSIGNAL HALT").await.is_err());
    }

    #[tokio::test]
    async fn eof_fails_pending_and_signals_closed() {
        let (c, srv) = pair();
        let mut closed = c.closed();
        let c2 = c.clone();
        let t = tokio::spawn(async move { c2.command("GETINFO x").await });
        tokio::task::yield_now().await;
        drop(srv);
        assert!(t.await.unwrap().is_err());
        closed.wait_for(|v| *v).await.unwrap();
        assert!(c.command("GETINFO y").await.is_err());
    }

    #[tokio::test]
    async fn command_times_out() {
        let (a, _b) = duplex(1024);
        let (r, w) = split(a);
        let c = ControlConn::from_halves(r, w, Duration::from_millis(50));
        let e = c.command("GETINFO x").await.unwrap_err();
        assert_eq!(e.code(), "timeout");
    }

    #[tokio::test]
    async fn rejects_non_loopback() {
        let e = ControlConn::connect("192.0.2.1:9051".parse().unwrap(), Duration::from_secs(1))
            .await
            .err()
            .unwrap();
        assert_eq!(e.code(), "engine");
    }

    #[tokio::test]
    async fn status_error_maps_to_error() {
        let (c, mut srv) = pair();
        let c2 = c.clone();
        let t = tokio::spawn(async move { c2.command_ok("EXTENDCIRCUIT 0").await });
        read_cmd(&mut srv).await;
        srv.write_all(b"551 Couldn't start circuit\r\n")
            .await
            .unwrap();
        let e = t.await.unwrap().unwrap_err();
        assert!(e.to_string().contains("551"));
    }
}
