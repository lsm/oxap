use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use oxap_adapter::{Error, UnsupportedControl, CONTROL_UNSATISFIABLE};
use oxap_protocol::{
    FeatureSupport, MessageSubmitRequest, SupportLevel, ToolChoice, FEATURE_TOOL_SELECTION,
    SCOPE_RUN,
};
use serde_json::{json, value::to_raw_value, Value};

use crate::adapter::call;
use crate::caller::Caller;
use crate::client::{Client, ClientFactory};
use crate::native::{
    ThreadResumeParams, ThreadResumeResponse, ThreadStartParams, ThreadStartResponse,
    METHOD_THREAD_RESUME, METHOD_THREAD_START,
};
use crate::permissions::confirm;
use crate::rpc::NotificationMessage;
use crate::session::{hold, Shared};
use crate::skills;
use crate::tools::{list_mcp, mcp_tool_name, Server};

const TIMEOUT: Duration = Duration::from_secs(5);
const UNEXCLUDABLE: &[&str] = &[
    "codex.command",
    "codex.file_change",
    "codex.subagent.activity",
    "codex.collab.spawnAgent",
    "codex.collab.sendInput",
    "codex.collab.resumeAgent",
    "codex.collab.wait",
    "codex.collab.closeAgent",
    "codex.collab.sendMessage",
    "codex.collab.followupTask",
    "codex.collab.interruptAgent",
    "codex.collab.listAgents",
];

pub(crate) fn feature() -> FeatureSupport {
    FeatureSupport {
        level: SupportLevel::DEGRADED,
        scope: SCOPE_RUN.into(),
        reason: "Reattaches the thread with MCP tool filters. Built-ins stay enabled. A first run's choice must ride the open message.".into(),
        constraints: [("unexcludable".into(), to_raw_value(UNEXCLUDABLE).unwrap())].into(),
        ..FeatureSupport::default()
    }
}

#[derive(Default)]
pub(crate) struct Selection {
    start: ThreadStartParams,
    catalog: Vec<Server>,
    pub(crate) disabled: BTreeMap<String, BTreeSet<String>>,
    pub(crate) skills: Vec<String>,
    loaded: bool,
    pub(crate) completed_turn: bool,
}

impl Selection {
    pub(crate) fn new(start: ThreadStartParams, completed_turn: bool) -> Self {
        Self {
            start,
            completed_turn,
            loaded: true,
            ..Self::default()
        }
    }

    pub(crate) fn prepare_open(
        &mut self,
        factory: &dyn ClientFactory,
        caller: &Caller,
        request: MessageSubmitRequest,
    ) -> Result<(), Error> {
        self.skills = skills::choice(&request)?;
        let Some(choice) = choice(&request)? else {
            return Ok(());
        };
        let discovery = factory
            .start(Some(Instant::now() + TIMEOUT), caller.cancelled())
            .map_err(|_| harness("Codex MCP discovery could not start"))?;
        let params = ThreadStartParams {
            ephemeral: true,
            ..self.start.clone()
        };
        let result = (|| {
            let result: ThreadStartResponse = caller
                .call(&discovery, || {
                    call(&*discovery, METHOD_THREAD_START, &params)
                })
                .map_err(|_| harness("Codex MCP discovery could not start an ephemeral thread"))?;
            if result.thread.id.is_empty() {
                return Err(harness("Codex MCP discovery returned no thread"));
            }
            list_mcp(&*discovery, &result.thread.id)
        })();
        let _ = discovery.close();
        self.catalog = result?;
        self.disabled = desired_filters(&choice, &self.catalog)?;
        Ok(())
    }

    pub(crate) fn catalog_for_listing(&self) -> Option<Vec<Server>> {
        (!self.loaded || !self.disabled.is_empty()).then(|| self.catalog.clone())
    }

    pub(crate) fn config(
        &self,
        client: &dyn Client,
        disabled: &BTreeMap<String, BTreeSet<String>>,
    ) -> Result<BTreeMap<String, Value>, Error> {
        let mut config = self.start.config.clone();
        if disabled.is_empty() {
            return Ok(config);
        }
        let params = if self.start.cwd.is_empty() {
            json!({})
        } else {
            json!({"cwd": self.start.cwd})
        };
        let base = query(client, "config/read", params)?;
        if !base["config"].is_object() {
            return Err(harness("Codex could not read the base MCP filters"));
        }
        let servers = config
            .entry("mcp_servers".into())
            .or_insert_with(|| json!({}));
        for (server, names) in disabled {
            let mut names = names.clone();
            if let Some(prior) = base["config"]["mcp_servers"][server]["disabled_tools"].as_array()
            {
                names.extend(prior.iter().filter_map(Value::as_str).map(str::to_owned));
            }
            servers[server]["disabled_tools"] = json!(names);
        }
        Ok(config)
    }
}

fn harness(detail: &str) -> Error {
    Error::Harness(detail.into())
}

fn refusal(tool: String, detail: String) -> Error {
    Error::UnsupportedControl(Box::new(UnsupportedControl {
        feature: FEATURE_TOOL_SELECTION.into(),
        reason: CONTROL_UNSATISFIABLE,
        field: "tool_choice".into(),
        tool,
        detail,
        ..UnsupportedControl::default()
    }))
}

fn choice(request: &MessageSubmitRequest) -> Result<Option<ToolChoice>, Error> {
    if request.tool_choice.is_none() {
        return Ok(None);
    }
    if !request.allows_degraded(FEATURE_TOOL_SELECTION) {
        return Err(Error::DegradedControl(FEATURE_TOOL_SELECTION.into()));
    }
    let choice = request
        .tool_choice_policy()
        .map_err(|err| refusal(String::new(), err.to_string()))?;
    if let Some(defect) = choice
        .as_ref()
        .and_then(|choice| choice.unsatisfiable_with_constraints(&[], false, &built_ins()))
    {
        return Err(refusal(defect.tool, defect.reason.into()));
    }
    Ok(choice)
}

fn built_ins() -> Vec<String> {
    UNEXCLUDABLE.iter().map(|name| (*name).to_owned()).collect()
}

fn desired_filters(
    choice: &ToolChoice,
    catalog: &[Server],
) -> Result<BTreeMap<String, BTreeSet<String>>, Error> {
    let mut names = Vec::new();
    let mut disabled = BTreeMap::<String, BTreeSet<String>>::new();
    let mut seen = BTreeSet::new();
    for server in catalog {
        if server.name.is_empty() {
            return Err(harness("Codex listed an unnamed MCP server"));
        }
        for tool in server.tools.values() {
            let name = mcp_tool_name(&server.name, &tool.name);
            if tool.name.is_empty() || !seen.insert(name.clone()) {
                return Err(harness("Codex listed an invalid or duplicate MCP tool"));
            }
            if !choice.permits(&name, &[], false) {
                disabled
                    .entry(server.name.clone())
                    .or_default()
                    .insert(tool.name.clone());
            }
            names.push(name);
        }
    }
    if let Some(defect) = choice.unsatisfiable_with_constraints(&names, true, &built_ins()) {
        return Err(refusal(defect.tool, defect.reason.into()));
    }
    Ok(disabled)
}

pub(crate) fn query(client: &dyn Client, method: &str, params: Value) -> Result<Value, Error> {
    let params = to_raw_value(&params).map_err(Error::harness)?;
    let reply = client
        .call_query(method, params, Instant::now() + TIMEOUT)
        .map_err(|_| harness("Codex could not query the run policy state"))?;
    serde_json::from_str(reply.get())
        .map_err(|_| harness("Codex returned invalid run policy state"))
}

impl Shared {
    pub(crate) fn needs_run_policy(&self, request: &MessageSubmitRequest) -> bool {
        if request.tool_choice.is_some() || request.skill_choice.is_some() {
            return true;
        }
        let selection = hold(&self.route.selection);
        !selection.loaded || !selection.disabled.is_empty() || !selection.skills.is_empty()
    }

    pub(crate) fn apply_run_policy(
        &self,
        request: &MessageSubmitRequest,
        caller: &Caller,
    ) -> Result<(), Error> {
        let _listing = hold(&self.listing);
        let mut selection = hold(&self.route.selection);
        let completed = self.lock().completed_turn;
        let skills = skills::choice(request)?;
        let disabled = if let Some(choice) = choice(request)?.filter(|choice| {
            choice.allowed.is_some()
                || choice
                    .disallowed
                    .as_ref()
                    .is_some_and(|names| !names.is_empty())
        }) {
            if selection.catalog.is_empty()
                || (completed && selection.loaded && selection.disabled.is_empty())
            {
                selection.catalog = list_mcp(&*self.client, &self.thread_id)?;
            }
            desired_filters(&choice, &selection.catalog)?
        } else {
            BTreeMap::new()
        };
        if selection.loaded && selection.disabled == disabled && selection.skills == skills {
            return Ok(());
        }
        if !completed {
            return Err(harness(
                "a first Codex run's choice must ride the open message",
            ));
        }
        let mut config = selection.config(&*self.client, &disabled)?;
        skills::add_config(
            &*self.client,
            &self.route.skill_directory,
            &mut config,
            &skills,
        )?;
        selection.skills = skills;
        selection.loaded = false;
        selection.disabled = disabled;
        self.reattach(&selection, config, caller)?;
        selection.loaded = true;
        Ok(())
    }

    pub(crate) fn observe_thread_closed(&self, event: &NotificationMessage) {
        let thread = event
            .params
            .as_ref()
            .and_then(|raw| serde_json::from_str::<Value>(raw.get()).ok());
        if thread.is_some_and(|thread| thread["threadId"].as_str() == Some(&self.thread_id)) {
            hold(&self.thread_closed).take();
        }
    }

    fn reattach(
        &self,
        selection: &Selection,
        mut config: BTreeMap<String, Value>,
        caller: &Caller,
    ) -> Result<(), Error> {
        let (closed, wait) = crossbeam_channel::bounded(0);
        *hold(&self.thread_closed) = Some(closed);
        let result = self.unload(&wait, caller);
        hold(&self.thread_closed).take();
        result?;
        let level = self.lock().state.reasoning_level.clone();
        if !level.is_empty() {
            config.insert(
                "model_reasoning_effort".into(),
                json!(crate::adapter::effort(&level)),
            );
        }
        let params = ThreadResumeParams {
            thread_id: self.thread_id.clone(),
            cwd: selection.start.cwd.clone(),
            approval_policy: selection.start.approval_policy.clone(),
            sandbox: selection.start.sandbox.clone(),
            config,
        };
        let response: ThreadResumeResponse = caller
            .call(&self.client, || {
                call(&*self.client, METHOD_THREAD_RESUME, &params)
            })
            .map_err(|_| harness("Codex could not reattach the thread with the run policy"))?;
        if response.thread.id != self.thread_id || confirm(&params, &response).is_err() {
            return Err(harness(
                "Codex could not reattach the thread with the run policy",
            ));
        }
        Ok(())
    }

    fn unload(&self, wait: &crossbeam_channel::Receiver<()>, caller: &Caller) -> Result<(), Error> {
        let params = to_raw_value(&json!({"threadId": self.thread_id})).map_err(Error::harness)?;
        let reply = caller
            .call(&self.client, || {
                self.client.call("thread/unsubscribe", params, None)
            })
            .map_err(|_| harness("Codex could not unsubscribe before applying the run policy"))?;
        let unsubscribed: Value = serde_json::from_str(reply.get()).map_err(Error::harness)?;
        if unsubscribed["status"] == "unsubscribed" {
            crossbeam_channel::select! {
                recv(wait) -> _ => {},
                recv(caller.cancelled()) -> _ => return Err(Error::SessionClosed),
                default(TIMEOUT) => {},
            }
        }
        let reply = query(&*self.client, "thread/loaded/list", json!({}))?;
        if !reply["data"].as_array().is_some_and(|threads| {
            threads
                .iter()
                .all(|thread| thread.as_str().is_some_and(|id| id != self.thread_id))
        }) {
            return Err(harness(
                "Codex could not confirm the thread unloaded before applying the run policy",
            ));
        }
        Ok(())
    }
}
