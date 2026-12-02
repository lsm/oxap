use std::time::Duration;

pub fn retry_delay(text: &str) -> Option<Duration> {
    let text = text.to_ascii_lowercase();
    let reset = after(&text, "reset after").and_then(|rest| {
        let end = rest.find(['.', ',', '\n', '\r']).unwrap_or(rest.len());
        parse_duration(rest[..end].trim_matches(' '))
    });
    let retry_in = || after(&text, "please retry in").and_then(parse_retry_in);
    let field = || {
        let rest = after(&text, "\"retrydelay\"")?;
        let colon = rest.find(':')?;
        parse_retry_in(rest[colon + 1..].trim_start_matches([' ', '\t']))
    };
    reset
        .or_else(retry_in)
        .or_else(field)
        .filter(|millis| *millis > 0)
        .map(|millis| Duration::from_millis(millis.saturating_add(1000)))
}

fn after<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.find(key).map(|at| &text[at + key.len()..])
}

fn leading_number(text: &str) -> Option<(f64, &str)> {
    let mut dot = false;
    let end = text
        .find(|c: char| {
            if c == '.' && !dot {
                dot = true;
                return false;
            }
            !c.is_ascii_digit()
        })
        .unwrap_or(text.len());
    if end == 0 {
        return None;
    }
    Some((text[..end].parse().ok()?, &text[end..]))
}

fn parse_retry_in(text: &str) -> Option<u64> {
    let (value, rest) = leading_number(text.trim_start_matches([' ', '\t', '"']))?;
    if value <= 0.0 {
        return None;
    }
    if rest.starts_with("ms") {
        return Some(value as u64);
    }
    rest.starts_with('s').then_some((value * 1000.0) as u64)
}

fn parse_duration(text: &str) -> Option<u64> {
    let mut total: u64 = 0;
    let mut rest = text;
    loop {
        rest = rest.trim_start_matches([' ', '\t']);
        let Some((value, unit)) = leading_number(rest) else {
            break;
        };
        let (millis, after) = match unit.as_bytes().first() {
            None => break,
            Some(b'm') if unit[1..].starts_with('s') => (1.0, &unit[2..]),
            Some(b'm') => (60_000.0, &unit[1..]),
            Some(b'h') => (3_600_000.0, &unit[1..]),
            Some(b's') => (1000.0, &unit[1..]),
            Some(_) => return None,
        };
        total = total.saturating_add((value * millis) as u64);
        rest = after;
    }
    (total > 0).then_some(total)
}
