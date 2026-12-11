use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::FileExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use oxap_validation::re2::{self, Compiled, Pattern};
use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::fs::{open, Mode, OFlags};
use serde::Serialize;

use crate::process::{self, end_group, Moved, Outcome};

const JOBS_DIR: &str = ".oxap/jobs";
const LIMIT: Duration = Duration::from_secs(60 * 60);
const FOREGROUND_BUDGET: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(100);
const STOP_DRAIN_BYTES: usize = 1024 * 1024;
const NOTICE_TAIL_BYTES: u64 = 2048;
const SCAN_CHUNK_BYTES: usize = 64 * 1024;
const WAKE_WINDOW_BYTES: usize = 4096;
const WAKE_CONTEXT_LINES: usize = 3;
const OUTPUT_PAGE_BYTES: usize = 32 * 1024;

pub type Ready = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the workspace root must be an absolute path")]
    WorkspaceRootMustBeAbsolute,
    #[error("no background job writes to that output path")]
    UnknownJob,
    #[error("the offset is not an output boundary")]
    InvalidOffset,
    #[error("the wake_on pattern is not one the RE2 subset compiles")]
    InvalidWakePattern,
    #[error(transparent)]
    Run(process::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
}

#[derive(Debug)]
pub struct Started {
    pub task_id: String,
    pub output_path: String,
    pub bytes: u64,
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

#[derive(Debug, Default)]
pub struct Output {
    pub text: String,
    pub next: u64,
    pub ended: bool,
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
    seen: u64,
    wake: Option<String>,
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

    fn owes_wake(&self) -> bool {
        self.wake.is_some() && !self.killed
    }
}

struct Rule {
    pattern: Pattern,
    from: u64,
    skipping: bool,
}

#[derive(Default)]
struct Watch {
    rule: Option<Rule>,
    output_ended: bool,
}

struct Scan {
    id: String,
    output: String,
    path: PathBuf,
    state: Shared,
    watch: Mutex<Watch>,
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
    scan: Arc<Scan>,
    watcher: Option<JoinHandle<()>>,
    moved_in: Option<u64>,
}

#[derive(Default)]
struct Runs {
    generation: u64,
    cancelled: Option<u64>,
}

pub struct Jobs {
    next: AtomicU64,
    list: Mutex<Vec<Job>>,
    limit: Duration,
    budget: Duration,
    ready: Arc<Mutex<Option<Ready>>>,
    ends: Arc<AtomicU64>,
    runs: Mutex<Runs>,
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
            budget: FOREGROUND_BUDGET,
            ready: Arc::default(),
            ends: Arc::default(),
            runs: Mutex::default(),
        }
    }

    pub fn with_foreground_budget(mut self, budget: Duration) -> Jobs {
        self.budget = budget;
        self
    }

    pub fn foreground_budget(&self) -> Duration {
        self.budget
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
        let started = Instant::now();
        let argv = ["/bin/sh", "-c", command];
        let never = || false;
        let outcome =
            process::run_with_budget(&argv, Some(root), limit, Some(Duration::ZERO), &never);
        let Outcome::Moved(moved) = outcome.map_err(Error::Run)? else {
            unreachable!()
        };
        self.adopt(root, moved, limit, tool_call_id, started, false)
    }

    pub fn adopt(
        &self,
        root: &Path,
        moved: Moved,
        limit: Duration,
        tool_call_id: &str,
        started: Instant,
        ends_with_run: bool,
    ) -> Result<Started, Error> {
        let (id, output, mut file) = match self.output_file(root) {
            Ok(created) => created,
            Err(error) => {
                moved.end_group();
                let mut leader = moved.leader;
                let _ = leader.wait();
                return Err(error);
            }
        };
        let deadline = started + limit;
        let bytes = (moved.stdout_head.len() + moved.stderr_head.len()) as u64;
        let mut leader = moved.leader;
        let pid = leader.id();
        if let Err(error) = file
            .write_all(&moved.stdout_head)
            .and_then(|()| file.write_all(&moved.stderr_head))
        {
            end_group(pid);
            let _ = leader.wait();
            return Err(error.into());
        }
        let stopping = Arc::new(AtomicBool::new(false));
        let stop = stopping.clone();
        let pipes = [moved.stdout, moved.stderr];
        let state: Shared = Arc::default();
        state.0.lock().unwrap().seen = bytes;
        let scan = Arc::new(Scan {
            id: id.clone(),
            output: output.clone(),
            path: root.join(&output),
            state: state.clone(),
            watch: Mutex::default(),
        });
        let looking = scan.clone();
        let woken = self.ready.clone();
        let copier = thread::spawn(move || {
            copy(pipes, file, &stop, &looking, &woken);
            if looking.look(true) {
                notify_aside(&woken);
            }
        });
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
            notify(&ready);
        });
        thread::spawn(move || expire(&limited, pid, deadline));
        let runs = self.runs.lock().unwrap();
        let moved_in = ends_with_run.then_some(runs.generation);
        if moved_in.is_some() && runs.cancelled == moved_in {
            kill(&mut state.0.lock().unwrap(), pid, Cause::CancelledByHost);
        }
        drop(runs);
        list.push(Job {
            id: id.clone(),
            tool_call_id: tool_call_id.to_owned(),
            output: output.clone(),
            root: root.to_path_buf(),
            leader: pid,
            limit,
            state,
            scan,
            watcher: Some(watcher),
            moved_in,
        });
        Ok(Started {
            task_id: id,
            output_path: output,
            bytes,
        })
    }

    fn output_file(&self, root: &Path) -> Result<(String, String, File), Error> {
        let mut entropy = [0u8; 6];
        getrandom::fill(&mut entropy)
            .map_err(|err| Error::Io(io::Error::other(err.to_string())))?;
        let number = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let hex: String = entropy.iter().map(|byte| format!("{byte:02x}")).collect();
        let id = format!("job-{number}-{hex}");
        let output = format!("{JOBS_DIR}/{id}.log");
        fs::create_dir_all(root.join(JOBS_DIR))?;
        let file = File::create(root.join(&output))?;
        Ok((id, output, file))
    }

    pub fn set_ready(&self, ready: Option<Ready>) {
        *self.ready.lock().unwrap() = ready;
    }

    pub fn notice_waiting(&self) -> bool {
        let list = self.list.lock().unwrap();
        list.iter().any(|job| {
            let state = job.state.0.lock().unwrap();
            state.owes_notice() || state.owes_wake()
        })
    }

    pub fn set_rule(&self, output_path: &str, pattern: &str) -> Result<bool, Error> {
        let (scan, ended, seen) = {
            let list = self.list.lock().unwrap();
            let job = list
                .iter()
                .find(|job| job.output == output_path)
                .ok_or(Error::UnknownJob)?;
            let state = job.state.0.lock().unwrap();
            (job.scan.clone(), state.ended, state.seen)
        };
        if ended {
            return Ok(false);
        }
        let Compiled::Regex(pattern) = re2::compile(&format!(".*(?:{pattern}).*")) else {
            return Err(Error::InvalidWakePattern);
        };
        let (from, skipping) = scan.line_start(seen);
        {
            let mut watch = scan.watch.lock().unwrap();
            if watch.output_ended {
                return Ok(false);
            }
            watch.rule = Some(Rule {
                pattern,
                from,
                skipping,
            });
        }
        if scan.look(false) {
            notify(&self.ready);
        }
        Ok(true)
    }

    pub fn take_notice(&self) -> Option<Notice> {
        let list = self.list.lock().unwrap();
        let mut notice: Option<Notice> = None;
        for job in list.iter() {
            let mut state = job.state.0.lock().unwrap();
            let mut text = Vec::new();
            if state.owes_wake() {
                text.extend(state.wake.take());
            }
            state.wake = None;
            if state.owes_notice() {
                state.noticed = true;
                text.push(job.notice(&state));
            }
            if text.is_empty() {
                continue;
            }
            let text = text.join("\n\n");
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
            let requested = kill(&mut state, job.leader, Cause::CancelledByHost);
            (requested, job.state.clone())
        };
        let (lock, ended) = &*shared;
        let mut state = lock.lock().unwrap();
        while !state.ended {
            state = ended.wait(state).unwrap();
        }
        Ok(requested)
    }

    pub fn output_task(&self, task_id: &str, from: u64) -> Result<Output, Error> {
        let (path, ended) = {
            let list = self.list.lock().unwrap();
            let job = list
                .iter()
                .find(|job| job.id == task_id)
                .ok_or(Error::UnknownJob)?;
            let ended = job.state.0.lock().unwrap().ended;
            (job.root.join(&job.output), ended)
        };
        let mut file = match File::open(path) {
            Err(err) if err.kind() == io::ErrorKind::NotFound && !ended && from == 0 => {
                return Ok(Output::default())
            }
            opened => opened?,
        };
        let size = file.metadata()?.len();
        let available = size.checked_sub(from).ok_or(Error::InvalidOffset)?;
        let prefix = from.min(3) as usize;
        let wanted = available.min(OUTPUT_PAGE_BYTES as u64 + 3);
        file.seek(SeekFrom::Start(from - prefix as u64))?;
        let mut bytes = Vec::new();
        file.take(prefix as u64 + wanted).read_to_end(&mut bytes)?;
        let cut = |at: usize| {
            let (length, complete, valid) = sequence(&bytes[at..]);
            at + length > prefix || (valid && !complete && !ended && at + length == prefix)
        };
        if bytes.len() < prefix || (0..prefix).any(cut) {
            return Err(Error::InvalidOffset);
        }
        let whole = ended && bytes.len() as u64 == prefix as u64 + available;
        let (text, consumed) = decode(&bytes[prefix..], whole);
        let next = from + consumed as u64;
        Ok(Output {
            text,
            next,
            ended: ended && next == size,
        })
    }

    pub fn begin_run(&self) {
        self.runs.lock().unwrap().generation += 1;
    }

    pub fn end_moved(&self) {
        let list = self.list.lock().unwrap();
        let mut runs = self.runs.lock().unwrap();
        runs.cancelled = Some(runs.generation);
        for job in list.iter().filter(|job| job.moved_in == runs.cancelled) {
            kill(
                &mut job.state.0.lock().unwrap(),
                job.leader,
                Cause::CancelledByHost,
            );
        }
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
        kill(&mut state, self.leader, cause);
        self.watcher.take()
    }
}

impl Jobs {
    pub fn end_all(&self) {
        let stopped: Vec<_> = self
            .list
            .lock()
            .unwrap()
            .iter_mut()
            .filter_map(|job| job.stop(Cause::SessionClosed))
            .collect();
        for watcher in stopped {
            let _ = watcher.join();
        }
    }
}

impl Drop for Jobs {
    fn drop(&mut self) {
        self.end_all();
    }
}

fn sequence(bytes: &[u8]) -> (usize, bool, bool) {
    let first = bytes[0];
    let length = match first {
        0x00..=0x7F => 1,
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => return (1, true, false),
    };
    let mut at = 1;
    while at < length && at < bytes.len() {
        let byte = bytes[at];
        let allowed = match (at, first) {
            (1, 0xE0) => 0xA0..=0xBF,
            (1, 0xED) => 0x80..=0x9F,
            (1, 0xF0) => 0x90..=0xBF,
            (1, 0xF4) => 0x80..=0x8F,
            _ => 0x80..=0xBF,
        };
        if !allowed.contains(&byte) {
            return (at, true, false);
        }
        at += 1;
    }
    (at, at == length, true)
}

fn decode(bytes: &[u8], whole: bool) -> (String, usize) {
    let mut text = String::new();
    let mut at = 0;
    while at < bytes.len() {
        let (length, complete, _) = sequence(&bytes[at..]);
        if (!complete && !whole) || at + length > OUTPUT_PAGE_BYTES {
            break;
        }
        match std::str::from_utf8(&bytes[at..at + length]) {
            Ok(character) => text.push_str(character),
            _ => text.push('\u{fffd}'),
        }
        at += length;
    }
    (text, at)
}

pub(crate) fn whole_characters(bytes: &[u8]) -> String {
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

fn kill(state: &mut State, leader: u32, cause: Cause) -> bool {
    let killing = !state.ended && state.cause.is_none();
    if killing {
        state.killed = true;
        state.cause = Some(cause);
        end_group(leader);
    }
    killing
}

fn notify_aside(ready: &Arc<Mutex<Option<Ready>>>) {
    let ready = ready.clone();
    thread::spawn(move || notify(&ready));
}

fn notify(ready: &Mutex<Option<Ready>>) {
    let ready = ready.lock().unwrap().clone();
    if let Some(ready) = ready {
        ready();
    }
}

fn read_full_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
    let mut read = 0;
    while read < buffer.len() {
        match file.read_at(&mut buffer[read..], offset + read as u64)? {
            0 => break,
            count => read += count,
        }
    }
    Ok(read)
}

fn line_matches(pattern: &Pattern, line: &[u8]) -> bool {
    if line.is_ascii() || pattern.names_unicode_script() {
        if let Some(matched) = std::str::from_utf8(line)
            .ok()
            .and_then(|text| pattern.matches(text))
        {
            return matched;
        }
    }
    let ascii: String = line
        .iter()
        .map(|&byte| if byte >= 0x80 { '?' } else { byte as char })
        .collect();
    pattern.matches(&ascii).unwrap_or(false)
}

fn text_or(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap_or("(not text)")
}

impl Scan {
    fn look(&self, last: bool) -> bool {
        let mut watch = self.watch.lock().unwrap();
        if last {
            watch.output_ended = true;
        }
        let Some(rule) = watch.rule.as_mut() else {
            return false;
        };
        let fired = self.scan(rule, last);
        if fired || last {
            watch.rule = None;
        }
        fired
    }

    fn scan(&self, rule: &mut Rule, last: bool) -> bool {
        let Ok(file) = File::open(&self.path) else {
            return false;
        };
        let mut buffer = vec![0u8; SCAN_CHUNK_BYTES];
        loop {
            let Ok(read) = read_full_at(&file, &mut buffer, rule.from) else {
                return false;
            };
            if read == 0 {
                return false;
            }
            let mut at = 0;
            if rule.skipping {
                let Some(newline) = buffer[..read].iter().position(|&b| b == b'\n') else {
                    rule.from += read as u64;
                    if read < buffer.len() {
                        return false;
                    }
                    continue;
                };
                at = newline + 1;
                rule.skipping = false;
            }
            while at < read {
                let newline = buffer[at..read].iter().position(|&b| b == b'\n');
                if newline.is_none() && !(last && read < buffer.len()) {
                    break;
                }
                let end = newline.map_or(read, |n| at + n);
                if line_matches(&rule.pattern, &buffer[at..end]) {
                    if self.fire(&file, rule.from + at as u64, rule.from + end as u64) {
                        return true;
                    }
                    rule.from += at as u64;
                    return false;
                }
                at = (end + 1).min(read);
            }
            rule.from += at as u64;
            if at == 0 && read == buffer.len() {
                rule.from += read as u64;
                rule.skipping = true;
                continue;
            }
            if at == 0 || read < buffer.len() {
                return false;
            }
        }
    }

    fn fire(&self, file: &File, line_start: u64, line_end: u64) -> bool {
        let first = line_start.saturating_sub(WAKE_WINDOW_BYTES as u64);
        let mut window = vec![0u8; 2 * WAKE_WINDOW_BYTES + SCAN_CHUNK_BYTES];
        let Ok(length) = read_full_at(file, &mut window, first) else {
            return false;
        };
        let held = &window[..length];
        let start = (line_start - first) as usize;
        let stop = ((line_end - first) as usize).min(length);
        let mut from = start;
        for _ in 0..WAKE_CONTEXT_LINES {
            if from == 0 {
                break;
            }
            from = held[..from - 1]
                .iter()
                .rposition(|&b| b == b'\n')
                .map_or(0, |at| at + 1);
        }
        let mut to = stop;
        for _ in 0..WAKE_CONTEXT_LINES {
            if to >= length {
                break;
            }
            to = held[to + 1..]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(length, |at| to + 1 + at);
        }
        let offset = first + to as u64;
        let wake = format!(
            "[SYSTEM NOTIFICATION - NOT USER INPUT]\nBackground job {} is still running and wrote a line matching your wake_on rule.\nThe rule is now gone; set it again to be woken again. You have seen its output up\nto byte {offset} of {}.\nMatching line: {}\nAround it:\n{}",
            self.id,
            self.output,
            text_or(&held[start..stop]),
            text_or(&held[from..to])
        );
        let mut state = self.state.0.lock().unwrap();
        state.wake = Some(wake);
        state.seen = offset;
        true
    }

    fn line_start(&self, offset: u64) -> (u64, bool) {
        let Ok(file) = File::open(&self.path) else {
            return (offset, false);
        };
        let first = offset.saturating_sub(SCAN_CHUNK_BYTES as u64);
        let mut buffer = vec![0u8; (offset - first) as usize];
        let Ok(read) = read_full_at(&file, &mut buffer, first) else {
            return (offset, false);
        };
        match buffer[..read].iter().rposition(|&b| b == b'\n') {
            Some(at) => (first + at as u64 + 1, false),
            None if first == 0 => (0, false),
            None => (offset, true),
        }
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

fn copy(
    mut pipes: [Option<File>; 2],
    mut file: File,
    stopping: &AtomicBool,
    scan: &Scan,
    woken: &Arc<Mutex<Option<Ready>>>,
) {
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
            if scan.look(false) {
                notify_aside(woken);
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
