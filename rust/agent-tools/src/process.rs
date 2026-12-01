use std::env;
use std::fs::File;
use std::io::Read;
use std::os::fd::OwnedFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::process::{kill_process_group, test_kill_process_group, Pid, Signal};

pub const OUTPUT_BYTES: usize = 16 * 1024 * 1024;
const POLL: Duration = Duration::from_millis(100);
const KILL_GRACE: Duration = Duration::from_millis(50);

#[derive(Debug)]
pub struct Finished {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the command was cancelled")]
    Cancelled,
    #[error("the command ran past its timeout")]
    Timeout,
    #[error("the command wrote more than {OUTPUT_BYTES} bytes to one stream")]
    StreamTooLong,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub fn run(
    argv: &[&str],
    cwd: Option<&Path>,
    timeout: Duration,
    cancelled: &dyn Fn() -> bool,
) -> Result<Finished, Error> {
    if cancelled() {
        return Err(Error::Cancelled);
    }
    let start = Instant::now();
    let mut command = Command::new(argv[0]);
    command
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    for (name, _) in env::vars_os() {
        if name
            .as_encoded_bytes()
            .ends_with(b"_PROVIDER_SERVICE_TOKEN")
        {
            command.env_remove(name);
        }
    }
    if let Some(dir) = cwd {
        command.current_dir(dir);
    }
    login_fallbacks(&mut command);
    let mut running = Running::spawn(command)?;
    let mut status = None;
    let mut pipes_closed = false;
    let mut reap_wait = Duration::from_millis(1);
    loop {
        if cancelled() {
            return Err(Error::Cancelled);
        }
        if start.elapsed() >= timeout {
            return Err(Error::Timeout);
        }
        if status.is_none() {
            status = running.child.try_wait()?;
        }
        if !pipes_closed {
            match running.fill()? {
                Fill::Idle => {
                    if let Some(status) = status {
                        return Ok(running.finish(status));
                    }
                }
                Fill::Ended => pipes_closed = true,
                Fill::Read => {}
            }
            if running.output.iter().any(|out| out.len() > OUTPUT_BYTES) {
                return Err(Error::StreamTooLong);
            }
        } else {
            sleep(reap_wait);
            reap_wait = (reap_wait * 2).min(POLL);
        }
        if let (Some(status), true) = (status, pipes_closed) {
            return Ok(running.finish(status));
        }
    }
}

enum Fill {
    Idle,
    Read,
    Ended,
}

struct Running {
    child: Child,
    group: Option<Pid>,
    pipes: [Option<File>; 2],
    output: [Vec<u8>; 2],
}

impl Running {
    fn spawn(mut command: Command) -> std::io::Result<Self> {
        let mut child = command.spawn()?;
        let pipes = [
            child.stdout.take().map(OwnedFd::from).map(File::from),
            child.stderr.take().map(OwnedFd::from).map(File::from),
        ];
        Ok(Running {
            group: Pid::from_raw(child.id() as i32),
            child,
            pipes,
            output: [Vec::new(), Vec::new()],
        })
    }

    fn fill(&mut self) -> std::io::Result<Fill> {
        let open: Vec<usize> = (0..2).filter(|&i| self.pipes[i].is_some()).collect();
        if open.is_empty() {
            return Ok(Fill::Ended);
        }
        let mut fds: Vec<PollFd> = open
            .iter()
            .map(|&i| PollFd::new(self.pipes[i].as_ref().unwrap(), PollFlags::IN))
            .collect();
        let wait = Timespec::try_from(POLL).unwrap();
        match poll(&mut fds, Some(&wait)) {
            Ok(0) => return Ok(Fill::Idle),
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => return Ok(Fill::Read),
            Err(errno) => return Err(errno.into()),
        }
        let ready: Vec<bool> = fds.iter().map(|fd| !fd.revents().is_empty()).collect();
        drop(fds);
        let mut chunk = [0u8; 64 * 1024];
        for (&i, ready) in open.iter().zip(ready) {
            if !ready {
                continue;
            }
            let read = self.pipes[i].as_mut().unwrap().read(&mut chunk)?;
            if read == 0 {
                self.pipes[i] = None;
            }
            self.output[i].extend_from_slice(&chunk[..read]);
        }
        Ok(if self.pipes.iter().all(Option::is_none) {
            Fill::Ended
        } else {
            Fill::Read
        })
    }

    fn finish(&mut self, status: ExitStatus) -> Finished {
        let [stdout, stderr] = std::mem::take(&mut self.output);
        Finished {
            status,
            stdout,
            stderr,
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(group) = self.group {
            let _ = kill_process_group(group, Signal::TERM);
            if test_kill_process_group(group).is_ok() {
                sleep(KILL_GRACE);
                let _ = kill_process_group(group, Signal::KILL);
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn login_fallbacks(command: &mut Command) {
    let missing = |name| !matches!(env::var_os(name), Some(value) if !value.is_empty());
    if !["HOME", "USER", "LOGNAME"].into_iter().any(missing) {
        return;
    }
    let Ok(Some(user)) = nix::unistd::User::from_uid(nix::unistd::getuid()) else {
        return;
    };
    if missing("HOME") && !user.dir.as_os_str().is_empty() {
        command.env("HOME", &user.dir);
    }
    for name in ["USER", "LOGNAME"] {
        if missing(name) && !user.name.is_empty() {
            command.env(name, &user.name);
        }
    }
}
