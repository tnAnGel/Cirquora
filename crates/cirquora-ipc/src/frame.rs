//! Bounded newline-delimited framing. Never buffers more than `max + one read chunk`.

use std::io;
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt};

#[derive(Debug, PartialEq, Eq)]
pub enum FrameRead {
    /// Clean end of stream (an unterminated trailing fragment is discarded).
    Eof,
    /// A full line (without the `\n`) is in the buffer.
    Frame,
    /// The line exceeded the limit. The connection should be closed: the stream is not resynced.
    TooLarge,
    /// A frame was started but did not complete within the partial-frame timeout.
    Stalled,
}

/// Read one frame into `buf` (cleared first). Once the first byte of a frame has arrived, the
/// remainder must arrive within `partial_timeout` per read (slow-loris defence).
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

/// Serialize `v` as one line (appends `\n`). JSON string escaping guarantees no raw newline.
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
    async fn reads_frames_and_eof() {
        let data: &[u8] = b"abc\r\ndef\nunterminated";
        let mut r = BufReader::new(data);
        let mut b = Vec::new();
        let t = Duration::from_secs(1);
        assert_eq!(
            read_frame(&mut r, 16, t, &mut b).await.unwrap(),
            FrameRead::Frame
        );
        assert_eq!(b, b"abc");
        assert_eq!(
            read_frame(&mut r, 16, t, &mut b).await.unwrap(),
            FrameRead::Frame
        );
        assert_eq!(b, b"def");
        assert_eq!(
            read_frame(&mut r, 16, t, &mut b).await.unwrap(),
            FrameRead::Eof
        );
    }

    #[tokio::test]
    async fn rejects_oversized_even_across_chunks() {
        let big = vec![b'x'; 10_000];
        let mut r = BufReader::with_capacity(64, &big[..]);
        let mut b = Vec::new();
        let t = Duration::from_secs(1);
        assert_eq!(
            read_frame(&mut r, 100, t, &mut b).await.unwrap(),
            FrameRead::TooLarge
        );
        assert!(b.len() <= 100 + 64);
        let mut line = vec![b'y'; 500];
        line.push(b'\n');
        let mut r = BufReader::new(&line[..]);
        assert_eq!(
            read_frame(&mut r, 100, t, &mut b).await.unwrap(),
            FrameRead::TooLarge
        );
    }
}
