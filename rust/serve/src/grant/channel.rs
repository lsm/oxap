use std::io::{ErrorKind, Read};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const ARRIVAL: Duration = Duration::from_secs(30);
pub const VALUE_LIMIT: usize = 64 * 1024;
const POLL: Duration = Duration::from_millis(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Late,
    Cancelled,
    Rejected,
}

pub struct Channel {
    directory: PathBuf,
    socket: PathBuf,
    listener: UnixListener,
}

impl Channel {
    pub fn open() -> std::io::Result<Channel> {
        let mut suffix = [0u8; 8];
        getrandom::fill(&mut suffix).map_err(|err| std::io::Error::other(err.to_string()))?;
        let suffix: String = suffix.iter().map(|byte| format!("{byte:02x}")).collect();
        let directory = std::env::temp_dir().join(format!("oxap-grant-{suffix}"));
        std::fs::DirBuilder::new().mode(0o700).create(&directory)?;
        let socket = directory.join("s");
        let bound = UnixListener::bind(&socket).and_then(|listener| {
            std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))?;
            Ok(listener)
        });
        match bound {
            Ok(listener) => Ok(Channel {
                directory,
                socket,
                listener,
            }),
            Err(err) => {
                let _ = std::fs::remove_file(&socket);
                let _ = std::fs::remove_dir(&directory);
                Err(err)
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.socket
    }

    pub fn receive(
        self,
        nonce: &str,
        deadline: Instant,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<u8>, Refusal> {
        let left = || match deadline.checked_duration_since(Instant::now()) {
            _ if cancelled() => Err(Refusal::Cancelled),
            Some(left) if !left.is_zero() => Ok(left),
            _ => Err(Refusal::Late),
        };
        let rejected = |_| Refusal::Rejected;
        self.listener.set_nonblocking(true).map_err(rejected)?;
        let mut stream = loop {
            match self.listener.accept() {
                Ok((stream, _)) => break stream,
                Err(err) if err.kind() == ErrorKind::WouldBlock => {}
                Err(_) => return Err(Refusal::Rejected),
            }
            std::thread::sleep(left()?.min(POLL));
        };
        stream.set_nonblocking(false).map_err(rejected)?;
        let mut received = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let _ = stream.set_read_timeout(Some(left()?.min(POLL)));
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => received.extend_from_slice(&chunk[..read]),
                Err(err) if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    continue
                }
                Err(_) => return Err(Refusal::Rejected),
            }
            let newline = received.iter().position(|byte| *byte == b'\n');
            if newline.is_some_and(|newline| &received[..newline] != nonce.as_bytes())
                || received.len() > nonce.len() + 1 + VALUE_LIMIT
            {
                return Err(Refusal::Rejected);
            }
        }
        left()?;
        let newline = received.iter().position(|byte| *byte == b'\n');
        let value = newline.map(|newline| received.split_off(newline + 1));
        value
            .filter(|value| !value.is_empty())
            .ok_or(Refusal::Rejected)
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket);
        let _ = std::fs::remove_dir(&self.directory);
    }
}
