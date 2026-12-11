use oxap_protocol::{
    ContentPart as WirePart, ContentPartType, ImageContent, Message as WireMessage, MessageContent,
    MessageRole,
};
use oxap_provider::{ContentPart, ImagePart, Message, ToolResult, UserContent};
use serde_json::value::{to_raw_value, RawValue};

pub(crate) fn wire(message: &Message) -> WireMessage {
    let (role, parts) = match message {
        Message::User(UserContent::Text(text)) => (MessageRole::USER, vec![text_part(text)]),
        Message::User(UserContent::Parts(parts)) => {
            (MessageRole::USER, parts.iter().map(part).collect())
        }
        Message::Assistant(reply) => (
            MessageRole::ASSISTANT,
            reply.parts.iter().map(part).collect(),
        ),
        Message::ToolResult(result) => (MessageRole::TOOL, vec![tool_result(result)]),
    };
    let content = match parts.is_empty() {
        true => MessageContent::from_text(""),
        false => MessageContent::from_parts(&parts),
    };
    WireMessage {
        role,
        content,
        ..WireMessage::default()
    }
}

pub(crate) fn summary_of(text: &str) -> &str {
    let Some((_, body)) = text.split_once("<summary>\n") else {
        return text;
    };
    body.rsplit_once("\n</summary>")
        .map_or(body, |(summary, _)| summary)
}

fn text_part(text: &str) -> WirePart {
    WirePart {
        part_type: ContentPartType::TEXT,
        text: text.into(),
        ..WirePart::default()
    }
}

fn image_part(image: &ImagePart) -> WirePart {
    let image = ImageContent {
        data: image.data.clone(),
        media_type: image.media_type.clone(),
        ..ImageContent::default()
    };
    WirePart {
        part_type: ContentPartType::IMAGE,
        image: Some(image),
        ..WirePart::default()
    }
}

fn or_unknown(value: &str) -> &str {
    if value.is_empty() {
        "unknown"
    } else {
        value
    }
}

fn part(part: &ContentPart) -> WirePart {
    match part {
        ContentPart::Text(text) => text_part(&text.text),
        ContentPart::Image(image) => image_part(image),
        ContentPart::Thinking(thinking) => WirePart {
            part_type: ContentPartType::REASONING,
            reasoning: thinking.thinking.clone(),
            ..WirePart::default()
        },
        ContentPart::ToolCall(call) => {
            let arguments = RawValue::from_string(call.arguments.clone()).ok();
            WirePart {
                part_type: ContentPartType::TOOL_CALL,
                tool_call_id: Some(or_unknown(&call.id).into()),
                name: or_unknown(&call.name).into(),
                arguments_json: arguments.or_else(|| to_raw_value(&call.arguments).ok()),
                ..WirePart::default()
            }
        }
    }
}

fn tool_result(result: &ToolResult) -> WirePart {
    let images = result
        .parts
        .iter()
        .any(|part| matches!(part, ContentPart::Image(_)));
    let value = match images {
        true => to_raw_value(&result.parts.iter().map(part).collect::<Vec<_>>()),
        false => {
            let text = result.parts.iter().filter_map(|part| match part {
                ContentPart::Text(text) => Some(text.text.as_str()),
                _ => None,
            });
            to_raw_value(&text.collect::<String>())
        }
    };
    WirePart {
        part_type: ContentPartType::TOOL_RESULT,
        tool_call_id: Some(or_unknown(&result.tool_call_id).into()),
        result: value.ok(),
        is_error: result.is_error.then_some(true),
        ..WirePart::default()
    }
}
