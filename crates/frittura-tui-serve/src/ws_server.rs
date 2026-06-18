use crate::trait_def::{ClientSession, Credential, TerminalGame};
use crate::ws_writer::WsWriterProxy;
use anyhow::Context;
use futures_util::{SinkExt, StreamExt};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

/// Stand up a WebSocket server for a game. Blocks until the listener stops.
///
/// Wire protocol (a browser client must match it):
/// - **Login**: the first frame is text `"<username>\n<password>"` (the
///   password may be empty). It drives [`TerminalGame::authenticate`] with a
///   [`Credential::Password`]. Public-key auth has no browser equivalent and
///   isn't offered here.
/// - **Input**: binary frames of raw terminal bytes (keystrokes, SGR mouse
///   reports) - exactly what `xterm.js` `onData` produces.
/// - **Resize**: a text frame `"resize:<cols>:<rows>"`.
/// - **Output**: binary frames of terminal bytes, written by the game.
///
/// TLS is expected to be terminated by a reverse proxy in front of this
/// (`wss://` -> `ws://`).
pub async fn run_ws_server<G: TerminalGame>(game: Arc<G>, port: u16) -> anyhow::Result<()> {
    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    let listener = TcpListener::bind(addr)
        .await
        .with_context(|| format!("binding WebSocket server to {addr}"))?;
    log::info!("Starting {} WebSocket server on {addr}.", G::TITLE);

    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(v) => v,
            Err(e) => {
                log::warn!("WebSocket accept failed: {e}");
                continue;
            }
        };
        let game = game.clone();
        tokio::spawn(async move {
            if let Err(e) = handle_connection(game, stream).await {
                log::info!("WebSocket session for {peer} ended: {e}");
            }
        });
    }
}

async fn handle_connection<G: TerminalGame>(game: Arc<G>, stream: TcpStream) -> anyhow::Result<()> {
    let ws = tokio_tungstenite::accept_async(stream)
        .await
        .context("WebSocket handshake failed")?;
    let (mut ws_tx, mut ws_rx) = ws.split();

    // First frame is the login.
    let (username, password) = match ws_rx.next().await {
        Some(Ok(Message::Text(t))) => parse_login(t.as_str()),
        _ => {
            let _ = ws_tx.close().await;
            return Ok(());
        }
    };

    let auth = match game
        .authenticate(&username, Credential::Password(password))
        .await
    {
        Ok(a) => a,
        Err(e) => {
            // `{username:?}` debug-formats to keep control chars out of logs.
            log::info!("WebSocket auth rejected for {username:?}: {e}");
            let _ = ws_tx.close().await;
            return Ok(());
        }
    };

    let (data_tx, data_rx) = mpsc::channel::<Vec<u8>>(64);
    let (resize_tx, resize_rx) = mpsc::channel::<(u32, u32)>(8);
    let (out_tx, mut out_rx) = mpsc::channel::<Vec<u8>>(64);

    let session = ClientSession {
        username,
        auth,
        term: "xterm-256color".to_string(),
        writer: WsWriterProxy::new(out_tx),
        // The browser has no PTY size at handshake time; seed with the game's
        // fixed viewport and let the client send a `resize:` frame on connect.
        initial_size: (G::SCREEN_SIZE.0 as u32, G::SCREEN_SIZE.1 as u32),
        exec_command: None,
        data_rx,
        resize_rx,
    };

    let game_task = tokio::spawn(game.on_session(session));

    // Writer task: drain the game's output frames to the socket. Ends when
    // the game drops its writer (`out_tx`), then closes the socket.
    let writer_task = tokio::spawn(async move {
        while let Some(bytes) = out_rx.recv().await {
            if ws_tx.send(Message::Binary(bytes.into())).await.is_err() {
                break;
            }
        }
        let _ = ws_tx.close().await;
    });

    // Read loop: pump client frames into the session.
    while let Some(msg) = ws_rx.next().await {
        match msg {
            Ok(Message::Binary(b)) => {
                if data_tx.send(b.to_vec()).await.is_err() {
                    break;
                }
            }
            Ok(Message::Text(t)) => {
                if let Some(size) = parse_resize(t.as_str()) {
                    let _ = resize_tx.send(size).await;
                } else if data_tx.send(t.as_str().as_bytes().to_vec()).await.is_err() {
                    break;
                }
            }
            Ok(Message::Close(_)) | Err(_) => break,
            // Ping/Pong are answered by tungstenite; Frame never appears on read.
            _ => {}
        }
    }

    // Client gone (or the game closed the socket): dropping the senders ends
    // the game's session, which drops the writer and finishes the writer task.
    drop(data_tx);
    drop(resize_tx);
    let _ = game_task.await;
    writer_task.abort();
    Ok(())
}

/// `"<username>\n<password>"`; a missing newline means an empty password.
fn parse_login(s: &str) -> (String, String) {
    match s.split_once('\n') {
        Some((user, pass)) => (user.to_string(), pass.to_string()),
        None => (s.to_string(), String::new()),
    }
}

/// `"resize:<cols>:<rows>"` -> `(cols, rows)`.
fn parse_resize(s: &str) -> Option<(u32, u32)> {
    let rest = s.strip_prefix("resize:")?;
    let (cols, rows) = rest.split_once(':')?;
    Some((cols.parse().ok()?, rows.parse().ok()?))
}
