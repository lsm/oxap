use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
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
const NOTICE_TAIL_BYTES: u64 = 2048;

pub type Ready = Arc<dyn Fn() + Send + Sync>;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    Finished,
    Expired,
    CancelledByHost,
    CancelledByModel,
    SessionClosed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Running,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug)]
pub struct Task {
    pub task_id: String,
    pub tool_call_id: String,
    pub status: Status,
    pub cause: Option<Cause>,
    pub ended_order: u64,
}

#[derive(Debug)]
pub struct Notice {
    pub task_id: String,
    pub text: String,
}

#[derive(Default)]
struct State {
    ended: bool,
    status: Option<ExitStatus>,
    killed: bool,
    limited: bool,
    noticed: bool,
    cause: Option<Cause>,
    ended_order: u64,
}

impl State {
    fn owes_notice(&self) -> bool {
        self.ended && !self.killed && !self.noticed
    }

    fn status(&self) -> Status {
        if !self.ended {
            return Status::Running;
        }
        match self.cause.unwrap_or(Cause::Finished) {
            Cause::Finished if self.status.and_then(|status| status.code()) == Some(0) => {
                Status::Completed
            }
            Cause::Finished | Cause::Expired => Status::Failed,
            Cause::CancelledByHost | Cause::CancelledByModel | Cause::SessionClosed => {
                Status::Cancelled
            }
        }
    }
}

type Shared = Arc<(Mutex<State>, Condvar)>;

struct Job {
    id: String,
    tool_call_id: String,
    output: String,
    root: PathBuf,
    leader: u32,
    limit: Duration,
    state: Shared,
    watcher: Option<JoinHandle<()>>,
}

pub struct Jobs {
    next: AtomicU64,
    list: Mutex<Vec<Job>>,
    limit: Duration,
    ready: Arc<Mutex<Option<Ready>>>,
    ends: Arc<AtomicU64>,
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
            ready: Arc::default(),
            ends: Arc::default(),
        }
    }

    pub fn limit_for(&self, timeout: Option<Duration>) -> Duration {
        timeout.map_or(self.limit, |timeout| timeout.min(self.limit))
    }

    pub fn start(
        &self,
        root: &Path,
        command: &str,
        limit: Duration,
        tool_call_id: &str,
    ) -> Result<Started, Error> {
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
        let ready = self.ready.clone();
        let ends = self.ends.clone();
        let mut list = self.list.lock().unwrap();
        let watcher = thread::spawn(move || {
            let status = leader.wait().ok();
            end_group(pid);
            stopping.store(true, Ordering::SeqCst);
            let _ = copier.join();
            let (lock, ended) = &*settled;
            let mut state = lock.lock().unwrap();
            state.ended = true;
            state.status = status;
            state.cause.get_or_insert(Cause::Finished);
            state.ended_order = ends.fetch_add(1, Ordering::SeqCst) + 1;
            ended.notify_all();
            drop(state);
            let ready = ready.lock().unwrap().clone();
            if let Some(ready) = ready {
                ready();
            }
        });
        thread::spawn(move || expire(&limited, pid, deadline));
        list.push(Job {
            id: id.clone(),
            tool_call_id: tool_call_id.to_owned(),
            output: output.clone(),
            root: root.to_path_buf(),
            leader: pid,
            limit,
            state,
            watcher: Some(watcher),
        });
        Ok(Started {
            task_id: id,
            output_path: output,
        })
    }

    pub fn set_ready(&self, ready: Option<Ready>) {
        *self.ready.lock().unwrap() = ready;
    }

    pub fn notice_waiting(&self) -> bool {
        let list = self.list.lock().unwrap();
        list.iter()
            .any(|job| job.state.0.lock().unwrap().owes_notice())
    }

    pub fn take_notice(&self) -> Option<Notice> {
        let list = self.list.lock().unwrap();
        let mut notice: Option<Notice> = None;
        for job in list.iter() {
            let mut state = job.state.0.lock().unwrap();
            if !state.owes_notice() {
                continue;
            }
            state.noticed = true;
            let text = job.notice(&state);
            match &mut notice {
                Some(notice) => {
                    notice.text.push_str("\n\n");
                    notice.text.push_str(&text);
                }
                None => {
                    notice = Some(Notice {
                        task_id: job.id.clone(),
                        text,
                    })
                }
            }
        }
        notice
    }

    pub fn tasks(&self) -> Vec<Task> {
        self.tasks_for_call(None)
    }

    pub fn tasks_for_call(&self, call_id: Option<&str>) -> Vec<Task> {
        let list = self.list.lock().unwrap();
        list.iter()
            .filter(|job| call_id.is_none_or(|named| named == job.tool_call_id))
            .map(|job| {
                let state = job.state.0.lock().unwrap();
                Task {
                    task_id: job.id.clone(),
                    tool_call_id: job.tool_call_id.clone(),
                    status: state.status(),
                    cause: state.cause.filter(|_| state.ended),
                    ended_order: state.ended_order,
                }
            })
            .collect()
    }

    pub fn cancel_task(&self, task_id: &str) -> Result<bool, Error> {
        let (requested, shared) = {
            let list = self.list.lock().unwrap();
            let job = list
                .iter()
                .find(|job| job.id == task_id)
                .ok_or(Error::UnknownJob)?;
            let mut state = job.state.0.lock().unwrap();
            let requested = !state.ended && state.cause.is_none();
            if requested {
                state.killed = true;
                state.cause = Some(Cause::CancelledByHost);
                end_group(job.leader);
            }
            (requested, job.state.clone())
        };
        let (lock, ended) = &*shared;
        let mut state = lock.lock().unwrap();
        while !state.ended {
            state = ended.wait(state).unwrap();
        }
        Ok(requested)
    }

    pub fn report(&self, output_path: &str, kill: bool) -> Result<Report, Error> {
        if kill {
            let watcher = {
                let mut list = self.list.lock().unwrap();
                list.iter_mut()
                    .find(|job| job.output == output_path)
                    .ok_or(Error::UnknownJob)?
                    .stop(Cause::CancelledByModel)
            };
            if let Some(watcher) = watcher {
                let _ = watcher.join();
            }
        }
        let list = self.list.lock().unwrap();
        let job = list
            .iter()
            .find(|job| job.output == output_path)
            .ok_or(Error::UnknownJob)?;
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
    fn notice(&self, state: &State) -> String {
        let status = state.status;
        let ended = if state.limited {
            format!("was ended because it reached its time limit of {} seconds; no command may run longer than 1 hour", self.limit.as_millis().div_ceil(1000))
        } else if let Some(code) = status.and_then(|status| status.code()) {
            format!("exited with code {code}")
        } else if let Some(signal) = status.and_then(|status| status.signal()) {
            format!("ended by signal {signal}")
        } else {
            "ended".to_owned()
        };
        format!(
            "[SYSTEM NOTIFICATION - NOT USER INPUT]\nBackground job {} {ended}. Its output is in {}; the end of it:\n{}",
            self.id,
            self.output,
            self.tail()
        )
    }

    fn tail(&self) -> String {
        let mut tail = Vec::new();
        if let Ok(mut file) = File::open(self.root.join(&self.output)) {
            let size = file.metadata().map_or(0, |meta| meta.len());
            let from = size.saturating_sub(NOTICE_TAIL_BYTES);
            if file.seek(SeekFrom::Start(from)).is_ok() {
                let _ = file.take(NOTICE_TAIL_BYTES).read_to_end(&mut tail);
            }
        }
        whole_characters(&tail)
    }

    fn stop(&mut self, cause: Cause) -> Option<JoinHandle<()>> {
        let mut state = self.state.0.lock().unwrap();
        if state.ended {
            return None;
        }
        if state.cause.is_none() {
            state.killed = true;
            state.cause = Some(cause);
            end_group(self.leader);
        }
        self.watcher.take()
    }
}

impl Drop for Jobs {
    fn drop(&mut self) {
        let stopped: Vec<_> = self
            .list
            .get_mut()
            .unwrap()
            .iter_mut()
            .filter_map(|job| job.stop(Cause::SessionClosed))
            .collect();
        for watcher in stopped {
            let _ = watcher.join();
        }
    }
}

fn whole_characters(bytes: &[u8]) -> String {
    let first = bytes
        .iter()
        .take(3)
        .take_while(|&&byte| byte & 0xC0 == 0x80)
        .count();
    let mut end = bytes.len();
    let mut last = end;
    while last > first && end - last < 4 {
        last -= 1;
        if bytes[last] & 0xC0 == 0x80 {
            continue;
        }
        let length = match bytes[last] {
            0x00..=0x7F => 1,
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF7 => 4,
            _ => break,
        };
        if length > end - last {
            end = last;
        }
        break;
    }
    match std::str::from_utf8(&bytes[first..end]) {
        Ok(text) => text.to_owned(),
        Err(_) => "(not text)".to_owned(),
    }
}

fn expire(shared: &Shared, leader: u32, deadline: Instant) {
    let (lock, ended) = &**shared;
    let mut state = lock.lock().unwrap();
    while !state.ended {
        let now = Instant::now();
        if now >= deadline {
            if state.cause.is_none() {
                state.limited = true;
                state.cause = Some(Cause::Expired);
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
