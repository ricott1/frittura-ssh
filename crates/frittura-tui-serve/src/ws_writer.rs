use crate::client_writer::ClientWriter;
use std::io;
use tokio::sync::mpsc;

/// A [`ClientWriter`] that funnels ratatui output to a WebSocket client.
///
/// Like [`SshWriterProxy`](crate::SshWriterProxy) it buffers what ratatui
/// writes during a draw and pushes it on [`send`](ClientWriter::send) - here,
/// as a single binary WebSocket message handed to the connection's writer
/// task (which owns the receiving end of `tx` and does the actual socket
/// write). Dropping the proxy drops `tx`, which the writer task observes and
/// uses to close the socket.
#[derive(Debug)]
pub struct WsWriterProxy {
    flushing: bool,
    sink: Vec<u8>,
    tx: mpsc::Sender<Vec<u8>>,
}

impl WsWriterProxy {
    pub(crate) fn new(tx: mpsc::Sender<Vec<u8>>) -> Self {
        Self {
            flushing: false,
            sink: Vec::new(),
            tx,
        }
    }
}

impl io::Write for WsWriterProxy {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.sink.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flushing = true;
        Ok(())
    }
}

impl ClientWriter for WsWriterProxy {
    async fn send(&mut self) -> io::Result<usize> {
        if !self.flushing {
            return Ok(0);
        }
        let data = std::mem::take(&mut self.sink);
        let len = data.len();
        self.flushing = false;
        if !data.is_empty() {
            // A closed receiver just means the client is gone; treat the
            // write as a no-op rather than an error.
            let _ = self.tx.send(data).await;
        }
        Ok(len)
    }

    async fn send_and_close(&mut self) {
        // Push the terminal-restore sequence as a final frame; the socket is
        // closed by the writer task once this proxy (and its `tx`) is dropped.
        let _ = self.restore().await;
    }
}
