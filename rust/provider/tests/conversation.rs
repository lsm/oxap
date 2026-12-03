use oxap_provider::{
    conversation_id, AssistantContent, ContentPart, Context, ImagePart, Message, StopReason,
    TextPart, UserContent,
};

fn said(texts: &[&str]) -> Context {
    Context {
        messages: texts
            .iter()
            .map(|text| Message::User(UserContent::Text((*text).into())))
            .collect(),
        ..Context::default()
    }
}

fn parts(parts: Vec<ContentPart>) -> Context {
    Context {
        messages: vec![Message::User(UserContent::Parts(parts))],
        ..Context::default()
    }
}

fn text(text: &str) -> ContentPart {
    ContentPart::Text(TextPart { text: text.into() })
}

fn image(data: &str) -> ContentPart {
    ContentPart::Image(ImagePart {
        data: data.into(),
        media_type: "image/png".into(),
    })
}

fn derived(context: &Context) -> String {
    conversation_id(None, context)
}

#[test]
fn a_given_session_id_is_the_conversation_id() {
    assert_eq!(
        conversation_id(Some("ses-tui-1"), &said(&["plan the work"])),
        "ses-tui-1"
    );
}

#[test]
fn later_turns_keep_the_id_their_first_user_message_gave() {
    let first = derived(&said(&["plan the work"]));
    let mut later = said(&["plan the work", "and then do it"]);
    later.messages.insert(
        1,
        Message::Assistant(AssistantContent {
            parts: vec![text("on it")],
            stop_reason: StopReason::Stop,
            api: "openai-responses".into(),
            provider: "openai".into(),
            model: "gpt-5".into(),
        }),
    );
    assert_eq!(derived(&later), first);
    assert_eq!(first, "oxap-9f93398ed2482424");
}

#[test]
fn a_different_opening_gives_a_different_id() {
    let first = derived(&said(&["plan the work"]));
    assert_ne!(derived(&said(&["something else"])), first);
    assert_ne!(
        derived(&parts(vec![text("plan the "), text("work")])),
        first
    );
    assert_ne!(
        derived(&parts(vec![image("aaaa")])),
        derived(&parts(vec![image("bbbb")]))
    );
    let mut prompted = said(&["plan the work"]);
    prompted.system_prompt = Some("be brief".into());
    assert_ne!(derived(&prompted), first);
}
