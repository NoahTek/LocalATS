use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, ReadBuf};

/// Async reader wrapper enforcing a maximum byte length per newline-delimited
/// JSON-RPC message before bytes are delivered to the deserializer.
pub(super) struct BoundedLineReader<R> {
    inner: R,
    max_line_bytes: usize,
    current_line_bytes: usize,
}

impl<R> BoundedLineReader<R> {
    pub(super) fn new(inner: R, max_line_bytes: usize) -> Self {
        Self {
            inner,
            max_line_bytes,
            current_line_bytes: 0,
        }
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for BoundedLineReader<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let prev_len = buf.filled().len();
        match Pin::new(&mut self.inner).poll_read(cx, buf) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(err)) => Poll::Ready(Err(err)),
            Poll::Ready(Ok(())) => {
                let mut current = self.current_line_bytes;
                let max = self.max_line_bytes;
                for &byte in &buf.filled()[prev_len..] {
                    if byte == b'\n' {
                        current = 0;
                    } else {
                        current = current.saturating_add(1);
                        if current > max {
                            buf.set_filled(prev_len);
                            return Poll::Ready(Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                format!(
                                    "stdio JSON-RPC message exceeds maximum allowed line length of {max} bytes"
                                ),
                            )));
                        }
                    }
                }
                self.current_line_bytes = current;
                Poll::Ready(Ok(()))
            }
        }
    }
}
