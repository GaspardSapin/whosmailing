//! A bounded line reader: lines over the cap are discarded without being stored, so a hostile client cannot
//! grow the server's memory.

use std::io;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};

/// Bytes read from the socket at a time.
const READ_CHUNK: usize = 8192;
/// Most bytes thrown away while looking for the end of an over-long line; past it the connection is closed.
const MAX_DISCARD: usize = 1024 * 1024;
/// How long a client may stay silent.
pub(crate) const IDLE_TIMEOUT: Duration = Duration::from_secs(120);

/// What `read_line` found.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Line {
    /// A line without its terminator (`\r\n` or a bare `\n`).
    Data(Vec<u8>),
    /// A line over the cap; its bytes were dropped up to its terminator.
    TooLong,
    /// The peer closed the connection.
    Eof,
}

/// Reads CRLF lines and fixed-size literals from a stream.
pub(crate) struct LineReader<R> {
    inner: R,
    buf: Vec<u8>,
    /// Bytes of `buf` already scanned for a newline.
    scanned: usize,
}

impl<R: AsyncRead + Unpin> LineReader<R> {
    /// Wraps a stream.
    pub(crate) fn new(inner: R) -> LineReader<R> {
        LineReader {
            inner,
            buf: Vec::new(),
            scanned: 0,
        }
    }

    async fn fill(&mut self) -> io::Result<usize> {
        let mut chunk = [0u8; READ_CHUNK];
        let n = match tokio::time::timeout(IDLE_TIMEOUT, self.inner.read(&mut chunk)).await {
            Ok(result) => result?,
            Err(_) => return Err(io::ErrorKind::TimedOut.into()),
        };
        self.buf
            .extend_from_slice(chunk.get(..n).unwrap_or_default());
        Ok(n)
    }

    /// Reads one line of at most `max` bytes (terminator excluded).
    ///
    /// Errors: `io::Error` on a read failure, an idle timeout, or `InvalidData` when an over-long line keeps
    /// going past the discard budget.
    pub(crate) async fn read_line(&mut self, max: usize) -> io::Result<Line> {
        let mut discarded = 0usize;
        let mut too_long = false;
        loop {
            let from = self.scanned;
            let found = self
                .buf
                .get(from..)
                .and_then(|tail| tail.iter().position(|b| *b == b'\n'))
                .map(|p| p + from);
            if let Some(pos) = found {
                let mut line: Vec<u8> = self.buf.drain(..=pos).collect();
                self.scanned = 0;
                if too_long || pos > max.saturating_add(1) {
                    return Ok(Line::TooLong);
                }
                line.pop();
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                if line.len() > max {
                    return Ok(Line::TooLong);
                }
                return Ok(Line::Data(line));
            }
            self.scanned = self.buf.len();
            if self.buf.len() > max.saturating_add(1) {
                // Too long already: keep reading only to find where it ends, storing nothing.
                too_long = true;
                discarded = discarded.saturating_add(self.buf.len());
                self.buf.clear();
                self.scanned = 0;
                if discarded > MAX_DISCARD {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "line never ends",
                    ));
                }
            }
            if self.fill().await? == 0 {
                return Ok(Line::Eof);
            }
        }
    }

    /// Reads exactly `n` bytes. Output: `None` when the peer closed first. The caller bounds `n`.
    pub(crate) async fn read_exact(&mut self, n: usize) -> io::Result<Option<Vec<u8>>> {
        while self.buf.len() < n {
            if self.fill().await? == 0 {
                return Ok(None);
            }
        }
        self.scanned = 0;
        Ok(Some(self.buf.drain(..n).collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn lines(input: &[u8], max: usize) -> Vec<Line> {
        let mut reader = LineReader::new(input);
        let mut out = Vec::new();
        loop {
            match reader.read_line(max).await {
                Ok(Line::Eof) | Err(_) => {
                    out.push(Line::Eof);
                    return out;
                }
                Ok(line) => out.push(line),
            }
        }
    }

    #[tokio::test]
    async fn splits_crlf_and_bare_lf() {
        let got = lines(b"A1 NOOP\r\nA2 NOOP\nA3", 100).await;
        assert_eq!(
            got,
            vec![
                Line::Data(b"A1 NOOP".to_vec()),
                Line::Data(b"A2 NOOP".to_vec()),
                Line::Eof
            ]
        );
    }

    #[tokio::test]
    async fn over_long_line_is_dropped_and_the_next_one_survives() {
        let mut input = vec![b'x'; 5000];
        input.extend_from_slice(b"\r\nA1 NOOP\r\n");
        let got = lines(&input, 100).await;
        assert_eq!(
            got,
            vec![Line::TooLong, Line::Data(b"A1 NOOP".to_vec()), Line::Eof]
        );
    }

    #[tokio::test]
    async fn a_line_that_never_ends_is_an_error_not_a_hoard() {
        let input = vec![b'x'; MAX_DISCARD * 2];
        let mut reader = LineReader::new(&input[..]);
        let result = reader.read_line(100).await;
        assert_eq!(
            result.map_err(|e| e.kind()),
            Err(io::ErrorKind::InvalidData)
        );
    }

    #[tokio::test]
    async fn literal_bytes_come_from_the_buffer_first() {
        let mut reader = LineReader::new(&b"A1 X {3}\r\nabcA2 NOOP\r\n"[..]);
        assert_eq!(
            reader.read_line(100).await.ok(),
            Some(Line::Data(b"A1 X {3}".to_vec()))
        );
        assert_eq!(
            reader.read_exact(3).await.ok().flatten(),
            Some(b"abc".to_vec())
        );
        assert_eq!(
            reader.read_line(100).await.ok(),
            Some(Line::Data(b"A2 NOOP".to_vec()))
        );
        assert_eq!(reader.read_exact(5).await.ok().flatten(), None);
    }
}
