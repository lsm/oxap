use serde_json::Value;

pub(crate) fn validate(role: &str, content: &Value) -> Result<(), String> {
    match content {
        Value::Null | Value::String(_) => Ok(()),
        Value::Array(blocks) => blocks
            .iter()
            .try_for_each(|block| validate_block(role, block)),
        _ => Err(format!("invalid {role} message content")),
    }
}

struct BlockShape {
    required: &'static [&'static str],
    text: &'static [&'static str],
    boolean: &'static [&'static str],
    carried: &'static [&'static str],
}

const TEXT: BlockShape = BlockShape {
    required: &["text"],
    text: &["text", "textSignature"],
    boolean: &[],
    carried: &[],
};

const THINKING: BlockShape = BlockShape {
    required: &["thinking"],
    text: &["thinking", "thinkingSignature"],
    boolean: &["redacted"],
    carried: &[],
};

const TOOL_CALL: BlockShape = BlockShape {
    required: &["id", "name", "arguments"],
    text: &[
        "id",
        "name",
        "thoughtSignature",
        "namespace",
        "argumentsError",
    ],
    boolean: &[],
    carried: &["arguments"],
};

const IMAGE: BlockShape = BlockShape {
    required: &["data", "mimeType"],
    text: &["data", "mimeType"],
    boolean: &[],
    carried: &[],
};

fn validate_block(role: &str, block: &Value) -> Result<(), String> {
    let fields = block.as_object().ok_or("content block must be an object")?;
    let kind = fields
        .get("type")
        .and_then(Value::as_str)
        .ok_or("content block requires a type")?;
    let shape = match (role, kind) {
        (_, "text") => &TEXT,
        ("assistant", "thinking") => &THINKING,
        ("assistant", "toolCall") => &TOOL_CALL,
        ("user" | "toolResult", "image") => &IMAGE,
        _ => return Err(format!("invalid {role} content block type {kind:?}")),
    };
    for name in shape.required {
        if !fields.contains_key(*name) {
            return Err(format!("{kind} block requires {name}"));
        }
    }
    for (name, value) in fields {
        if !shape.accepts(name, value) {
            return Err(format!("invalid {kind} block member {name:?}"));
        }
    }
    Ok(())
}

impl BlockShape {
    fn accepts(&self, name: &str, value: &Value) -> bool {
        let names = |fields: &[&str]| fields.iter().any(|field| field.eq_ignore_ascii_case(name));
        if name.eq_ignore_ascii_case("type") || names(self.text) {
            value.is_string() || value.is_null()
        } else if names(self.boolean) {
            value.is_boolean() || value.is_null()
        } else {
            names(self.carried)
        }
    }
}

pub(crate) fn validate_tool_call_shape(block: &Value) -> Result<(), String> {
    if block.is_null() {
        return Ok(());
    }
    let fields = block.as_object().ok_or("tool call must be an object")?;
    if fields
        .iter()
        .all(|(name, value)| TOOL_CALL.accepts(name, value))
    {
        return Ok(());
    }
    Err("invalid tool call member".into())
}
