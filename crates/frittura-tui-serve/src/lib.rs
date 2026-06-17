//! Transport-neutral runtime for ratatui-based terminal games served to
//! remote clients.
//!
//! Implement the [`TerminalGame`] trait on your game type and pass it to a
//! transport runner - [`run_server`] for SSH. The runtime authenticates via
//! [`TerminalGame::authenticate`], allocates a session, and hands the game a
//! [`ClientSession`] containing a ratatui-ready [`ClientWriter`] plus raw
//! `data_rx` / `resize_rx` receivers. Because the session is generic over the
//! writer, the same game body serves any transport.
//!
//! Most games convert the raw receivers into a single
//! [`Receiver<TerminalEvent>`](TerminalEvent) by calling
//! [`spawn_event_converter`]; bridge-style consumers can read raw bytes
//! directly.
//!
//! Closing a session cleanly: call [`ClientWriter::send_and_close`] when
//! you're done. For SSH, the [`SshWriterProxy`]'s `Drop` is a panic-safe
//! fallback that flushes a terminal-restore sequence and closes the channel.
//!
//! ```ignore
//! use frittura_tui_serve::{run_server, ClientSession, ClientWriter, Credential, TerminalGame};
//! use std::{sync::Arc, time::Duration};
//!
//! struct MyGame;
//!
//! impl TerminalGame for MyGame {
//!     type Auth = ();
//!     const SCREEN_SIZE: (u16, u16) = (80, 24);
//!     const TITLE: &'static str = "MyGame";
//!     const SERVER_INACTIVITY: Duration = Duration::from_secs(60);
//!
//!     async fn authenticate(&self, _: &str, _: Credential) -> anyhow::Result<()> { Ok(()) }
//!     async fn on_session<W: ClientWriter>(self: Arc<Self>, _session: ClientSession<(), W>) { /* ... */ }
//! }
//!
//! # async fn run() -> anyhow::Result<()> {
//! run_server(Arc::new(MyGame), 2222).await
//! # }
//! ```

pub mod client_writer;
pub mod event;
pub mod idle;
pub mod input;
pub mod trait_def;

#[cfg(feature = "ssh")]
pub(crate) mod channel;
#[cfg(feature = "ssh")]
pub(crate) mod client;
#[cfg(feature = "ssh")]
pub mod keys;
#[cfg(feature = "ssh")]
pub mod server;
#[cfg(feature = "ssh")]
pub mod writer;

#[cfg(feature = "ws")]
pub mod ws_server;
#[cfg(feature = "ws")]
pub mod ws_writer;

pub use client_writer::ClientWriter;
pub use event::TerminalEvent;
pub use idle::{idle_warning_text, kick_warning_secs};
pub use input::{convert_data_to_terminal_event, CMD_RESIZE};
pub use trait_def::{spawn_event_converter, ClientSession, Credential, TerminalGame};

#[cfg(feature = "ssh")]
pub use keys::load_or_generate;
#[cfg(feature = "ssh")]
pub use russh::keys::{HashAlg, PublicKey};
#[cfg(feature = "ssh")]
pub use server::run_server;
#[cfg(feature = "ssh")]
pub use trait_def::SshSession;
#[cfg(feature = "ssh")]
pub use writer::SshWriterProxy;

#[cfg(feature = "ws")]
pub use ws_server::run_ws_server;
#[cfg(feature = "ws")]
pub use ws_writer::WsWriterProxy;
