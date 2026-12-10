//! In-process embedded HDC server + client for desktop and on-device HarmonyOS callers.
//!
//! Runs a private `muka_rust_hdc` server on an ephemeral loopback port (`127.0.0.1:0`)
//! inside a dedicated Tokio runtime thread, avoiding port conflicts with DevEco Studio
//! or system `hdc` (`8710`) and eliminating external `hdc` binary spawning.

use crate::parser::{auto_connect_key, split_opt_and_cmd};
use crate::server::{run_server_on_listener, ConnectMap, TcpMap, UsbMap};
use hdc_protocol::config::{BANNER_SIZE, HANDSHAKE_MESSAGE, KEY_MAX_SIZE};
use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub struct EmbeddedHdc {
    runtime: tokio::runtime::Runtime,
    server_addr: SocketAddr,
}

static GLOBAL_HDC: OnceLock<Result<Arc<EmbeddedHdc>, String>> = OnceLock::new();

impl EmbeddedHdc {
    /// Start a new embedded HDC server instance on an ephemeral `127.0.0.1:0` port.
    /// When `key_dir` is provided, RSA-3072 keys are stored there instead of `$HOME/.harmony`.
    pub fn start(key_dir: Option<PathBuf>) -> Result<Self, String> {
        if let Some(dir) = key_dir {
            crate::auth::set_key_dir_override(dir);
        }
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("muka-hdc")
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build Tokio runtime for embedded HDC: {e}"))?;

        let server_addr = runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .map_err(|e| format!("failed to bind embedded HDC server: {e}"))?;
            let addr = listener
                .local_addr()
                .map_err(|e| format!("failed to query embedded HDC server addr: {e}"))?;
            let connect_map = ConnectMap::new();
            let tcp_map = TcpMap::new();
            let usb_map = UsbMap::new();
            tokio::spawn(async move {
                if let Err(e) =
                    run_server_on_listener(listener, connect_map, tcp_map, usb_map, true).await
                {
                    tracing::error!("embedded HDC server exited: {e}");
                }
            });
            Ok::<SocketAddr, String>(addr)
        })?;

        Ok(Self {
            runtime,
            server_addr,
        })
    }

    /// Return the process-wide embedded HDC instance (initializing it once on first call).
    pub fn global(key_dir: Option<PathBuf>) -> Result<Arc<Self>, String> {
        let res = GLOBAL_HDC.get_or_init(|| Self::start(key_dir).map(Arc::new));
        res.clone()
    }

    /// Address of the embedded loopback server.
    pub fn server_addr(&self) -> SocketAddr {
        self.server_addr
    }

    /// Execute an HDC command (e.g. `["list", "targets"]`, `["tconn", "10.0.0.140:37269"]`,
    /// `["shell", "-b", "fun.oboard.harmonios", "pwd"]`, `["file", "send", "-b", ...]`,
    /// `["install", "-r", "/path/to/app.hap"]`) and capture its full output.
    pub fn run(&self, target: Option<&str>, args: &[&str]) -> Result<String, String> {
        let target_owned = target.unwrap_or("").to_string();
        let args_owned: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
        let addr = self.server_addr;
        self.runtime
            .block_on(async move { execute_once(addr, &target_owned, &args_owned).await })
            .map_err(|e| format!("embedded hdc error: {e}"))
    }
}

fn quote_if_needed(arg: &str) -> String {
    if arg.is_empty() || arg.contains(' ') {
        format!("\"{arg}\"")
    } else {
        arg.to_string()
    }
}

async fn read_frame(rd: &mut tokio::net::tcp::OwnedReadHalf) -> io::Result<Vec<u8>> {
    let mut len_buf = [0u8; 4];
    rd.read_exact(&mut len_buf).await?;
    let len = u32::from_be_bytes(len_buf) as usize;
    let mut buf = vec![0u8; len];
    rd.read_exact(&mut buf).await?;
    Ok(buf)
}

async fn write_frame(wr: &mut tokio::net::tcp::OwnedWriteHalf, data: &[u8]) -> io::Result<()> {
    let mut framed = Vec::with_capacity(4 + data.len());
    framed.extend_from_slice(&(data.len() as u32).to_be_bytes());
    framed.extend_from_slice(data);
    wr.write_all(&framed).await
}

async fn execute_once(
    server_addr: SocketAddr,
    target: &str,
    args: &[String],
) -> io::Result<String> {
    if args.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "empty hdc args"));
    }

    let parsed = split_opt_and_cmd(args.to_vec());
    let cmd = parsed.command.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("unsupported hdc command: {}", args.join(" ")),
        )
    })?;
    let connect_key = auto_connect_key(target, cmd);

    let stream = TcpStream::connect(server_addr).await?;
    let _ = stream.set_nodelay(true);
    let (mut rd, mut wr) = stream.into_split();

    // 1. Server -> Client hello ("OHOS HDC...")
    let hello = read_frame(&mut rd).await?;
    if hello.len() < HANDSHAKE_MESSAGE.len()
        || &hello[..HANDSHAKE_MESSAGE.len()] != HANDSHAKE_MESSAGE.as_bytes()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid embedded HDC server handshake",
        ));
    }

    // 2. Client -> Server handshake with connect_key
    let mut hs = Vec::with_capacity(BANNER_SIZE + KEY_MAX_SIZE);
    hs.extend_from_slice(HANDSHAKE_MESSAGE.as_bytes());
    hs.resize(BANNER_SIZE, 0);
    let key_bytes = connect_key.as_bytes();
    let copy_len = key_bytes.len().min(KEY_MAX_SIZE);
    hs.extend_from_slice(&key_bytes[..copy_len]);
    hs.resize(BANNER_SIZE + KEY_MAX_SIZE, 0);
    write_frame(&mut wr, &hs).await?;

    // 3. Build wire command string (preserve quoted paths with spaces)
    let wire_cmd = args
        .iter()
        .map(|a| quote_if_needed(a))
        .collect::<Vec<_>>()
        .join(" ");
    write_frame(&mut wr, wire_cmd.as_bytes()).await?;

    // 4. Collect all response frames until server closes channel
    let mut output = Vec::new();
    loop {
        match read_frame(&mut rd).await {
            Ok(chunk) => output.extend_from_slice(&chunk),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::UnexpectedEof
                        | io::ErrorKind::ConnectionAborted
                        | io::ErrorKind::ConnectionReset
                        | io::ErrorKind::BrokenPipe
                ) =>
            {
                break;
            }
            Err(e) => return Err(e),
        }
    }

    Ok(String::from_utf8_lossy(&output).to_string())
}
