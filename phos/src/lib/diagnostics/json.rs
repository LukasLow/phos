/// Minimal zero-dependency JSON parser for `rustc --error-format=json` lines.
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Number(f64),
    Str(String),
    Array(Vec<JsonValue>),
    Object(HashMap<String, JsonValue>),
}

impl JsonValue {
    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        match self {
            JsonValue::Object(map) => map.get(key),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            JsonValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match self {
            JsonValue::Number(n) if *n >= 0.0 => Some(*n as u64),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&Vec<JsonValue>> {
        match self {
            JsonValue::Array(a) => Some(a),
            _ => None,
        }
    }
}

pub fn parse_json(input: &str) -> Result<JsonValue, String> {
    let mut p = JsonParser {
        bytes: input.as_bytes(),
        pos: 0,
        strict: false,
    };
    p.parse_value(0)
}

/// Strict, depth-bounded JSON for untrusted standalone documents.
/// The diagnostics parser above retains its existing permissive behavior.
pub fn parse_json_strict(input: &str) -> Result<JsonValue, String> {
    let mut p = JsonParser {
        bytes: input.as_bytes(),
        pos: 0,
        strict: true,
    };
    let value = p.parse_value(0)?;
    p.skip_ws();
    if p.pos != p.bytes.len() {
        return Err("Trailing data after JSON value".into());
    }
    Ok(value)
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
    strict: bool,
}

impl<'a> JsonParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && if self.strict {
                matches!(self.bytes[self.pos], b' ' | b'\t' | b'\r' | b'\n')
            } else {
                self.bytes[self.pos].is_ascii_whitespace()
            }
        {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self, depth: usize) -> Result<JsonValue, String> {
        if self.strict && depth > 32 {
            return Err("JSON nesting too deep".into());
        }
        self.skip_ws();
        match self.peek() {
            Some(b'"') => self.parse_string().map(JsonValue::Str),
            Some(b'{') => self.parse_object(depth + 1),
            Some(b'[') => self.parse_array(depth + 1),
            Some(b't') => {
                self.expect_bytes(b"true")?;
                Ok(JsonValue::Bool(true))
            }
            Some(b'f') => {
                self.expect_bytes(b"false")?;
                Ok(JsonValue::Bool(false))
            }
            Some(b'n') => {
                self.expect_bytes(b"null")?;
                Ok(JsonValue::Null)
            }
            Some(b'-' | b'0'..=b'9') => self.parse_number(),
            other => Err(format!("Unexpected byte in JSON: {other:?}")),
        }
    }

    fn expect_bytes(&mut self, expected: &[u8]) -> Result<(), String> {
        if self.bytes.get(self.pos..self.pos + expected.len()) == Some(expected) {
            self.pos += expected.len();
            Ok(())
        } else {
            Err("Unexpected JSON literal".to_string())
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        if self.peek() != Some(b'"') {
            return Err("Expected '\"'".to_string());
        }
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                self.pos += 1;
                if self.pos >= self.bytes.len() {
                    return Err("Unterminated escape".to_string());
                }
                match self.bytes[self.pos] {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        self.pos += 1;
                        let hex = std::str::from_utf8(
                            self.bytes
                                .get(self.pos..self.pos + 4)
                                .ok_or("Short \\u escape")?,
                        )
                        .map_err(|_| "Bad utf8")?;
                        if self.strict && !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                            return Err("Bad JSON hex".into());
                        }
                        let code = u32::from_str_radix(hex, 16).map_err(|_| "Bad \\u hex")?;
                        if let Some(ch) = char::from_u32(code) {
                            out.push(ch);
                        } else if self.strict {
                            if !(0xd800..=0xdbff).contains(&code)
                                || self.bytes.get(self.pos + 4..self.pos + 6) != Some(b"\\u")
                            {
                                return Err("Invalid JSON surrogate".into());
                            }
                            let low = std::str::from_utf8(
                                self.bytes
                                    .get(self.pos + 6..self.pos + 10)
                                    .ok_or("Short surrogate")?,
                            )
                            .map_err(|_| "Bad utf8")?;
                            if !low.bytes().all(|b| b.is_ascii_hexdigit()) {
                                return Err("Bad surrogate".into());
                            }
                            let low = u32::from_str_radix(low, 16).map_err(|_| "Bad surrogate")?;
                            if !(0xdc00..=0xdfff).contains(&low) {
                                return Err("Invalid JSON surrogate".into());
                            }
                            out.push(
                                char::from_u32(0x10000 + ((code - 0xd800) << 10) + low - 0xdc00)
                                    .ok_or("Invalid surrogate")?,
                            );
                            self.pos += 6;
                        }
                        self.pos += 3;
                    }
                    _ if self.strict => return Err("Invalid JSON escape".into()),
                    other => out.push(other as char),
                }
                self.pos += 1;
            } else {
                if self.strict && b < 0x20 {
                    return Err("Unescaped control character in JSON".into());
                }
                let width = match b {
                    0..=0x7f => 1,
                    0xc2..=0xdf => 2,
                    0xe0..=0xef => 3,
                    0xf0..=0xf4 => 4,
                    _ => return Err("Bad utf8".into()),
                };
                let s = std::str::from_utf8(
                    self.bytes
                        .get(self.pos..self.pos + width)
                        .ok_or("Bad utf8")?,
                )
                .map_err(|_| "Bad utf8")?;
                let c = s.chars().next().unwrap();
                out.push(c);
                self.pos += c.len_utf8();
            }
        }
        Err("Unterminated string".to_string())
    }

    fn parse_number(&mut self) -> Result<JsonValue, String> {
        let start = self.pos;
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9' => self.pos += 1,
                _ => break,
            }
        }
        let s = std::str::from_utf8(&self.bytes[start..self.pos]).map_err(|_| "Bad number")?;
        let n: f64 = s.parse().map_err(|_| "Invalid number")?;
        if self.strict
            && (!n.is_finite()
                || !valid_number(s.as_bytes())
                || (n == 0.0
                    && s.bytes()
                        .take_while(|b| !matches!(b, b'e' | b'E'))
                        .any(|b| matches!(b, b'1'..=b'9'))))
        {
            return Err("Invalid or unrepresentable JSON number".into());
        }
        Ok(JsonValue::Number(n))
    }

    fn parse_array(&mut self, depth: usize) -> Result<JsonValue, String> {
        self.pos += 1; // [
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            items.push(self.parse_value(depth)?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonValue::Array(items));
                }
                _ => return Err("Expected ',' or ']'".to_string()),
            }
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<JsonValue, String> {
        self.pos += 1; // {
        let mut map = HashMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Object(map));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err("Expected ':'".to_string());
            }
            self.pos += 1;
            let val = self.parse_value(depth)?;
            if map.insert(key, val).is_some() && self.strict {
                return Err("Duplicate JSON object key".into());
            }
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonValue::Object(map));
                }
                _ => return Err("Expected ',' or '}'".to_string()),
            }
        }
    }
}

fn valid_number(bytes: &[u8]) -> bool {
    let mut i = usize::from(bytes.first() == Some(&b'-'));
    match bytes.get(i) {
        Some(b'0') => i += 1,
        Some(b'1'..=b'9') => {
            i += 1;
            while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
        }
        _ => return false,
    }
    if bytes.get(i) == Some(&b'.') {
        i += 1;
        let start = i;
        while bytes.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        if i == start {
            return false;
        }
    }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(bytes.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let start = i;
        while bytes.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        if i == start {
            return false;
        }
    }
    i == bytes.len()
}
