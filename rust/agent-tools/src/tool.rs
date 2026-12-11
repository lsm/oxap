use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::time::{Duration, Instant};

use base64::{engine::general_purpose::STANDARD, Engine};
use oxap_provider::{ContentPart, ImagePart, TextPart, Tool, ToolCall, ToolResult};
use rustix::io::Errno;
use serde_json::{json, Map, Value};

use crate::{
    artifact::{self, ArtifactStore},
    edit::{self, Edited},
    jobs::{self, Jobs},
    permission::Operation,
    process,
    read::{self, Content},
    shell, spill,
    text::is_binary,
    workspace::{self, Error},
    write,
};

const MOVED_TAIL_BYTES: usize = 4096;

const SCHEMA_READ: &str = r#"{"type":"object","properties":{"description":{"type":"string","description":"Why this tool call is needed and what information or change it is intended to produce."},"workspace_root":{"type":"string"},"path":{"type":"string"},"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":0}},"required":["description","workspace_root","path"],"additionalProperties":false}"#;
const SCHEMA_EDIT: &str = r#"{"type":"object","properties":{"description":{"type":"string","description":"Why this tool call is needed and what information or change it is intended to produce."},"workspace_root":{"type":"string"},"path":{"type":"string"},"operation":{"type":"string","enum":["find_replace","line_replace","insert","delete","hash_replace","hash_range_replace"]},"find":{"type":"string"},"replace":{"type":"string"},"start_line":{"type":"integer","minimum":1},"end_line":{"type":"integer","minimum":1},"line_hash":{"type":"string"},"start_hash":{"type":"string"},"end_hash":{"type":"string"},"content":{"type":"string"}},"required":["description","workspace_root","path","operation"],"additionalProperties":false}"#;
const SCHEMA_SHELL: &str = r#"{"type":"object","properties":{"description":{"type":"string","description":"Why this tool call is needed and what information or change it is intended to produce."},"workspace_root":{"type":"string"},"command":{"type":"string"},"timeout_ms":{"type":"integer","minimum":1},"run_in_background":{"type":"boolean","description":"Start the command as a background job that outlives this call. It ends when the session closes or at its time limit: timeout_ms, at most 1 hour. Returns task_id and output_path at once; read output_path with Read and check or stop the job with ShellJob."}},"required":["description","workspace_root","command"],"additionalProperties":false}"#;
const SCHEMA_JOB: &str = r#"{"type":"object","properties":{"description":{"type":"string","description":"Why this tool call is needed and what information or change it is intended to produce."},"workspace_root":{"type":"string"},"path":{"type":"string","description":"The output_path the background Shell call returned."},"kill":{"type":"boolean"},"wake_on":{"type":"string","description":"An RE2 regular expression. The session is woken once, with the matching line, when the job writes a line it matches anywhere in; output since the offset you last saw counts. The rule then ends, so set it again to be woken again."}},"required":["description","workspace_root","path"],"additionalProperties":false}"#;
const SCHEMA_WRITE: &str = r#"{"type":"object","properties":{"description":{"type":"string","description":"Why this tool call is needed and what information or change it is intended to produce."},"workspace_root":{"type":"string"},"path":{"type":"string"},"content":{"type":"string"},"compact_output":{"type":"boolean"}},"required":["description","workspace_root","path","content"],"additionalProperties":false}"#;

pub fn read_tool() -> Tool {
    Tool {
        name: "Read".into(),
        description: "Read a text file from the workspace, optionally by byte range. Output includes per-line content hashes as line_no:hash|content for hash-anchored edits. A PNG, JPEG, GIF or WebP image up to 5 MB is returned as the image itself.".into(),
        parameters: serde_json::from_str(SCHEMA_READ).unwrap(),
    }
}

pub fn edit_tool() -> Tool {
    Tool {
        name: "Edit".into(),
        description: "Apply structured edits: find/replace, line range replace, insert, delete, hash_replace, or hash_range_replace. Hash operations reject stale reads before mutation; insert takes an optional line_hash of the line it goes before, and delete optional start_hash and end_hash.".into(),
        parameters: serde_json::from_str(SCHEMA_EDIT).unwrap(),
    }
}

pub fn write_tool() -> Tool {
    Tool {
        name: "Write".into(),
        description: "Create or overwrite a file in the workspace.".into(),
        parameters: serde_json::from_str(SCHEMA_WRITE).unwrap(),
    }
}

pub fn shell_tool() -> Tool {
    Tool {
        name: "Shell".into(),
        description: "Run a shell command in the workspace and return stdout, stderr, exit status, duration, and byte counts. Large output is stored as a retrievable artifact.".into(),
        parameters: serde_json::from_str(SCHEMA_SHELL).unwrap(),
    }
}

pub fn shell_job_tool() -> Tool {
    Tool {
        name: "ShellJob".into(),
        description: "Report a background job, named by the output_path its Shell call returned: running, or its exit code or signal, with the bytes written to its output file. wake_on sets a one-shot rule that wakes the session on a matching output line. kill: true ends the job and everything it started.".into(),
        parameters: serde_json::from_str(SCHEMA_JOB).unwrap(),
    }
}

pub fn tools() -> Vec<Tool> {
    vec![read_tool(), edit_tool(), write_tool(), shell_tool()]
}

pub fn operation(name: &str) -> Option<Operation> {
    match name {
        "Read" | "ShellJob" => Some(Operation::Read),
        "Edit" | "Write" => Some(Operation::Write),
        "Shell" => Some(Operation::Shell),
        _ => None,
    }
}

pub fn execute(call: &ToolCall) -> Option<ToolResult> {
    execute_builtin(call, None, &|| false)
}

pub fn execute_cancellable(
    call: &ToolCall,
    store: Option<&ArtifactStore>,
    cancelled: &dyn Fn() -> bool,
) -> Option<ToolResult> {
    execute_builtin(call, store, cancelled)
}

pub fn execute_with_artifact_store(call: &ToolCall, store: &ArtifactStore) -> Option<ToolResult> {
    execute_builtin(call, Some(store), &|| false)
}

fn execute_builtin(
    call: &ToolCall,
    store: Option<&ArtifactStore>,
    cancelled: &dyn Fn() -> bool,
) -> Option<ToolResult> {
    Some(match call.name.as_str() {
        "Read" => read_in(call, store),
        "Edit" => run_edit(call),
        "Write" => run_write(call),
        "Shell" => shell_in(None, call, store, cancelled),
        _ => return None,
    })
}

pub fn execute_job(
    jobs: &Jobs,
    call: &ToolCall,
    store: Option<&ArtifactStore>,
    cancelled: &dyn Fn() -> bool,
) -> Option<ToolResult> {
    match call.name.as_str() {
        "Shell" if !in_background(&call.arguments) => {
            Some(shell_in(Some(jobs), call, store, cancelled))
        }
        "Shell" | "ShellJob" => execute_in_cancellable(jobs, call, cancelled),
        _ => None,
    }
}

pub fn execute_in(jobs: &Jobs, call: &ToolCall) -> Option<ToolResult> {
    execute_in_cancellable(jobs, call, &|| false)
}

pub fn execute_in_cancellable(
    jobs: &Jobs,
    call: &ToolCall,
    cancelled: &dyn Fn() -> bool,
) -> Option<ToolResult> {
    let outcome = match call.name.as_str() {
        "Shell" if in_background(&call.arguments) && cancelled() => Err("Cancelled".into()),
        "Shell" if in_background(&call.arguments) => {
            run_background(jobs, &call.id, &call.arguments)
        }
        "Shell" => return Some(shell_in(Some(jobs), call, None, cancelled)),
        "ShellJob" => run_job(jobs, &call.arguments),
        _ => return execute(call),
    };
    Some(text_answer(call, outcome))
}

fn text_answer(call: &ToolCall, outcome: Result<(String, Value), String>) -> ToolResult {
    match outcome {
        Ok((body, details)) => ToolResult {
            details: Some(details),
            ..answer(call, Ok(vec![text(body)]))
        },
        Err(error) => answer(call, Err(error)),
    }
}

pub(crate) fn answer(call: &ToolCall, outcome: Result<Vec<ContentPart>, String>) -> ToolResult {
    let (parts, is_error) = match outcome {
        Ok(parts) => (parts, false),
        Err(name) => (vec![text(format!("Tool execution failed: {name}"))], true),
    };
    ToolResult {
        tool_call_id: call.id.clone(),
        tool_name: call.name.clone(),
        parts,
        is_error,
        ..ToolResult::default()
    }
}

pub(crate) fn run_read(call: &ToolCall) -> ToolResult {
    read_in(call, None)
}

fn read_in(call: &ToolCall, store: Option<&ArtifactStore>) -> ToolResult {
    read_result(call, store).unwrap_or_else(|error| answer(call, Err(error)))
}

fn read_result(call: &ToolCall, store: Option<&ArtifactStore>) -> Result<ToolResult, String> {
    let started = Instant::now();
    let args = parse(&call.arguments)?;
    let root = required(&args, "workspace_root")?;
    let path = required(&args, "path")?;
    let offset = optional_u64(&args, "offset").unwrap_or(0);
    let limit = optional_u64(&args, "limit")
        .unwrap_or(read::MAX_FILE_BYTES)
        .min(read::MAX_FILE_BYTES);
    let output = read::read(Path::new(root), Path::new(path), offset, Some(limit)).map_err(name)?;
    let duration_ms = started.elapsed().as_millis();
    match output.content {
        Content::Text(body) => {
            let returned_bytes = body.len() as u64;
            let details = json!({
                "ok": true,
                "path": path,
                "duration_ms": duration_ms,
                "raw_bytes": output.size,
                "returned_bytes": returned_bytes,
                "saved_bytes": output.size.saturating_sub(returned_bytes),
                "compressed": false,
                "offset": offset,
                "limit": limit,
            });
            text_result_with_artifact(call, "Read", body, details, store)
        }
        Content::Image { media_type, data } => {
            let details = json!({
                "ok": true,
                "path": path,
                "duration_ms": duration_ms,
                "raw_bytes": data.len(),
                "media_type": media_type,
            });
            let parts = vec![
                text(format!("image {path}: {media_type}, {} bytes", data.len())),
                ContentPart::Image(ImagePart {
                    data: STANDARD.encode(&data),
                    media_type: media_type.into(),
                }),
            ];
            Ok(ToolResult {
                details: Some(details),
                ..answer(call, Ok(parts))
            })
        }
    }
}

fn text_result_with_artifact(
    call: &ToolCall,
    tool: &str,
    output: Vec<u8>,
    details: Value,
    store: Option<&ArtifactStore>,
) -> Result<ToolResult, String> {
    let raw_bytes = output.len();
    let (output, artifact) =
        spill::spill(tool, &call.id, output, store).map_err(|error| match error {
            artifact::Error::Io(io) => name(Error::Io(io)),
            other => format!("{other:?}"),
        })?;
    let details = match &artifact {
        Some(reference) => json!({
            "raw_bytes": raw_bytes,
            "returned_bytes": output.len(),
            "saved_bytes": raw_bytes.saturating_sub(output.len()),
            "compressed": true,
            "artifact_path": reference.uri,
            "details": details,
        }),
        None => details,
    };
    Ok(ToolResult {
        details: Some(details),
        artifacts: artifact.into_iter().collect(),
        ..answer(
            call,
            Ok(vec![text(String::from_utf8_lossy(&output).into_owned())]),
        )
    })
}

pub(crate) fn run_write(call: &ToolCall) -> ToolResult {
    text_answer(call, write_result(&call.arguments))
}

fn write_result(arguments: &str) -> Result<(String, Value), String> {
    let started = Instant::now();
    let args = parse(arguments)?;
    let root = required(&args, "workspace_root")?;
    let path = required(&args, "path")?;
    let content = required(&args, "content")?;
    let compact = args.get("compact_output").and_then(Value::as_bool) == Some(true);
    let output = write::write(
        Path::new(root),
        Path::new(path),
        content.as_bytes(),
        compact,
    )
    .map_err(name)?;
    let details = json!({
        "ok": true,
        "path": path,
        "duration_ms": started.elapsed().as_millis(),
        "raw_bytes": output.written_bytes,
        "returned_bytes": output.text.len(),
        "saved_bytes": output.written_bytes.saturating_sub(output.text.len()),
        "compressed": false,
        "written_bytes": output.written_bytes,
    });
    Ok((output.text, details))
}

pub(crate) fn run_edit(call: &ToolCall) -> ToolResult {
    text_answer(call, edit_result(&call.arguments))
}

fn edit_result(arguments: &str) -> Result<(String, Value), String> {
    let started = Instant::now();
    let args = parse(arguments)?;
    let (root, path) = (required(&args, "workspace_root")?, required(&args, "path")?);
    let operation = required(&args, "operation")?;
    let (root, file) = (Path::new(root), Path::new(path));
    let original = workspace::read(root, file, read::MAX_FILE_BYTES).map_err(name)?;
    if is_binary(&original) {
        return Err(name(Error::BinaryFileRejected));
    }
    let input = original.as_slice();
    let line = |key| optional_u64(&args, key).map_or(0, |line| line as usize);
    let string = |key| required(&args, key).map(str::as_bytes);
    let end = |start| optional_u64(&args, "end_line").map_or(start, |line| line as usize);
    let anchor = |key, line| match args.get(key).and_then(Value::as_str) {
        Some(expected) => edit::check_line_hash(input, line, expected),
        None => Ok(()),
    };
    let edited = match operation {
        "find_replace" => {
            let find = string("find")?;
            edit::find_replace(input, find, string("replace")?)
        }
        "line_replace" => {
            let start = line("start_line");
            edit::line_range(input, start, end(start), string("content")?)
        }
        "insert" => {
            let (start, content) = (line("start_line"), string("content")?);
            anchor("line_hash", start)
                .and_then(|()| edit::line_range(input, start, start.saturating_sub(1), content))
        }
        "delete" => {
            let start = line("start_line");
            let end = end(start);
            anchor("start_hash", start)
                .and_then(|()| anchor("end_hash", end))
                .and_then(|()| edit::line_range(input, start, end, b""))
        }
        "hash_replace" => {
            let start = line("start_line");
            let (expected, content) = (required(&args, "line_hash")?, string("content")?);
            edit::hash_replace(input, start, expected, content)
        }
        "hash_range_replace" => {
            let start = line("start_line");
            let hashes = (required(&args, "start_hash")?, required(&args, "end_hash")?);
            edit::hash_range_replace(input, (start, end(start)), hashes, string("content")?)
        }
        _ => return Err("InvalidEditOperation".into()),
    };
    let Edited { data, replacements } = edited.map_err(name)?;
    workspace::write(root, file, &data).map_err(name)?;
    let details = json!({
        "ok": true,
        "path": path,
        "operation": operation,
        "duration_ms": started.elapsed().as_millis(),
        "raw_bytes": original.len(),
        "returned_bytes": data.len(),
        "replacement_count": replacements,
    });
    Ok((
        format!("edited {path}: {replacements} replacement(s)"),
        details,
    ))
}

pub(crate) fn run_shell(call: &ToolCall) -> ToolResult {
    shell_in(None, call, None, &|| false)
}

fn shell_in(
    jobs: Option<&Jobs>,
    call: &ToolCall,
    store: Option<&ArtifactStore>,
    cancelled: &dyn Fn() -> bool,
) -> ToolResult {
    shell_result(jobs, call, store, cancelled).unwrap_or_else(|reason| answer(call, Err(reason)))
}

fn shell_result(
    jobs: Option<&Jobs>,
    call: &ToolCall,
    store: Option<&ArtifactStore>,
    cancelled: &dyn Fn() -> bool,
) -> Result<ToolResult, String> {
    let started = Instant::now();
    let args = parse(&call.arguments)?;
    if args.get("run_in_background").and_then(Value::as_bool) == Some(true) {
        return Err("BackgroundJobsUnavailable".into());
    }
    let root = required(&args, "workspace_root")?;
    let command = required(&args, "command")?;
    let asked = optional_u64(&args, "timeout_ms");
    let timeout = match jobs {
        Some(jobs) => jobs.limit_for(asked.map(Duration::from_millis)),
        None => Duration::from_millis(asked.map_or(30_000, |ms| ms.min(i64::MAX as u64))),
    };
    let budget = jobs
        .map(Jobs::foreground_budget)
        .filter(|&budget| timeout > budget);
    let root = Path::new(root);
    let failed = match shell::run_with_budget(root, command, timeout, budget, cancelled) {
        Ok(shell::Ran::Moved(moved)) => {
            let jobs = jobs.expect("only a session's jobs give a budget");
            return moved_result(jobs, call, root, moved, timeout, started);
        }
        Ok(shell::Ran::Finished(shelled)) => {
            let details = json!({
                "ok": shelled.status.success(),
                "exit_code": shelled.status.code(),
                "signal": shelled.status.signal(),
                "duration_ms": started.elapsed().as_millis(),
                "stdout_bytes": shelled.stdout.len(),
                "stderr_bytes": shelled.stderr.len(),
                "raw_bytes": shelled.stdout.len() + shelled.stderr.len(),
                "working_directory": shelled.working_directory.to_string_lossy(),
                "working_directory_observed": shelled.working_directory_observed,
            });
            let mut output = b"stdout:\n".to_vec();
            output.extend_from_slice(&shelled.stdout);
            output.extend_from_slice(b"\nstderr:\n");
            output.extend_from_slice(&shelled.stderr);
            return text_result_with_artifact(call, "Shell", output, details, store);
        }
        Err(shell::Error::WorkspaceRootMustBeAbsolute) => {
            return Err("WorkspaceRootMustBeAbsolute".into())
        }
        Err(shell::Error::Open(io)) => return Err(name(Error::Io(io))),
        Err(shell::Error::Run(process::Error::Cancelled)) => return Err("Cancelled".into()),
        Err(shell::Error::Run(process::Error::Io(io))) => name(Error::Io(io)),
        Err(shell::Error::Run(other)) => format!("{other:?}"),
    };
    let details = json!({
        "ok": false,
        "err": failed,
        "duration_ms": started.elapsed().as_millis(),
        "stdout_bytes": 0,
        "stderr_bytes": 0,
        "raw_bytes": 0,
        "working_directory": workspace::normalize(root).to_string_lossy(),
        "working_directory_observed": false,
    });
    Ok(ToolResult {
        details: Some(details),
        ..answer(
            call,
            Ok(vec![text(format!("shell command failed: {failed}"))]),
        )
    })
}

fn moved_result(
    jobs: &Jobs,
    call: &ToolCall,
    root: &Path,
    moved: process::Moved,
    limit: Duration,
    started: Instant,
) -> Result<ToolResult, String> {
    let mut head = moved.stdout_head.clone();
    head.extend_from_slice(&moved.stderr_head);
    let adopted = jobs
        .adopt(root, moved, limit, &call.id, started, true)
        .map_err(job_error)?;
    let shown = jobs::whole_characters(&head[head.len().saturating_sub(MOVED_TAIL_BYTES)..]);
    let message = format!(
        "The command is still running in the background as job {}. It has not failed.\nIt has written {} bytes so far. The last of them are at the end of this message, and all of its output goes to {}.\nYou will be told when the command ends, so keep working. To be woken earlier, for\nexample on an error or a server coming up, call ShellJob with path and wake_on.\n\n{shown}",
        adopted.task_id, adopted.bytes, adopted.output_path
    );
    Ok(ToolResult {
        details: Some(json!({
            "ok": true,
            "running": true,
            "task_id": adopted.task_id,
            "output_path": adopted.output_path,
            "bytes": adopted.bytes,
        })),
        ..answer(call, Ok(vec![text(message)]))
    })
}

fn in_background(arguments: &str) -> bool {
    parse(arguments).is_ok_and(|args| args.get("run_in_background") == Some(&Value::Bool(true)))
}

fn run_background(
    jobs: &Jobs,
    tool_call_id: &str,
    arguments: &str,
) -> Result<(String, Value), String> {
    let args = parse(arguments)?;
    let root = required(&args, "workspace_root")?;
    let command = required(&args, "command")?;
    let timeout = optional_u64(&args, "timeout_ms").map(Duration::from_millis);
    let limit = jobs.limit_for(timeout);
    let started = jobs
        .start(Path::new(root), command, limit, tool_call_id)
        .map_err(job_error)?;
    let body = format!(
        "started background job {}; its stdout and stderr go to {}. Read that file for output, and pass its path to ShellJob to check or stop the job. It ends when the session closes or at its time limit of at most 1 hour.",
        started.task_id, started.output_path
    );
    let details =
        json!({"ok": true, "task_id": started.task_id, "output_path": started.output_path});
    Ok((body, details))
}

fn run_job(jobs: &Jobs, arguments: &str) -> Result<(String, Value), String> {
    let args = parse(arguments)?;
    let path = required(&args, "path")?;
    let kill = args.get("kill") == Some(&Value::Bool(true));
    let wake_on = match args.get("wake_on") {
        None => None,
        Some(Value::String(pattern)) if !kill => Some(pattern.as_str()),
        Some(_) => return Err("InvalidWakePattern".into()),
    };
    let watching = match wake_on {
        Some(pattern) => Some(jobs.set_rule(path, pattern).map_err(job_error)?),
        None => None,
    };
    let mut report = jobs.report(path, kill).map_err(job_error)?;
    report.wake_rule_set = watching;
    let body = serde_json::to_string(&report).unwrap();
    let details = serde_json::to_value(report).unwrap();
    Ok((body, details))
}

fn job_error(error: jobs::Error) -> String {
    match error {
        jobs::Error::Io(io) | jobs::Error::Run(process::Error::Io(io)) => name(Error::Io(io)),
        jobs::Error::Run(other) => format!("{other:?}"),
        other => format!("{other:?}"),
    }
}

fn text(text: String) -> ContentPart {
    ContentPart::Text(TextPart { text })
}

fn parse(arguments: &str) -> Result<Map<String, Value>, String> {
    match serde_json::from_str(arguments) {
        Ok(Value::Object(args)) => Ok(args),
        _ => Err("InvalidArgumentsJson".into()),
    }
}

fn required<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    let value = args.get(key).ok_or("MissingRequiredArgument")?;
    Ok(value.as_str().ok_or("InvalidArgumentType")?)
}

fn optional_u64(args: &Map<String, Value>, key: &str) -> Option<u64> {
    let value = args.get(key)?;
    value.as_u64().or_else(|| {
        let float = value.as_f64().filter(|f| f.is_finite() && *f >= 0.0)?;
        (float < 18446744073709551616.0).then_some(float as u64)
    })
}

fn name(error: Error) -> String {
    let io = match error {
        Error::Io(io) => io,
        Error::TooLarge(_) => return "StreamTooLong".into(),
        other => return format!("{other:?}"),
    };
    let Some(errno) = io.raw_os_error().map(Errno::from_raw_os_error) else {
        return "Unexpected".into();
    };
    let named = match errno {
        Errno::ACCESS => "AccessDenied",
        Errno::AGAIN => "WouldBlock",
        Errno::BUSY => "DeviceBusy",
        Errno::DQUOT => "DiskQuota",
        Errno::EXIST => "PathAlreadyExists",
        Errno::FBIG | Errno::OVERFLOW => "FileTooBig",
        Errno::INVAL | Errno::ILSEQ => "BadPathName",
        Errno::IO => "InputOutput",
        Errno::ISDIR => "IsDir",
        Errno::LOOP => "SymLinkLoop",
        Errno::MFILE => "ProcessFdQuotaExceeded",
        Errno::NAMETOOLONG => "NameTooLong",
        Errno::NFILE => "SystemFdQuotaExceeded",
        Errno::NODEV | Errno::NXIO => "NoDevice",
        Errno::NOENT => "FileNotFound",
        Errno::NOMEM => "SystemResources",
        Errno::NOSPC => "NoSpaceLeft",
        Errno::NOTDIR => "NotDir",
        Errno::PERM => "PermissionDenied",
        Errno::ROFS => "ReadOnlyFileSystem",
        Errno::TXTBSY => "FileBusy",
        _ => "Unexpected",
    };
    named.into()
}
