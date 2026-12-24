//! Strict TOML subset: sections, strings, bools, ints, floats, string arrays.
//!
//! Deliberately narrower than full TOML. A settings file does not need dotted
//! keys, inline tables, dates, or multiline strings, and rejecting them keeps
//! hand-edits honest. Every error carries a 1-based line number.

use std::collections::BTreeMap;
use std::fmt;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Str(String),
    Bool(bool),
    Int(i64),
    Float(f64),
    StrArray(Vec<String>),
}

impl Value {
    pub fn kind(&self) -> &'static str {
        match self {
            Value::Str(_) => "string",
            Value::Bool(_) => "boolean",
            Value::Int(_) => "integer",
            Value::Float(_) => "float",
            Value::StrArray(_) => "array of strings",
        }
    }
}

/// section path ("" for root) -> key -> (value, line)
pub type Document = BTreeMap<String, BTreeMap<String, (Value, usize)>>;

#[derive(Clone, Debug, PartialEq)]
pub struct TomlError {
    pub line: usize,
    pub message: String,
}

impl fmt::Display for TomlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}
impl std::error::Error for TomlError {}

fn err(line: usize, message: impl Into<String>) -> TomlError {
    TomlError { line, message: message.into() }
}

fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

pub fn parse(src: &str) -> Result<Document, TomlError> {
    let mut doc: Document = BTreeMap::new();
    let mut section = String::new();
    let mut seen_sections: Vec<String> = Vec::new();

    for (i, raw) in src.lines().enumerate() {
        let line_no = i + 1;
        let line = strip_comment(raw).trim().to_string();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            if !line.ends_with(']') || line.starts_with("[[") {
                return Err(err(line_no, format!("malformed section header: {line:?}")));
            }
            let name = line[1..line.len() - 1].trim();
            if name.is_empty() || !name.split('.').all(valid_name) {
                return Err(err(line_no, format!("invalid section name: {name:?}")));
            }
            if seen_sections.iter().any(|s| s == name) {
                return Err(err(line_no, format!("duplicate section [{name}]")));
            }
            seen_sections.push(name.to_string());
            section = name.to_string();
            doc.entry(section.clone()).or_default();
            continue;
        }
        let Some(eq) = line.find('=') else {
            return Err(err(line_no, format!("expected key = value, got: {line:?}")));
        };
        let key = line[..eq].trim();
        if !valid_name(key) {
            return Err(err(line_no, format!("invalid key: {key:?}")));
        }
        let value = parse_value(line[eq + 1..].trim(), line_no)?;
        let table = doc.entry(section.clone()).or_default();
        if table.contains_key(key) {
            let where_ = if section.is_empty() { "root".into() } else { format!("[{section}]") };
            return Err(err(line_no, format!("duplicate key {key:?} in {where_}")));
        }
        table.insert(key.to_string(), (value, line_no));
    }
    Ok(doc)
}

fn strip_comment(line: &str) -> &str {
    let mut in_str = false;
    let mut prev = '\0';
    for (i, c) in line.char_indices() {
        match c {
            '"' if prev != '\\' => in_str = !in_str,
            '#' if !in_str => return &line[..i],
            _ => {}
        }
        prev = c;
    }
    line
}

fn parse_value(s: &str, line: usize) -> Result<Value, TomlError> {
    if s.is_empty() {
        return Err(err(line, "missing value"));
    }
    if let Some(rest) = s.strip_prefix('"') {
        let (text, tail) = parse_string(rest, line)?;
        if !tail.trim().is_empty() {
            return Err(err(line, format!("trailing characters after string: {tail:?}")));
        }
        return Ok(Value::Str(text));
    }
    if s == "true" {
        return Ok(Value::Bool(true));
    }
    if s == "false" {
        return Ok(Value::Bool(false));
    }
    if s.starts_with('[') {
        if !s.ends_with(']') {
            return Err(err(line, "unterminated array"));
        }
        let inner = s[1..s.len() - 1].trim();
        let mut items = Vec::new();
        if !inner.is_empty() {
            let mut rest = inner;
            loop {
                let rest_trim = rest.trim_start();
                let Some(after_quote) = rest_trim.strip_prefix('"') else {
                    return Err(err(line, "only arrays of strings are supported"));
                };
                let (text, tail) = parse_string(after_quote, line)?;
                items.push(text);
                let tail = tail.trim_start();
                if tail.is_empty() {
                    break;
                }
                let Some(next) = tail.strip_prefix(',') else {
                    return Err(err(line, format!("expected ',' in array, got: {tail:?}")));
                };
                rest = next;
                if rest.trim().is_empty() {
                    break; // trailing comma
                }
            }
        }
        return Ok(Value::StrArray(items));
    }
    if let Ok(n) = s.parse::<i64>() {
        return Ok(Value::Int(n));
    }
    if let Ok(x) = s.parse::<f64>() {
        if x.is_finite() {
            return Ok(Value::Float(x));
        }
        return Err(err(line, format!("non-finite number: {s:?}")));
    }
    Err(err(line, format!("unsupported value: {s:?} (strings need double quotes)")))
}

/// Parse a string body starting just after the opening quote.
/// Returns (decoded, remainder after closing quote).
fn parse_string(s: &str, line: usize) -> Result<(String, &str), TomlError> {
    let mut out = String::new();
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Ok((out, &s[i + 1..])),
            '\\' => match chars.next() {
                Some((_, '"')) => out.push('"'),
                Some((_, '\\')) => out.push('\\'),
                Some((_, 'n')) => out.push('\n'),
                Some((_, 't')) => out.push('\t'),
                Some((_, other)) => {
                    return Err(err(line, format!("unsupported escape \\{other}")));
                }
                None => return Err(err(line, "unterminated string")),
            },
            c => out.push(c),
        }
    }
    Err(err(line, "unterminated string"))
}

pub fn escape_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn format_value(v: &Value) -> String {
    match v {
        Value::Str(s) => escape_string(s),
        Value::Bool(b) => b.to_string(),
        Value::Int(n) => n.to_string(),
        Value::Float(x) => {
            let s = format!("{x}");
            if s.contains('.') { s } else { format!("{s}.0") }
        }
        Value::StrArray(items) => {
            let parts: Vec<String> = items.iter().map(|s| escape_string(s)).collect();
            format!("[{}]", parts.join(", "))
        }
    }
}
