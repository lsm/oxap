use crate::{ContentPart, Context, Message, UserContent};

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

pub fn conversation_id(session_id: Option<&str>, context: &Context) -> String {
    if let Some(id) = session_id {
        return id.to_owned();
    }
    let mut hash = FNV_OFFSET;
    let prompt = context.system_prompt.as_deref().unwrap_or_default();
    field(&mut hash, b's', prompt.as_bytes());
    let opening = context.messages.iter().find_map(|message| match message {
        Message::User(user) => Some(user),
        _ => None,
    });
    match opening {
        Some(UserContent::Text(text)) => field(&mut hash, b't', text.as_bytes()),
        Some(UserContent::Parts(parts)) => {
            for part in parts {
                match part {
                    ContentPart::Text(text) => field(&mut hash, b't', text.text.as_bytes()),
                    ContentPart::Image(image) => {
                        field(&mut hash, b'm', image.media_type.as_bytes());
                        field(&mut hash, b'i', image.data.as_bytes());
                    }
                    _ => {}
                }
            }
        }
        None => {}
    }
    format!("oxap-{hash:016x}")
}

fn field(hash: &mut u64, tag: u8, bytes: &[u8]) {
    let length = (bytes.len() as u64).to_le_bytes();
    for &byte in [tag].iter().chain(&length).chain(bytes) {
        *hash = (*hash ^ u64::from(byte)).wrapping_mul(FNV_PRIME);
    }
}
