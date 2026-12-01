use std::fmt;

use serde::de::{Deserialize, Deserializer, Error as _, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

#[cfg(target_os = "linux")]
const MAX_PATH_BYTES: usize = 4096;
#[cfg(not(target_os = "linux"))]
const MAX_PATH_BYTES: usize = 1024;
const MAX_SEGMENTS: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Deny,
    Prompt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Unknown,
    Read,
    Write,
    Shell,
    External,
    Destructive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub tool_name: String,
    pub operation: Operation,
    pub path: Option<String>,
    pub command: Option<String>,
    pub workspace_root: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Engine {
    workspace_root: String,
    bypass_all: bool,
}

impl Engine {
    pub fn new(workspace_root: impl Into<String>) -> Self {
        Self {
            workspace_root: workspace_root.into(),
            bypass_all: false,
        }
    }

    pub fn set_workspace_root(&mut self, root: impl Into<String>) {
        self.workspace_root = root.into();
    }

    pub fn set_bypass_all(&mut self, enabled: bool) {
        self.bypass_all = enabled;
    }

    pub fn evaluate(&self, tool_name: &str, args_json: &str) -> Decision {
        self.evaluate_tool(Operation::Unknown, tool_name, args_json)
    }

    pub fn evaluate_tool(
        &self,
        operation: Operation,
        tool_name: &str,
        args_json: &str,
    ) -> Decision {
        if self.bypass_all {
            return Decision::Allow;
        }
        match parse_call(operation, tool_name, args_json) {
            Some(call) => self.evaluate_call(&call),
            None => Decision::Prompt,
        }
    }

    pub fn evaluate_call(&self, call: &Call) -> Decision {
        if self.bypass_all {
            return Decision::Allow;
        }
        if call.operation == Operation::Destructive {
            return Decision::Deny;
        }
        if matches!(call.operation, Operation::Read | Operation::Write) {
            if let Some(root) = &call.workspace_root {
                if !self.workspace_root.is_empty() && !self.inside(root) {
                    return Decision::Deny;
                }
            }
        }
        let within = |decision| match &call.path {
            Some(path) if self.inside(path) => decision,
            Some(_) => Decision::Deny,
            None => Decision::Prompt,
        };
        match call.operation {
            Operation::Read => within(Decision::Allow),
            Operation::Write => within(Decision::Prompt),
            Operation::Shell => match call.command.as_deref() {
                Some(command) if is_destructive_shell(command) => Decision::Deny,
                Some(command) if is_safe_shell(command) => Decision::Allow,
                _ => Decision::Prompt,
            },
            Operation::Unknown | Operation::External => Decision::Prompt,
            Operation::Destructive => Decision::Deny,
        }
    }

    fn inside(&self, path: &str) -> bool {
        let Some(root) = normalize_absolute(&self.workspace_root) else {
            return false;
        };
        match normalize_tool_path(path, &root) {
            Some(path) => {
                path == root
                    || (path.starts_with(&root)
                        && (root.ends_with('/') || path.as_bytes()[root.len()] == b'/'))
            }
            None => false,
        }
    }
}

pub fn resolve_operation(declared: Operation, tool_name: &str) -> Operation {
    if declared != Operation::Unknown {
        return declared;
    }
    let has = |needles: &[&str]| {
        tool_name
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|token| {
                needles
                    .iter()
                    .any(|needle| token.eq_ignore_ascii_case(needle))
            })
    };
    if has(&["read", "grep", "glob", "list"]) {
        Operation::Read
    } else if has(&["write", "edit", "delete", "move", "rename"]) {
        Operation::Write
    } else if has(&["shell", "bash", "exec", "run"]) {
        Operation::Shell
    } else {
        Operation::Unknown
    }
}

pub fn parse_call(declared: Operation, tool_name: &str, args_json: &str) -> Option<Call> {
    let Strict(value) = serde_json::from_str(args_json).ok()?;
    let field = |keys: &[&str]| {
        value
            .as_object()
            .and_then(|object| keys.iter().find_map(|key| object.get(*key)?.as_str()))
    };
    let workspace_root = field(&["workspace_root"]);
    let path =
        field(&["path", "file_path", "target_path", "cwd"]).map(|path| match workspace_root {
            Some(root) if !path.starts_with('/') => join(root, path),
            _ => path.to_owned(),
        });
    Some(Call {
        tool_name: tool_name.to_owned(),
        operation: resolve_operation(declared, tool_name),
        path,
        command: field(&["command", "cmd", "script"]).map(str::to_owned),
        workspace_root: workspace_root.map(str::to_owned),
    })
}

fn join(root: &str, path: &str) -> String {
    match (root.is_empty(), path.is_empty()) {
        (true, _) => path.to_owned(),
        (_, true) => root.to_owned(),
        _ if root.ends_with('/') => format!("{root}{path}"),
        _ => format!("{root}/{path}"),
    }
}

fn normalize_tool_path(path: &str, root: &str) -> Option<String> {
    if path.starts_with('/') {
        return normalize_absolute(path);
    }
    let mut depth = 0usize;
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => depth = depth.checked_sub(1)?,
            _ => depth += 1,
        }
    }
    normalize_absolute(&format!("{root}/{path}"))
}

fn normalize_absolute(path: &str) -> Option<String> {
    if !path.starts_with('/') || path.len() > MAX_PATH_BYTES {
        return None;
    }
    let mut segments = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop()?;
            }
            _ if segments.len() == MAX_SEGMENTS => return None,
            _ => segments.push(segment),
        }
    }
    Some(format!("/{}", segments.join("/")))
}

fn is_safe_shell(command: &str) -> bool {
    let trimmed = command.trim_matches([' ', '\t', '\r', '\n']);
    !trimmed.contains([';', '&', '|', '`', '$', '(', ')', '<', '>', '\r', '\n'])
        && (trimmed == "echo" || trimmed.starts_with("echo "))
}

fn is_destructive_shell(command: &str) -> bool {
    ["rm -rf /", "rm -fr /", "mkfs", ":(){"]
        .iter()
        .any(|needle| command.contains(needle))
}

struct Strict(Value);

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(StrictVisitor).map(Strict)
    }
}

struct StrictVisitor;

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("JSON without duplicate object keys")
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Bool(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_f64<E>(self, value: f64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_str<E>(self, value: &str) -> Result<Value, E> {
        Ok(Value::String(value.to_owned()))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(Strict(item)) = seq.next_element()? {
            items.push(item);
        }
        Ok(Value::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut object = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if object.contains_key(&key) {
                return Err(A::Error::custom("duplicate key"));
            }
            let Strict(item) = map.next_value()?;
            object.insert(key, item);
        }
        Ok(Value::Object(object))
    }
}
