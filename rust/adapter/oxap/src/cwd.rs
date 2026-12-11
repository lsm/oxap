use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use oxap_agent::Config;
use oxap_provider::{ContentPart, ToolCall, ToolResult};
use serde_json::{Map, Value};

const PATH_ARGUMENTS: [&str; 4] = ["path", "file_path", "target_path", "cwd"];

pub(crate) fn carried(agent: Config, root: &str, foreign: Vec<String>) -> Config {
    if root.is_empty() {
        return agent;
    }
    let cwd = Arc::new(Mutex::new(root.to_owned()));
    let foreign_shell = foreign.iter().any(|tool| tool == "Shell");
    let (named, current) = (root.to_owned(), cwd.clone());
    let own_rewrite = agent.rewrite_tool_args.clone();
    let rewrite = move |name: &str, arguments: &str| {
        let arguments = own_rewrite
            .as_ref()
            .and_then(|rewrite| rewrite(name, arguments))
            .unwrap_or_else(|| arguments.to_owned());
        let rewritten = (!foreign.iter().any(|tool| tool == name))
            .then(|| started_in(&current, &named, &arguments))
            .flatten();
        Some(rewritten.unwrap_or(arguments))
    };
    let (named, own_middleware) = (root.to_owned(), agent.tool_output_middleware.clone());
    let middleware = move |call: &ToolCall, result: &mut ToolResult| {
        if let Some(middleware) = &own_middleware {
            middleware(call, result);
        }
        if !foreign_shell {
            adopt(&cwd, &named, call, result);
        }
    };
    Config {
        rewrite_tool_args: Some(Arc::new(rewrite)),
        tool_output_middleware: Some(Arc::new(middleware)),
        ..agent
    }
}

fn started_in(cwd: &Mutex<String>, root: &str, arguments: &str) -> Option<String> {
    let current = cwd.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let current = inside(root, &current).filter(|current| current != root)?;
    let mut arguments: Map<String, Value> = serde_json::from_str(arguments).ok()?;
    let absolute = PATH_ARGUMENTS.iter().any(|key| {
        let value = arguments.get(*key).and_then(Value::as_str);
        value.is_some_and(|path| Path::new(path).is_absolute())
    });
    let named = arguments.get("workspace_root").and_then(Value::as_str);
    if absolute || named != Some(root) {
        return None;
    }
    arguments.insert("workspace_root".into(), current.into());
    serde_json::to_string(&arguments).ok()
}

fn adopt(cwd: &Mutex<String>, root: &str, call: &ToolCall, result: &mut ToolResult) {
    if call.name != "Shell" {
        return;
    }
    let details = result.details.as_ref().and_then(|details| {
        match details.get("working_directory_observed") {
            Some(_) => Some(details),
            None => details.get("details"),
        }
    });
    let observed = details.and_then(|details| details.get("working_directory_observed"));
    let reported = details.and_then(|details| details.get("working_directory"));
    let (Some(Value::Bool(true)), Some(Value::String(reported))) = (observed, reported) else {
        return;
    };
    let arguments: Option<Value> = serde_json::from_str(&call.arguments).ok();
    let started = arguments
        .as_ref()
        .and_then(|args| args.get("workspace_root"))
        .and_then(Value::as_str);
    let under = inside(root, reported);
    let unmoved = started.is_some_and(|started| {
        let real = |path: &str| fs::canonicalize(path).ok();
        started == reported || under.is_some() && real(started) == real(reported)
    });
    if unmoved {
        return;
    }
    let mut current = cwd.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(under) = under {
        *current = under;
    }
    if let Some(ContentPart::Text(last)) = result.parts.last_mut() {
        last.text = format!("{}\ncwd: {}", last.text, current.as_str());
    }
}

fn inside(root: &str, directory: &str) -> Option<String> {
    let real = fs::canonicalize(directory).ok()?;
    let below = real.strip_prefix(fs::canonicalize(root).ok()?).ok()?;
    match below.as_os_str().is_empty() {
        true => Some(root.to_owned()),
        false => Path::new(root).join(below).to_str().map(str::to_owned),
    }
}
