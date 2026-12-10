use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::de::{Deserialize, Deserializer, Error as _, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

#[cfg(target_os = "linux")]
const MAX_PATH_BYTES: usize = 4096;
#[cfg(not(target_os = "linux"))]
const MAX_PATH_BYTES: usize = 1024;
const MAX_SEGMENTS: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Allow,
    Deny,
    Prompt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Approval {
    Approve,
    Reject,
    ApproveAlways,
    RejectAlways,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Operation {
    Read,
    Write,
    Shell,
    External,
    Destructive,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub tool_name: String,
    pub args_json: String,
    pub operation: Operation,
    pub path: Option<String>,
    pub command: Option<String>,
    pub workspace_root: Option<String>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct Remembered {
    tool_name: String,
    #[serde(default = "unknown")]
    operation: Operation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    command: Option<String>,
    decision: Decision,
}

#[derive(serde::Deserialize)]
struct Remembrance {
    #[serde(default)]
    decisions: Vec<Remembered>,
}

fn unknown() -> Operation {
    Operation::Unknown
}

type Approver = Box<dyn FnMut(&Call) -> Approval + Send>;

pub struct Engine {
    workspace_root: String,
    bypass_all: bool,
    store: Option<PathBuf>,
    approver: Option<Approver>,
    remembered: Vec<Remembered>,
}

pub fn home_permissions_path(home: &Path) -> PathBuf {
    home.join(".oxap").join("permissions.json")
}

fn load(store: &Path) -> io::Result<Vec<Remembered>> {
    match fs::read(store) {
        Ok(bytes) => {
            let object: Map<String, Value> = serde_json::from_slice(&bytes)?;
            Ok(serde_json::from_value::<Remembrance>(Value::Object(object))?.decisions)
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(err),
    }
}

fn remember(remembered: &mut Vec<Remembered>, entry: Remembered) {
    match remembered.iter_mut().find(|known| known.matches(&entry)) {
        Some(known) => known.decision = entry.decision,
        None => remembered.push(entry),
    }
}

fn beside(store: &Path, suffix: &str) -> PathBuf {
    let mut name = store.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

impl Engine {
    pub fn new(workspace_root: impl Into<String>) -> Self {
        Self {
            workspace_root: workspace_root.into(),
            bypass_all: false,
            store: None,
            approver: None,
            remembered: Vec::new(),
        }
    }

    pub fn open(workspace_root: impl Into<String>, store: impl Into<PathBuf>) -> io::Result<Self> {
        let store = store.into();
        Ok(Self {
            remembered: load(&store)?,
            store: Some(store),
            ..Self::new(workspace_root)
        })
    }

    pub fn with_approver(
        mut self,
        approver: impl FnMut(&Call) -> Approval + Send + 'static,
    ) -> Self {
        self.approver = Some(Box::new(approver));
        self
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
        if let Some(remembered) = self.remembered(call) {
            return remembered;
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

    pub fn approve(&mut self, tool_name: &str, args_json: &str) -> Approval {
        self.approve_tool(Operation::Unknown, tool_name, args_json)
    }

    pub fn approve_tool(
        &mut self,
        operation: Operation,
        tool_name: &str,
        args_json: &str,
    ) -> Approval {
        if self.bypass_all {
            return Approval::Approve;
        }
        match parse_call(operation, tool_name, args_json) {
            Some(call) => self.approve_call(&call),
            None => Approval::Reject,
        }
    }

    pub fn approve_call(&mut self, call: &Call) -> Approval {
        match self.evaluate_call(call) {
            Decision::Allow => return Approval::Approve,
            Decision::Deny => return Approval::Reject,
            Decision::Prompt => {}
        }
        let Some(approver) = self.approver.as_mut() else {
            return Approval::Reject;
        };
        let answer = approver(call);
        let (once, remember) = match answer {
            Approval::ApproveAlways => (Approval::Approve, Decision::Allow),
            Approval::RejectAlways => (Approval::Reject, Decision::Deny),
            Approval::Approve | Approval::Reject => return answer,
        };
        let scoped = match call.operation {
            Operation::Read | Operation::Write => call.path.is_some(),
            Operation::Shell => call.command.is_some(),
            _ => false,
        };
        if scoped && self.persist_decision(call, remember).is_ok() {
            answer
        } else {
            once
        }
    }

    pub fn persist_decision(&mut self, call: &Call, decision: Decision) -> io::Result<()> {
        let path = match &call.path {
            Some(path) => Some(self.scope(path).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "path outside any root")
            })?),
            None => None,
        };
        let entry = Remembered {
            tool_name: call.tool_name.clone(),
            operation: call.operation,
            path,
            command: call.command.clone(),
            decision,
        };
        let Some(store) = &self.store else {
            remember(&mut self.remembered, entry);
            return Ok(());
        };
        if let Some(parent) = store.parent() {
            fs::create_dir_all(parent)?;
        }
        let lock = fs::File::create(beside(store, ".lock"))?;
        lock.lock()?;
        let mut latest = load(store)?;
        remember(&mut latest, entry);
        let temporary = beside(store, ".tmp");
        let body = serde_json::to_vec(&BTreeMap::from([("decisions", &latest)]))?;
        fs::write(&temporary, body)?;
        fs::rename(&temporary, store)?;
        self.remembered = latest;
        Ok(())
    }

    fn remembered(&self, call: &Call) -> Option<Decision> {
        let probe = Remembered {
            tool_name: call.tool_name.clone(),
            operation: call.operation,
            path: call
                .path
                .as_ref()
                .map(|path| self.scope(path).unwrap_or_else(|| path.clone())),
            command: call.command.clone(),
            decision: Decision::Prompt,
        };
        self.remembered
            .iter()
            .find(|known| known.matches(&probe))
            .map(|known| known.decision)
    }

    fn scope(&self, path: &str) -> Option<String> {
        normalize_tool_path(path, &normalize_absolute(&self.workspace_root)?)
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
        args_json: args_json.to_owned(),
        operation: resolve_operation(declared, tool_name),
        path,
        command: field(&["command", "cmd", "script"]).map(str::to_owned),
        workspace_root: workspace_root.map(str::to_owned),
    })
}

impl Remembered {
    fn matches(&self, other: &Remembered) -> bool {
        self.tool_name == other.tool_name
            && self.operation == other.operation
            && self.path == other.path
            && self.command == other.command
    }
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
