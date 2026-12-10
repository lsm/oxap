use oxap_protocol::{EnvelopeId, ToolCallId};
use serde::Deserialize;
use serde_json::{value::RawValue, Value};

use crate::native::{decode_strict, Event, EVENT_TOOL_END, EVENT_TOOL_START, EVENT_TOOL_UPDATE};

#[derive(Default)]
pub(crate) struct RunTools(pub(crate) Vec<Tool>);

pub(crate) struct Tool {
    native_id: String,
    pub(crate) name: String,
    ended: bool,
    pub(crate) wire: Option<(ToolCallId, EnvelopeId)>,
}

pub(crate) enum Change {
    Started(Box<RawValue>),
    Progress(Box<RawValue>),
    Ended { result: Box<RawValue>, failed: bool },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ToolEvent {
    tool_call_id: Option<String>,
    tool_name: Option<String>,
    #[serde(rename = "parentToolCallId")]
    _parent_tool_call_id: Option<String>,
    is_error: Option<bool>,
    #[serde(default, deserialize_with = "oxap_adapter::gojson::raw")]
    args: Option<Box<RawValue>>,
    #[serde(default, deserialize_with = "oxap_adapter::gojson::raw")]
    partial_result: Option<Box<RawValue>>,
    #[serde(default, deserialize_with = "oxap_adapter::gojson::raw")]
    result: Option<Box<RawValue>>,
}

pub(crate) fn is_tool_event(kind: &str) -> bool {
    matches!(kind, EVENT_TOOL_START | EVENT_TOOL_UPDATE | EVENT_TOOL_END)
}

impl RunTools {
    pub(crate) fn observe(
        &mut self,
        event: &Event,
    ) -> Result<(usize, Change), (&'static str, String)> {
        let native: ToolEvent =
            decode_strict(&event.raw).map_err(|error| ("pi_invalid_event", error))?;
        let invalid = |message: &str| ("pi_invalid_tool_lifecycle", message.into());
        let id = native.tool_call_id.unwrap_or_default();
        let name = native.tool_name.unwrap_or_default();
        let index = self.0.iter().position(|tool| tool.native_id == id);
        if event.kind == EVENT_TOOL_START {
            let args = native.args.ok_or_else(|| invalid("invalid tool start"))?;
            if id.is_empty() || name.is_empty() {
                return Err(invalid("invalid tool start"));
            }
            if index.is_some() {
                return Err(invalid("duplicate tool start"));
            }
            let index = self.0.len();
            self.0.push(Tool {
                native_id: id,
                name,
                ended: false,
                wire: None,
            });
            return Ok((index, Change::Started(args)));
        }
        let invalid = || invalid("tool event without matching active start");
        let index = index
            .filter(|index| {
                let tool = &self.0[*index];
                !tool.ended && tool.name == name
            })
            .ok_or_else(invalid)?;
        let change = if event.kind == EVENT_TOOL_END {
            let result = native.result.ok_or_else(invalid)?;
            self.0[index].ended = true;
            Change::Ended {
                result,
                failed: native.is_error.unwrap_or_default(),
            }
        } else {
            Change::Progress(native.partial_result.ok_or_else(invalid)?)
        };
        Ok((index, change))
    }

    pub(crate) fn reference(&self, block: &Value) -> Result<&Tool, String> {
        let id = block["id"].as_str().unwrap_or_default();
        let name = block["name"].as_str().unwrap_or_default();
        let tool = self
            .0
            .iter()
            .find(|tool| tool.native_id == id)
            .ok_or_else(|| format!("final message references unknown tool {id:?}"))?;
        if tool.name != name {
            return Err(format!(
                "final message calls tool {id:?} {name:?}, which was started as {:?}",
                tool.name,
            ));
        }
        Ok(tool)
    }

    pub(crate) fn check_references(&self, content: &Value) -> Result<(), String> {
        content
            .as_array()
            .into_iter()
            .flatten()
            .filter(|block| block["type"] == "toolCall")
            .try_for_each(|block| self.reference(block).map(|_| ()))
    }

    pub(crate) fn open(&self) -> impl Iterator<Item = &Tool> {
        self.0.iter().filter(|tool| !tool.ended)
    }
}
