use serde_json::{Map, Value};

const MAX_DEPTH: usize = 64;

type Parsed<T> = Result<T, String>;

pub(crate) fn parse(input: &[u8]) -> Parsed<Value> {
    let Ok(text) = std::str::from_utf8(input) else {
        return Err("line 1, column 1: invalid UTF-8".into());
    };
    let mut parser = Parser { text, pos: 0 };
    while parser.pos < input.len() {
        let byte = input[parser.pos];
        if (byte < 0x20 && !matches!(byte, b'\n' | b'\r' | b'\t')) || byte == 0x7f {
            return parser.refuse("control character");
        }
        if byte == b'\r' && parser.next() != b'\n' {
            return parser.refuse("expected LF after CR");
        }
        parser.pos += 1;
    }
    parser.pos = 0;
    let flow = text.trim_start_matches([' ', '\t', '\r', '\n']);
    if flow.starts_with(['{', '[']) && oxap_validation::duplicate_key(text).is_none() {
        if let Ok(value) = serde_json::from_str::<Value>(text) {
            if too_deep(&value, 0) {
                return parser.refuse("nesting limit exceeded");
            }
            return Ok(value);
        }
    }
    parser.prepare()?;
    if parser.marker("---") {
        parser.end_line_after_marker()?;
    }
    if parser.peek() == 0 {
        return Ok(Value::Null);
    }
    if parser.column() != 0 {
        return parser.refuse("expected an unindented document");
    }
    let value = parser.block(0, 0)?;
    if parser.marker("...") {
        parser.end_line_after_marker()?;
    }
    if parser.peek() != 0 {
        return parser.refuse("unexpected indentation or another document");
    }
    Ok(value)
}

fn too_deep(value: &Value, depth: usize) -> bool {
    depth >= MAX_DEPTH
        || match value {
            Value::Array(items) => items.iter().any(|child| too_deep(child, depth + 1)),
            Value::Object(members) => members.values().any(|child| too_deep(child, depth + 1)),
            _ => false,
        }
}

#[derive(Clone, Copy, PartialEq)]
enum Context {
    Block,
    Flow,
}

struct Key {
    text: String,
    position: usize,
    plain: bool,
}

struct Parser<'a> {
    text: &'a str,
    pos: usize,
}

impl Parser<'_> {
    fn refuse<T>(&self, message: &str) -> Parsed<T> {
        let line = self.text[..self.pos].matches('\n').count() + 1;
        let column = self.column() + 1;
        Err(format!("line {line}, column {column}: {message}"))
    }

    fn column(&self) -> usize {
        self.pos
            - self.text[..self.pos]
                .rfind('\n')
                .map_or(0, |start| start + 1)
    }

    fn at(&self, position: usize) -> u8 {
        self.text.as_bytes().get(position).copied().unwrap_or(0)
    }

    fn peek(&self) -> u8 {
        self.at(self.pos)
    }

    fn next(&self) -> u8 {
        self.at(self.pos + 1)
    }

    fn take(&mut self, byte: u8) -> bool {
        let taken = self.peek() == byte;
        self.pos += usize::from(taken);
        taken
    }

    fn horizontal(&mut self) {
        while matches!(self.peek(), b' ' | b'\t') {
            self.pos += 1;
        }
    }

    fn comment(&mut self) {
        while !line_break(self.peek()) {
            self.pos += 1;
        }
    }

    fn prepare(&mut self) -> Parsed<()> {
        loop {
            while self.take(b' ') {}
            if self.peek() == b'\t' {
                return self.refuse("tabs cannot indent a block");
            }
            if self.peek() == b'#' {
                self.comment();
            }
            self.take(b'\r');
            if !self.take(b'\n') {
                return Ok(());
            }
        }
    }

    fn rest_of_line(&mut self) -> Parsed<()> {
        let previous = self.pos;
        self.horizontal();
        if self.pos != previous && self.peek() == b'#' {
            self.comment();
        }
        if !line_break(self.peek()) {
            return self.refuse("expected end of line");
        }
        self.take(b'\r');
        self.take(b'\n');
        self.prepare()
    }

    fn flow_space(&mut self) {
        loop {
            self.horizontal();
            if self.peek() == b'#' {
                self.comment();
            }
            self.take(b'\r');
            if !self.take(b'\n') {
                return;
            }
        }
    }

    fn marker(&self, text: &str) -> bool {
        self.column() == 0
            && self.text[self.pos..].starts_with(text)
            && separation(self.at(self.pos + text.len()))
    }

    fn end_line_after_marker(&mut self) -> Parsed<()> {
        self.pos += 3;
        self.rest_of_line()
    }

    fn block(&mut self, indent: usize, depth: usize) -> Parsed<Value> {
        if depth >= MAX_DEPTH {
            return self.refuse("nesting limit exceeded");
        }
        if self.marker("---") || self.marker("...") {
            return self.refuse("only one document is allowed");
        }
        if self.sequence_item() {
            return self.block_sequence(indent, depth);
        }
        if self.pair_ahead() {
            return self.block_mapping(indent, depth);
        }
        let value = self.flow_value(Context::Block, depth)?;
        self.rest_of_line()?;
        Ok(value)
    }

    fn sequence_item(&self) -> bool {
        self.peek() == b'-' && separation(self.next())
    }

    fn pair_ahead(&self) -> bool {
        let mut index = self.pos;
        let first = self.at(index);
        if matches!(first, b'{' | b'[') {
            return false;
        }
        if matches!(first, b'"' | b'\'') {
            index += 1;
            while !line_break(self.at(index)) {
                let byte = self.at(index);
                let escaped = match first {
                    b'"' => byte == b'\\' && !line_break(self.at(index + 1)),
                    _ => byte == first && self.at(index + 1) == b'\'',
                };
                if escaped {
                    index += 1;
                } else if byte == first {
                    index += 1;
                    while matches!(self.at(index), b' ' | b'\t') {
                        index += 1;
                    }
                    return self.at(index) == b':' && separation(self.at(index + 1));
                }
                index += 1;
            }
            return false;
        }
        while !line_break(self.at(index)) {
            if self.at(index) == b':' && separation(self.at(index + 1)) {
                return true;
            }
            if self.at(index) == b'#' && (index == self.pos || separation(self.at(index - 1))) {
                return false;
            }
            index += 1;
        }
        false
    }

    fn block_mapping(&mut self, indent: usize, depth: usize) -> Parsed<Value> {
        let mut mapping = Map::new();
        while self.peek() != 0 && self.column() == indent && self.pair_ahead() {
            let name = self.key(Context::Block)?;
            self.colon()?;
            let value = self.block_child(indent, depth + 1, false)?;
            self.put(&mut mapping, name, value)?;
        }
        Ok(Value::Object(mapping))
    }

    fn block_sequence(&mut self, indent: usize, depth: usize) -> Parsed<Value> {
        let mut sequence = Vec::new();
        while self.column() == indent && self.sequence_item() {
            self.pos += 1;
            sequence.push(self.block_child(indent, depth + 1, true)?);
        }
        Ok(Value::Array(sequence))
    }

    fn block_child(&mut self, parent: usize, depth: usize, compact: bool) -> Parsed<Value> {
        self.horizontal();
        if line_break(self.peek()) || self.peek() == b'#' {
            self.comment();
            self.rest_of_line()?;
            if self.peek() == 0 || self.column() <= parent {
                return Ok(Value::Null);
            }
            return self.block(self.column(), depth);
        }
        if compact && (self.sequence_item() || self.pair_ahead()) {
            return self.block(self.column(), depth);
        }
        let value = self.flow_value(Context::Block, depth)?;
        self.rest_of_line()?;
        Ok(value)
    }

    fn flow_value(&mut self, context: Context, depth: usize) -> Parsed<Value> {
        if depth >= MAX_DEPTH {
            return self.refuse("nesting limit exceeded");
        }
        match self.peek() {
            b'{' => self.flow_mapping(depth + 1),
            b'[' => self.flow_sequence(depth + 1),
            b'\'' | b'"' => self.quoted().map(Value::String),
            _ => {
                let start = self.pos;
                let text = self.plain(context, false)?;
                let end = std::mem::replace(&mut self.pos, start);
                let value = self.scalar(&text)?;
                self.pos = end;
                Ok(value)
            }
        }
    }

    fn flow_mapping(&mut self, depth: usize) -> Parsed<Value> {
        self.pos += 1;
        self.flow_space();
        let mut mapping = Map::new();
        while !self.take(b'}') {
            let name = self.key(Context::Flow)?;
            if name.plain && !separation(self.next()) && !matches!(self.next(), b'[' | b'{') {
                return self.refuse("expected separation after a plain mapping key");
            }
            self.colon()?;
            self.flow_space();
            let value = match self.peek() {
                b',' | b'}' => Value::Null,
                _ => self.flow_value(Context::Flow, depth)?,
            };
            self.put(&mut mapping, name, value)?;
            self.flow_space();
            if self.take(b'}') {
                break;
            }
            if !self.take(b',') {
                return self.refuse("expected ',' or '}'");
            }
            self.flow_space();
        }
        Ok(Value::Object(mapping))
    }

    fn flow_sequence(&mut self, depth: usize) -> Parsed<Value> {
        self.pos += 1;
        self.flow_space();
        let mut sequence = Vec::new();
        while !self.take(b']') {
            sequence.push(self.flow_value(Context::Flow, depth)?);
            self.flow_space();
            if self.take(b']') {
                break;
            }
            if !self.take(b',') {
                return self.refuse("expected ',' or ']'");
            }
            self.flow_space();
        }
        Ok(Value::Array(sequence))
    }

    fn key(&mut self, context: Context) -> Parsed<Key> {
        let position = self.pos;
        let plain = !matches!(self.peek(), b'"' | b'\'');
        let text = if plain {
            self.plain(context, true)?
        } else {
            self.quoted()?
        };
        if plain && text == "<<" {
            return self.refuse("merge keys are unsupported");
        }
        if plain && !self.scalar(&text)?.is_string() {
            return self.refuse("mapping keys must be strings");
        }
        self.horizontal();
        Ok(Key {
            text,
            position,
            plain,
        })
    }

    fn colon(&mut self) -> Parsed<()> {
        if self.take(b':') {
            return Ok(());
        }
        self.refuse("expected ':' after mapping key")
    }

    fn put(&mut self, mapping: &mut Map<String, Value>, name: Key, value: Value) -> Parsed<()> {
        if mapping.contains_key(&name.text) {
            self.pos = name.position;
            return self.refuse("duplicate mapping key");
        }
        mapping.insert(name.text, value);
        Ok(())
    }

    fn quoted(&mut self) -> Parsed<String> {
        let delimiter = self.peek();
        let start = self.pos;
        self.pos += 1;
        let mut single = Vec::new();
        while !line_break(self.peek()) {
            let byte = self.peek();
            self.pos += 1;
            if byte == delimiter && delimiter == b'"' {
                return serde_json::from_str(&self.text[start..self.pos])
                    .or_else(|_| self.refuse("invalid double-quoted string"));
            }
            if byte == delimiter && !self.take(b'\'') {
                return String::from_utf8(single).or_else(|_| self.refuse("invalid UTF-8"));
            }
            if delimiter == b'"' && byte == b'\\' && !line_break(self.peek()) {
                self.pos += 1;
            }
            if delimiter == b'\'' {
                single.push(byte);
            }
        }
        self.refuse("unterminated quoted string")
    }

    fn plain(&mut self, context: Context, mapping_key: bool) -> Parsed<String> {
        let start = self.pos;
        if b"&*!|>%@`?{}[],".contains(&self.peek()) {
            return self.refuse("unsupported YAML indicator");
        }
        let flow = context == Context::Flow;
        while !line_break(self.peek()) {
            let byte = self.peek();
            if byte == b'#' && (self.pos == start || separation(self.at(self.pos - 1))) {
                break;
            }
            if flow && matches!(byte, b',' | b']' | b'}') {
                break;
            }
            if flow && matches!(byte, b'[' | b'{') {
                return self.refuse("unexpected flow collection");
            }
            if byte == b':' && separation(self.next()) {
                break;
            }
            if mapping_key && flow && byte == b':' && matches!(self.next(), b'[' | b'{') {
                break;
            }
            self.pos += 1;
        }
        let text = self.text[start..self.pos].trim_end_matches([' ', '\t']);
        if text.is_empty() {
            return self.refuse("expected a scalar");
        }
        self.pos = start + text.len();
        Ok(text.to_owned())
    }

    fn scalar(&self, text: &str) -> Parsed<Value> {
        match text {
            "null" | "Null" | "NULL" | "~" => return Ok(Value::Null),
            "true" | "True" | "TRUE" => return Ok(Value::Bool(true)),
            "false" | "False" | "FALSE" => return Ok(Value::Bool(false)),
            _ => {}
        }
        let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
        if digits.is_empty() || !digits.bytes().all(|digit| digit.is_ascii_digit()) {
            return Ok(Value::String(text.to_owned()));
        }
        match text.parse::<i64>() {
            Ok(value) => Ok(Value::from(value)),
            Err(_) => self.refuse("integer is outside the signed 64-bit range"),
        }
    }
}

fn line_break(byte: u8) -> bool {
    matches!(byte, 0 | b'\n' | b'\r')
}

fn separation(byte: u8) -> bool {
    line_break(byte) || matches!(byte, b' ' | b'\t')
}
