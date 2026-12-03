use oxap_provider::{Tool, ToolCall, ToolResult};

use crate::{permission::Operation, tool};

pub type Execute = fn(&ToolCall) -> ToolResult;

#[derive(Debug, Clone)]
pub struct AgentTool {
    pub label: String,
    pub definition: Tool,
    pub short_description: Option<String>,
    pub operation: Operation,
    pub execute: Execute,
}

impl AgentTool {
    pub fn name(&self) -> &str {
        &self.definition.name
    }

    pub fn to_tool(&self) -> Tool {
        Tool {
            description: self
                .short_description
                .clone()
                .unwrap_or_else(|| self.definition.description.clone()),
            ..self.definition.clone()
        }
    }

    pub fn run(&self, call: &ToolCall) -> ToolResult {
        (self.execute)(call)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("DuplicateTool")]
    DuplicateTool,
}

#[derive(Debug, Clone, Default)]
pub struct Registry {
    tools: Vec<AgentTool>,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, tool: AgentTool) -> Result<(), Error> {
        if self.resolve(tool.name()).is_some() {
            return Err(Error::DuplicateTool);
        }
        self.tools.push(tool);
        Ok(())
    }

    pub fn replace_or_register(&mut self, tool: AgentTool) {
        match self.tools.iter_mut().find(|t| t.name() == tool.name()) {
            Some(existing) => *existing = tool,
            None => self.tools.push(tool),
        }
    }

    pub fn register_defaults(&mut self) -> Result<(), Error> {
        default_tools()
            .into_iter()
            .try_for_each(|t| self.register(t))
    }

    pub fn resolve(&self, name: &str) -> Option<&AgentTool> {
        self.tools.iter().find(|tool| tool.name() == name)
    }

    pub fn list(&self) -> &[AgentTool] {
        &self.tools
    }
}

pub fn default_tools() -> Vec<AgentTool> {
    let entry = |definition: Tool, short: &str, operation: Operation, execute: Execute| AgentTool {
        label: definition.name.clone(),
        definition,
        short_description: Some(short.into()),
        operation,
        execute,
    };
    vec![
        entry(
            tool::shell_tool(),
            "Run shell command; past 20 KiB, shows head and tail and saves the rest.",
            Operation::Shell,
            tool::run_shell,
        ),
        entry(
            tool::read_tool(),
            "Read file with line hashes.",
            Operation::Read,
            |call| tool::answer(call, tool::run_read(&call.arguments)),
        ),
        entry(
            tool::edit_tool(),
            "Edit file; supports hash-anchored replacements.",
            Operation::Write,
            |call| tool::answer(call, tool::run_edit(&call.arguments)),
        ),
        entry(
            tool::write_tool(),
            "Write file content.",
            Operation::Write,
            |call| tool::answer(call, tool::run_write(&call.arguments)),
        ),
    ]
}
