use std::io::{ErrorKind, Read};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const ARRIVAL: Duration = Duration::from_secs(30);
pub const VALUE_LIMIT: usize = 64 * 1024;
const POLL: Duration = Duration::from_millis(20);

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
        match UnixListener::bind(&socket) {
            Ok(listener) => Ok(Channel {
                directory,
                socket,
                listener,
            }),
            Err(err) => {
                let _ = std::fs::remove_dir(&directory);
                Err(err)
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.socket
    }

    pub fn receive(
        &self,
        nonce: &str,
        deadline: Instant,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<Vec<u8>> {
        let left = || {
            deadline
                .checked_duration_since(Instant::now())
                .filter(|left| !left.is_zero() && !cancelled())
        };
        self.listener.set_nonblocking(true).ok()?;
        let mut stream = loop {
            match self.listener.accept() {
                Ok((stream, _)) => break stream,
                Err(err) if err.kind() == ErrorKind::WouldBlock => {}
                Err(_) => return None,
            }
            std::thread::sleep(left()?.min(POLL));
        };
        stream.set_nonblocking(false).ok()?;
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
                Err(_) => return None,
            }
            let newline = received.iter().position(|byte| *byte == b'\n');
            if newline.is_some_and(|newline| &received[..newline] != nonce.as_bytes())
                || received.len() > nonce.len() + 1 + VALUE_LIMIT
            {
                return None;
            }
        }
        left()?;
        let newline = received.iter().position(|byte| *byte == b'\n')?;
        let value = received.split_off(newline + 1);
        (!value.is_empty()).then_some(value)
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket);
        let _ = std::fs::remove_dir(&self.directory);
    }
}
