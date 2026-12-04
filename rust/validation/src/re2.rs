pub use crate::state::name_pattern::Pattern;

pub enum Compiled {
    Regex(Pattern),
    Invalid,
    Unsupported,
}

const UNICODE17_SCRIPTS: [&str; 4] = ["Beria_Erfe", "Sidetic", "Tai_Yo", "Tolong_Siki"];

pub fn compile(pattern: &str) -> Compiled {
    match crate::state::name_pattern::compile(pattern) {
        Ok(Some(_)) if stands_down(pattern) => Compiled::Unsupported,
        Ok(Some(pattern)) => Compiled::Regex(pattern),
        Ok(None) => Compiled::Unsupported,
        Err(()) => Compiled::Invalid,
    }
}

fn stands_down(pattern: &str) -> bool {
    if !pattern.is_ascii() {
        return true;
    }
    let bytes = pattern.as_bytes();
    let mut at = 0;
    let mut class: Option<usize> = None;
    while at < bytes.len() {
        let c = bytes[at];
        at += 1;
        let rest = &bytes[at..];
        let down = match (c, class) {
            (b']', Some(first)) if at - 1 > first => {
                class = None;
                false
            }
            (b'[', Some(_)) => rest.starts_with(b":") && pattern[at..].contains(":]"),
            (b'\\', _) => escape_stands_down(pattern, &mut at, class.is_some()),
            (_, Some(_)) => false,
            (b'[', None) => {
                at += usize::from(rest.first() == Some(&b'^'));
                class = Some(at);
                false
            }
            (b'(', None) => {
                rest.starts_with(b"?")
                    && !(rest.starts_with(b"?:")
                        || rest.starts_with(b"?P<")
                        || rest.starts_with(b"?<"))
            }
            (b'^' | b'$', None) => match rest {
                [b'*' | b'+' | b'?', ..] => true,
                [b'{', digit, ..] => digit.is_ascii_digit(),
                _ => false,
            },
            _ => false,
        };
        if down {
            return true;
        }
    }
    false
}

fn escape_stands_down(pattern: &str, at: &mut usize, in_class: bool) -> bool {
    let bytes = pattern.as_bytes();
    let Some(&kind) = bytes.get(*at) else {
        return false;
    };
    *at += 1;
    match kind {
        b'b' | b'B' | b'A' | b'z' | b'Q' => true,
        b'p' | b'P' => {
            let Some((name, _)) = pattern[*at..]
                .strip_prefix('{')
                .and_then(|rest| rest.split_once('}'))
            else {
                return true;
            };
            *at += name.len() + 2;
            in_class || !UNICODE17_SCRIPTS.contains(&name.strip_prefix('^').unwrap_or(name))
        }
        b'x' => {
            let digits = match pattern[*at..].strip_prefix('{') {
                Some(rest) => {
                    let digits = rest.split_once('}').map_or(rest, |(digits, _)| digits);
                    *at += digits.len() + 2;
                    digits
                }
                None => {
                    let end = (*at + 2).min(pattern.len());
                    let digits = &pattern[*at..end];
                    *at = end;
                    digits
                }
            };
            !u32::from_str_radix(digits, 16).is_ok_and(|value| value < 0x80)
        }
        b'0'..=b'7' => {
            let mut value = u32::from(kind - b'0');
            let mut taken = 1;
            while taken < 3 && matches!(bytes.get(*at), Some(b'0'..=b'7')) {
                value = value * 8 + u32::from(bytes[*at] - b'0');
                *at += 1;
                taken += 1;
            }
            value >= 0x80
        }
        _ => false,
    }
}
