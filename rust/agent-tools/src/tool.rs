use std::path::Path;

use base64::{engine::general_purpose::STANDARD, Engine};
use oxap_provider::{ContentPart, ImagePart, TextPart, Tool, ToolCall, ToolResult};
use rustix::io::Errno;
use serde_json::{Map, Value};

use crate::{
    read::{self, Content},
    workspace::Error,
    write,
};

const SCHEMA_READ: &str = r#"{"type":"object","properties":{"description":{"type":"string","description":"Why this tool call is needed and what information or change it is intended to produce."},"workspace_root":{"type":"string"},"path":{"type":"string"},"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":0}},"required":["description","workspace_root","path"],"additionalProperties":false}"#;
const SCHEMA_WRITE: &str = r#"{"type":"object","properties":{"description":{"type":"string","description":"Why this tool call is needed and what information or change it is intended to produce."},"workspace_root":{"type":"string"},"path":{"type":"string"},"content":{"type":"string"},"compact_output":{"type":"boolean"}},"required":["description","workspace_root","path","content"],"additionalProperties":false}"#;

pub fn read_tool() -> Tool {
    Tool {
        name: "Read".into(),
        description: "Read a text file from the workspace, optionally by byte range. Output includes per-line content hashes as line_no:hash|content for hash-anchored edits. A PNG, JPEG, GIF or WebP image up to 5 MB is returned as the image itself.".into(),
        parameters: serde_json::from_str(SCHEMA_READ).unwrap(),
    }
}

pub fn write_tool() -> Tool {
    Tool {
        name: "Write".into(),
        description: "Create or overwrite a file in the workspace.".into(),
        parameters: serde_json::from_str(SCHEMA_WRITE).unwrap(),
    }
}

pub fn tools() -> Vec<Tool> {
    vec![read_tool(), write_tool()]
}

pub fn execute(call: &ToolCall) -> Option<ToolResult> {
    let outcome = match call.name.as_str() {
        "Read" => run_read(&call.arguments),
        "Write" => run_write(&call.arguments),
        _ => return None,
    };
    let (parts, is_error) = match outcome {
        Ok(parts) => (parts, false),
        Err(name) => (vec![text(format!("Tool execution failed: {name}"))], true),
    };
    Some(ToolResult {
        tool_call_id: call.id.clone(),
        tool_name: call.name.clone(),
        parts,
        is_error,
    })
}

fn run_read(arguments: &str) -> Result<Vec<ContentPart>, String> {
    let args = parse(arguments)?;
    let root = required(&args, "workspace_root")?;
    let path = required(&args, "path")?;
    let offset = optional_u64(&args, "offset").unwrap_or(0);
    let limit = optional_u64(&args, "limit");
    let output = read::read(Path::new(root), Path::new(path), offset, limit).map_err(name)?;
    Ok(match output.content {
        Content::Text(body) => vec![text(String::from_utf8_lossy(&body).into_owned())],
        Content::Image { media_type, data } => vec![
            text(format!("image {path}: {media_type}, {} bytes", data.len())),
            ContentPart::Image(ImagePart {
                data: STANDARD.encode(&data),
                media_type: media_type.into(),
            }),
        ],
    })
}

fn run_write(arguments: &str) -> Result<Vec<ContentPart>, String> {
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
    Ok(vec![text(output.text)])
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
