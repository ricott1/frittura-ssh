use crate::client_writer::ClientWriter;
use crate::event::TerminalEvent;
#[cfg(feature = "ssh")]
use crate::writer::SshWriterProxy;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

/// What the user proved at the front door.
#[derive(Clone, Debug)]
pub enum Credential {
    /// The plaintext password the client sent in `password` auth.
    Password(String),
    /// The parsed public key the client offered in `publickey` auth.
    /// SSH-only; WebSocket clients authenticate by password.
    #[cfg(feature = "ssh")]
    PublicKey(russh::keys::PublicKey),
}

pub trait TerminalGame: Send + Sync + 'static {
    /// Fixed ratatui viewport size. Wired into `Viewport::Fixed` by the
    /// runtime if the game uses the bundled `Tui` helper.
    const SCREEN_SIZE: (u16, u16);

    /// Terminal title set on session open.
    const TITLE: &'static str;

    /// Forwarded to `russh::server::Config::inactivity_timeout`. Whole
    /// connections idle for this long get dropped by russh itself.
    const SERVER_INACTIVITY: Duration;

    /// Per-session state the game produces at auth time (a loaded save, a
    /// session id, parsed credential, etc). Use `()` if the game doesn't
    /// need any. `Clone` is required so the runtime can hand a fresh copy
    /// to each channel when an SSH connection opens multiple.
    type Auth: Send + Sync + Clone + 'static;

    /// Validate the user's credential and produce per-session state.
    /// Reject by returning `Err` - the runtime turns that into an
    /// SSH-level auth failure.
    fn authenticate(
        &self,
        username: &str,
        credential: Credential,
    ) -> impl std::future::Future<Output = anyhow::Result<Self::Auth>> + Send;

    /// Called once per successful session start. The game decides what to do
    /// with it (spawn a per-channel App, forward to a matchmaker, bridge to
    /// another server, etc). Generic over the writer `W` so the same game
    /// body serves any transport - SSH or WebSocket.
    fn on_session<W: ClientWriter>(
        self: Arc<Self>,
        session: ClientSession<Self::Auth, W>,
    ) -> impl std::future::Future<Output = ()> + Send;
}

/// Everything the runtime hands a game when a new session is ready, over any
/// transport. Output goes through the transport-neutral [`writer`](Self::writer)
/// ([`ClientWriter`]); raw `data_rx` is exposed for byte-bridging use cases,
/// but most games call [`spawn_event_converter`] to get a single
/// [`Receiver<TerminalEvent>`](TerminalEvent) instead.
pub struct ClientSession<A, W: ClientWriter> {
    /// The username the client offered at auth.
    pub username: String,
    /// Game-defined per-session state produced by `authenticate`.
    pub auth: A,
    /// `TERM` the client advertised at session start (e.g. `xterm-256color`).
    /// Most games can ignore it; useful only when you need to relay or echo
    /// it to another process.
    pub term: String,
    /// Owned writer for sending bytes back to the client. Use it as a ratatui
    /// `CrosstermBackend` target, and call [`ClientWriter::send`] after each
    /// draw to push the frame.
    pub writer: W,
    /// `(cols, rows)` the client advertised at session start.
    pub initial_size: (u32, u32),
    /// `Some(cmd)` when the client requested `ssh ... <cmd>` (exec_request);
    /// `None` for a plain shell. Games that don't care about exec-routing
    /// can ignore this.
    pub exec_command: Option<String>,
    /// Raw inbound bytes from the client. Yields `None` on disconnect.
    pub data_rx: mpsc::Receiver<Vec<u8>>,
    /// Window-change events `(cols, rows)`. Yields `None` on disconnect.
    pub resize_rx: mpsc::Receiver<(u32, u32)>,
}

/// A session served over SSH: a [`ClientSession`] whose writer is the
/// russh-backed [`SshWriterProxy`].
#[cfg(feature = "ssh")]
pub type SshSession<A> = ClientSession<A, SshWriterProxy>;

/// Convenience: drain raw inbound bytes + window-change events into a single
/// parsed `TerminalEvent` stream. Useful for games that don't need raw
/// byte access.
///
/// Idle behavior:
/// - `idle_kick = None`: no idle tracking.
/// - `idle_kick = Some(d)`, `idle_warning = None`: emit `Quit` after `d` of
///   no `Key` events.
/// - `idle_kick = Some(d)`, `idle_warning = Some(w)`: emit
///   `TerminalEvent::IdleWarning(secs)` once per second during the last `w`
///   of the idle window, then `Quit` at the deadline.
///
/// Only `Key` events reset the idle timer - `Resize` and other events don't,
/// since some terminals fire spurious WINCH events without user input.
pub fn spawn_event_converter(
    mut data_rx: mpsc::Receiver<Vec<u8>>,
    mut resize_rx: mpsc::Receiver<(u32, u32)>,
    idle_kick: Option<std::time::Duration>,
    idle_warning: Option<std::time::Duration>,
) -> mpsc::Receiver<TerminalEvent> {
    let (tx, rx) = mpsc::channel::<TerminalEvent>(64);
    tokio::spawn(async move {
        let mut last_key = std::time::Instant::now();
        let mut last_warned_secs: Option<u32> = None;
        let mut idle_ticker = tokio::time::interval(std::time::Duration::from_millis(200));
        idle_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                bytes = data_rx.recv() => {
                    let Some(bytes) = bytes else { break; };
                    if let Some(ev) = crate::input::convert_data_to_terminal_event(&bytes) {
                        if matches!(ev, TerminalEvent::Key(_)) {
                            last_key = std::time::Instant::now();
                            last_warned_secs = None;
                        }
                        if tx.send(ev).await.is_err() { break; }
                    }
                }
                resize = resize_rx.recv() => {
                    let Some((w, h)) = resize else { break; };
                    let ev = TerminalEvent::Resize(w.min(u16::MAX as u32) as u16, h.min(u16::MAX as u32) as u16);
                    if tx.send(ev).await.is_err() { break; }
                }
                _ = idle_ticker.tick(), if idle_kick.is_some() => {
                    let kick = idle_kick.expect("guarded by select condition");
                    let now = std::time::Instant::now();
                    if now.saturating_duration_since(last_key) >= kick {
                        break;
                    }
                    if let Some(warn) = idle_warning {
                        if let Some(secs) = crate::idle::kick_warning_secs(last_key, now, kick, warn) {
                            if last_warned_secs != Some(secs) {
                                last_warned_secs = Some(secs);
                                if tx.send(TerminalEvent::IdleWarning(secs)).await.is_err() { break; }
                            }
                        }
                    }
                }
            }
        }
        let _ = tx.send(TerminalEvent::Quit).await;
    });
    rx
}
