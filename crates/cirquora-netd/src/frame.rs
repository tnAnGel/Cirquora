//! Bounded newline-delimited framing (own copy: the privileged helper keeps a minimal dependency set).
//! Never buffers more than `max + one read chunk`; slow-loris safe.

use std::io;
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt};

#[derive(Debug, PartialEq, Eq)]
pub enum FrameRead {
    Eof,
    Frame,
    /// Line exceeded the limit; the stream is not resynchronised: close the connection.
    TooLarge,
    /// A frame was started but did not complete within `partial_timeout` per read.
    Stalled,
}

pub async fn read_frame<R: AsyncBufRead + Unpin>(
    r: &mut R,
    max: usize,
    partial_timeout: Duration,
    buf: &mut Vec<u8>,
) -> io::Result<FrameRead> {
    buf.clear();
    loop {
        let available = if buf.is_empty() {
            r.fill_buf().await?
        } else {
            match tokio::time::timeout(partial_timeout, r.fill_buf()).await {
                Ok(v) => v?,
                Err(_) => return Ok(FrameRead::Stalled),
            }
        };
        if available.is_empty() {
            return Ok(FrameRead::Eof);
        }
        match available.iter().position(|b| *b == b'\n') {
            Some(pos) => {
                if buf.len() + pos > max {
                    return Ok(FrameRead::TooLarge);
                }
                buf.extend_from_slice(&available[..pos]);
                r.consume(pos + 1);
                if buf.last() == Some(&b'\r') {
                    buf.pop();
                }
                return Ok(FrameRead::Frame);
            }
            None => {
                let n = available.len();
                if buf.len() + n > max {
                    return Ok(FrameRead::TooLarge);
                }
                buf.extend_from_slice(available);
                r.consume(n);
            }
        }
    }
}

pub fn encode_line<T: serde::Serialize>(v: &T) -> serde_json::Result<Vec<u8>> {
    let mut b = serde_json::to_vec(v)?;
    b.push(b'\n');
    Ok(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::BufReader;

    #[tokio::test]
    async fn frames_eof_and_oversize() {
        let t = Duration::from_secs(1);
        let mut r = BufReader::new(&b"abc\r\ndef\nrest"[..]);
        let mut b = Vec::new();
        assert_eq!(
            read_frame(&mut r, 16, t, &mut b).await.unwrap(),
            FrameRead::Frame
        );
        assert_eq!(b, b"abc");
        assert_eq!(
            read_frame(&mut r, 16, t, &mut b).await.unwrap(),
            FrameRead::Frame
        );
        assert_eq!(
            read_frame(&mut r, 16, t, &mut b).await.unwrap(),
            FrameRead::Eof
        );
        let big = vec![b'x'; 10_000];
        let mut r = BufReader::with_capacity(64, &big[..]);
        assert_eq!(
            read_frame(&mut r, 100, t, &mut b).await.unwrap(),
            FrameRead::TooLarge
        );
        assert!(b.len() <= 164);
    }
}
