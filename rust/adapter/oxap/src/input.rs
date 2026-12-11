use std::collections::HashSet;

use oxap_adapter::{index_input_answers, Error, InteractionResolution};
use oxap_protocol::{InputAnswer, InputQuestion, UserInputRequestedPayload};
use oxap_provider::Tool;
use serde_json::{json, Map, Value};

pub(crate) const TOOL: &str = "request_user_input";

pub(crate) const FEATURE: (&str, &str) = (
    "user_input",
    "request_user_input asks text or choice questions and validates answers before returning them to the tool",
);

pub(crate) struct Prompt {
    pub(crate) title: String,
    pub(crate) questions: Vec<InputQuestion>,
}

pub(crate) fn tool() -> Tool {
    let option = json!({"type": "object", "required": ["id", "label"], "properties": {"id": {"type": "string"}, "label": {"type": "string"}}});
    let kinds = ["text", "single_choice", "multi_choice"];
    let question = json!({"type": "object", "required": ["id", "prompt", "kind"], "properties": {"id": {"type": "string", "minLength": 1}, "prompt": {"type": "string"}, "kind": {"enum": kinds}, "required": {"type": "boolean"}, "options": {"type": "array", "items": option}}});
    Tool {
        name: TOOL.into(),
        description: "Ask the user for information needed to continue.".into(),
        parameters: json!({"type": "object", "required": ["questions"], "properties": {"title": {"type": "string"}, "questions": {"type": "array", "minItems": 1, "items": question}}}),
    }
}

pub(crate) fn offered(metadata: &Map<String, Value>) -> bool {
    let setting = metadata.get("oxap").and_then(|oxap| oxap.get("user_input"));
    setting != Some(&Value::Bool(false))
}

pub(crate) fn prompt(arguments: &str) -> Option<Prompt> {
    let mut asked: Map<String, Value> = serde_json::from_str(arguments).ok()?;
    let title = match asked.remove("title") {
        None => "User input".into(),
        Some(Value::String(title)) if !title.is_empty() => title,
        Some(_) => return None,
    };
    let Some(Value::Array(mut listed)) = asked.remove("questions") else {
        return None;
    };
    for question in &mut listed {
        let fields = question.as_object_mut()?;
        fields.entry("required").or_insert(Value::Bool(true));
        fields.get("required")?.as_bool()?;
    }
    let questions: Vec<InputQuestion> = serde_json::from_value(Value::Array(listed)).ok()?;
    let mut ids = HashSet::new();
    let mut sound = |question: &InputQuestion| {
        let options: HashSet<&str> = question.options.iter().map(|o| o.id.as_str()).collect();
        let choice = question.kind.as_str() != "text";
        !question.id.is_empty()
            && !question.prompt.is_empty()
            && ids.insert(question.id.clone())
            && question.kind.is_known()
            && options.len() == question.options.len()
            && !options.contains("")
            && question.options.iter().all(|o| !o.label.is_empty())
            && choice != options.is_empty()
    };
    let sound = !questions.is_empty() && questions.iter().all(&mut sound);
    sound.then_some(Prompt { title, questions })
}

pub(crate) fn decide(
    asked: &UserInputRequestedPayload,
    resolution: &InteractionResolution,
) -> Result<Vec<InputAnswer>, Error> {
    let answer = match (&resolution.permission, &resolution.input) {
        (None, Some(answer)) => answer,
        _ => return Err(Error::InvalidResolution),
    };
    if resolution.responded_by != asked.responded_by || answer.responded_by != asked.responded_by {
        return Err(Error::WrongResponder);
    }
    if answer.interaction_id != asked.interaction_id
        || answer.requested_by != asked.requested_by
        || answer.session_id != asked.session_id
        || answer.run_id != asked.run_id
        || resolution.run_id != asked.run_id
        || answer.answers.is_empty()
    {
        return Err(Error::InvalidResolution);
    }
    index_input_answers(&asked.questions, &answer.answers)?;
    Ok(answer.answers.clone())
}
