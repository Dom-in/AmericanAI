//! Opening a connection to the local Discord client.

use std::future::Future;
use std::io;
use tokio::io::{AsyncRead, AsyncWrite};

/// Opens a byte stream to the Discord client. The real one is
/// [`IpcConnector`]; tests use an in-memory duplex with a fake Discord.
pub trait Connector: Send + Sync + 'static {
    type Stream: AsyncRead + AsyncWrite + Send + Unpin + 'static;

    /// Connect, or fail with an I/O error when Discord is not running.
    fn connect(&self) -> impl Future<Output = io::Result<Self::Stream>> + Send;
}

/// Discord's IPC endpoint: `\\.\pipe\discord-ipc-{0..9}` on Windows, a
/// `discord-ipc-{0..9}` Unix socket elsewhere. The first that accepts wins.
#[derive(Debug, Clone, Copy, Default)]
pub struct IpcConnector;

/// Discord numbers its endpoints 0 to 9 (several clients can run at once).
// None in a test profile: it must not show up on the owner's Discord.
const SLOTS: u32 = if cfg!(feature = "test-profile") {
    0
} else {
    10
};

#[cfg(windows)]
impl Connector for IpcConnector {
    type Stream = tokio::net::windows::named_pipe::NamedPipeClient;

    async fn connect(&self) -> io::Result<Self::Stream> {
        use tokio::net::windows::named_pipe::ClientOptions;
        let mut last = io::Error::new(io::ErrorKind::NotFound, "Discord is not running");
        for slot in 0..SLOTS {
            match ClientOptions::new().open(format!(r"\\.\pipe\discord-ipc-{slot}")) {
                Ok(client) => return Ok(client),
                // Not found: try the next slot. Busy (ERROR_PIPE_BUSY):
                // that instance is serving someone else; also try the next.
                Err(e) => last = e,
            }
        }
        Err(last)
    }
}

#[cfg(unix)]
impl Connector for IpcConnector {
    type Stream = tokio::net::UnixStream;

    fn connect(&self) -> impl Future<Output = io::Result<Self::Stream>> + Send {
        async {
            // The documented search order: the first of these that is set.
            let dir = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"]
                .iter()
                .find_map(|k| std::env::var_os(k).filter(|v| !v.is_empty()))
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| std::path::PathBuf::from("/tmp"));
            let mut last = io::Error::new(io::ErrorKind::NotFound, "Discord is not running");
            for slot in 0..SLOTS {
                match tokio::net::UnixStream::connect(dir.join(format!("discord-ipc-{slot}"))).await
                {
                    Ok(stream) => return Ok(stream),
                    Err(e) => last = e,
                }
            }
            Err(last)
        }
    }
}

#[cfg(not(any(windows, unix)))]
impl Connector for IpcConnector {
    type Stream = tokio::io::DuplexStream;

    fn connect(&self) -> impl Future<Output = io::Result<Self::Stream>> + Send {
        async {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Discord presence is not supported on this platform",
            ))
        }
    }
}
