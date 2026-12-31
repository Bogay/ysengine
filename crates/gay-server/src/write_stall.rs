//! A connection whose client stops reading. Nothing else ends it: hyper waits
//! for the socket to take more bytes for as long as it stays open, and holds
//! the rest of the reply meanwhile.

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::Sleep;

/// A stream whose writes fail once `wait` passes with none of the bytes
/// taken. A connection with nothing to write may stay quiet.
pub struct WriteStall<S> {
    stream: S,
    wait: Duration,
    /// Since when a write has waited; None: the last one went through.
    stuck: Option<Pin<Box<Sleep>>>,
}

impl<S> WriteStall<S> {
    pub fn new(stream: S, wait: Duration) -> Self {
        WriteStall { stream, wait, stuck: None }
    }

    /// `done`, what the stream said to a write, or the error when it has waited too long.
    fn timed<T>(&mut self, cx: &mut Context<'_>, done: Poll<io::Result<T>>) -> Poll<io::Result<T>> {
        if done.is_ready() {
            self.stuck = None;
            return done;
        }
        let wait = self.wait;
        let stuck = self.stuck.get_or_insert_with(|| Box::pin(tokio::time::sleep(wait)));
        stuck.as_mut().poll(cx).map(|()| Err(io::ErrorKind::TimedOut.into()))
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for WriteStall<S> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for WriteStall<S> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let done = Pin::new(&mut self.stream).poll_write(cx, buf);
        self.timed(cx, done)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let done = Pin::new(&mut self.stream).poll_flush(cx);
        self.timed(cx, done)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let done = Pin::new(&mut self.stream).poll_shutdown(cx);
        self.timed(cx, done)
    }

    fn poll_write_vectored(mut self: Pin<&mut Self>, cx: &mut Context<'_>, bufs: &[io::IoSlice<'_>]) -> Poll<io::Result<usize>> {
        let done = Pin::new(&mut self.stream).poll_write_vectored(cx, bufs);
        self.timed(cx, done)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn a_write_that_nobody_reads_fails_and_a_slow_one_goes_on() {
        let wait = Duration::from_millis(200);
        let (mut client, server) = tokio::io::duplex(4);
        let mut server = WriteStall::new(server, wait);
        // Quiet for longer than that, with nothing to write.
        tokio::time::sleep(wait * 2).await;
        let slow = async {
            let mut got = [0; 4];
            for _ in 0..5 {
                tokio::time::sleep(wait / 2).await;
                client.read_exact(&mut got).await.unwrap();
            }
        };
        let (sent, ()) = tokio::join!(server.write_all(&[7; 24]), slow);
        sent.unwrap();
        assert_eq!(server.write_all(&[7; 8]).await.unwrap_err().kind(), io::ErrorKind::TimedOut);
    }
}
