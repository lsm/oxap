use base64::{engine::general_purpose::STANDARD, Engine};
use oxap_adapter::{refuse_unadvertised_controls, Error};
use oxap_protocol::{
    ContentPartType, ImageContent, MessageRole, MessageSubmitRequest, RequestedDeliveryMode,
    FEATURE_TOOL_SELECTION,
};
use serde_json::{json, value::RawValue, Value};

const MAX_ENCODED_IMAGE: usize = 5 << 20;
const MAX_ENCODED_IMAGES: usize = 6 << 20;

pub(crate) fn submission(request: &MessageSubmitRequest) -> Result<Value, Error> {
    refuse_unadvertised_controls(request, &[FEATURE_TOOL_SELECTION])?;
    let [message] = request.messages.as_slice() else {
        return Err(Error::InvalidSubmission);
    };
    if request.session_id.as_str().is_empty()
        || message.role != MessageRole::USER
        || (!request.delivery.is_empty() && request.delivery != RequestedDeliveryMode::AUTO)
    {
        return Err(Error::InvalidSubmission);
    }
    if let Some(text) = message.content.text() {
        return Ok(text.into());
    }
    if message.content.raw().is_some_and(|raw| raw.get() == "null") {
        return Ok("".into());
    }
    let parts = message.content.parts().ok_or(Error::InvalidSubmission)?;
    let (mut texts, mut blocks, mut encoded) = (Vec::new(), Vec::new(), 0);
    for part in parts {
        if part.part_type == ContentPartType::TEXT {
            blocks.push(json!({"text": part.text, "type": "text"}));
            texts.push(part.text);
        } else if part.part_type == ContentPartType::IMAGE {
            let image = part.image.ok_or(Error::InvalidSubmission)?;
            admit_image(&image, &mut encoded).map_err(Error::InvalidSubmissionDetail)?;
            blocks.push(json!({
                "source": {"data": image.data, "media_type": image.media_type, "type": "base64"},
                "type": "image"
            }));
        } else {
            return Err(Error::InvalidSubmission);
        }
    }
    Ok(if texts.len() == blocks.len() {
        texts.join("\n").into()
    } else {
        blocks.into()
    })
}

fn admit_image(image: &ImageContent, total: &mut usize) -> Result<(), &'static str> {
    let refuse = |detail| Err(detail);
    let ImageContent {
        media_type,
        data,
        url,
    } = image;
    if !url.is_empty() || data.is_empty() {
        return refuse("image input requires inline base64 data");
    }
    if !matches!(
        media_type.as_str(),
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    ) {
        return refuse("inline images require PNG, JPEG, GIF or WebP media_type");
    }
    if data.len() > MAX_ENCODED_IMAGE {
        return refuse("an inline image exceeds 5 MiB of base64");
    }
    if data.len() > MAX_ENCODED_IMAGES - *total {
        return refuse("inline images exceed 6 MiB of base64 per submission");
    }
    if STANDARD.decode(data).is_err() {
        return refuse("image input requires valid standard base64");
    }
    *total += data.len();
    Ok(())
}

pub(crate) fn tool_result(result: &RawValue) -> Value {
    let stated = serde_json::from_str(result.get()).unwrap_or_default();
    let text = match &stated {
        Value::String(text) => text,
        _ => result.get(),
    };
    content_result(&stated).unwrap_or_else(|| json!([{"type": "text", "text": text}]))
}

fn content_result(stated: &Value) -> Option<Value> {
    let parts = stated.as_array().filter(|parts| !parts.is_empty())?;
    let mut encoded = 0;
    let blocks = parts.iter().map(|part| {
        let part = part.as_object().filter(|part| part.len() == 2)?;
        match part.get("type")?.as_str()? {
            "text" => Some(json!({"type": "text", "text": part.get("text")?.as_str()?})),
            "image" => {
                let image = result_image(part.get("image")?)?;
                Some(match admit_image(&image, &mut encoded) {
                    Ok(()) => {
                        json!({"type": "image", "data": image.data, "mimeType": image.media_type})
                    }
                    Err(detail) => {
                        json!({"type": "text", "text": format!("[image left out: {detail}]")})
                    }
                })
            }
            _ => None,
        }
    });
    blocks.collect::<Option<Vec<_>>>().map(Value::from)
}

fn result_image(source: &Value) -> Option<ImageContent> {
    let source = source.as_object()?;
    let filled = |key| source.get(key)?.as_str().filter(|text| !text.is_empty());
    let mut image = ImageContent::default();
    if source.len() == 1 {
        image.url = filled("url")?.into();
    } else if source.len() == 2 {
        image.data = filled("data")?.into();
        image.media_type = filled("media_type")?.into();
    } else {
        return None;
    }
    Some(image)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content_of(parts: Value) -> Result<String, Error> {
        let request = serde_json::from_value(json!({
            "session_id": "s1", "delivery": "auto",
            "messages": [{"role": "user", "content": parts}]
        }))
        .unwrap();
        submission(&request).map(|content| content.to_string())
    }

    fn picture(data: &str, media_type: &str) -> Value {
        json!({"type": "image", "image": {"data": data, "media_type": media_type}})
    }

    #[test]
    fn a_submission_with_a_picture_becomes_blocks_in_order_and_one_without_stays_a_string() {
        let text = |text| json!({"type": "text", "text": text});
        assert_eq!(
            content_of(json!([text("a"), text("b")])).unwrap(),
            r#""a\nb""#
        );
        assert_eq!(
            content_of(json!([
                text("what"),
                picture("aGk=", "image/png"),
                text("?")
            ]))
            .unwrap(),
            concat!(
                r#"[{"text":"what","type":"text"},"#,
                r#"{"source":{"data":"aGk=","media_type":"image/png","type":"base64"},"type":"image"},"#,
                r#"{"text":"?","type":"text"}]"#
            )
        );
    }

    #[test]
    fn a_provided_tools_content_parts_become_blocks_and_a_picture_the_cli_cannot_take_a_note() {
        let linked = json!({"type": "image", "image": {"url": "https://example.invalid/a.png"}});
        let extra = json!([{"type": "image", "image": {"data": "aGk=", "media_type": "image/png", "alt": 1}}]);
        let blank = json!([{"type": "image", "image": {"data": "aGk=", "media_type": "image/png", "url": ""}}]);
        let text = |text: &str| json!({"type": "text", "text": text});
        for (result, want) in [
            (
                json!([text("a chart"), picture("aGk=", "image/png")]),
                json!([text("a chart"), {"type": "image", "data": "aGk=", "mimeType": "image/png"}]),
            ),
            (
                json!([linked]),
                json!([text(
                    "[image left out: image input requires inline base64 data]"
                )]),
            ),
            (extra.clone(), json!([text(&extra.to_string())])),
            (blank.clone(), json!([text(&blank.to_string())])),
            (json!([1, 2]), json!([text("[1,2]")])),
            (json!("hi"), json!([text("hi")])),
        ] {
            let raw = serde_json::value::to_raw_value(&result).unwrap();
            assert_eq!(tool_result(&raw), want);
        }
    }

    #[test]
    fn a_submission_refuses_a_picture_linked_of_another_type_not_base64_or_over_the_limits() {
        let large = "A".repeat(4 << 20);
        let linked = json!({"type": "image", "image": {"url": "https://example.invalid/a.png", "media_type": "image/png"}});
        for (parts, says) in [
            (json!([linked]), "inline base64"),
            (json!([picture("aGk=", "image/tiff")]), "media_type"),
            (
                json!([picture("a*k=", "image/png")]),
                "valid standard base64",
            ),
            (json!([picture(&large.repeat(2), "image/png")]), "5 MiB"),
            (
                json!([picture(&large, "image/png"), picture(&large, "image/png")]),
                "6 MiB",
            ),
        ] {
            assert!(
                matches!(content_of(parts), Err(Error::InvalidSubmissionDetail(detail)) if detail.contains(says)),
                "{says}"
            );
        }
    }
}
