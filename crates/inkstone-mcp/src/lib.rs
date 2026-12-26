//! Authenticated local channel between the stdio adapter and a sharing desktop.
//! A live connection belongs to exactly one grant and gets one request at a
//! time. Closing a grant drops all of its streams, including pending approvals.
mod endpoint;

use endpoint::{ClientStream, Endpoint, Listener};
use inkstone_tools::Call;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::{Semaphore, mpsc, oneshot},
    time::timeout,
};

const MAX_FRAME: usize = 8 * 1024 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(10);
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(45);
const CALL_TIMEOUT: Duration = Duration::from_secs(60);
const OFFLINE: &str = "墨砚未共享。请打开墨砚，在「设置 → MCP」中开始共享，再重试。";
const DISCONNECTED: &str = "墨砚连接已断开。请核对共享范围和实际写入结果，系统不会自动重发。";

pub fn app_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(unix)]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
    base.filter(|p| p.is_absolute())
        .map(|dir| dir.join("Inkstone"))
}

pub type Reply = Result<Value, String>;
pub type Approval = oneshot::Sender<bool>;
pub type Disconnect = oneshot::Sender<()>;
pub type Responder = oneshot::Sender<Reply>;
pub type Events = mpsc::Receiver<Event>;

pub enum Event {
    Connect {
        id: u64,
        client: String,
        approve: Approval,
        disconnect: Disconnect,
    },
    Request {
        id: u64,
        call: Call,
        reply: Responder,
    },
    Closed(u64),
}

#[derive(Serialize, Deserialize)]
struct Hello {
    token: [u8; 32],
    client: String,
}

async fn send<T: Serialize>(stream: &mut (impl AsyncWrite + Unpin), message: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec(message)?;
    if bytes.len() > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "数据超过本次传输上限",
        ));
    }
    timeout(IO_TIMEOUT, async {
        stream.write_u32(bytes.len() as u32).await?;
        stream.write_all(&bytes).await?;
        stream.flush().await
    })
    .await?
}

async fn receive<T: DeserializeOwned>(
    stream: &mut (impl AsyncRead + Unpin),
    limit: usize,
) -> io::Result<T> {
    let len = stream.read_u32().await? as usize;
    if len == 0 || len > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; len];
    timeout(IO_TIMEOUT, stream.read_exact(&mut bytes)).await??;
    Ok(serde_json::from_slice(&bytes)?)
}

/// The desktop owns this guard. Dropping it synchronously revokes the endpoint
/// without waiting for blocked peers or a running notebook search.
pub struct Server {
    stop: Option<oneshot::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Server {
    pub fn start(dir: &Path) -> io::Result<(Self, Events)> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let dir = dir.to_owned();
        let (ready, startup) = std::sync::mpsc::sync_channel(1);
        let (stop, shutdown) = oneshot::channel();
        let (events, receiver) = mpsc::channel(32);
        let thread = thread::Builder::new()
            .name("inkstone-mcp".into())
            .spawn(move || {
                runtime.block_on(async move {
                    let listener = match Listener::bind(&dir) {
                        Ok(listener) => listener,
                        Err(e) => {
                            let _ = ready.send(Err(e));
                            return;
                        }
                    };
                    let _ = ready.send(Ok(()));
                    tokio::select! {
                        _ = shutdown => (),
                        _ = accept_clients(listener, events) => (),
                    }
                });
            })?;
        startup.recv().map_err(io::Error::other)??;
        Ok((
            Self {
                stop: Some(stop),
                thread: Some(thread),
            },
            receiver,
        ))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

async fn accept_clients(mut listener: Listener, events: mpsc::Sender<Event>) {
    let slots = Arc::new(Semaphore::new(8));
    let mut id = 0_u64;
    while let Ok(stream) = listener.accept().await {
        let Ok(slot) = slots.clone().try_acquire_owned() else {
            continue;
        };
        id += 1;
        let events = events.clone();
        let token = listener.endpoint.token;
        tokio::spawn(async move {
            let _slot = slot;
            let _ = serve(stream, id, token, &events).await;
            let _ = events.send(Event::Closed(id)).await;
        });
    }
}

async fn serve(
    mut stream: impl AsyncRead + AsyncWrite + Unpin,
    id: u64,
    token: [u8; 32],
    events: &mpsc::Sender<Event>,
) -> io::Result<()> {
    let hello: Hello = timeout(IO_TIMEOUT, receive(&mut stream, 4096)).await??;
    if hello.token != token {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    // A client name is a display hint, never proof of identity.
    let client: String = hello
        .client
        .chars()
        .filter(|ch| ch.is_alphanumeric() || " ._-".contains(*ch))
        .take(64)
        .collect();
    let client = if client.trim().is_empty() {
        "MCP".into()
    } else {
        client
    };
    let (approve, decision) = oneshot::channel();
    let (disconnect, mut revoked) = oneshot::channel();
    events
        .send(Event::Connect {
            id,
            client,
            approve,
            disconnect,
        })
        .await
        .map_err(|_| io::ErrorKind::BrokenPipe)?;
    let accepted = tokio::select! {
        value = timeout(APPROVAL_TIMEOUT, decision) => matches!(value, Ok(Ok(true))),
        _ = stream.read_u8() => return Ok(()),
    };
    send(&mut stream, &accepted).await?;
    if !accepted {
        return Ok(());
    }
    loop {
        let call = tokio::select! {
            biased;
            _ = &mut revoked => return Ok(()),
            call = receive::<Call>(&mut stream, MAX_FRAME) => call?,
        };
        let (reply, result) = oneshot::channel();
        events
            .send(Event::Request { id, call, reply })
            .await
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        let response = tokio::select! {
            biased;
            _ = &mut revoked => return Ok(()),
            _ = stream.read_u8() => return Ok(()),
            response = timeout(CALL_TIMEOUT, result) => response?.map_err(|_| io::ErrorKind::BrokenPipe)?,
        };
        if let Err(error) = send(&mut stream, &response).await {
            if error.kind() != io::ErrorKind::InvalidData {
                return Err(error);
            }
            send(
                &mut stream,
                &Reply::Err("结果过大，请减少每页数量或缩小共享范围。".into()),
            )
            .await?;
        }
    }
}

pub struct Connection {
    stream: ClientStream,
}

impl Connection {
    pub async fn connect(dir: &Path, client: String) -> Result<Self, String> {
        let endpoint = Endpoint::discover(dir).map_err(|_| OFFLINE)?;
        let mut stream = timeout(IO_TIMEOUT, endpoint.connect())
            .await
            .map_err(|_| OFFLINE)?
            .map_err(|_| OFFLINE)?;
        send(
            &mut stream,
            &Hello {
                token: endpoint.token,
                client,
            },
        )
        .await
        .map_err(|_| DISCONNECTED)?;
        let accepted = timeout(
            APPROVAL_TIMEOUT + IO_TIMEOUT,
            receive::<bool>(&mut stream, 16),
        )
        .await
        .map_err(|_| "请在墨砚中确认连接")?
        .map_err(|_| DISCONNECTED)?;
        if !accepted {
            return Err("墨砚未批准连接或确认超时，请在桌面端检查授权。".into());
        }
        Ok(Self { stream })
    }

    /// Consume and return the socket so timeout/cancellation cannot leave an
    /// unread response that would be mistaken for the next request's result.
    pub async fn request(mut self, call: Call) -> Result<(Self, Reply), String> {
        send(&mut self.stream, &call).await.map_err(|e| {
            if e.kind() == io::ErrorKind::InvalidData {
                e.to_string()
            } else {
                DISCONNECTED.into()
            }
        })?;
        let reply = timeout(
            CALL_TIMEOUT + IO_TIMEOUT,
            receive(&mut self.stream, MAX_FRAME),
        )
        .await
        .map_err(|_| DISCONNECTED)?
        .map_err(|_| DISCONNECTED)?;
        Ok((self, reply))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn exclusive_grant_rejects_wrong_tokens_and_revokes_open_sockets() {
        let dir = tempfile::tempdir().unwrap();
        let (server, mut events) = Server::start(dir.path()).unwrap();
        assert!(Server::start(dir.path()).is_err());
        let endpoint = Endpoint::discover(dir.path()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(dir.path().join("mcp-v1.json"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o077,
                0
            );
            assert_eq!(
                std::fs::metadata(endpoint.address())
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o077,
                0
            );
        }
        let mut wrong = endpoint.connect().await.unwrap();
        let mut token = endpoint.token;
        token[0] ^= 1;
        send(
            &mut wrong,
            &Hello {
                token,
                client: "test".into(),
            },
        )
        .await
        .unwrap();
        assert!(matches!(
            timeout(IO_TIMEOUT, events.recv()).await.unwrap(),
            Some(Event::Closed(_))
        ));
        let interact = async {
            let Some(Event::Connect {
                approve,
                disconnect,
                client,
                ..
            }) = events.recv().await
            else {
                panic!("missing approval")
            };
            assert_eq!(client, "test");
            approve.send(true).unwrap();
            let Some(Event::Request { reply, .. }) = events.recv().await else {
                panic!("missing call")
            };
            reply.send(Ok(json!({"scope":"selection"}))).unwrap();
            disconnect
        };
        let client = async {
            let conn = Connection::connect(dir.path(), "t\nest".into())
                .await
                .unwrap();
            let (conn, reply) = conn
                .request(Call::parse("get_context", json!({})).unwrap())
                .await
                .unwrap();
            assert_eq!(reply.unwrap()["scope"], "selection");
            conn
        };
        let (disconnect, conn) = timeout(IO_TIMEOUT, async { tokio::join!(interact, client) })
            .await
            .unwrap();
        drop(server);
        assert!(!dir.path().join("mcp-v1.json").exists());
        assert!(
            conn.request(Call::parse("get_context", json!({})).unwrap())
                .await
                .is_err()
        );
        assert!(disconnect.is_closed());
        let (_next, _events) = Server::start(dir.path()).unwrap();
        let next = Endpoint::discover(dir.path()).unwrap();
        assert_ne!(next.token, endpoint.token);
        assert_ne!(next.address(), endpoint.address());
    }

    #[tokio::test]
    async fn rejects_oversize_frames_without_waiting_for_the_body() {
        let (mut input, mut output) = tokio::io::duplex(64);
        input.write_u32((MAX_FRAME + 1) as u32).await.unwrap();
        let err = receive::<Value>(&mut output, MAX_FRAME).await.unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }
}
