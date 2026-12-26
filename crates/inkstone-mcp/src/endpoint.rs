//! The random endpoint is local to one desktop grant. The bridge discovers
//! it via app data, never via a note, argv, stdin, or a TCP listener.
use super::*;
use std::{
    fs::{self, File},
    io::Write,
    path::PathBuf,
};

// Older adapters could forward writes without asking the harness.
const LOCATOR: &str = "mcp-v2.json";

#[derive(Serialize, Deserialize)]
pub(super) struct Endpoint {
    address: [u8; 16],
    pub token: [u8; 32],
}

impl Endpoint {
    fn fresh() -> io::Result<Self> {
        let mut endpoint = Self {
            address: [0; 16],
            token: [0; 32],
        };
        getrandom::fill(&mut endpoint.address).map_err(io::Error::other)?;
        getrandom::fill(&mut endpoint.token).map_err(io::Error::other)?;
        Ok(endpoint)
    }

    pub(super) fn address(&self) -> String {
        // Derive a fixed-shape local name. Never accept paths or UNC hosts
        // from the discovery file.
        let id = u128::from_be_bytes(self.address);
        #[cfg(unix)]
        return format!("/tmp/inkstone-mcp-{id:032x}");
        #[cfg(windows)]
        return format!(r"\\.\pipe\inkstone-mcp-{id:032x}");
    }

    pub fn discover(dir: &Path) -> io::Result<Self> {
        let file = File::open(dir.join(LOCATOR))?;
        serde_json::from_reader(std::io::Read::take(file, 4096)).map_err(io::Error::other)
    }

    #[cfg(unix)]
    pub async fn connect(&self) -> io::Result<ClientStream> {
        ClientStream::connect(Path::new(&self.address()).join("stdio")).await
    }

    #[cfg(windows)]
    pub async fn connect(&self) -> io::Result<ClientStream> {
        use tokio::net::windows::named_pipe::ClientOptions;
        loop {
            match ClientOptions::new().open(self.address()) {
                Err(e) if e.raw_os_error() == Some(231) => {
                    // ERROR_PIPE_BUSY
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                result => return result,
            }
        }
    }
}

#[cfg(unix)]
type PlatformListener = tokio::net::UnixListener;
#[cfg(unix)]
pub(super) type ClientStream = tokio::net::UnixStream;
#[cfg(unix)]
type ServerStream = ClientStream;

#[cfg(windows)]
use tokio::net::windows::named_pipe::{NamedPipeClient, NamedPipeServer, ServerOptions};
#[cfg(windows)]
type PlatformListener = NamedPipeServer;
#[cfg(windows)]
pub(super) type ClientStream = NamedPipeClient;
#[cfg(windows)]
type ServerStream = NamedPipeServer;

pub(super) struct Listener {
    listener: PlatformListener,
    pub endpoint: Endpoint,
    locator: PathBuf,
    _lock: File,
}

impl Listener {
    pub fn bind(dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("mcp.lock"))?;
        lock.try_lock()
            .map_err(|_| io::Error::other("另一个墨砚窗口正在共享，请先停止共享"))?;
        let endpoint = Endpoint::fresh()?;
        let address = endpoint.address();
        #[cfg(unix)]
        let listener = {
            use std::os::unix::fs::DirBuilderExt;
            // A short private directory also works with long macOS home paths.
            fs::DirBuilder::new().mode(0o700).create(&address)?;
            PlatformListener::bind(Path::new(&address).join("stdio")).inspect_err(|_| {
                let _ = fs::remove_dir(&address);
            })?
        };
        #[cfg(windows)]
        let listener = ServerOptions::new()
            .reject_remote_clients(true)
            .first_pipe_instance(true)
            .create(&address)?;
        let service = Self {
            listener,
            endpoint,
            locator: dir.join(LOCATOR),
            _lock: lock,
        };
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(&serde_json::to_vec(&service.endpoint)?)?;
        temp.persist(&service.locator)?;
        Ok(service)
    }

    #[cfg(unix)]
    pub async fn accept(&mut self) -> io::Result<ServerStream> {
        self.listener.accept().await.map(|(stream, _)| stream)
    }

    #[cfg(windows)]
    pub async fn accept(&mut self) -> io::Result<ServerStream> {
        self.listener.connect().await?;
        let next = ServerOptions::new()
            .reject_remote_clients(true)
            .create(self.endpoint.address())?;
        Ok(std::mem::replace(&mut self.listener, next))
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.locator);
        #[cfg(unix)]
        {
            let dir = PathBuf::from(self.endpoint.address());
            let _ = fs::remove_file(dir.join("stdio"));
            let _ = fs::remove_dir(dir);
        }
    }
}
