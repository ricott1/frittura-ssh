# frittura-tui-serve

Transport-neutral server runtime for [ratatui](https://ratatui.rs/)-based
terminal games. Implement one trait and serve the same game over **SSH**
(via [russh](https://docs.rs/russh)) or **WebSocket** (via
[tokio-tungstenite](https://docs.rs/tokio-tungstenite)), driving a ratatui TUI
per connection.

Transports are behind cargo features so you only compile what you use:

```toml
# SSH only (default)
frittura-tui-serve = "0.3"
# WebSocket only - does not pull in russh
frittura-tui-serve = { version = "0.3", default-features = false, features = ["ws"] }
# both
frittura-tui-serve = { version = "0.3", features = ["ws"] }
```

## Usage

Implement [`TerminalGame`] on your game type and hand it to a transport runner
([`run_server`] for SSH, [`run_ws_server`] for WebSocket). `on_session` is
generic over the writer, so one body serves any transport:

```rust,ignore
use frittura_tui_serve::{run_server, ClientSession, ClientWriter, Credential, TerminalGame};
use std::{sync::Arc, time::Duration};

struct MyGame;

impl TerminalGame for MyGame {
    type Auth = ();
    const SCREEN_SIZE: (u16, u16) = (80, 24);
    const TITLE: &'static str = "MyGame";
    const SERVER_INACTIVITY: Duration = Duration::from_secs(60);

    async fn authenticate(&self, _u: &str, _c: Credential) -> anyhow::Result<()> {
        Ok(())
    }

    async fn on_session<W: ClientWriter>(self: Arc<Self>, session: ClientSession<(), W>) {
        // Build a ratatui Terminal over session.writer, drive your TUI,
        // and call session.writer.send() after each draw to push the frame.
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    run_server(Arc::new(MyGame), 2222).await
}
```

For a typical `Receiver<TerminalEvent>` stream (keys, mouse, resizes, quit),
call `frittura_tui_serve::spawn_event_converter(session.data_rx, session.resize_rx, None, None)`
inside `on_session`.

`on_session` fires when the client starts a session - over SSH, either a
`shell_request` (`ssh user@host`) or an `exec_request`
(`ssh -t user@host <command>`); in the latter case the command shows up in
`session.exec_command`, so a hub can route directly to a named game.

## Examples in the wild

- [sshattrick](https://github.com/ricott1/sshattrick) — hockey
- [asterion](https://github.com/ricott1/asterion) — minotaur maze
- [stonks](https://github.com/ricott1/stonks) — market sim
- [frittura-ssh-hub](https://github.com/ricott1/frittura-ssh) — multi-game SSH lobby

## License

GPL-3.0-only.
