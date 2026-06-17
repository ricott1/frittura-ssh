use std::io;

/// A transport-neutral sink for bytes destined for a connected client.
///
/// It is `io::Write` so it can back a ratatui `CrosstermBackend`, plus an
/// async flush ([`send`](ClientWriter::send)) that actually pushes the
/// buffered bytes over the wire. Both the SSH transport
/// ([`SshWriterProxy`](crate::SshWriterProxy)) and the WebSocket transport
/// implement this, so a [`TerminalGame`](crate::TerminalGame) can be served
/// over either without knowing which.
///
/// The split between the sync `flush()` (from `io::Write`, which only marks
/// the buffer dirty) and the async `send()` exists because ratatui calls
/// `flush()` synchronously at the end of a draw, but the actual transport
/// write is async. The runtime (or game) calls `send()` after each draw.
pub trait ClientWriter: io::Write + std::fmt::Debug + Send + 'static {
    /// Push everything buffered since the last `flush()` to the client. The
    /// connection stays open. A no-op if nothing has been flushed since the
    /// previous `send()`.
    fn send(&mut self) -> impl std::future::Future<Output = io::Result<usize>> + Send;

    /// Restore the terminal, flush any remaining bytes, and initiate an
    /// orderly close of the connection, making a best effort to deliver the
    /// final bytes first. (The SSH transport awaits eof/close; the WebSocket
    /// transport hands the close off to its writer task.)
    fn send_and_close(&mut self) -> impl std::future::Future<Output = ()> + Send;

    /// Write the standard terminal-restore sequence (leave alternate screen,
    /// disable mouse capture, clear, show cursor) and flush it, leaving the
    /// connection open. Use when handing a client off to another renderer -
    /// e.g. the hub lobby passing control to a game bridge.
    fn restore(&mut self) -> impl std::future::Future<Output = io::Result<usize>> + Send
    where
        Self: Sized,
    {
        async {
            write_restore_sequence(self);
            self.send().await
        }
    }
}

/// Queue the standard terminal-restore sequence (leave alternate screen,
/// disable mouse capture, clear, show cursor) into `w`. Synchronous - it only
/// writes into the underlying buffer and does not push to the transport.
/// Shared by [`ClientWriter::restore`] and the SSH writer's close/`Drop` paths
/// so the sequence is defined in exactly one place.
pub(crate) fn write_restore_sequence<W: io::Write>(w: &mut W) {
    let _ = crossterm::execute!(
        w,
        crossterm::terminal::LeaveAlternateScreen,
        crossterm::event::DisableMouseCapture,
        crossterm::terminal::Clear(crossterm::terminal::ClearType::All),
        crossterm::cursor::Show
    );
}
