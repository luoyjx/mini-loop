//! A JSON value that survives a round trip, and the exact text Python writes for it.
//!
//! The database, the action journal and the event stream are shared with the Python
//! runtime, and one hash is taken over JSON text. So objects keep the order of their
//! keys, integers keep all their digits, and [`Style`] reproduces `json.dumps`.
//!
//! Three inputs that Python accepts are refused with an error of their own (see
//! [`JsonErrorKind::is_refused`]): `NaN` and the infinities, an unpaired surrogate, and
//! nesting or numbers beyond the limits below. A Rust string cannot hold the second.

use std::collections::HashMap;
use std::fmt;

/// Deepest nesting that is read. Deeper input is refused, not truncated.
pub const MAX_DEPTH: usize = 512;
/// Most digits of an integer that are read; CPython has the same limit.
pub const MAX_INT_DIGITS: usize = 4300;

/// Any JSON value.
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    /// `null`
    Null,
    /// `true` or `false`
    Bool(bool),
    /// A number written without fraction or exponent.
    Int(Int),
    /// Any other number. Never infinite and never NaN when it was parsed.
    Float(f64),
    /// A string.
    Str(String),
    /// An array.
    Array(Vec<Json>),
    /// An object, in the order its keys were first written.
    Object(Object),
}

/// An integer of any size.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Int(Repr);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Repr {
    Small(i64),
    /// Decimal digits, with a sign if negative. Only used outside the range of `i64`,
    /// so that equal numbers have equal representations.
    Big(Box<str>),
}

impl Int {
    /// Reads JSON integer syntax: an optional minus sign and digits.
    fn from_digits(digits: &str) -> Int {
        match digits.parse::<i64>() {
            Ok(small) => Int(Repr::Small(small)),
            Err(_) => Int(Repr::Big(digits.into())),
        }
    }

    /// The value, if it fits.
    pub fn as_i64(&self) -> Option<i64> {
        match &self.0 {
            Repr::Small(value) => Some(*value),
            Repr::Big(_) => None,
        }
    }

    /// The value, if it fits and is not negative.
    pub fn as_u64(&self) -> Option<u64> {
        match &self.0 {
            Repr::Small(value) => u64::try_from(*value).ok(),
            Repr::Big(digits) => digits.parse().ok(),
        }
    }

    /// The nearest floating point number.
    pub fn as_f64(&self) -> f64 {
        match &self.0 {
            // Every i64 has a nearest f64.
            Repr::Small(value) => *value as f64,
            Repr::Big(digits) => digits.parse().unwrap_or(f64::MAX),
        }
    }
}

impl fmt::Display for Int {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Repr::Small(value) => write!(f, "{value}"),
            Repr::Big(digits) => f.write_str(digits),
        }
    }
}

impl From<i64> for Int {
    fn from(value: i64) -> Int {
        Int(Repr::Small(value))
    }
}

/// A JSON object. Iterates in the order in which the keys were first inserted.
#[derive(Clone, Debug, Default)]
pub struct Object {
    entries: Vec<(String, Json)>,
}

impl Object {
    /// An object without entries.
    pub fn new() -> Object {
        Object::default()
    }

    /// The value of `key`.
    pub fn get(&self, key: &str) -> Option<&Json> {
        self.entries
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    }

    /// The value of `key`, to change it.
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Json> {
        self.entries
            .iter_mut()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    }

    /// The value of `key` if it is a string.
    pub fn str(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(Json::as_str)
    }

    /// Whether there is a value for `key`, `null` included.
    pub fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// Sets `key`. A key that exists keeps its place, as in a Python dict.
    pub fn insert(&mut self, key: impl Into<String>, value: impl Into<Json>) -> Option<Json> {
        let (key, value) = (key.into(), value.into());
        match self.get_mut(&key) {
            Some(old) => Some(std::mem::replace(old, value)),
            None => {
                self.entries.push((key, value));
                None
            }
        }
    }

    /// Removes `key` and closes the gap.
    pub fn remove(&mut self, key: &str) -> Option<Json> {
        let at = self.entries.iter().position(|(name, _)| name == key)?;
        Some(self.entries.remove(at).1)
    }

    /// The entries in order.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (&str, &Json)> {
        self.entries
            .iter()
            .map(|(key, value)| (key.as_str(), value))
    }

    /// The number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether there are no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The text of this object.
    pub fn write(&self, style: Style) -> String {
        let mut out = String::new();
        write_object(self, style, 0, &mut out);
        out
    }
}

/// Like a Python dict, two objects are equal whatever the order of their keys.
impl PartialEq for Object {
    fn eq(&self, other: &Object) -> bool {
        if self.len() != other.len() {
            return false;
        }
        if self
            .entries
            .iter()
            .zip(&other.entries)
            .all(|(a, b)| a.0 == b.0)
        {
            return self
                .entries
                .iter()
                .zip(&other.entries)
                .all(|(a, b)| a.1 == b.1);
        }
        let theirs: HashMap<&str, &Json> = other.iter().collect();
        self.iter()
            .all(|(key, value)| theirs.get(key) == Some(&value))
    }
}

impl<K: Into<String>, V: Into<Json>> FromIterator<(K, V)> for Object {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(entries: I) -> Object {
        let mut builder = ObjectBuilder::default();
        for (key, value) in entries {
            builder.insert(key.into(), value.into());
        }
        builder.object
    }
}

impl IntoIterator for Object {
    type Item = (String, Json);
    type IntoIter = std::vec::IntoIter<(String, Json)>;
    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

/// Builds an [`Object`](crate::json::Object): `object! {"type" => "text", "text" => answer}`.
#[macro_export]
macro_rules! object {
    () => { $crate::json::Object::new() };
    ($($key:expr => $value:expr),+ $(,)?) => {{
        let mut object = $crate::json::Object::new();
        $( object.insert($key, $value); )+
        object
    }};
}

/// Finds a repeated key without comparing it to every earlier one: the text may come
/// from a model or a client, and a quadratic scan would let it stall the process.
#[derive(Default)]
struct ObjectBuilder {
    object: Object,
    index: HashMap<String, usize>,
}

impl ObjectBuilder {
    const SCANNED: usize = 16;

    fn insert(&mut self, key: String, value: Json) {
        if self.object.len() < Self::SCANNED {
            self.object.insert(key, value);
            return;
        }
        if self.index.is_empty() {
            let keys = self.object.entries.iter().enumerate();
            self.index = keys.map(|(at, (key, _))| (key.clone(), at)).collect();
        }
        if let Some(&at) = self.index.get(&key) {
            self.object.entries[at].1 = value;
        } else {
            self.index.insert(key.clone(), self.object.len());
            self.object.entries.push((key, value));
        }
    }
}

impl Json {
    /// Reads one JSON value from `text`, which must hold nothing else.
    pub fn parse(text: &str) -> Result<Json, JsonError> {
        let mut parser = Parser {
            text,
            bytes: text.as_bytes(),
            at: 0,
        };
        parser.space();
        let value = parser.value(0)?;
        parser.space();
        match parser.at == text.len() {
            true => Ok(value),
            false => Err(parser.error(JsonErrorKind::Syntax("extra data"))),
        }
    }

    /// Reads one JSON value from UTF-8 bytes.
    pub fn parse_bytes(bytes: &[u8]) -> Result<Json, JsonError> {
        let text = std::str::from_utf8(bytes).map_err(|error| JsonError {
            kind: JsonErrorKind::Utf8,
            offset: error.valid_up_to(),
        })?;
        Json::parse(text)
    }

    /// The text of this value.
    pub fn write(&self, style: Style) -> String {
        let mut out = String::new();
        self.write_to(style, &mut out);
        out
    }

    /// Appends the text of this value to `out`.
    pub fn write_to(&self, style: Style, out: &mut String) {
        write_value(self, style, 0, out);
    }

    /// A number, or `null` for a value that JSON cannot write.
    pub fn float(value: f64) -> Json {
        if value.is_finite() {
            Json::Float(value)
        } else {
            Json::Null
        }
    }

    /// The string, if this is one.
    pub fn as_str(&self) -> Option<&str> {
        if let Json::Str(value) = self {
            Some(value)
        } else {
            None
        }
    }

    /// The truth value, if this is one. Numbers are not.
    pub fn as_bool(&self) -> Option<bool> {
        if let Json::Bool(value) = self {
            Some(*value)
        } else {
            None
        }
    }

    /// The integer, if this is one that fits. `1.0` is not.
    pub fn as_i64(&self) -> Option<i64> {
        if let Json::Int(value) = self {
            value.as_i64()
        } else {
            None
        }
    }

    /// The integer, if this is one that fits and is not negative.
    pub fn as_u64(&self) -> Option<u64> {
        if let Json::Int(value) = self {
            value.as_u64()
        } else {
            None
        }
    }

    /// The number, whichever way it was written.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Int(value) => Some(value.as_f64()),
            Json::Float(value) => Some(*value),
            _ => None,
        }
    }

    /// The elements, if this is an array.
    pub fn as_array(&self) -> Option<&[Json]> {
        if let Json::Array(items) = self {
            Some(items)
        } else {
            None
        }
    }

    /// The object, if this is one.
    pub fn as_object(&self) -> Option<&Object> {
        if let Json::Object(object) = self {
            Some(object)
        } else {
            None
        }
    }

    /// The value of `key`, if this is an object that has it.
    pub fn get(&self, key: &str) -> Option<&Json> {
        self.as_object().and_then(|object| object.get(key))
    }

    /// Whether this is `null`.
    pub fn is_null(&self) -> bool {
        matches!(self, Json::Null)
    }
}

macro_rules! from {
    ($($source:ty => |$value:ident| $result:expr),+ $(,)?) => {$(
        impl From<$source> for Json {
            fn from($value: $source) -> Json { $result }
        }
    )+};
}

from! {
    bool => |value| Json::Bool(value),
    i32 => |value| Json::Int(Int::from(i64::from(value))),
    u32 => |value| Json::Int(Int::from(i64::from(value))),
    i64 => |value| Json::Int(Int::from(value)),
    u64 => |value| Json::Int(match i64::try_from(value) {
        Ok(small) => Int::from(small),
        Err(_) => Int(Repr::Big(value.to_string().into())),
    }),
    // A usize is at most 64 bits wide on every platform Rust supports.
    usize => |value| Json::from(value as u64),
    f64 => |value| Json::float(value),
    &str => |value| Json::Str(value.to_owned()),
    String => |value| Json::Str(value),
    &String => |value| Json::Str(value.clone()),
    Vec<Json> => |value| Json::Array(value),
    Object => |value| Json::Object(value),
}

impl From<&Json> for Json {
    fn from(value: &Json) -> Json {
        value.clone()
    }
}

impl<T: Into<Json>> From<Option<T>> for Json {
    fn from(value: Option<T>) -> Json {
        value.map_or(Json::Null, Into::into)
    }
}

impl<T: Into<Json>> FromIterator<T> for Json {
    fn from_iter<I: IntoIterator<Item = T>>(items: I) -> Json {
        Json::Array(items.into_iter().map(Into::into).collect())
    }
}

/// Why a text was not read as JSON.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JsonError {
    /// What is wrong.
    pub kind: JsonErrorKind,
    /// The byte at which it is wrong.
    pub offset: usize,
}

/// What is wrong with a text that was not read as JSON.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsonErrorKind {
    /// Not JSON.
    Syntax(&'static str),
    /// The text ends inside a value.
    UnexpectedEnd,
    /// The bytes are not UTF-8.
    Utf8,
    /// `NaN`, an infinity, or a number too large for a double.
    NonFinite,
    /// A `\ud800` escape without its other half.
    LoneSurrogate,
    /// More than [`MAX_DEPTH`] arrays and objects inside each other.
    TooDeep,
    /// More than [`MAX_INT_DIGITS`] digits.
    IntTooLong,
}

impl JsonErrorKind {
    /// Whether Python would have read this text, but this program does not by decision.
    pub fn is_refused(self) -> bool {
        matches!(
            self,
            JsonErrorKind::NonFinite | JsonErrorKind::LoneSurrogate | JsonErrorKind::TooDeep
        )
    }
}

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self.kind {
            JsonErrorKind::Syntax(text) => text,
            JsonErrorKind::UnexpectedEnd => "unexpected end",
            JsonErrorKind::Utf8 => "invalid UTF-8",
            JsonErrorKind::NonFinite => "a number that is not finite",
            JsonErrorKind::LoneSurrogate => "an unpaired surrogate",
            JsonErrorKind::TooDeep => "nested too deeply",
            JsonErrorKind::IntTooLong => "an integer with too many digits",
        };
        write!(f, "invalid JSON at byte {}: {text}", self.offset)
    }
}

impl std::error::Error for JsonError {}

struct Parser<'a> {
    text: &'a str,
    bytes: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn error(&self, kind: JsonErrorKind) -> JsonError {
        JsonError {
            kind,
            offset: self.at,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn literal(&mut self, word: &str, value: Json) -> Result<Json, JsonError> {
        if self.bytes[self.at..].starts_with(word.as_bytes()) {
            self.at += word.len();
            return Ok(value);
        }
        Err(self.error(JsonErrorKind::Syntax("expected a value")))
    }

    /// Reads a value that lies inside `depth` arrays and objects.
    fn value(&mut self, depth: usize) -> Result<Json, JsonError> {
        match self.peek() {
            None => Err(self.error(JsonErrorKind::UnexpectedEnd)),
            Some(b'n') => self.literal("null", Json::Null),
            Some(b't') => self.literal("true", Json::Bool(true)),
            Some(b'f') => self.literal("false", Json::Bool(false)),
            Some(b'"') => self.string().map(Json::Str),
            Some(b'[' | b'{') if depth == MAX_DEPTH => Err(self.error(JsonErrorKind::TooDeep)),
            Some(b'[') => self.array(depth),
            Some(b'{') => self.object(depth),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(b'N' | b'I') if self.non_finite() => Err(self.error(JsonErrorKind::NonFinite)),
            Some(_) => Err(self.error(JsonErrorKind::Syntax("expected a value"))),
        }
    }

    fn non_finite(&self) -> bool {
        ["NaN", "Infinity", "-Infinity"]
            .iter()
            .any(|word| self.bytes[self.at..].starts_with(word.as_bytes()))
    }

    fn array(&mut self, depth: usize) -> Result<Json, JsonError> {
        self.at += 1;
        let mut items = Vec::new();
        self.space();
        if self.peek() == Some(b']') {
            self.at += 1;
            return Ok(Json::Array(items));
        }
        loop {
            self.space();
            items.push(self.value(depth + 1)?);
            self.space();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b']') => {
                    self.at += 1;
                    return Ok(Json::Array(items));
                }
                None => return Err(self.error(JsonErrorKind::UnexpectedEnd)),
                Some(_) => return Err(self.error(JsonErrorKind::Syntax("expected ',' or ']'"))),
            }
        }
    }

    fn object(&mut self, depth: usize) -> Result<Json, JsonError> {
        self.at += 1;
        let mut builder = ObjectBuilder::default();
        self.space();
        if self.peek() == Some(b'}') {
            self.at += 1;
            return Ok(Json::Object(builder.object));
        }
        loop {
            self.space();
            let key = match self.peek() {
                Some(b'"') => self.string()?,
                None => return Err(self.error(JsonErrorKind::UnexpectedEnd)),
                Some(_) => return Err(self.error(JsonErrorKind::Syntax("expected a key"))),
            };
            self.space();
            match self.peek() {
                Some(b':') => self.at += 1,
                None => return Err(self.error(JsonErrorKind::UnexpectedEnd)),
                Some(_) => return Err(self.error(JsonErrorKind::Syntax("expected ':'"))),
            }
            self.space();
            let value = self.value(depth + 1)?;
            builder.insert(key, value);
            self.space();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b'}') => {
                    self.at += 1;
                    return Ok(Json::Object(builder.object));
                }
                None => return Err(self.error(JsonErrorKind::UnexpectedEnd)),
                Some(_) => return Err(self.error(JsonErrorKind::Syntax("expected ',' or '}'"))),
            }
        }
    }

    fn digits(&mut self) -> usize {
        let start = self.at;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.at += 1;
        }
        self.at - start
    }

    fn number(&mut self) -> Result<Json, JsonError> {
        let start = self.at;
        if self.peek() == Some(b'-') {
            if self.non_finite() {
                return Err(self.error(JsonErrorKind::NonFinite));
            }
            self.at += 1;
        }
        let zero = self.peek() == Some(b'0');
        let whole = self.digits();
        if whole == 0 || (zero && whole > 1) {
            return Err(self.error(JsonErrorKind::Syntax("expected a number")));
        }
        let mut float = false;
        if self.peek() == Some(b'.') {
            self.at += 1;
            float = true;
            if self.digits() == 0 {
                return Err(self.error(JsonErrorKind::Syntax("expected a digit")));
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.at += 1;
            float = true;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.at += 1;
            }
            if self.digits() == 0 {
                return Err(self.error(JsonErrorKind::Syntax("expected a digit")));
            }
        }
        let text = &self.text[start..self.at];
        if !float {
            if whole > MAX_INT_DIGITS {
                return Err(JsonError {
                    kind: JsonErrorKind::IntTooLong,
                    offset: start,
                });
            }
            return Ok(Json::Int(Int::from_digits(text)));
        }
        match text.parse::<f64>() {
            Ok(value) if value.is_finite() => Ok(Json::Float(value)),
            _ => Err(JsonError {
                kind: JsonErrorKind::NonFinite,
                offset: start,
            }),
        }
    }

    fn string(&mut self) -> Result<String, JsonError> {
        self.at += 1;
        let mut out = String::new();
        loop {
            let start = self.at;
            while !matches!(self.peek(), None | Some(b'"' | b'\\' | 0..=0x1f)) {
                self.at += 1;
            }
            // Only ASCII bytes stop the scan, so both ends are character boundaries.
            out.push_str(&self.text[start..self.at]);
            match self.peek() {
                None => return Err(self.error(JsonErrorKind::UnexpectedEnd)),
                Some(b'"') => {
                    self.at += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.at += 1;
                    self.escape(&mut out)?;
                }
                Some(_) => {
                    return Err(
                        self.error(JsonErrorKind::Syntax("a control character in a string"))
                    );
                }
            }
        }
    }

    fn escape(&mut self, out: &mut String) -> Result<(), JsonError> {
        let plain = match self.peek() {
            None => return Err(self.error(JsonErrorKind::UnexpectedEnd)),
            Some(b'"') => '"',
            Some(b'\\') => '\\',
            Some(b'/') => '/',
            Some(b'b') => '\u{8}',
            Some(b'f') => '\u{c}',
            Some(b'n') => '\n',
            Some(b'r') => '\r',
            Some(b't') => '\t',
            Some(b'u') => return self.unicode_escape(out),
            Some(_) => return Err(self.error(JsonErrorKind::Syntax("an unknown escape"))),
        };
        self.at += 1;
        out.push(plain);
        Ok(())
    }

    /// Reads from the `u` of an escape; a pair of surrogates is one character.
    fn unicode_escape(&mut self, out: &mut String) -> Result<(), JsonError> {
        let start = self.at - 1;
        let first = self.hex()?;
        let lone = JsonError {
            kind: JsonErrorKind::LoneSurrogate,
            offset: start,
        };
        let code = match first {
            0xd800..=0xdbff => {
                if !self.bytes[self.at..].starts_with(b"\\u") {
                    return Err(lone);
                }
                self.at += 1;
                match self.hex()? {
                    second @ 0xdc00..=0xdfff => {
                        0x10000 + ((first - 0xd800) << 10) + (second - 0xdc00)
                    }
                    _ => return Err(lone),
                }
            }
            other => other,
        };
        out.push(char::from_u32(code).ok_or(lone)?);
        Ok(())
    }

    fn hex(&mut self) -> Result<u32, JsonError> {
        let digits = self
            .bytes
            .get(self.at + 1..self.at + 5)
            .ok_or(self.error(JsonErrorKind::UnexpectedEnd))?;
        let mut code = 0;
        for digit in digits {
            let digit = char::from(*digit).to_digit(16);
            code = code * 16
                + digit.ok_or(self.error(JsonErrorKind::Syntax("expected four hex digits")))?;
        }
        self.at += 5;
        Ok(code)
    }
}

/// How a value is written; each constant is one way in which Python calls `json.dumps`.
#[derive(Clone, Copy, Debug)]
pub struct Style {
    item: &'static str,
    key: &'static str,
    ascii: bool,
    sorted: bool,
    /// Whether every item has a line of its own.
    lines: bool,
}

impl Style {
    /// `json.dumps(value)`
    pub const PYTHON: Style = Style {
        item: ", ",
        key: ": ",
        ascii: true,
        sorted: false,
        lines: false,
    };
    /// `json.dumps(value, ensure_ascii=False)`
    pub const UNICODE: Style = Style {
        ascii: false,
        ..Style::PYTHON
    };
    /// `json.dumps(value, ensure_ascii=False, separators=(",", ":"))`
    pub const COMPACT: Style = Style {
        item: ",",
        key: ":",
        ..Style::UNICODE
    };
    /// `json.dumps(value, ensure_ascii=False, indent=2)`
    pub const PRETTY: Style = Style {
        item: ",",
        lines: true,
        ..Style::UNICODE
    };
    /// `json.dumps(value, ensure_ascii=False, separators=(",", ":"), sort_keys=True)`
    pub const CANONICAL: Style = Style::COMPACT.sorted();

    /// The same with `sort_keys=True`.
    pub const fn sorted(self) -> Style {
        Style {
            sorted: true,
            ..self
        }
    }

    /// The same with `ensure_ascii=True`.
    pub const fn ascii(self) -> Style {
        Style {
            ascii: true,
            ..self
        }
    }
}

fn write_value(value: &Json, style: Style, depth: usize, out: &mut String) {
    match value {
        Json::Null => out.push_str("null"),
        Json::Bool(true) => out.push_str("true"),
        Json::Bool(false) => out.push_str("false"),
        Json::Int(value) => out.push_str(&value.to_string()),
        Json::Float(value) => out.push_str(&float_text(*value)),
        Json::Str(value) => write_string(value, style, out),
        Json::Object(object) => write_object(object, style, depth, out),
        Json::Array(items) => {
            write_items(['[', ']'], items.iter(), style, depth, out, |item, out| {
                write_value(item, style, depth + 1, out);
            })
        }
    }
}

fn write_object(object: &Object, style: Style, depth: usize, out: &mut String) {
    let mut entries: Vec<&(String, Json)> = object.entries.iter().collect();
    if style.sorted {
        // UTF-8 sorts like the code points that Python compares.
        entries.sort_by(|a, b| a.0.cmp(&b.0));
    }
    write_items(
        ['{', '}'],
        entries.into_iter(),
        style,
        depth,
        out,
        |(key, value), out| {
            write_string(key, style, out);
            out.push_str(style.key);
            write_value(value, style, depth + 1, out);
        },
    );
}

fn write_items<T>(
    [open, close]: [char; 2],
    items: impl ExactSizeIterator<Item = T>,
    style: Style,
    depth: usize,
    out: &mut String,
    write: impl Fn(T, &mut String),
) {
    let line = |depth: usize, out: &mut String| {
        if style.lines {
            out.push('\n');
            out.extend(std::iter::repeat_n("  ", depth));
        }
    };
    let is_empty = items.len() == 0;
    out.push(open);
    for (at, item) in items.enumerate() {
        if at > 0 {
            out.push_str(style.item);
        }
        line(depth + 1, out);
        write(item, out);
    }
    if !is_empty {
        line(depth, out);
    }
    out.push(close);
}

fn write_string(text: &str, style: Style, out: &mut String) {
    out.reserve(text.len() + 2);
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\0'..='\u{1f}' => push_unicode_escapes(character, out),
            '\u{7f}'.. if style.ascii => push_unicode_escapes(character, out),
            _ => out.push(character),
        }
    }
    out.push('"');
}

fn push_unicode_escapes(character: char, out: &mut String) {
    for unit in character.encode_utf16(&mut [0; 2]) {
        out.push_str(&format!("\\u{unit:04x}"));
    }
}

/// The text of a float as Python's `repr` writes it: the shortest digits that read back
/// as the same number, with an exponent below `1e-04` and from `1e+16` on.
pub fn float_text(value: f64) -> String {
    if !value.is_finite() {
        return "null".to_owned();
    }
    // Rust finds the same number of digits, but where two such decimals are equally near
    // it takes the upper one and Python the even one. Rounding to that number of digits
    // gives the even one; at a power of two it can also give one that reads back as
    // another number, and then there was no choice.
    let shortest = format!("{value:e}");
    let digits = shortest
        .bytes()
        .take_while(|byte| *byte != b'e')
        .filter(u8::is_ascii_digit);
    let nearest = format!("{value:.*e}", digits.count() - 1);
    let text = if nearest.parse() == Ok(value) {
        nearest
    } else {
        shortest
    };
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let (sign, mantissa) = mantissa
        .strip_prefix('-')
        .map_or(("", mantissa), |rest| ("-", rest));
    let digits = mantissa.replace('.', "");
    if !(-4..16).contains(&exponent) {
        let (first, rest) = digits.split_at(1);
        let point = if rest.is_empty() { "" } else { "." };
        let direction = if exponent < 0 { '-' } else { '+' };
        return format!(
            "{sign}{first}{point}{rest}e{direction}{:02}",
            exponent.abs()
        );
    }
    if exponent < 0 {
        let zeros = "0".repeat(exponent.unsigned_abs() as usize - 1);
        return format!("{sign}0.{zeros}{digits}");
    }
    let whole = exponent.unsigned_abs() as usize + 1;
    if digits.len() <= whole {
        return format!("{sign}{digits}{}.0", "0".repeat(whole - digits.len()));
    }
    format!("{sign}{}.{}", &digits[..whole], &digits[whole..])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Json {
        Json::parse(text).unwrap_or_else(|error| panic!("{text}: {error}"))
    }

    fn refused(text: &str) -> JsonErrorKind {
        Json::parse(text).expect_err(text).kind
    }

    #[test]
    fn every_item_can_have_a_line_of_its_own() {
        let value = Json::parse(r#"{"a": [1, {"b": []}, {}], "ü": "\u001c"}"#).unwrap();
        let text = "{\n  \"a\": [\n    1,\n    {\n      \"b\": []\n    },\n    {}\n  ],\n  \"ü\": \"\\u001c\"\n}";
        assert_eq!(value.write(Style::PRETTY), text);
    }

    #[test]
    fn text_is_python_text() {
        // Written by CPython 3.11: json.dumps(json.loads(input)).
        for (input, python) in [
            (
                r#"{"b":1,"a":[true,false,null]}"#,
                r#"{"b": 1, "a": [true, false, null]}"#,
            ),
            (
                r#"["\u00e9\ud83d\ude00\u007f\u0001/\b\f\n\r\t\"\\"]"#,
                r#"["\u00e9\ud83d\ude00\u007f\u0001/\b\f\n\r\t\"\\"]"#,
            ),
            (
                "[1e16,1e15,1e-4,1e-5,1.5e300,-0.0,-0,1E+2]",
                "[1e+16, 1000000000000000.0, 0.0001, 1e-05, 1.5e+300, -0.0, 0, 100.0]",
            ),
            (
                "[123456789012345678901234567890,-9223372036854775808,9223372036854775808]",
                "[123456789012345678901234567890, -9223372036854775808, 9223372036854775808]",
            ),
            (
                "[0.1,1.0,123456789.125,5e-324,1.7976931348623157e308,1e22,9007199254740993.0]",
                "[0.1, 1.0, 123456789.125, 5e-324, 1.7976931348623157e+308, 1e+22, 9007199254740992.0]",
            ),
            // Exactly between two shortest decimals, and next to a power of two.
            (
                "[2112062564112634.2,-162111526578588.12,5e-324,9007199254740992.0,2.2250738585072014e-308]",
                "[2112062564112634.2, -162111526578588.12, 5e-324, 9007199254740992.0, 2.2250738585072014e-308]",
            ),
            (" [ ] ", "[]"),
            ("{ }", "{}"),
        ] {
            assert_eq!(parse(input).write(Style::PYTHON), python);
        }
    }

    #[test]
    fn styles_differ_in_separators_order_and_escapes() {
        let value = parse(r#"{"é":1,"a":{"z":"é\u007f","b":[1,2]}}"#);
        assert_eq!(
            value.write(Style::UNICODE),
            "{\"é\": 1, \"a\": {\"z\": \"é\u{7f}\", \"b\": [1, 2]}}"
        );
        assert_eq!(
            value.write(Style::COMPACT),
            "{\"é\":1,\"a\":{\"z\":\"é\u{7f}\",\"b\":[1,2]}}"
        );
        assert_eq!(
            value.write(Style::CANONICAL),
            "{\"a\":{\"b\":[1,2],\"z\":\"é\u{7f}\"},\"é\":1}"
        );
        assert_eq!(
            value.write(Style::CANONICAL.ascii()),
            r#"{"a":{"b":[1,2],"z":"\u00e9\u007f"},"\u00e9":1}"#
        );
    }

    #[test]
    fn sorted_keys_follow_code_points_not_utf16() {
        let value = parse(r#"{"\ud83d\ude00":1,"\uffff":2}"#);
        assert_eq!(
            value.write(Style::CANONICAL),
            "{\"\u{ffff}\":2,\"\u{1f600}\":1}"
        );
    }

    #[test]
    fn a_repeated_key_keeps_its_place_and_takes_the_last_value() {
        assert_eq!(
            parse(r#"{"a":1,"b":2,"a":3}"#).write(Style::COMPACT),
            r#"{"a":3,"b":2}"#
        );
        // The same above the size from which keys are looked up in an index.
        let many: Vec<String> = (0..40)
            .chain(3..5)
            .map(|n| format!("\"k{n}\":{}", n * 2))
            .collect();
        let object = parse(&format!("{{{},\"k3\":\"last\"}}", many.join(",")));
        let object = object.as_object().unwrap();
        assert_eq!(object.len(), 40);
        assert_eq!(object.iter().nth(3), Some(("k3", &Json::from("last"))));
    }

    #[test]
    fn equality_ignores_the_order_of_keys_but_not_the_kind_of_number() {
        assert_eq!(parse(r#"{"a":1,"b":[2]}"#), parse(r#"{"b":[2],"a":1}"#));
        assert_ne!(parse(r#"{"a":1,"b":2}"#), parse(r#"{"a":1,"c":2}"#));
        assert_ne!(parse("1"), parse("1.0"));
    }

    #[test]
    fn what_python_reads_and_this_does_not_is_named() {
        for text in ["NaN", "[Infinity]", "-Infinity", "1e999", "[-1e999]"] {
            assert_eq!(refused(text), JsonErrorKind::NonFinite, "{text}");
        }
        for text in [
            r#""\ud800""#,
            r#""\udc00""#,
            r#""\ud800\ud800""#,
            r#""\ud800x""#,
            r#""\ud800\n""#,
        ] {
            assert_eq!(refused(text), JsonErrorKind::LoneSurrogate, "{text}");
        }
        assert!(refused("NaN").is_refused() && refused(r#""\ud800""#).is_refused());
        assert!(!refused("nope").is_refused());
    }

    #[test]
    fn limits_hold_exactly() {
        let nested = |depth: usize| format!("{}1{}", "[".repeat(depth), "]".repeat(depth));
        assert!(Json::parse(&nested(MAX_DEPTH)).is_ok());
        assert_eq!(refused(&nested(MAX_DEPTH + 1)), JsonErrorKind::TooDeep);
        assert_eq!(refused(&"[".repeat(1_000_000)), JsonErrorKind::TooDeep);
        assert!(Json::parse(&"9".repeat(MAX_INT_DIGITS)).is_ok());
        assert_eq!(
            refused(&"9".repeat(MAX_INT_DIGITS + 1)),
            JsonErrorKind::IntTooLong
        );
    }

    #[test]
    fn broken_text_is_an_error_at_the_right_byte() {
        for (text, offset) in [
            ("", 0),
            ("[1,]", 3),
            ("[1 2]", 3),
            ("{\"a\" 1}", 5),
            ("{a:1}", 1),
            ("{\"a\":1,}", 7),
            ("01", 2),
            ("1.", 2),
            ("1e", 2),
            ("-", 1),
            ("+1", 0),
            ("tru", 0),
            ("\"a", 2),
            ("\"\\x\"", 2),
            ("\"\\u12g4\"", 2),
            ("\"\u{1}\"", 1),
            ("1 1", 2),
            ("[", 1),
            ("{\"a\":", 5),
            ("\u{feff}1", 0),
            ("\"\\u12", 2),
        ] {
            assert_eq!(
                Json::parse(text).expect_err(text).offset,
                offset,
                "{text:?}"
            );
        }
        assert_eq!(
            Json::parse_bytes(b"\"a\xff\"").unwrap_err(),
            JsonError {
                kind: JsonErrorKind::Utf8,
                offset: 2
            }
        );
    }

    #[test]
    fn integers_convert_only_when_they_fit() {
        let big = parse("18446744073709551615");
        assert_eq!((big.as_i64(), big.as_u64()), (None, Some(u64::MAX)));
        assert_eq!(big, Json::from(u64::MAX));
        assert_eq!(parse("-1").as_u64(), None);
        assert_eq!(parse("7.0").as_i64(), None);
        assert_eq!(parse("7").as_f64(), Some(7.0));
    }

    #[test]
    fn objects_behave_like_dicts() {
        let mut object = object! {"a" => 1, "b" => "x", "c" => Json::Null};
        assert_eq!(object.insert("a", 2), Some(Json::from(1)));
        assert_eq!(object.remove("b"), Some(Json::from("x")));
        assert_eq!(object.write(Style::COMPACT), r#"{"a":2,"c":null}"#);
        assert!(object.contains_key("c") && !object.contains_key("b"));
        assert_eq!(Json::from(None::<i64>), Json::Null);
        assert_eq!(Json::from(f64::NAN), Json::Null);
    }
}
