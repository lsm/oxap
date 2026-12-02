use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::fs::{open, Mode, OFlags};
use serde::Serialize;

use crate::process::{self, end_group, Outcome};

const JOBS_DIR: &str = ".oxap/jobs";
const LIMIT: Duration = Duration::from_secs(60 * 60);
const POLL: Duration = Duration::from_millis(100);
const STOP_DRAIN_BYTES: usize = 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the workspace root must be an absolute path")]
    WorkspaceRootMustBeAbsolute,
    #[error("no background job writes to that output path")]
    UnknownJob,
    #[error(transparent)]
    Run(process::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
}

#[derive(Debug)]
pub struct Started {
    pub task_id: String,
    pub output_path: String,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub task_id: String,
    pub status: &'static str,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub reason: Option<&'static str>,
    pub wake_rule_set: Option<bool>,
    pub bytes: u64,
    pub output_path: String,
}

#[derive(Default)]
struct State {
    ended: bool,
    status: Option<ExitStatus>,
    killed: bool,
    limited: bool,
}

type Shared = Arc<(Mutex<State>, Condvar)>;

struct Job {
    id: String,
    output: String,
    root: PathBuf,
    leader: u32,
    state: Shared,
    watcher: Option<JoinHandle<()>>,
}

pub struct Jobs {
    next: AtomicU64,
    list: Mutex<Vec<Job>>,
    limit: Duration,
}

impl Default for Jobs {
    fn default() -> Jobs {
        Jobs::with_limit(LIMIT)
    }
}

impl Jobs {
    pub fn new() -> Jobs {
        Jobs::default()
    }

    pub fn with_limit(limit: Duration) -> Jobs {
        Jobs {
            next: AtomicU64::new(0),
            list: Mutex::new(Vec::new()),
            limit,
        }
    }

    pub fn limit_for(&self, timeout: Option<Duration>) -> Duration {
        timeout.map_or(self.limit, |timeout| timeout.min(self.limit))
    }

    pub fn start(&self, root: &Path, command: &str, limit: Duration) -> Result<Started, Error> {
        if !root.is_absolute() {
            return Err(Error::WorkspaceRootMustBeAbsolute);
        }
        open(root, OFlags::DIRECTORY | OFlags::RDONLY, Mode::empty())
            .map_err(|errno| Error::Io(errno.into()))?;
        let mut entropy = [0u8; 6];
        getrandom::fill(&mut entropy)
            .map_err(|err| Error::Io(io::Error::other(err.to_string())))?;
        let number = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let hex: String = entropy.iter().map(|byte| format!("{byte:02x}")).collect();
        let id = format!("job-{number}-{hex}");
        let output = format!("{JOBS_DIR}/{id}.log");
        let deadline = Instant::now() + limit;
        fs::create_dir_all(root.join(JOBS_DIR))?;
        let mut file = File::create(root.join(&output))?;
        let argv = ["/bin/sh", "-c", command];
        let never = || false;
        let outcome =
            process::run_with_budget(&argv, Some(root), limit, Some(Duration::ZERO), &never);
        let Outcome::Moved(moved) = outcome.map_err(Error::Run)? else {
            unreachable!()
        };
        let mut leader = moved.leader;
        let pid = leader.id();
        file.write_all(&moved.stdout_head)?;
        file.write_all(&moved.stderr_head)?;
        let stopping = Arc::new(AtomicBool::new(false));
        let stop = stopping.clone();
        let pipes = [moved.stdout, moved.stderr];
        let copier = thread::spawn(move || copy(pipes, file, &stop));
        let state: Shared = Arc::default();
        let settled = state.clone();
        let limited = state.clone();
        let watcher = thread::spawn(move || {
            let status = leader.wait().ok();
            end_group(pid);
            stopping.store(true, Ordering::SeqCst);
            let _ = copier.join();
            let (lock, ended) = &*settled;
            let mut state = lock.lock().unwrap();
            state.ended = true;
            state.status = status;
            ended.notify_all();
        });
        thread::spawn(move || expire(&limited, pid, deadline));
        self.list.lock().unwrap().push(Job {
            id: id.clone(),
            output: output.clone(),
            root: root.to_path_buf(),
            leader: pid,
            state,
            watcher: Some(watcher),
        });
        Ok(Started {
            task_id: id,
            output_path: output,
        })
    }

    pub fn report(&self, output_path: &str, kill: bool) -> Result<Report, Error> {
        let mut list = self.list.lock().unwrap();
        let job = list
            .iter_mut()
            .find(|job| job.output == output_path)
            .ok_or(Error::UnknownJob)?;
        if kill {
            job.end();
        }
        let state = job.state.0.lock().unwrap();
        let status = state.status;
        Ok(Report {
            task_id: job.id.clone(),
            status: match (
                state.ended,
                state.killed || state.limited,
                status.and_then(|s| s.code()),
            ) {
                (false, _, _) => "running",
                (true, true, _) => "killed",
                (true, false, Some(_)) => "exited",
                (true, false, None) => "signalled",
            },
            exit_code: status.and_then(|status| status.code()),
            signal: status.and_then(|status| status.signal()),
            reason: state.limited.then_some("time_limit"),
            wake_rule_set: None,
            bytes: fs::metadata(job.root.join(&job.output)).map_or(0, |meta| meta.len()),
            output_path: job.output.clone(),
        })
    }
}

impl Job {
    fn end(&mut self) {
        {
            let mut state = self.state.0.lock().unwrap();
            if state.ended {
                return;
            }
            if !state.limited {
                state.killed = true;
                end_group(self.leader);
            }
        }
        if let Some(watcher) = self.watcher.take() {
            let _ = watcher.join();
        }
    }
}

impl Drop for Jobs {
    fn drop(&mut self) {
        for job in self.list.get_mut().unwrap().iter_mut() {
            job.end();
        }
    }
}

fn expire(shared: &Shared, leader: u32, deadline: Instant) {
    let (lock, ended) = &**shared;
    let mut state = lock.lock().unwrap();
    while !state.ended {
        let now = Instant::now();
        if now >= deadline {
            if !state.killed {
                state.limited = true;
                end_group(leader);
            }
            return;
        }
        state = ended.wait_timeout(state, deadline - now).unwrap().0;
    }
}

fn copy(mut pipes: [Option<File>; 2], mut file: File, stopping: &AtomicBool) {
    let mut buffer = [0u8; 16 * 1024];
    let mut drained = 0;
    loop {
        let open: Vec<usize> = (0..2).filter(|&i| pipes[i].is_some()).collect();
        if open.is_empty() {
            return;
        }
        let stop = stopping.load(Ordering::SeqCst);
        let wait = Timespec::try_from(if stop { Duration::ZERO } else { POLL }).unwrap();
        let mut fds: Vec<PollFd> = open
            .iter()
            .map(|&i| PollFd::new(pipes[i].as_ref().unwrap(), PollFlags::IN))
            .collect();
        match poll(&mut fds, Some(&wait)) {
            Ok(0) if stop => return,
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(_) => return,
        }
        let ready: Vec<bool> = fds.iter().map(|fd| !fd.revents().is_empty()).collect();
        drop(fds);
        for (&i, ready) in open.iter().zip(ready) {
            if !ready {
                continue;
            }
            let count = pipes[i].as_mut().unwrap().read(&mut buffer).unwrap_or(0);
            if count == 0 {
                pipes[i] = None;
                continue;
            }
            if file.write_all(&buffer[..count]).is_err() {
                return;
            }
            if stop {
                drained += count;
                if drained >= STOP_DRAIN_BYTES {
                    return;
                }
            }
        }
    }
}
