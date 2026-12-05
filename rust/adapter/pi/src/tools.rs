use std::collections::{btree_map::Entry, BTreeMap};

use serde::Deserialize;
use serde_json::Value;

use crate::native::{decode_strict, Event, EVENT_TOOL_END, EVENT_TOOL_START};

#[derive(Default)]
pub(crate) struct RunTools(BTreeMap<String, Tool>);

struct Tool {
    name: String,
    ended: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ToolEvent {
    tool_call_id: Option<String>,
    tool_name: Option<String>,
    #[serde(rename = "parentToolCallId")]
    _parent_tool_call_id: Option<String>,
    #[serde(rename = "isError")]
    _is_error: Option<bool>,
}

impl RunTools {
    pub(crate) fn observe(&mut self, event: &Event) -> Result<(), (&'static str, String)> {
        let native: ToolEvent =
            decode_strict(&event.raw).map_err(|error| ("pi_invalid_event", error))?;
        let invalid = |message: &str| ("pi_invalid_tool_lifecycle", message.into());
        let id = native.tool_call_id.unwrap_or_default();
        let name = native.tool_name.unwrap_or_default();
        if event.kind == EVENT_TOOL_START {
            if id.is_empty() || name.is_empty() {
                return Err(invalid("invalid tool start"));
            }
            match self.0.entry(id) {
                Entry::Vacant(entry) => {
                    entry.insert(Tool { name, ended: false });
                    Ok(())
                }
                Entry::Occupied(_) => Err(invalid("duplicate tool start")),
            }
        } else {
            let tool = self
                .0
                .get_mut(&id)
                .filter(|tool| !tool.ended && tool.name == name)
                .ok_or_else(|| invalid("tool event without matching active start"))?;
            tool.ended = event.kind == EVENT_TOOL_END;
            Ok(())
        }
    }

    pub(crate) fn check_references(&self, content: &Value) -> Result<(), String> {
        let Some(blocks) = content.as_array() else {
            return Ok(());
        };
        for block in blocks.iter().filter(|block| block["type"] == "toolCall") {
            let id = block["id"].as_str().unwrap_or_default();
            let name = block["name"].as_str().unwrap_or_default();
            let tool = self
                .0
                .get(id)
                .ok_or_else(|| format!("final message references unknown tool {id:?}"))?;
            if tool.name != name {
                return Err(format!(
                    "final message calls tool {id:?} {name:?}, which was started as {:?}",
                    tool.name
                ));
            }
        }
        Ok(())
    }
}
