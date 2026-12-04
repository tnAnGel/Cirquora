//! Minimal SOCKS5 client + echo server used by the load phases.

use std::io;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

pub const TARGET_HOST: &str = "echo.bench";
pub const TARGET_PORT: u16 = 80;

pub async fn socks_connect(proxy: SocketAddr, timeout: Duration) -> io::Result<TcpStream> {
    tokio::time::timeout(timeout, async {
        let mut s = TcpStream::connect(proxy).await?;
        s.set_nodelay(true)?;
        s.write_all(&[5, 1, 0]).await?;
        let mut r = [0u8; 2];
        s.read_exact(&mut r).await?;
        if r != [5, 0] {
            return Err(io::Error::other("method refused"));
        }
        let mut req = vec![5, 1, 0, 3, TARGET_HOST.len() as u8];
        req.extend(TARGET_HOST.as_bytes());
        req.extend(TARGET_PORT.to_be_bytes());
        s.write_all(&req).await?;
        let mut h = [0u8; 4];
        s.read_exact(&mut h).await?;
        if h[1] != 0 {
            return Err(io::Error::other(format!("socks reply {}", h[1])));
        }
        let rest = match h[3] {
            1 => 6,
            4 => 18,
            _ => 1,
        };
        let mut b = vec![0u8; rest];
        s.read_exact(&mut b).await?;
        if h[3] == 3 {
            let mut d = vec![0u8; b[0] as usize + 2];
            s.read_exact(&mut d).await?;
        }
        Ok(s)
    })
    .await
    .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "socks timeout"))?
}

/// Loopback echo server. Returns its address; runs until the runtime ends.
pub async fn spawn_echo() -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else {
                break;
            };
            let _ = s.set_nodelay(true);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 64 * 1024];
                while let Ok(n) = s.read(&mut buf).await {
                    if n == 0 || s.write_all(&buf[..n]).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    addr
}

/// Reserve `n` distinct free loopback ports starting from `start`.
pub fn free_ports(start: u16, n: usize) -> Vec<u16> {
    let mut out = Vec::with_capacity(n);
    let mut p = start;
    while out.len() < n {
        assert!(p < 65_000, "port range exhausted");
        if std::net::TcpListener::bind(("127.0.0.1", p)).is_ok() {
            out.push(p);
        }
        p += 1;
    }
    out
}
