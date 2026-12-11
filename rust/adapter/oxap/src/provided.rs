use std::collections::HashSet;

use oxap_adapter::{Error, UnsupportedControl, CONTROL_UNSATISFIABLE};
use oxap_protocol::{
    FeatureSupport, ProtocolError, SupportLevel, ToolDefinition, ToolSourceDescriptor,
    FEATURE_TOOLS_PROVIDE,
};
use oxap_provider::{ContentPart, ImagePart, TextPart, Tool, ToolResult};
use serde_json::value::RawValue;
use serde_json::{json, Value};

pub(crate) fn support() -> FeatureSupport {
    FeatureSupport {
        level: SupportLevel::NATIVE,
        reason: "a provided tool joins the loop's tools for the session, and each call to it waits for the opener's resolution".into(),
        ..FeatureSupport::default()
    }
}

fn refused(tool: &str, source: &str, detail: &str) -> Error {
    Error::UnsupportedControl(Box::new(UnsupportedControl {
        feature: FEATURE_TOOLS_PROVIDE.into(),
        reason: CONTROL_UNSATISFIABLE,
        tool: tool.into(),
        source: source.into(),
        detail: detail.into(),
        ..UnsupportedControl::default()
    }))
}

pub(crate) fn admit(
    provided: &[ToolDefinition],
    participant: &str,
    catalog: &[ToolDefinition],
    sources: &[ToolSourceDescriptor],
) -> Result<Vec<ToolDefinition>, Error> {
    let mut taken: HashSet<&str> = catalog.iter().map(|tool| tool.name.as_str()).collect();
    for tool in provided {
        let (name, source) = (tool.name.as_str(), tool.source.as_str());
        let refusal = if name.is_empty() {
            Some("a provided tool needs a name")
        } else if tool.execution_owner.as_str() != participant {
            Some("execution_owner must be the opening participant")
        } else if source.is_empty() {
            Some("a provided tool must name a source in the session catalog")
        } else if !sources.iter().any(|known| known.id == source) {
            return Err(refused(
                name,
                source,
                "this source resolves to nothing in the session catalog",
            ));
        } else if !taken.insert(name) {
            Some("the name already resolves to a catalog entry")
        } else {
            None
        };
        if let Some(detail) = refusal {
            return Err(refused(name, "", detail));
        }
    }
    Ok(provided.to_vec())
}

pub(crate) fn tool(definition: &ToolDefinition) -> Tool {
    let schema = definition.input_schema.as_deref();
    let parameters = schema.and_then(|schema| serde_json::from_str(schema.get()).ok());
    Tool {
        name: definition.name.clone(),
        description: match definition.description.as_str() {
            "" => definition.name.clone(),
            description => description.into(),
        },
        parameters: parameters
            .filter(|value: &Value| !value.is_null())
            .unwrap_or_else(|| json!({"type": "object"})),
    }
}

pub(crate) fn outcome(result: Option<&RawValue>, error: Option<&ProtocolError>) -> ToolResult {
    if let Some(parts) = result.filter(|_| error.is_none()).and_then(content) {
        return ToolResult {
            parts,
            ..ToolResult::default()
        };
    }
    let text = match (error, result) {
        (Some(error), _) if !error.message.is_empty() => error.message.clone(),
        (Some(_), _) => "the tool failed".into(),
        (None, Some(result)) => match serde_json::from_str(result.get()) {
            Ok(Value::String(text)) => text,
            _ => result.get().into(),
        },
        (None, None) => String::new(),
    };
    ToolResult {
        parts: vec![ContentPart::Text(TextPart { text })],
        is_error: error.is_some(),
        ..ToolResult::default()
    }
}

fn content(result: &RawValue) -> Option<Vec<ContentPart>> {
    let parts: Vec<oxap_protocol::ContentPart> = serde_json::from_str(result.get()).ok()?;
    let read = parts
        .into_iter()
        .map(|part| match (part.part_type.as_str(), part.image) {
            ("text", None) => Some(ContentPart::Text(TextPart { text: part.text })),
            ("image", Some(image)) if !image.data.is_empty() => {
                Some(ContentPart::Image(ImagePart {
                    data: image.data,
                    media_type: image.media_type,
                }))
            }
            _ => None,
        });
    read.collect::<Option<Vec<_>>>()
        .filter(|parts| !parts.is_empty())
}
