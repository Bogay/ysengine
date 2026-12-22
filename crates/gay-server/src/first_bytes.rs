//! A time limit on a connection's first bytes. hyper tells HTTP/1 from
//! HTTP/2 by them and has no timeout until it has: a client that connects
//! and sends nothing would hold its place in `limits.connections` for good.

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::Sleep;

/// What an HTTP/2 connection opens with.
const H2_PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";

/// A stream whose reads fail once `wait` passes before the client has sent
/// enough to tell its protocol: the whole HTTP/2 preface, or a byte that
/// isn't in it. After that it is the stream itself.
pub struct FirstBytes<S> {
    stream: S,
    /// How much of the preface came, and when to stop waiting for the
    /// rest; None: the protocol is known.
    waiting: Option<(usize, Pin<Box<Sleep>>)>,
}

impl<S> FirstBytes<S> {
    pub fn new(stream: S, wait: Duration) -> Self {
        FirstBytes { stream, waiting: Some((0, Box::pin(tokio::time::sleep(wait)))) }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for FirstBytes<S> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = &mut *self;
        let before = buf.filled().len();
        let read = Pin::new(&mut this.stream).poll_read(cx, buf);
        let Some((seen, timeout)) = &mut this.waiting else { return read };
        if read.is_pending() {
            return timeout.as_mut().poll(cx).map(|()| Err(io::ErrorKind::TimedOut.into()));
        }
        let new = &buf.filled()[before..];
        if H2_PREFACE[*seen..].starts_with(new) && *seen + new.len() < H2_PREFACE.len() {
            *seen += new.len();
        } else {
            this.waiting = None;
        }
        read
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for FirstBytes<S> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }

    fn poll_write_vectored(mut self: Pin<&mut Self>, cx: &mut Context<'_>, bufs: &[io::IoSlice<'_>]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Whether a client that sent `sent` and went quiet is cut off.
    fn cut_off(sent: &[u8]) -> bool {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let (mut client, server) = tokio::io::duplex(64);
            let mut server = FirstBytes::new(server, Duration::from_millis(50));
            client.write_all(sent).await.unwrap();
            let mut got = vec![0; sent.len()];
            server.read_exact(&mut got).await.unwrap();
            assert_eq!(got, sent);
            match tokio::time::timeout(Duration::from_millis(300), server.read(&mut [0; 8])).await {
                Ok(r) => r.unwrap_err().kind() == io::ErrorKind::TimedOut,
                Err(_) => false,
            }
        })
    }

    #[test]
    fn only_the_first_bytes_are_timed() {
        assert!(cut_off(b""));
        assert!(cut_off(b"P"));
        assert!(cut_off(&H2_PREFACE[..23]));
        assert!(!cut_off(H2_PREFACE));
        assert!(!cut_off(b"G"));
        assert!(!cut_off(b"POST / HTTP/1.1\r\n"));
    }
}
