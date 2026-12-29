//! EDL import and export, ported from LosslessCut `src/renderer/src/edlFormats.ts`, `cmx3600.ts` and the
//! format dispatch of `edlStore.ts` (`readEdlFile`).
//!
//! Every parser returns plain [`Segment`]s in the shape the TypeScript builds: markers have no `end`,
//! `name` is a plain string (an absent name and an empty one coincide), tag values that TypeScript leaves
//! `null`/`undefined` are dropped. The CSV reader and writer reproduce the `csv-parse` 7 / `csv-stringify` 6
//! defaults LosslessCut relies on, the XML readers reproduce `fast-xml-parser` 5 for well-formed input, and
//! CUE sheets reproduce `cue-parser` 0.3 without its `chardet`-based encoding detection.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::segments::{invert_segments, sort_segments, Segment};
use crate::timecode::format_duration;
use crate::util::js_parse_float;

/// `types.ts EdlFileType`: the importable file formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EdlFileType {
    Llc,
    Csv,
    CsvFrames,
    Cutlist,
    Xmeml,
    Fcpxml,
    DvAnalyzerSummaryTxt,
    Cue,
    Pbf,
    Edl,
    Srt,
    Otio,
}

/// `types.ts EdlImportType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EdlImportType {
    Youtube,
    Llc,
    Csv,
    CsvFrames,
    Cutlist,
    Xmeml,
    Fcpxml,
    DvAnalyzerSummaryTxt,
    Cue,
    Pbf,
    Edl,
    Srt,
    Otio,
}

/// `types.ts EdlExportType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EdlExportType {
    Csv,
    TsvHuman,
    CsvHuman,
    CsvFrames,
    Srt,
    Llc,
}

/// A validation issue as zod reports it (`ZodError.issues`).
#[derive(Debug, Clone, PartialEq)]
pub struct ZodIssue {
    pub code: &'static str,
    /// `invalid_type`: the expected type.
    pub expected: Option<&'static str>,
    /// `invalid_type`: only set for `NaN`/`±Infinity` inputs, as zod does.
    pub received: Option<String>,
    /// `invalid_value`: the accepted literals.
    pub values: Option<Vec<f64>>,
    pub path: Vec<Value>,
    pub message: String,
}

/// Everything the TypeScript throws out of an EDL reader/writer.
#[derive(Debug, Clone, PartialEq)]
pub enum EdlError {
    /// `UserFacingError`: an i18n text shown to the user as-is.
    UserFacing(String),
    /// `tiny-invariant` violation; [`EdlError::message`] is `Invariant failed: …` (the development form).
    Invariant(String),
    /// Any other thrown `Error` (library errors).
    Message(String),
    /// A `TypeError` raised by the TypeScript on malformed input (missing nested properties).
    TypeError(String),
    /// `JSON.parse` / `JSON5.parse` failure; the wording may differ from V8's.
    Syntax(String),
    /// `ZodError` from a schema.
    Zod(Vec<ZodIssue>),
}

impl EdlError {
    /// `err.message`.
    pub fn message(&self) -> String {
        match self {
            EdlError::UserFacing(m)
            | EdlError::Message(m)
            | EdlError::TypeError(m)
            | EdlError::Syntax(m) => m.clone(),
            EdlError::Invariant(m) if m.is_empty() => "Invariant failed".into(),
            EdlError::Invariant(m) => format!("Invariant failed: {m}"),
            EdlError::Zod(issues) => zod_issues_text(issues),
        }
    }

    /// `err.name`.
    pub fn name(&self) -> &'static str {
        match self {
            EdlError::UserFacing(_) => "UserFacingError",
            EdlError::Invariant(_) | EdlError::Message(_) => "Error",
            EdlError::TypeError(_) => "TypeError",
            EdlError::Syntax(_) => "SyntaxError",
            EdlError::Zod(_) => "ZodError",
        }
    }
}

impl std::fmt::Display for EdlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

/// `ZodError.message`: `JSON.stringify(issues, null, 2)`.
fn zod_issues_text(issues: &[ZodIssue]) -> String {
    let list = JsVal::Arr(
        issues
            .iter()
            .map(|issue| {
                let mut fields: Vec<(String, JsVal)> = Vec::new();
                if let Some(expected) = issue.expected {
                    fields.push(("expected".into(), JsVal::Str(expected.into())));
                }
                fields.push(("code".into(), JsVal::Str(issue.code.into())));
                if let Some(received) = &issue.received {
                    fields.push(("received".into(), JsVal::Str(received.clone())));
                }
                if let Some(values) = &issue.values {
                    fields.push((
                        "values".into(),
                        JsVal::Arr(values.iter().map(|v| JsVal::Num(*v)).collect()),
                    ));
                }
                fields.push((
                    "path".into(),
                    JsVal::Arr(issue.path.iter().map(js_val_from_json).collect()),
                ));
                fields.push(("message".into(), JsVal::Str(issue.message.clone())));
                JsVal::Obj(fields)
            })
            .collect(),
    );
    js_json_stringify(&list, Some(2))
}

/// A JavaScript value with ordered object keys: what `JSON5.parse` builds and `JSON5.stringify` writes.
#[derive(Debug, Clone, PartialEq)]
pub enum JsVal {
    Undefined,
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<JsVal>),
    Obj(Vec<(String, JsVal)>),
}

impl JsVal {
    /// Property access `value[key]`: `None` when missing or not an object.
    pub fn get(&self, key: &str) -> Option<&JsVal> {
        match self {
            JsVal::Obj(fields) => fields.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Property access `value[key]`: `undefined` when missing or not an object.
    pub fn get_or_undefined(&self, key: &str) -> &JsVal {
        self.get(key).unwrap_or(&UNDEFINED)
    }

    pub fn as_arr(&self) -> Option<&Vec<JsVal>> {
        match self {
            JsVal::Arr(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            JsVal::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            JsVal::Num(n) => Some(*n),
            _ => None,
        }
    }

    /// `typeof`-style name zod uses in messages.
    pub fn type_name(&self) -> String {
        match self {
            JsVal::Undefined => "undefined".into(),
            JsVal::Null => "null".into(),
            JsVal::Bool(_) => "boolean".into(),
            JsVal::Num(n) if n.is_finite() => "number".into(),
            JsVal::Num(n) => js_number_to_string(*n),
            JsVal::Str(_) => "string".into(),
            JsVal::Arr(_) => "array".into(),
            JsVal::Obj(_) => "object".into(),
        }
    }
}

pub fn js_val_from_json(v: &Value) -> JsVal {
    match v {
        Value::Null => JsVal::Null,
        Value::Bool(b) => JsVal::Bool(*b),
        Value::Number(n) => JsVal::Num(n.as_f64().unwrap_or(f64::NAN)),
        Value::String(s) => JsVal::Str(s.clone()),
        Value::Array(a) => JsVal::Arr(a.iter().map(js_val_from_json).collect()),
        Value::Object(o) => JsVal::Obj(
            o.iter()
                .map(|(k, v)| (k.clone(), js_val_from_json(v)))
                .collect(),
        ),
    }
}

/// `JSON.stringify(value, space)`: key order is kept, `undefined` properties are dropped (and become
/// `null` inside arrays), numbers print as JavaScript does.
pub(crate) fn js_json_stringify(v: &JsVal, space: Option<usize>) -> String {
    let gap = " ".repeat(space.unwrap_or(0));
    fn write(v: &JsVal, gap: &str, indent: &str, out: &mut String) -> bool {
        match v {
            JsVal::Undefined => return false,
            JsVal::Null => out.push_str("null"),
            JsVal::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            JsVal::Num(n) => out.push_str(&js_number_to_string(*n)),
            JsVal::Str(s) => out.push_str(&json_quoted(s)),
            JsVal::Arr(items) => {
                out.push('[');
                let mut first = true;
                for item in items {
                    out.push_str(if first { "" } else { "," });
                    first = false;
                    if !gap.is_empty() {
                        out.push('\n');
                        out.push_str(indent);
                        out.push_str(gap);
                    }
                    let mut buffer = String::new();
                    out.push_str(
                        if write(item, gap, &format!("{indent}{gap}"), &mut buffer) {
                            &buffer
                        } else {
                            "null"
                        },
                    );
                }
                if !gap.is_empty() && !items.is_empty() {
                    out.push('\n');
                    out.push_str(indent);
                }
                out.push(']');
            }
            JsVal::Obj(fields) => {
                out.push('{');
                let mut first = true;
                for (k, val) in fields {
                    let mut buffer = String::new();
                    if !write(val, gap, &format!("{indent}{gap}"), &mut buffer) {
                        continue;
                    }
                    out.push_str(if first { "" } else { "," });
                    first = false;
                    if !gap.is_empty() {
                        out.push('\n');
                        out.push_str(indent);
                        out.push_str(gap);
                    }
                    out.push_str(&json_quoted(k));
                    out.push(':');
                    if !gap.is_empty() {
                        out.push(' ');
                    }
                    out.push_str(&buffer);
                }
                if !gap.is_empty() && !first {
                    out.push('\n');
                    out.push_str(indent);
                }
                out.push('}');
            }
        }
        true
    }
    let mut out = String::new();
    write(v, &gap, "", &mut out);
    out
}

/// `JSON.stringify` of a string.
pub(crate) fn json_quoted(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// `Number.prototype.toString()`: shortest round-trip digits, exponent notation outside `1e-6 .. 1e21`.
pub fn js_number_to_string(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x == 0.0 {
        return "0".into();
    }
    if x.is_infinite() {
        return if x > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        };
    }
    let scientific = format!("{:e}", x.abs());
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    let n = exponent + 1;
    let exponential = || {
        let sign = if exponent < 0 { '-' } else { '+' };
        if k == 1 {
            format!("{digits}e{sign}{}", exponent.abs())
        } else {
            format!("{}.{}e{sign}{}", &digits[..1], &digits[1..], exponent.abs())
        }
    };
    let body = if k <= n && n <= 21 {
        format!("{digits}{}", "0".repeat((n - k) as usize))
    } else if k <= n {
        exponential()
    } else if n > 0 {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    } else if n >= -5 {
        format!("0.{}{digits}", "0".repeat((-n) as usize))
    } else {
        exponential()
    };
    if x < 0.0 {
        format!("-{body}")
    } else {
        body
    }
}

/// `Math.round`: `.5` rounds toward +∞ (`floor(n + 0.5)`), keeping the sign of a zero result.
pub(crate) fn js_round(x: f64) -> f64 {
    if x.is_nan() || x == 0.0 {
        return x;
    }
    if x < 0.0 && x >= -0.5 {
        return -0.0;
    }
    (x + 0.5).floor()
}

/// ECMAScript `\s` (WhiteSpace + LineTerminator) as a regex character class body.
const JS_WS: &str = "\t\n\x0B\x0C\r \u{00A0}\u{FEFF}\u{1680}\u{2000}-\u{200A}\u{2028}\u{2029}\u{202F}\u{205F}\u{3000}";

fn is_js_ws(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n'
            | '\x0B'
            | '\x0C'
            | '\r'
            | ' '
            | '\u{00A0}'
            | '\u{FEFF}'
            | '\u{1680}'
            | '\u{2000}'
            ..='\u{200A}' | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}'
    )
}

/// `String.prototype.trim()`.
pub(crate) fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_ws)
}

/// `String.prototype.trimStart()`.
fn js_trim_start(s: &str) -> &str {
    s.trim_start_matches(is_js_ws)
}

/// `parseInt(s, 10)` (the radix is explicit everywhere the app uses it); `None` for NaN.
fn js_parse_int_10(s: &str) -> Option<f64> {
    let s = js_trim_start(s);
    let (sign, rest) = match s.as_bytes().first() {
        Some(b'-') => (-1.0, &s[1..]),
        Some(b'+') => (1.0, &s[1..]),
        _ => (1.0, s),
    };
    let digits_len = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    if digits_len == 0 {
        return None;
    }
    Some(sign * rest[..digits_len].parse::<f64>().ok()?)
}

/// `Number(value)` on a string: `""` → 0, hex/binary/octal literals, decimal with exponent, `Infinity`.
pub(crate) fn js_to_number_str(s: &str) -> f64 {
    let t = js_trim(s);
    if t.is_empty() {
        return 0.0;
    }
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0b", 2),
        ("0B", 2),
        ("0o", 8),
        ("0O", 8),
    ] {
        if let Some(digits) = t.strip_prefix(prefix) {
            return match u128::from_str_radix(digits, radix) {
                Ok(n) if !digits.is_empty() => n as f64,
                _ => f64::NAN,
            };
        }
    }
    if matches!(t, "Infinity" | "+Infinity") {
        return f64::INFINITY;
    }
    if t == "-Infinity" {
        return f64::NEG_INFINITY;
    }
    static DECIMAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[+-]?([0-9]+\.?[0-9]*|\.[0-9]+)([eE][+-]?[0-9]+)?$").expect("valid regex")
    });
    if DECIMAL.is_match(t) {
        js_parse_float(t).unwrap_or(f64::NAN)
    } else {
        f64::NAN
    }
}

fn segment(
    start: f64,
    end: Option<f64>,
    name: Option<String>,
    tags: Option<BTreeMap<String, String>>,
) -> Segment {
    Segment {
        start,
        end,
        name: name.unwrap_or_default(),
        tags,
        ..Segment::default()
    }
}

// ---------------------------------------------------------------------------------------------
// zod-like validation helpers (shared by the OTIO and project schemas); they work on JavaScript values
// so that `undefined` (a missing key), `NaN` and `Infinity` are distinguishable
// ---------------------------------------------------------------------------------------------

static UNDEFINED: JsVal = JsVal::Undefined;

/// Sets an object property with JavaScript ordering: an existing key keeps its place, integer-like keys
/// come first in ascending order, everything else in insertion order.
pub(crate) fn js_obj_set(fields: &mut Vec<(String, JsVal)>, key: String, value: JsVal) {
    if let Some(existing) = fields.iter_mut().find(|(k, _)| *k == key) {
        existing.1 = value;
        return;
    }
    if let Some(index) = js_array_index(&key) {
        let position = fields
            .iter()
            .position(|(k, _)| match js_array_index(k) {
                Some(other) => other > index,
                None => true,
            })
            .unwrap_or(fields.len());
        fields.insert(position, (key, value));
    } else {
        fields.push((key, value));
    }
}

/// An array index key (`0`..`2^32-2` in canonical form) the way JavaScript object ordering treats it.
pub(crate) fn js_array_index(key: &str) -> Option<u32> {
    if key.is_empty()
        || key.len() > 10
        || !key.bytes().all(|b| b.is_ascii_digit())
        || (key.len() > 1 && key.starts_with('0'))
    {
        return None;
    }
    key.parse::<u32>().ok().filter(|n| *n != u32::MAX)
}

fn path_with(path: &[Value], key: Value) -> Vec<Value> {
    let mut p = path.to_vec();
    p.push(key);
    p
}

fn invalid_type(expected: &'static str, input: &JsVal, path: Vec<Value>) -> ZodIssue {
    // zod only adds `received` for non-finite numbers (everything else is spelled out in the message).
    let received = match input {
        JsVal::Num(n) if !n.is_finite() => Some(js_number_to_string(*n)),
        _ => None,
    };
    ZodIssue {
        code: "invalid_type",
        expected: Some(expected),
        received,
        values: None,
        path,
        message: format!(
            "Invalid input: expected {expected}, received {}",
            input.type_name()
        ),
    }
}

/// `z.string()`: reports an issue and returns `false` for anything but a string.
pub(crate) fn z_string(input: &JsVal, path: &[Value], issues: &mut Vec<ZodIssue>) -> bool {
    if matches!(input, JsVal::Str(_)) {
        return true;
    }
    issues.push(invalid_type("string", input, path.to_vec()));
    false
}

/// `z.number()` (finite only).
pub(crate) fn z_number(input: &JsVal, path: &[Value], issues: &mut Vec<ZodIssue>) -> bool {
    if matches!(input, JsVal::Num(n) if n.is_finite()) {
        return true;
    }
    issues.push(invalid_type("number", input, path.to_vec()));
    false
}

/// `z.boolean()`.
pub(crate) fn z_boolean(input: &JsVal, path: &[Value], issues: &mut Vec<ZodIssue>) -> bool {
    if matches!(input, JsVal::Bool(_)) {
        return true;
    }
    issues.push(invalid_type("boolean", input, path.to_vec()));
    false
}

/// `z.object({...})`'s type check (the shape is checked by the caller).
pub(crate) fn z_object(input: &JsVal, path: &[Value], issues: &mut Vec<ZodIssue>) -> bool {
    if matches!(input, JsVal::Obj(_)) {
        return true;
    }
    issues.push(invalid_type("object", input, path.to_vec()));
    false
}

/// `z.array(...)`: the items when the input is an array (an issue is reported otherwise).
pub(crate) fn z_array<'a>(
    input: &'a JsVal,
    path: &[Value],
    issues: &mut Vec<ZodIssue>,
) -> Option<&'a Vec<JsVal>> {
    match input {
        JsVal::Arr(items) => Some(items),
        _ => {
            issues.push(invalid_type("array", input, path.to_vec()));
            None
        }
    }
}

/// `z.literal(n)`.
pub(crate) fn z_literal(
    input: &JsVal,
    path: &[Value],
    issues: &mut Vec<ZodIssue>,
    literal: f64,
) -> bool {
    let matches = matches!(input, JsVal::Num(n) if *n == literal);
    if !matches {
        issues.push(ZodIssue {
            code: "invalid_value",
            expected: None,
            received: None,
            values: Some(vec![literal]),
            path: path.to_vec(),
            message: format!("Invalid input: expected {}", js_number_to_string(literal)),
        });
    }
    matches
}

/// `z.string().refine(startsWith)`.
pub(crate) fn z_string_prefix(
    input: &JsVal,
    prefix: &str,
    message: &str,
    path: Vec<Value>,
    issues: &mut Vec<ZodIssue>,
) {
    if !z_string(input, &path, issues) {
        return;
    }
    if !input.as_str().is_some_and(|s| s.starts_with(prefix)) {
        issues.push(ZodIssue {
            code: "custom",
            expected: None,
            received: None,
            values: None,
            path,
            message: message.to_owned(),
        });
    }
}

/// `z.record(z.string(), z.string())`; keys are visited in object order (`__proto__` is ignored by zod).
pub(crate) fn z_record_strings(input: &JsVal, path: &[Value], issues: &mut Vec<ZodIssue>) {
    match input {
        JsVal::Obj(fields) => {
            for (key, value) in fields {
                if key == "__proto__" {
                    continue;
                }
                z_string(value, &path_with(path, Value::String(key.clone())), issues);
            }
        }
        _ => issues.push(invalid_type("record", input, path.to_vec())),
    }
}

// ---------------------------------------------------------------------------------------------
// Time primitives
// ---------------------------------------------------------------------------------------------

static PARSE_TIME_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[^0-9]*(?:(?:([0-9]+):)?([0-9]{1,2}):)?([0-9]+)(?:\.([0-9]{1,3}))?:?")
        .expect("valid regex")
});

/// `parseTime`: the leading time of a string and the text after it. Accepts `S`, `M:S`, `H:M:S` with an
/// optional `.mmm` fraction (at most three digits) and a trailing `:`; leading non-digits are skipped, so a
/// minus sign is silently ignored (`-5` is 5 s).
pub fn parse_time(s: &str) -> Option<(f64, &str)> {
    let m = PARSE_TIME_RE.captures(s)?;
    let rest = &s[m.get(0).expect("match").end()..];
    let hour = m
        .get(1)
        .and_then(|g| js_parse_int_10(g.as_str()))
        .unwrap_or(0.0);
    let min = m
        .get(2)
        .and_then(|g| js_parse_int_10(g.as_str()))
        .unwrap_or(0.0);
    let sec = match m.get(4) {
        Some(ms) => js_parse_float(&format!("{}.{}", &m[3], ms.as_str())),
        None => js_parse_float(&m[3]),
    }?;
    Some((((hour * 60.0) + min) * 60.0 + sec, rest))
}

/// `parseCsvTime`: `parseTime` on a trimmed string.
pub fn parse_csv_time(s: &str) -> Option<f64> {
    parse_time(js_trim(s)).map(|(time, _)| time)
}

/// `getTimeFromFrameNum`.
pub fn get_time_from_frame_num(fps: f64, frame_num: f64) -> f64 {
    frame_num / fps
}

/// `getFrameCountRaw`: `Math.round(sec * fps)`; `None` without a frame rate.
pub fn get_frame_count_raw(fps: Option<f64>, sec: f64) -> Option<f64> {
    fps.map(|fps| js_round(sec * fps))
}

/// `getFrameValParser(fps)`: an empty cell is a marker, otherwise the value is a frame number (unparseable
/// text becomes `NaN`, which `parseCsv` then rejects).
pub fn get_frame_val_parser(fps: f64, s: &str) -> Option<f64> {
    if s.is_empty() {
        return None;
    }
    Some(get_time_from_frame_num(
        fps,
        js_parse_float(s).unwrap_or(f64::NAN),
    ))
}

// ---------------------------------------------------------------------------------------------
// CSV: csv-parse 7 defaults (comma delimiter, `"` quotes with `""` escapes, auto-detected record delimiter)
// ---------------------------------------------------------------------------------------------

/// `csvParse(text, {})` from `csv-parse/browser/esm/sync`, with its error messages. All rows must have the
/// same number of columns (`relax_column_count` is off).
pub fn csv_parse(text: &str) -> Result<Vec<Vec<String>>, EdlError> {
    fn auto_discover_record_delimiter(
        buf: &[u8],
        pos: usize,
        record_delimiter: &mut Option<&'static [u8]>,
    ) -> usize {
        for candidate in [b"\r\n".as_slice(), b"\n", b"\r"] {
            if buf[pos..].starts_with(candidate) {
                *record_delimiter = Some(candidate);
                return candidate.len();
            }
        }
        0
    }
    fn record_delimiter_at(buf: &[u8], pos: usize, record_delimiter: Option<&[u8]>) -> usize {
        record_delimiter.map_or(0, |d| {
            if buf[pos..].starts_with(d) {
                d.len()
            } else {
                0
            }
        })
    }
    fn end_field(record: &mut Vec<String>, field: &mut Vec<u8>, was_quoting: &mut bool) {
        record.push(String::from_utf8_lossy(field).into_owned());
        field.clear();
        *was_quoting = false;
    }
    fn end_record(
        record: &mut Vec<String>,
        records: &mut Vec<Vec<String>>,
        expected: &mut Option<usize>,
        lines: usize,
    ) -> Result<(), EdlError> {
        if records.is_empty() {
            *expected = Some(record.len());
        }
        if Some(record.len()) != *expected {
            return Err(EdlError::Message(format!(
                "Invalid Record Length: expect {}, got {} on line {lines}",
                expected.unwrap_or(0),
                record.len()
            )));
        }
        records.push(std::mem::take(record));
        Ok(())
    }

    let buf = text.as_bytes();
    let len = buf.len();
    let mut records: Vec<Vec<String>> = Vec::new();
    let mut record: Vec<String> = Vec::new();
    let mut field: Vec<u8> = Vec::new();
    let mut record_delimiter: Option<&'static [u8]> = None;
    let mut quoting = false;
    let mut was_quoting = false;
    let mut escaping = false;
    let mut was_row_delimiter = false;
    let mut expected: Option<usize> = None;
    let mut lines = 1usize;
    let mut pos = 0;
    while pos < len {
        let chr = buf[pos];
        if was_row_delimiter {
            lines += 1;
            was_row_delimiter = false;
        }
        if !quoting && record_delimiter.is_none() {
            auto_discover_record_delimiter(buf, pos, &mut record_delimiter);
        }
        if chr == b'\r' || chr == b'\n' {
            was_row_delimiter = true;
        }
        if escaping {
            escaping = false;
        } else {
            // An escaped quote inside a quoted field (`""`): the first quote is skipped.
            if quoting && chr == b'"' && buf.get(pos + 1) == Some(&b'"') {
                escaping = true;
                pos += 1;
                continue;
            }
            if chr == b'"' {
                if quoting {
                    let next = buf.get(pos + 1).copied();
                    let closes = match next {
                        None | Some(0) | Some(b',') => true,
                        Some(_) => match record_delimiter {
                            None => {
                                auto_discover_record_delimiter(buf, pos + 1, &mut record_delimiter)
                                    != 0
                            }
                            Some(_) => record_delimiter_at(buf, pos + 1, record_delimiter) != 0,
                        },
                    };
                    if closes {
                        quoting = false;
                        was_quoting = true;
                        pos += 1;
                        continue;
                    }
                    return Err(EdlError::Message(format!(
                        "Invalid Closing Quote: got \"{}\" at line {lines} instead of delimiter, record delimiter, trimable character (if activated) or comment",
                        char::from_u32(next.unwrap_or(0) as u32).unwrap_or('\u{FFFD}')
                    )));
                }
                if !field.is_empty() {
                    let bom = match field.as_slice() {
                        [0xef, 0xbb, 0xbf] => " (utf8 bom)",
                        [0xff, 0xfe] => " (utf16le bom)",
                        _ => "",
                    };
                    return Err(EdlError::Message(format!(
                        "Invalid Opening Quote: a quote is found on field {} at line {lines}, value is {}{bom}",
                        record.len(),
                        json_quoted(&String::from_utf8_lossy(&field))
                    )));
                }
                quoting = true;
                pos += 1;
                continue;
            }
            if !quoting {
                let record_delimiter_length = record_delimiter_at(buf, pos, record_delimiter);
                if record_delimiter_length != 0 {
                    end_field(&mut record, &mut field, &mut was_quoting);
                    end_record(&mut record, &mut records, &mut expected, lines)?;
                    pos += record_delimiter_length;
                    continue;
                }
                if chr == b',' {
                    end_field(&mut record, &mut field, &mut was_quoting);
                    pos += 1;
                    continue;
                }
            }
        }
        field.push(chr);
        pos += 1;
    }
    if quoting {
        return Err(EdlError::Message(format!(
            "Quote Not Closed: the parsing is finished with an opening quote at line {lines}"
        )));
    }
    if was_quoting || !record.is_empty() || !field.is_empty() {
        end_field(&mut record, &mut field, &mut was_quoting);
        end_record(&mut record, &mut records, &mut expected, lines)?;
    }
    Ok(records)
}

/// `parseCsv(csvStr, parseTimeFn)`: rows of `start, end, name, tag…`. A `Start,End,Name` header names the
/// tag columns; otherwise they are `tag1`, `tag2`…; an empty `end` makes a marker.
pub fn parse_csv(
    csv_str: &str,
    parse_time_fn: impl Fn(&str) -> Option<f64>,
) -> Result<Vec<Segment>, EdlError> {
    let rows = csv_parse(csv_str)?;
    if rows.is_empty() {
        return Err(EdlError::UserFacing("No rows found".into()));
    }
    if rows.iter().any(Vec::is_empty) {
        return Err(EdlError::Invariant("One row had no columns.".into()));
    }
    let mut tags_keys: Option<Vec<String>> = None;
    let mut mapped = Vec::new();
    for (row_index, row) in rows.iter().enumerate() {
        let start_col = row[0].as_str();
        let end = row.get(1).map(String::as_str);
        let name = row.get(2).map(String::as_str);
        let tag_columns: &[String] = row.get(3..).unwrap_or(&[]);
        if row_index == 0
            && start_col == "Start"
            && matches!(end, None | Some("End"))
            && matches!(name, None | Some("Name"))
        {
            if end == Some("End") && name == Some("Name") {
                tags_keys = Some(tag_columns.iter().map(|t| js_trim(t).to_owned()).collect());
            }
            continue;
        }
        let start = parse_time_fn(start_col).unwrap_or(0.0);
        let end = end.and_then(|e| parse_time_fn(e));
        let name = name.map(|n| js_trim(n).to_owned());
        let tags = (!tag_columns.is_empty()).then(|| {
            tag_columns
                .iter()
                .enumerate()
                .filter(|(_, v)| !js_trim(v).is_empty())
                .map(|(i, v)| {
                    (
                        tags_keys
                            .as_ref()
                            .and_then(|k| k.get(i))
                            .cloned()
                            .unwrap_or_else(|| format!("tag{}", i + 1)),
                        js_trim(v).to_owned(),
                    )
                })
                .collect()
        });
        if start.is_nan() || end.is_some_and(f64::is_nan) {
            return Err(EdlError::UserFacing(
                "Invalid start or end value. Must contain a number of seconds".into(),
            ));
        }
        mapped.push(segment(start, end, name, tags));
    }
    Ok(mapped)
}

// ---------------------------------------------------------------------------------------------
// Cutlist
// ---------------------------------------------------------------------------------------------

static CUTLIST_SECTION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^[{JS_WS}]*\[[{JS_WS}]*([^\]]*)[{JS_WS}]*\][{JS_WS}]*$"
    ))
    .expect("valid regex")
});
static CUTLIST_PARAM_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^[{JS_WS}]*([^=]+?)[{JS_WS}]*=[{JS_WS}]*([^\n\r\u{{2028}}\u{{2029}}]*?)[{JS_WS}]*$"
    ))
    .expect("valid regex")
});
static CUTLIST_COMMENT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!("^[{JS_WS}]*;.*$")).expect("valid regex"));
static LINE_BREAKS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\n\r]+").expect("valid regex"));

/// `parseCutlist`: the INI-like VirtualDub format; `[CutN]` sections with `Start` and `Duration` (seconds),
/// numbered consecutively from 0. The end is rounded to two decimals.
pub fn parse_cutlist(cl_str: &str) -> Result<Vec<Segment>, EdlError> {
    #[derive(Clone)]
    enum IniValue {
        Other,
        Section(BTreeMap<String, String>),
    }
    let mut ini: BTreeMap<String, IniValue> = BTreeMap::new();
    let mut section: Option<String> = None;
    for line in LINE_BREAKS_RE.split(cl_str) {
        if CUTLIST_COMMENT_RE.is_match(line) {
            continue;
        }
        if let Some(m) = CUTLIST_PARAM_RE.captures(line) {
            if let Some(section) = &section {
                if let Some(IniValue::Section(obj)) = ini.get_mut(section) {
                    obj.insert(m[1].to_owned(), m[2].to_owned());
                }
            } else {
                ini.insert(m[1].to_owned(), IniValue::Other);
            }
        } else if let Some(m) = CUTLIST_SECTION_RE.captures(line) {
            if !m[1].is_empty() {
                let name = m[1].to_owned();
                ini.insert(name.clone(), IniValue::Section(BTreeMap::new()));
                section = Some(name);
            }
        } else if line.is_empty() && section.is_some() {
            section = None;
        }
    }

    let mut cuts = Vec::new();
    for i in 0.. {
        let cut_entry = match ini.get(&format!("Cut{i}")) {
            Some(IniValue::Section(obj)) => obj,
            _ => break,
        };
        let start = cut_entry
            .get("Start")
            .and_then(|v| js_parse_float(v))
            .unwrap_or(f64::NAN);
        let duration = cut_entry
            .get("Duration")
            .and_then(|v| js_parse_float(v))
            .unwrap_or(f64::NAN);
        let end = js_round((start + duration + f64::EPSILON) * 100.0) / 100.0;
        if start.is_nan() {
            return Err(EdlError::Invariant("Invalid Start".into()));
        }
        if end.is_nan() {
            return Err(EdlError::Invariant("Invalid End".into()));
        }
        cuts.push(segment(start, Some(end), Some(format!("Cut {i}")), None));
    }
    Ok(cuts)
}

// ---------------------------------------------------------------------------------------------
// MPlayer EDL and CMX 3600
// ---------------------------------------------------------------------------------------------

static MPLAYER_LINE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^[{JS_WS}]*([^{JS_WS}]+)[{JS_WS}]+([^{JS_WS}]+)[{JS_WS}]+([0-3])[{JS_WS}]*$"
    ))
    .expect("valid regex")
});

/// `parseMplayerEdl`: lines of `start end type` where type 0 = cut away (inverted into "Cut" segments),
/// 1 = mute, 2 = scene marker, 3 = commercial break.
pub fn parse_mplayer_edl(text: &str) -> Result<Vec<Segment>, EdlError> {
    let mut cut_away = Vec::new();
    let mut others: Vec<(f64, f64, u8)> = Vec::new();
    for line in text.split('\n') {
        let Some(m) = MPLAYER_LINE_RE.captures(line) else {
            continue;
        };
        let start = js_parse_float(&m[1]).unwrap_or(f64::NAN);
        let end = js_parse_float(&m[2]).unwrap_or(f64::NAN);
        if start.is_nan() || end.is_nan() || start < 0.0 || end < 0.0 || start >= end {
            continue;
        }
        if &m[3] == "0" {
            cut_away.push(segment(start, Some(end), None, None));
        } else {
            others.push((start, end, m[3].as_bytes()[0]));
        }
    }
    let inverted = invert_segments(&sort_segments(cut_away), true, true, None);
    fn named(segments: impl IntoIterator<Item = Segment>, name: &str, kind: u8) -> Vec<Segment> {
        segments
            .into_iter()
            .map(|s| {
                segment(
                    s.start,
                    s.end,
                    Some(name.to_owned()),
                    Some(BTreeMap::from([(
                        "mplayerEdlType".to_owned(),
                        (kind - b'0').to_string(),
                    )])),
                )
            })
            .collect()
    }
    let mut out = named(inverted, "Cut", b'0');
    for (kind, name) in [
        (b'1', "Mute"),
        (b'2', "Scene Marker"),
        (b'3', "Commercial Break"),
    ] {
        out.extend(named(
            others
                .iter()
                .filter(|(_, _, k)| *k == kind)
                .map(|(s, e, _)| segment(*s, Some(*e), None, None)),
            name,
            kind,
        ));
    }
    if out.is_empty() {
        return Err(EdlError::UserFacing("Invalid EDL data found".into()));
    }
    Ok(out)
}

/// One line of a CMX 3600 EDL (`cmx3600.ts EDLEvent`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdlEvent {
    pub event_number: String,
    pub reel_number: String,
    pub track_type: String,
    pub transition: String,
    pub source_in: String,
    pub source_out: String,
    pub record_in: String,
    pub record_out: String,
}

/// `cmx3600.ts parseCmx3600`: lines starting with an event number and at least eight columns become
/// events; everything else (title, comments) is ignored. Only the first line is trimmed (BOM).
pub fn parse_cmx3600(edl_content: &str) -> Vec<EdlEvent> {
    static EVENT_NUMBER_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r"^[0-9]+[{JS_WS}]+")).expect("valid regex"));
    static WHITESPACE_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!("[{JS_WS}]+")).expect("valid regex"));
    let mut lines = edl_content.split('\n');
    let first = lines.next().unwrap_or("");
    let first = if first.is_empty() {
        None
    } else {
        Some(js_trim(first).to_owned())
    };
    let mut events = Vec::new();
    for line in first.as_deref().into_iter().chain(lines) {
        if !EVENT_NUMBER_RE.is_match(line) {
            continue;
        }
        let parts: Vec<&str> = WHITESPACE_RE.split(js_trim(line)).collect();
        if parts.len() >= 8 {
            events.push(EdlEvent {
                event_number: parts[0].to_owned(),
                reel_number: parts[1].to_owned(),
                track_type: parts[2].to_owned(),
                transition: parts[3].to_owned(),
                source_in: parts[4].to_owned(),
                source_out: parts[5].to_owned(),
                record_in: parts[6].to_owned(),
                record_out: parts[7].to_owned(),
            });
        }
    }
    events
}

static TIMECODE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([0-9]+)[:;]([0-9]+)[:;]([0-9]+)[:;]([0-9]+)$").expect("valid regex")
});

/// A `HH:MM:SS:FF` timecode in seconds at `fps`, exactly as luxon's `Duration.fromObject(...).as('seconds')`
/// computes it (including its rounding artefacts).
fn timecode_to_seconds(t: &str, fps: f64) -> Result<f64, EdlError> {
    let Some(m) = TIMECODE_RE.captures(t) else {
        return Err(EdlError::Invariant(format!("Invalid EDL line: {t}")));
    };
    let hours = js_parse_int_10(&m[1]).unwrap_or(f64::NAN);
    let minutes = js_parse_int_10(&m[2]).unwrap_or(f64::NAN);
    let seconds = js_parse_int_10(&m[3]).unwrap_or(f64::NAN)
        + js_parse_int_10(&m[4]).unwrap_or(f64::NAN) / fps;
    // luxon rejects non-finite values: `Invalid unit value NaN`.
    let first_bad = [hours, minutes, seconds]
        .into_iter()
        .find(|v| !v.is_finite());
    if let Some(bad) = first_bad {
        return Err(EdlError::Message(format!(
            "Invalid unit value {}",
            js_number_to_string(bad)
        )));
    }
    // shiftTo('seconds'): the integer part and the fraction are recombined.
    let mut own = 0.0;
    own += 3600.0 * hours;
    own += 60.0 * minutes;
    own += seconds;
    let whole = own.trunc();
    Ok(whole + (own * 1000.0 - whole * 1000.0) / 1000.0)
}

/// `parseEdlCmx3600`: `sourceIn`/`sourceOut` of every event at the detected `fps`; the event number is
/// the name, reel/track/transition become tags.
pub fn parse_edl_cmx3600(text: &str, fps: f64) -> Result<Vec<Segment>, EdlError> {
    parse_cmx3600(text)
        .into_iter()
        .map(|event| {
            let start = timecode_to_seconds(&event.source_in, fps)?;
            let end = timecode_to_seconds(&event.source_out, fps)?;
            Ok(segment(
                start,
                Some(end),
                Some(event.event_number),
                Some(BTreeMap::from([
                    ("reel".to_owned(), event.reel_number),
                    ("trackType".to_owned(), event.track_type),
                    ("transition".to_owned(), event.transition),
                ])),
            ))
        })
        .collect()
}

/// `parseEdl`: text starting with `TITLE: ` is CMX 3600, anything else MPlayer EDL.
pub fn parse_edl(text: &str, fps: f64) -> Result<Vec<Segment>, EdlError> {
    if text.starts_with("TITLE: ") {
        return parse_edl_cmx3600(text, fps);
    }
    parse_mplayer_edl(text)
}

// ---------------------------------------------------------------------------------------------
// CUE sheets (cue-parser 0.3)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CueTime {
    #[serde(default, deserialize_with = "de_lenient_f64")]
    pub min: f64,
    #[serde(default, deserialize_with = "de_lenient_f64")]
    pub sec: f64,
    #[serde(default, deserialize_with = "de_lenient_f64")]
    pub frame: f64,
}

/// A hand-written `CueSheet` may hold anything in a time; non-numbers read as `NaN` (as `undefined`
/// arithmetic does in the library).
fn de_lenient_f64<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    Ok(match Option::<Value>::deserialize(d)? {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        _ => f64::NAN,
    })
}

fn de_cue_time_opt<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<CueTime>, D::Error> {
    // `if (!time) return undefined`: null, 0, "" and false are "no time"; a non-object is all NaN.
    Ok(match Value::deserialize(d)? {
        Value::Null => None,
        Value::Number(n) if n.as_f64() == Some(0.0) => None,
        Value::String(s) if s.is_empty() => None,
        Value::Bool(false) => None,
        Value::Object(o) => Some(CueTime {
            min: o.get("min").and_then(|v| v.as_f64()).unwrap_or(f64::NAN),
            sec: o.get("sec").and_then(|v| v.as_f64()).unwrap_or(f64::NAN),
            frame: o.get("frame").and_then(|v| v.as_f64()).unwrap_or(f64::NAN),
        }),
        _ => Some(CueTime {
            min: f64::NAN,
            sec: f64::NAN,
            frame: f64::NAN,
        }),
    })
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CueIndex {
    #[serde(default, deserialize_with = "de_cue_time_opt")]
    pub time: Option<CueTime>,
    pub number: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CueTrack {
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub title: Option<String>,
    pub flags: Option<Vec<String>>,
    pub isrc: Option<String>,
    pub performer: Option<String>,
    pub song_writer: Option<String>,
    pub pregap: Option<CueTime>,
    pub postgap: Option<CueTime>,
    pub indexes: Option<Vec<CueIndex>>,
    pub number: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CueFile {
    pub name: Option<String>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub tracks: Option<Vec<CueTrack>>,
}

/// The object `cue-parser` builds (`ICueSheet`); `track` is its "current track" pointer, which is also the
/// last element of the last file's `tracks` once an `INDEX 01` was seen.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CueSheet {
    pub catalog: Option<String>,
    pub cd_text_file: Option<String>,
    pub files: Option<Vec<CueFile>>,
    pub performer: Option<String>,
    pub song_writer: Option<String>,
    pub title: Option<String>,
    pub rem: Option<Vec<String>>,
    pub track: Option<CueTrack>,
}

/// `.` in JavaScript does not cross line terminators (`\r`, `\u2028`, `\u2029`), so a lone `\r` makes a
/// line "not a command".
static CUE_COMMAND_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([A-Z]+)\s+([^\n\r\u{2028}\u{2029}]*)$").expect("valid regex"));
static CUE_TIME_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([0-9]{2,}):([0-9]{2}):([0-9]{2})$").expect("valid regex"));
static BLANK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!("^[{JS_WS}]*$")).expect("valid regex"));

fn cue_parse_time(time: &str) -> Result<CueTime, EdlError> {
    let Some(m) = CUE_TIME_RE.captures(time) else {
        return Err(EdlError::Message(format!("Invalid time format: {time}")));
    };
    let time = CueTime {
        min: js_parse_int_10(&m[1]).unwrap_or(f64::NAN),
        sec: js_parse_int_10(&m[2]).unwrap_or(f64::NAN),
        frame: js_parse_int_10(&m[3]).unwrap_or(f64::NAN),
    };
    if time.sec > 59.0 {
        return Err(EdlError::Message(format!(
            "Time second should be less than 60: {}",
            &m[0]
        )));
    }
    if time.frame > 74.0 {
        return Err(EdlError::Message(format!(
            "Time frame should be less than 75: {}",
            &m[0]
        )));
    }
    Ok(time)
}

/// `cue-parser`'s `parseParams`: a quoted first parameter, then space-separated words.
fn cue_parse_params(line: &str) -> Vec<String> {
    let mut params = Vec::new();
    let mut rest = line;
    if let Some(after_quote) = rest.strip_prefix('"') {
        let quote_index = after_quote.find('"').map(|i| i + 1);
        params.push(match quote_index {
            Some(q) => line[1..q].to_owned(),
            None => String::new(),
        });
        rest = js_trim(&line[quote_index.map_or(0, |q| q + 1)..]);
    }
    if !rest.is_empty() {
        params.extend(rest.split(' ').map(str::to_owned));
    }
    params
}

/// `cue-parser`'s `parse(filename)` on already-decoded text: the lines of a CUE sheet into a
/// [`CueSheet`]. (LosslessCut hands the library a path and lets it detect the encoding with `chardet`;
/// that part is not reproduced — decode the file as UTF-8 first.)
pub fn parse_cue(text: &str) -> Result<CueSheet, EdlError> {
    let mut sheet = CueSheet::default();
    // Whether the current track has been pushed into the last file's tracks (the library pushes a
    // reference at `INDEX 01`, so later edits show up there too).
    let mut pushed = false;
    let sync = |sheet: &mut CueSheet, pushed: bool| {
        if pushed {
            let track = sheet.track.clone().expect("a current track was pushed");
            if let Some(file) = sheet.files.as_mut().and_then(|f| f.last_mut()) {
                if let Some(copy) = file.tracks.as_mut().and_then(|t| t.last_mut()) {
                    *copy = track;
                }
            }
        }
    };
    // cue-parser only normalizes the first CRLF.
    let text = text.replacen("\r\n", "\n", 1);
    for line in text.split('\n') {
        if BLANK_RE.is_match(line) {
            continue;
        }
        let trimmed = js_trim(line);
        let Some(command) = CUE_COMMAND_RE.captures(trimmed) else {
            return Err(EdlError::Message(format!("Not a command: {trimmed}")));
        };
        let params = cue_parse_params(&command[2]);
        let param = |i: usize| params.get(i).cloned();
        let params_text = params.join(",");
        let time_param = |i: usize| cue_parse_time(&param(i).unwrap_or_else(|| "undefined".into()));
        let mut touches_track = false;
        match &command[1] {
            "CATALOG" => sheet.catalog = param(0),
            "CDTEXTFILE" => sheet.cd_text_file = param(0),
            "FILE" => {
                let needs_new = sheet
                    .files
                    .as_ref()
                    .and_then(|f| f.last())
                    .is_none_or(|f| f.name.is_some());
                if needs_new {
                    sheet
                        .files
                        .get_or_insert_with(Vec::new)
                        .push(CueFile::default());
                }
                let file = sheet
                    .files
                    .as_mut()
                    .and_then(|f| f.last_mut())
                    .expect("just pushed");
                file.name = param(0);
                file.kind = param(1);
            }
            "FLAGS" => match sheet.track.as_mut() {
                Some(track) => track.flags = Some(params.clone()),
                None => {
                    return Err(EdlError::Message(format!(
                        "No track for adding flag: {params_text}"
                    )))
                }
            },
            "INDEX" => {
                let number = param(0).and_then(|p| js_parse_int_10(&p));
                let time = time_param(1)?;
                let Some(track) = sheet.track.as_mut() else {
                    return Err(EdlError::Message(format!(
                        "No track found for index {params_text}"
                    )));
                };
                touches_track = true;
                if track.postgap.is_some() {
                    return Err(EdlError::Message(
                        "POSTGAP should be after all indexes".into(),
                    ));
                }
                if let Some(number) = number {
                    if !(0.0..=99.0).contains(&number) {
                        return Err(EdlError::Message(format!(
                            "Index number must between 0 and 99: {}",
                            js_number_to_string(number)
                        )));
                    }
                    if number == 1.0 {
                        let Some(file) = sheet.files.as_mut().and_then(|f| f.last_mut()) else {
                            return Err(EdlError::TypeError(
                                "Cannot read properties of null (reading 'tracks')".into(),
                            ));
                        };
                        file.tracks.get_or_insert_with(Vec::new).push(track.clone());
                        pushed = true;
                    }
                }
                match &track.indexes {
                    None => {
                        if number.is_some_and(|n| n > 2.0) {
                            return Err(EdlError::Message(format!(
                                "Invalid index number {}, First index number must be 0 or 1",
                                js_number_to_string(number.unwrap_or(f64::NAN))
                            )));
                        }
                        track.indexes = Some(Vec::new());
                    }
                    Some(indexes) => {
                        let last = indexes.last().and_then(|i| i.number).unwrap_or(f64::NAN);
                        if number != Some(last + 1.0) {
                            return Err(EdlError::Message(format!(
                                "Invalid index number: {}, it should follow the last sequence",
                                js_number_to_string(number.unwrap_or(f64::NAN))
                            )));
                        }
                    }
                }
                track.indexes.as_mut().expect("set above").push(CueIndex {
                    time: Some(time),
                    number,
                });
            }
            "ISRC" => match sheet.track.as_mut() {
                Some(track) => {
                    track.isrc = param(0);
                    touches_track = true;
                }
                None => {
                    return Err(EdlError::Message(format!(
                        "No track for adding isrc: {params_text}"
                    )))
                }
            },
            "PERFORMER" => match sheet.track.as_mut() {
                Some(track) => {
                    track.performer = param(0);
                    touches_track = true;
                }
                None => sheet.performer = param(0),
            },
            "POSTGAP" => match sheet.track.as_mut() {
                Some(track) => {
                    if track.postgap.is_some() {
                        return Err(EdlError::Message(
                            "only one POSTGAP is allowed for a track".into(),
                        ));
                    }
                    track.postgap = Some(time_param(0)?);
                    touches_track = true;
                }
                None => return Err(EdlError::Message("POSTGAP can only used in TRACK".into())),
            },
            "PREGAP" => match sheet.track.as_mut() {
                Some(track) => {
                    if track.pregap.is_some() {
                        return Err(EdlError::Message(
                            "only one PREGAP is allowed for a track".into(),
                        ));
                    }
                    if track.indexes.as_ref().is_some_and(|i| !i.is_empty()) {
                        return Err(EdlError::Message(
                            "PREGAP should be before any INDEX".into(),
                        ));
                    }
                    track.pregap = Some(time_param(0)?);
                    touches_track = true;
                }
                None => return Err(EdlError::Message("PREGAP can only used in TRACK".into())),
            },
            "REM" => sheet
                .rem
                .get_or_insert_with(Vec::new)
                .push(params.join(" ")),
            "SONGWRITER" => match sheet.track.as_mut() {
                Some(track) => {
                    track.song_writer = param(0);
                    touches_track = true;
                }
                None => sheet.song_writer = param(0),
            },
            "TITLE" => match sheet.track.as_mut() {
                Some(track) => {
                    track.title = param(0);
                    touches_track = true;
                }
                None => sheet.title = param(0),
            },
            "TRACK" => {
                sheet.track = Some(CueTrack {
                    number: param(0).and_then(|p| js_parse_int_10(&p)),
                    kind: param(1),
                    ..CueTrack::default()
                });
                pushed = false;
            }
            other => {
                return Err(EdlError::TypeError(format!(
                    "commandMap[{other}] is not a function"
                )))
            }
        }
        if touches_track {
            sync(&mut sheet, pushed);
        }
    }
    let Some(files) = &mut sheet.files else {
        // `cuesheet.files[cuesheet.files.length - 1].name` on the library's initial `null`.
        return Err(EdlError::TypeError(
            "Cannot read properties of null (reading 'length')".into(),
        ));
    };
    if files.last().is_none_or(|f| f.name.is_none()) {
        files.pop();
    }
    Ok(sheet)
}

/// `parseCuesheet`: the tracks of the first file; a track starts at its first `INDEX` (`mm:ss:ff` at
/// 75 frames per second) and ends at the next track's start, so the last one is a marker.
pub fn parse_cuesheet(cuesheet: &CueSheet) -> Result<Vec<Segment>, EdlError> {
    fn get_time(track: Option<&CueTrack>) -> Result<Option<f64>, EdlError> {
        let Some(track) = track else {
            return Err(EdlError::TypeError(
                "Cannot read properties of undefined (reading '0')".into(),
            ));
        };
        let index = match &track.indexes {
            None => {
                return Err(EdlError::TypeError(
                    "Cannot read properties of null (reading '0')".into(),
                ))
            }
            Some(indexes) => indexes.first(),
        };
        let Some(time) = index.and_then(|i| i.time.as_ref()) else {
            return Ok(None);
        };
        Ok(Some((time.min * 60.0) + time.sec + time.frame / 75.0))
    }
    let Some(file) = cuesheet.files.as_ref().and_then(|f| f.first()) else {
        return Err(EdlError::TypeError(
            "Cannot destructure property 'tracks' of 'cuesheet.files[0]' as it is undefined."
                .into(),
        ));
    };
    let Some(tracks) = &file.tracks else {
        // cue-parser leaves `tracks` null until an `INDEX 01` is seen.
        return Err(EdlError::TypeError(
            "Cannot read properties of null (reading 'map')".into(),
        ));
    };
    let mut out = Vec::new();
    for (i, track) in tracks.iter().enumerate() {
        let end = match tracks.get(i + 1) {
            Some(next) => get_time(Some(next))?,
            None => None,
        };
        // The library leaves title/performer `null` when absent: those tag entries are dropped.
        let tags = [("performer", &track.performer), ("title", &track.title)]
            .into_iter()
            .filter_map(|(k, v)| v.clone().map(|v| (k.to_owned(), v)))
            .collect::<BTreeMap<_, _>>();
        out.push(segment(
            get_time(Some(track))?.unwrap_or(0.0),
            end,
            track.title.clone(),
            Some(tags),
        ));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// PotPlayer bookmarks
// ---------------------------------------------------------------------------------------------

/// `parsePbf`: UTF-16LE text with lines `id=milliseconds*name`; every bookmark becomes a marker.
pub fn parse_pbf(buf: &[u8]) -> Vec<Segment> {
    static PBF_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[0-9]+=([0-9]+)\*([^*]+)*([^*]+)?").expect("valid regex"));
    let units: Vec<u16> = buf
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let text = String::from_utf16_lossy(&units);
    text.split('\n')
        .filter_map(|line| {
            let m = PBF_RE.captures(line)?;
            Some(segment(
                js_parse_int_10(&m[1]).unwrap_or(f64::NAN) / 1000.0,
                None,
                m.get(2).map(|g| g.as_str().to_owned()),
                None,
            ))
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// XML: fast-xml-parser 5 with default options (xmeml, FCPXML, DJI subtitles)
// ---------------------------------------------------------------------------------------------

/// The JavaScript value `XMLParser().parse()` returns.
#[derive(Debug, Clone, PartialEq)]
enum XmlVal {
    Obj(Vec<(String, XmlVal)>),
    Arr(Vec<XmlVal>),
    Str(String),
    Num(f64),
    Bool(bool),
}

impl XmlVal {
    fn truthy(&self) -> bool {
        match self {
            XmlVal::Str(s) => !s.is_empty(),
            XmlVal::Num(n) => !(*n == 0.0 || n.is_nan()),
            XmlVal::Bool(b) => *b,
            XmlVal::Obj(_) | XmlVal::Arr(_) => true,
        }
    }

    fn get(&self, key: &str) -> Option<&XmlVal> {
        match self {
            XmlVal::Obj(fields) => fields.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// `xmlList`: a single value or an array, always as a vector (`None` — null/undefined — is empty).
    fn list<'a>(value: Option<&'a XmlVal>) -> Vec<&'a XmlVal> {
        match value {
            Some(XmlVal::Arr(items)) => items.iter().collect(),
            Some(other) => vec![other],
            None => Vec::new(),
        }
    }

    /// JavaScript `Number(value)` for a text or attribute value.
    fn to_number(&self) -> f64 {
        match self {
            XmlVal::Str(s) => js_to_number_str(s),
            XmlVal::Num(n) => *n,
            XmlVal::Bool(b) => f64::from(u8::from(*b)),
            XmlVal::Arr(items) if items.len() == 1 => items[0].to_number(),
            XmlVal::Arr(items) if items.is_empty() => 0.0,
            _ => f64::NAN,
        }
    }
}

fn xml_to_js_string(v: &XmlVal) -> String {
    match v {
        XmlVal::Str(s) => s.clone(),
        XmlVal::Num(n) => js_number_to_string(*n),
        XmlVal::Bool(b) => b.to_string(),
        _ => "[object Object]".into(),
    }
}

struct XmlNode {
    tagname: String,
    attrs: Vec<(String, String)>,
    text: XmlVal,
    children: Vec<XmlNode>,
}

fn new_node(tagname: &str) -> XmlNode {
    XmlNode {
        tagname: tagname.to_owned(),
        attrs: Vec::new(),
        text: XmlVal::Str(String::new()),
        children: Vec::new(),
    }
}

fn utf16_len(chars: &[char]) -> usize {
    chars.iter().map(|c| c.len_utf16()).sum()
}

fn find_seq(chars: &[char], from: usize, seq: &str) -> Option<usize> {
    let seq: Vec<char> = seq.chars().collect();
    (from..chars.len()).find(|&i| chars[i..].starts_with(&seq))
}

/// `tagExpWithClosingIndex`: the text up to `closing` (outside quotes; tabs become spaces), and the index
/// where `closing` starts.
fn read_tag_exp(chars: &[char], from: usize, closing: &str) -> Option<(String, usize)> {
    let closing: Vec<char> = closing.chars().collect();
    let mut quote: Option<char> = None;
    let mut out = String::new();
    let mut i = from;
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
        } else if c == '"' || c == '\'' {
            quote = Some(c);
        } else if chars[i..].starts_with(&closing) {
            return Some((out, i));
        } else if c == '\t' {
            out.push(' ');
            i += 1;
            continue;
        }
        out.push(c);
        i += 1;
    }
    None
}

/// `strnum`'s `toNumber` with fast-xml-parser's options: hex integers, leading zeros and e-notation are
/// numbers; anything else is left as the string it was.
fn strnum(s: &str) -> XmlVal {
    static HEX_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[-+]?0x[a-fA-F0-9]+$").expect("valid regex"));
    static E_NOTATION_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^([-+])?(0*)([0-9]*(\.[0-9]*)?[eE][-+]?[0-9]+)$").expect("valid regex")
    });
    static NUM_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^([-+])?(0*)([0-9]*(\.[0-9]*)?)$").expect("valid regex"));
    let t = js_trim(s);
    let as_string = || XmlVal::Str(s.to_owned());
    if t.is_empty() {
        return as_string();
    }
    if t == "0" {
        return XmlVal::Num(0.0);
    }
    if HEX_RE.is_match(t) {
        return XmlVal::Num(crate::util::js_parse_int(s).unwrap_or(f64::NAN));
    }
    let num = js_to_number_str(t);
    let as_number = || XmlVal::Num(num);
    if !num.is_finite() {
        return as_string();
    }
    if t.contains('e') || t.contains('E') {
        let m = E_NOTATION_RE.captures(t).expect("checked");
        let sign_len = usize::from(m.get(1).is_some());
        let leading_zeros = m[2].len();
        let body = &m[3];
        let e_char = if body.contains('e') { 'e' } else { 'E' };
        let adjacent = t.chars().nth(leading_zeros + sign_len) == Some(e_char);
        if leading_zeros > 1 && adjacent {
            return as_string();
        }
        if leading_zeros == 1
            && (body.starts_with(&format!(".{e_char}")) || body.starts_with(e_char))
        {
            return as_number();
        }
        if leading_zeros > 0 && adjacent {
            return as_string();
        }
        return as_number();
    }
    let Some(m) = NUM_RE.captures(t) else {
        return as_string();
    };
    let sign = m.get(1).map(|g| g.as_str()).unwrap_or("");
    let leading_zeros = &m[2];
    let trimmed_zeros = trim_zeros(&m[3]);
    if num == 0.0 {
        return as_number();
    }
    let parsed = js_number_to_string(num);
    if parsed.contains(['e', 'E'])
        || t.contains('.')
            && (parsed == "0"
                || parsed == trimmed_zeros
                || parsed == format!("{sign}{trimmed_zeros}"))
    {
        return as_number();
    }
    if t.contains('.') {
        return as_string();
    }
    let n = if leading_zeros.is_empty() {
        t.to_owned()
    } else {
        trimmed_zeros
    };
    if n == parsed || n == format!("{sign}{parsed}") {
        as_number()
    } else {
        as_string()
    }
}

fn trim_zeros(s: &str) -> String {
    if !s.contains('.') {
        return s.to_owned();
    }
    let s = s.trim_end_matches('0');
    if s == "." {
        "0".into()
    } else if let Some(rest) = s.strip_prefix('.') {
        format!("0{rest}")
    } else {
        s.strip_suffix('.').unwrap_or(s).to_owned()
    }
}

/// `parseInt` with a radix, lenient like JavaScript (the longest valid digit prefix).
fn js_parse_int_radix(s: &str, radix: u32) -> Option<u32> {
    let s = js_trim_start(s);
    let (sign, digits) = match s.as_bytes().first() {
        Some(b'-') => (-1i64, &s[1..]),
        Some(b'+') => (1, &s[1..]),
        _ => (1, s),
    };
    let end = digits
        .find(|c: char| !c.is_digit(radix))
        .unwrap_or(digits.len());
    if end == 0 {
        return None;
    }
    let n = u64::from_str_radix(&digits[..end], radix)
        .ok()
        .map(|n| sign * n.min(i64::MAX as u64) as i64)?;
    (0..=0x10FFFF).contains(&n).then_some(n as u32)
}

/// The five XML entities, the ones declared in the DOCTYPE, and the numeric references fast-xml-parser
/// removes by default (null, surrogates and, in XML 1.0, control characters).
fn decode_entities(s: &str, xml_1_1: bool, declared: &[(String, String)]) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut last = 0;
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '&' {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < chars.len() && chars[j] != ';' && j - i <= 32 {
            j += 1;
        }
        if j >= chars.len() || chars[j] != ';' || j == i + 1 {
            i += 1;
            continue;
        }
        let token: String = chars[i + 1..j].iter().collect();
        let replacement = match token.as_str() {
            "amp" => Some("&".to_owned()),
            "apos" => Some("'".to_owned()),
            "gt" => Some(">".to_owned()),
            "lt" => Some("<".to_owned()),
            "quot" => Some("\"".to_owned()),
            _ if token.starts_with('#') => {
                let (digits, radix) = match token.chars().nth(1) {
                    Some('x') | Some('X') => (&token[2..], 16),
                    _ => (&token[1..], 10),
                };
                match js_parse_int_radix(digits, radix) {
                    Some(0 | 0xD800..=0xDFFF) => Some(String::new()),
                    Some(1..=0x1F)
                        if !matches!(js_parse_int_radix(digits, radix), Some(9 | 10 | 13))
                            && !xml_1_1 =>
                    {
                        Some(String::new())
                    }
                    _ => None,
                }
            }
            _ => declared
                .iter()
                .find(|(name, _)| *name == token)
                .map(|(_, value)| value.clone()),
        };
        if let Some(replacement) = replacement {
            out.extend(chars[last..i].iter());
            out.push_str(&replacement);
            last = j + 1;
            i = last;
        } else {
            i += 1;
        }
    }
    out.extend(chars[last..].iter());
    out
}

/// `parseTextData`: trimmed, entity-decoded, then `true`/`false`/number/string; empty text gives `None`.
fn parse_text_data(
    text: &str,
    trim: bool,
    decode: bool,
    xml_1_1: bool,
    declared: &[(String, String)],
) -> Option<XmlVal> {
    let val = if trim { js_trim(text) } else { text };
    if val.is_empty() {
        return None;
    }
    let val = if decode {
        decode_entities(val, xml_1_1, declared)
    } else {
        val.to_owned()
    };
    Some(match val.as_str() {
        "true" => XmlVal::Bool(true),
        "false" => XmlVal::Bool(false),
        _ => strnum(&val),
    })
}

/// `buildAttributesMap`: `name="value"` pairs (values trimmed and decoded). The `version` of an `<?xml>`
/// declaration is returned so the entity decoder knows the XML version.
fn parse_attributes(
    tag_exp: &str,
    xml_1_1: &mut bool,
    declared: &[(String, String)],
) -> Vec<(String, String)> {
    let chars: Vec<char> = tag_exp.chars().collect();
    let mut attrs = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        while i < chars.len() && is_js_ws(chars[i]) {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        let name_start = i;
        while i < chars.len() && !is_js_ws(chars[i]) && chars[i] != '=' {
            i += 1;
        }
        let name: String = chars[name_start..i].iter().collect();
        if name.is_empty() {
            i += 1;
            continue;
        }
        while i < chars.len() && is_js_ws(chars[i]) {
            i += 1;
        }
        if chars.get(i) != Some(&'=') {
            continue; // boolean attributes are not allowed by default
        }
        i += 1;
        while i < chars.len() && is_js_ws(chars[i]) {
            i += 1;
        }
        let Some(quote) = chars.get(i).copied() else {
            break;
        };
        if quote != '"' && quote != '\'' {
            continue;
        }
        i += 1;
        let value_start = i;
        while i < chars.len() && chars[i] != quote {
            i += 1;
        }
        let value: String = chars[value_start..i.min(chars.len())].iter().collect();
        let value = decode_entities(js_trim(&value), *xml_1_1, declared);
        if name == "version" {
            *xml_1_1 = js_to_number_str(&value) == 1.1;
        }
        attrs.push((name, value));
        i += 1;
    }
    attrs
}

/// A DOCTYPE declaration is skipped; internal `<!ENTITY name "value">` declarations are collected.
fn read_doctype(chars: &[char], i: usize) -> Result<(usize, Vec<(String, String)>), EdlError> {
    let starts = |at: usize, s: &str| chars[at..].starts_with(&s.chars().collect::<Vec<_>>());
    if !starts(i + 2, "DOCTYPE") {
        return Err(EdlError::Message("Invalid Tag instead of DOCTYPE".into()));
    }
    let mut entities = Vec::new();
    let mut i = i + 9;
    let mut angle_brackets = 1usize;
    let mut has_body = false;
    let mut comment = false;
    let mut quote: Option<char> = None;
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if !has_body && !comment && (c == '"' || c == '\'') {
            quote = Some(c);
        } else if c == '<' && !comment {
            if has_body && starts(i, "!ENTITY") {
                i += 7;
                while i < chars.len() && is_js_ws(chars[i]) {
                    i += 1;
                }
                let name_start = i;
                while i < chars.len() && !is_js_ws(chars[i]) && chars[i] != '"' && chars[i] != '\''
                {
                    i += 1;
                }
                let name: String = chars[name_start..i].iter().collect();
                while i < chars.len() && is_js_ws(chars[i]) {
                    i += 1;
                }
                let following: String = chars[i..(i + 6).min(chars.len())].iter().collect();
                if following.to_uppercase() == "SYSTEM" {
                    return Err(EdlError::Message(
                        "External entities are not supported".into(),
                    ));
                }
                if chars.get(i) == Some(&'%') {
                    return Err(EdlError::Message(
                        "Parameter entities are not supported".into(),
                    ));
                }
                if let Some(q) = chars.get(i).copied() {
                    if q == '"' || q == '\'' {
                        i += 1;
                        let value_start = i;
                        while i < chars.len() && chars[i] != q {
                            i += 1;
                        }
                        let value: String = chars[value_start..i.min(chars.len())].iter().collect();
                        if !value.contains('&') && entities.len() < 1000 {
                            entities.push((name, value));
                        }
                    }
                }
            } else if has_body
                && (starts(i, "!ELEMENT") || starts(i, "!ATTLIST") || starts(i, "!NOTATION"))
            {
                // not supported, skipped
            } else if starts(i, "!--") {
                comment = true;
            } else {
                return Err(EdlError::Message("Invalid DOCTYPE".into()));
            }
            angle_brackets += 1;
        } else if c == '>' {
            if comment {
                if chars.get(i.wrapping_sub(1)) == Some(&'-')
                    && chars.get(i.wrapping_sub(2)) == Some(&'-')
                {
                    comment = false;
                    angle_brackets -= 1;
                }
            } else {
                angle_brackets -= 1;
            }
            if angle_brackets == 0 {
                return Ok((i, entities));
            }
        } else if c == '[' {
            has_body = true;
        }
        i += 1;
    }
    Err(EdlError::Message("Unclosed DOCTYPE".into()))
}

/// Repeated element names become arrays, in document order.
fn xml_push(fields: &mut Vec<(String, XmlVal)>, key: &str, val: XmlVal) {
    if let Some(existing) = fields.iter_mut().rev().find(|(k, _)| k == key) {
        match &mut existing.1 {
            XmlVal::Arr(items) => items.push(val),
            other => existing.1 = XmlVal::Arr(vec![other.clone(), val]),
        }
        return;
    }
    fields.push((key.to_owned(), val));
}

/// `node2json.js compress`: children grouped by name (repeated names become arrays), `#text` joined, a
/// lone text collapsed to its value, attributes kept as `@_name` keys.
fn compress(node: &XmlNode) -> XmlVal {
    let mut fields: Vec<(String, XmlVal)> = Vec::new();
    let mut text: Option<XmlVal> = None;
    for child in &node.children {
        if child.tagname == "#text" {
            text = Some(match text {
                None => child.text.clone(),
                Some(prev) => XmlVal::Str(format!(
                    "{}{}",
                    xml_to_js_string(&prev),
                    xml_to_js_string(&child.text)
                )),
            });
            continue;
        }
        let mut val = compress(child);
        let XmlVal::Obj(val_fields) = &mut val else {
            unreachable!("compress always builds an object")
        };
        if !child.attrs.is_empty() {
            val_fields.extend(
                child
                    .attrs
                    .iter()
                    .map(|(k, v)| (format!("@_{k}"), XmlVal::Str(v.clone()))),
            );
        } else if val_fields.len() == 1 && val_fields[0].0 == "#text" {
            val = val_fields.swap_remove(0).1;
        } else if val_fields.is_empty() {
            val = XmlVal::Str(String::new());
        }
        xml_push(&mut fields, &child.tagname, val);
    }
    match text {
        Some(XmlVal::Str(t)) if !t.is_empty() => fields.push(("#text".into(), XmlVal::Str(t))),
        Some(t) => fields.push(("#text".into(), t)),
        None => {}
    }
    XmlVal::Obj(fields)
}

/// `new XMLParser({ ignoreAttributes }).parse(xmlStr)` for well-formed XML.
fn xml_parse(xml_str: &str, ignore_attributes: bool) -> Result<XmlVal, EdlError> {
    let chars: Vec<char> = xml_str
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .collect();
    let mut xml_1_1 = false;
    let mut doctype_found = false;
    let mut declared: Vec<(String, String)> = Vec::new();
    let mut stack: Vec<XmlNode> = Vec::new();
    let mut current = new_node("!xml");
    let mut text_data = String::new();
    let save_text = |current: &mut XmlNode,
                     text_data: &mut String,
                     declared: &[(String, String)],
                     xml_1_1: bool| {
        if text_data.is_empty() {
            return;
        }
        if let Some(val) = parse_text_data(text_data, true, true, xml_1_1, declared) {
            if !matches!(&val, XmlVal::Str(s) if s.is_empty()) {
                current.children.push(XmlNode {
                    tagname: "#text".into(),
                    attrs: Vec::new(),
                    text: val,
                    children: Vec::new(),
                });
            }
        }
        text_data.clear();
    };
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '<' {
            text_data.push(chars[i]);
            i += 1;
            continue;
        }
        match chars.get(i + 1) {
            // Closing tag: the current node is completed (whatever its name).
            Some('/') => {
                let close = find_seq(&chars, i, ">")
                    .ok_or_else(|| EdlError::Message("Closing Tag is not closed.".into()))?;
                save_text(&mut current, &mut text_data, &declared, xml_1_1);
                let done = match stack.pop() {
                    Some(parent) => std::mem::replace(&mut current, parent),
                    None => std::mem::replace(&mut current, new_node("!xml")),
                };
                current.children.push(done);
                i = close + 1;
            }
            // Processing instruction (the `<?xml … ?>` declaration included) becomes an element.
            Some('?') => {
                let (tag_exp, close) = read_tag_exp(&chars, i + 1, "?>")
                    .ok_or_else(|| EdlError::Message("Pi Tag is not closed.".into()))?;
                save_text(&mut current, &mut text_data, &declared, xml_1_1);
                let mut attrs = parse_attributes(&tag_exp, &mut xml_1_1, &declared);
                if ignore_attributes {
                    attrs.clear();
                }
                let tag_name = tag_exp.split(is_js_ws).next().unwrap_or("").to_owned();
                let mut child = new_node(&tag_name);
                if tag_name != tag_exp {
                    child.attrs = attrs;
                }
                child.children.push(XmlNode {
                    tagname: "#text".into(),
                    attrs: Vec::new(),
                    text: XmlVal::Str(String::new()),
                    children: Vec::new(),
                });
                current.children.push(child);
                i = close + 2;
            }
            Some('!') if chars.get(i + 2) == Some(&'-') && chars.get(i + 3) == Some(&'-') => {
                let end = find_seq(&chars, i + 4, "-->")
                    .ok_or_else(|| EdlError::Message("Comment is not closed.".into()))?;
                i = end + 3;
            }
            Some('!') if chars.get(i + 2) == Some(&'D') => {
                if doctype_found {
                    return Err(EdlError::Message(
                        "Multiple DOCTYPE declarations found.".into(),
                    ));
                }
                doctype_found = true;
                let (end, entities) = read_doctype(&chars, i)?;
                declared.extend(entities);
                i = end + 1;
            }
            Some('!') if chars.get(i + 2) == Some(&'[') => {
                let close = find_seq(&chars, i, "]]>")
                    .ok_or_else(|| EdlError::Message("CDATA is not closed.".into()))?;
                let content: String = chars[i + 9..close].iter().collect();
                save_text(&mut current, &mut text_data, &declared, xml_1_1);
                let val = parse_text_data(&content, false, false, xml_1_1, &declared)
                    .unwrap_or(XmlVal::Str(String::new()));
                current.children.push(XmlNode {
                    tagname: "#text".into(),
                    attrs: Vec::new(),
                    text: val,
                    children: Vec::new(),
                });
                i = close + 3;
            }
            // Opening tag.
            Some(_) => {
                let (tag_exp, close) = read_tag_exp(&chars, i + 1, ">").ok_or_else(|| {
                    let context: String = chars[i.saturating_sub(50)..(i + 50).min(chars.len())]
                        .iter()
                        .collect();
                    EdlError::Message(format!(
                        "readTagExp returned undefined at position {}. Context: \"{}\"",
                        utf16_len(&chars[..i]),
                        context
                    ))
                })?;
                let (tag_name, rest) = match tag_exp.find(is_js_ws) {
                    Some(sep) => (
                        tag_exp[..sep].to_owned(),
                        js_trim_start(&tag_exp[sep + 1..]).to_owned(),
                    ),
                    None => (tag_exp.clone(), String::new()),
                };
                if tag_name == "#text" {
                    return Err(EdlError::Message(format!("Invalid tag name: {tag_name}")));
                }
                if current.tagname != "!xml" {
                    save_text(&mut current, &mut text_data, &declared, xml_1_1);
                }
                let mut rest = rest;
                let mut tag_name = tag_name;
                // `<name/>` (no attributes) carries the slash in its name; `<name a="b"/>` in the expression.
                let self_closing = tag_exp.ends_with('/');
                if self_closing {
                    if tag_name.ends_with('/') {
                        tag_name.pop();
                        rest = tag_name.clone();
                    } else {
                        rest.pop();
                    }
                }
                let mut child = new_node(&tag_name);
                if tag_name != rest && !ignore_attributes {
                    child.attrs = parse_attributes(&rest, &mut xml_1_1, &declared);
                }
                text_data.clear();
                i = close + 1;
                if self_closing {
                    current.children.push(child);
                } else {
                    stack.push(std::mem::replace(&mut current, child));
                }
            }
            None => {
                text_data.push('<');
                i += 1;
            }
        }
    }
    // Tags left open at the end of the input are closed implicitly (fast-xml-parser is lenient here).
    save_text(&mut current, &mut text_data, &declared, xml_1_1);
    while let Some(parent) = stack.pop() {
        let done = std::mem::replace(&mut current, parent);
        current.children.push(done);
    }
    Ok(compress(&current))
}

/// `parseXmeml`: the `clipitem`s of the first video track of the sequence (`project/children/sequence` or
/// `sequence`), `in`/`out` divided by the rate's `timebase`.
pub fn parse_xmeml(xml_str: &str) -> Result<Vec<Segment>, EdlError> {
    let xml = xml_parse(xml_str, true)?;
    let xmeml = xml
        .get("xmeml")
        .filter(|x| x.truthy())
        .ok_or_else(|| EdlError::Message("Root element <xmeml> not found in file".into()))?;
    // `if (xmeml.project?.children?.sequence) … else if (xmeml.sequence) …`: an empty `<sequence/>` parses
    // to `""`, which is falsy.
    let sequence = xmeml
        .get("project")
        .and_then(|p| p.get("children"))
        .and_then(|c| c.get("sequence"))
        .filter(|s| s.truthy())
        .or_else(|| xmeml.get("sequence").filter(|s| s.truthy()))
        .ok_or_else(|| EdlError::Message("No <sequence> element found".into()))?;
    let track = sequence
        .get("media")
        .and_then(|m| m.get("video"))
        .and_then(|v| v.get("track"))
        .filter(|t| t.truthy())
        .ok_or_else(|| EdlError::Message("No <track> element found".into()))?;
    let main_track = match track {
        XmlVal::Arr(tracks) => tracks.first(),
        other => Some(other),
    };
    let mut out = Vec::new();
    for item in XmlVal::list(main_track.and_then(|t| t.get("clipitem"))) {
        let Some(rate) = item.get("rate") else {
            return Err(EdlError::TypeError(
                "Cannot read properties of undefined (reading 'timebase')".into(),
            ));
        };
        let timebase = rate
            .get("timebase")
            .map(XmlVal::to_number)
            .unwrap_or(f64::NAN);
        let start = item.get("in").map(XmlVal::to_number).unwrap_or(f64::NAN) / timebase;
        let end = item.get("out").map(XmlVal::to_number).unwrap_or(f64::NAN) / timebase;
        out.push(segment(start, Some(end), None, None));
    }
    Ok(out)
}

/// FCPXML time attribute: `num/dens` or `decimal` seconds.
fn fcpxml_get_time(s: &str) -> Result<f64, EdlError> {
    static RATIONAL_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^([0-9]+)/([0-9]+)s$").expect("valid regex"));
    static SECONDS_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^([0-9]+(?:\.[0-9]+)?)s$").expect("valid regex"));
    if let Some(m) = RATIONAL_RE.captures(s) {
        return Ok(
            js_parse_int_10(&m[1]).unwrap_or(f64::NAN) / js_parse_int_10(&m[2]).unwrap_or(f64::NAN)
        );
    }
    if let Some(m) = SECONDS_RE.captures(s) {
        return Ok(js_parse_float(&m[1]).unwrap_or(f64::NAN));
    }
    Err(EdlError::Message("Invalid attribute".into()))
}

/// `parseFcpXml`: the `asset-clip`s of the first sequence's spine, `start` (default 0) to
/// `start + duration` from their attributes.
pub fn parse_fcpxml(xml_str: &str) -> Result<Vec<Segment>, EdlError> {
    let xml = xml_parse(xml_str, false)?;
    let fcpxml = xml
        .get("fcpxml")
        .filter(|x| x.truthy())
        .ok_or_else(|| EdlError::Message("Root element <fcpxml> not found in file".into()))?;
    let clips = fcpxml
        .get("library")
        .and_then(|l| l.get("event"))
        .and_then(|e| e.get("project"))
        .and_then(|p| p.get("sequence"))
        .and_then(|s| s.get("spine"))
        .and_then(|s| s.get("asset-clip"));
    let mut out = Vec::new();
    for clip in XmlVal::list(clips) {
        let attribute = |name: &str| match clip.get(name) {
            Some(XmlVal::Str(s)) => Some(s.as_str()),
            _ => None,
        };
        let start = match attribute("@_start") {
            Some(s) => fcpxml_get_time(s)?,
            None => 0.0,
        };
        let duration = fcpxml_get_time(
            attribute("@_duration").ok_or_else(|| EdlError::Message("Missing attribute".into()))?,
        )?;
        out.push(segment(start, Some(start + duration), None, None));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// YouTube chapters, SRT, DV Analyzer
// ---------------------------------------------------------------------------------------------

static YOUTUBE_NAME_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"^[{JS_WS}-]+([^\n]*)$")).expect("valid regex"));
static CRLF_SPLIT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\r?\n").expect("valid regex"));

/// `parseYouTube`: lines of `time name` sorted by time; each chapter ends at the next one (the last is a
/// marker) and zero-length chapters are dropped.
pub fn parse_youtube(s: &str) -> Vec<Segment> {
    let mut lines: Vec<(f64, String)> = Vec::new();
    for line in CRLF_SPLIT_RE.split(s) {
        let Some((time, rest)) = parse_time(line) else {
            continue;
        };
        let Some(m) = YOUTUBE_NAME_RE.captures(rest) else {
            continue;
        };
        lines.push((
            time,
            m.get(1).map(|g| g.as_str().to_owned()).unwrap_or_default(),
        ));
    }
    // lodash sortBy is stable.
    lines.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(Ordering::Equal));
    lines
        .iter()
        .enumerate()
        .filter(|(i, (time, _))| lines.get(i + 1).map(|l| l.0) != Some(*time))
        .map(|(i, (time, name))| {
            segment(
                *time,
                lines.get(i + 1).map(|l| l.0),
                Some(name.clone()),
                None,
            )
        })
        .collect()
}

/// One subtitle of `parseSrt`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SrtCue {
    pub start: f64,
    pub end: f64,
    pub lines: Vec<String>,
    pub index: Option<f64>,
}

/// `parseSrt`: numbered `HH:MM:SS,mmm --> HH:MM:SS,mmm` blocks separated by blank lines (text lines may
/// span several lines); blocks without a number are ignored.
pub fn parse_srt(text: &str) -> Vec<SrtCue> {
    static ARROW_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^([0-9]+:[0-9]+:[0-9]+[,.][0-9]+\s+)-->(\s+[0-9]+:[0-9]+:[0-9]+[,.][0-9]+)$")
            .expect("valid regex")
    });
    static NUMBER_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[0-9]+$").expect("valid regex"));
    let mut ret = Vec::new();
    let mut cue = SrtCue {
        start: 0.0,
        end: 0.0,
        lines: Vec::new(),
        index: None,
    };
    let mut open = false;
    let flush = |cue: &mut SrtCue, open: &mut bool, ret: &mut Vec<SrtCue>| {
        if *open && !cue.lines.is_empty() {
            ret.push(std::mem::replace(
                cue,
                SrtCue {
                    start: 0.0,
                    end: 0.0,
                    lines: Vec::new(),
                    index: None,
                },
            ));
        }
        cue.lines.clear();
        cue.index = None;
        *open = false;
    };
    for line_raw in CRLF_SPLIT_RE.split(js_trim(text)) {
        let line = js_trim(line_raw);
        if line.is_empty() {
            flush(&mut cue, &mut open, &mut ret);
        } else if cue.index.is_some_and(|i| i > 0.0) {
            if let Some(m) = ARROW_RE.captures(line) {
                cue.start = parse_time(&m[1].replace(',', ".")).map_or(f64::NAN, |(t, _)| t);
                cue.end = parse_time(&m[2].replace(',', ".")).map_or(f64::NAN, |(t, _)| t);
                open = true;
            } else if open {
                cue.lines.push(line.to_owned());
            }
        } else if NUMBER_RE.is_match(line) {
            if let Some(parsed) = js_parse_int_10(line).filter(|p| *p > 0.0) {
                cue.index = Some(parsed);
            }
        }
    }
    flush(&mut cue, &mut open, &mut ret);
    ret
}

/// `parseSrtToSegments`: the subtitle text (lines joined with CRLF) as the name, the number as the `index` tag.
pub fn parse_srt_to_segments(text: &str) -> Vec<Segment> {
    parse_srt(text)
        .into_iter()
        .map(|cue| {
            segment(
                cue.start,
                Some(cue.end),
                Some(cue.lines.join("\r\n")),
                Some(
                    cue.index
                        .map(|i| BTreeMap::from([("index".to_owned(), js_number_to_string(i))]))
                        .unwrap_or_default(),
                ),
            )
        })
        .collect()
}

/// `formatSrt`: CRLF subtitle blocks; a marker's end is `00:00:00,000`, an empty name becomes `-`.
pub fn format_srt(segments: &[Segment]) -> String {
    let time = |t: Option<f64>| format_duration(t, true, false, false, None).replace('.', ",");
    segments
        .iter()
        .enumerate()
        .map(|(i, seg)| {
            format!(
                "{}{}\r\n{} --> {}\r\n{}\r\n",
                if i > 0 { "\r\n" } else { "" },
                i + 1,
                time(Some(seg.start)),
                time(seg.end),
                if seg.name.is_empty() { "-" } else { &seg.name }
            )
        })
        .collect()
}

static DV_HEADER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"^Absolute time[{JS_WS}]+DV timecode range[{JS_WS}]+Recorded date/time range[{JS_WS}]+Frame range[{JS_WS}]*$")).expect("valid regex")
});
static DV_ROW_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"^([0-9]{{2}}):([0-9]{{2}}):([0-9]{{2}}).([0-9]{{3}})[{JS_WS}]+([^{JS_WS}]+)[{JS_WS}]+-[{JS_WS}]+([^{JS_WS}]+)[{JS_WS}]+([^{JS_WS}]+[{JS_WS}]+[^{JS_WS}]+)[{JS_WS}]+-[{JS_WS}]+([^{JS_WS}]+[{JS_WS}]+[^{JS_WS}]+)")).expect("valid regex")
});

/// `parseDvAnalyzerSummaryTxt`: the table below the `Absolute time … Frame range` header; each row is a
/// segment ending at the next row's time, named by its recorded start and tagged with the recorded range.
pub fn parse_dv_analyzer_summary_txt(txt: &str) -> Vec<Segment> {
    let mut header_found = false;
    let mut times: Vec<(f64, String, String)> = Vec::new();
    for line in CRLF_SPLIT_RE.split(txt) {
        if header_found {
            let Some(m) = DV_ROW_RE.captures(line) else {
                break;
            };
            let (h, mins, s, ms) = (
                js_parse_int_10(&m[1]),
                js_parse_int_10(&m[2]),
                js_parse_int_10(&m[3]),
                js_parse_int_10(&m[4]),
            );
            let total = match (h, mins, s, ms) {
                (Some(h), Some(mins), Some(s), Some(ms)) => {
                    s + ((mins + (h * 60.0)) * 60.0) + (ms / 1000.0)
                }
                _ => f64::NAN,
            };
            times.push((total, m[7].to_owned(), m[8].to_owned()));
        }
        if DV_HEADER_RE.is_match(line) {
            header_found = true;
        }
    }
    times
        .iter()
        .enumerate()
        .map(|(i, (time, recorded_start, recorded_end))| {
            segment(
                *time,
                times.get(i + 1).map(|t| t.0),
                Some(recorded_start.clone()),
                Some(BTreeMap::from([
                    ("recordedStart".to_owned(), recorded_start.clone()),
                    ("recordedEnd".to_owned(), recorded_end.clone()),
                ])),
            )
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// OpenTimelineIO
// ---------------------------------------------------------------------------------------------

/// `parseOtio`: validates the timeline schema (a `ZodError` on any violation) and maps every clip of every
/// track to a segment; `otioTrack`/`otioClip` tags hold the schema names without `Track.`/`Clip.`.
pub fn parse_otio(data: &Value) -> Result<Vec<Segment>, EdlError> {
    let data = js_val_from_json(data);
    let mut issues = Vec::new();
    let key = |path: &[&str]| {
        path.iter()
            .map(|p| Value::String((*p).into()))
            .collect::<Vec<_>>()
    };
    if z_object(&data, &[], &mut issues) {
        z_string_prefix(
            data.get_or_undefined("OTIO_SCHEMA"),
            "Timeline.",
            "Invalid OTIO schema",
            key(&["OTIO_SCHEMA"]),
            &mut issues,
        );
        z_string(data.get_or_undefined("name"), &key(&["name"]), &mut issues);
        let tracks = data.get_or_undefined("tracks");
        if z_object(tracks, &key(&["tracks"]), &mut issues) {
            z_string_prefix(
                tracks.get_or_undefined("OTIO_SCHEMA"),
                "Stack.",
                "Invalid OTIO schema for tracks",
                key(&["tracks", "OTIO_SCHEMA"]),
                &mut issues,
            );
            if let Some(track_list) = z_array(
                tracks.get_or_undefined("children"),
                &key(&["tracks", "children"]),
                &mut issues,
            ) {
                for (track_index, track) in track_list.iter().enumerate() {
                    let track_path = key(&["tracks", "children"]);
                    let track_path = path_with(&track_path, Value::Number(track_index.into()));
                    if !z_object(track, &track_path, &mut issues) {
                        continue;
                    }
                    z_string_prefix(
                        track.get_or_undefined("OTIO_SCHEMA"),
                        "Track.",
                        "Invalid OTIO schema for track",
                        path_with(&track_path, Value::String("OTIO_SCHEMA".into())),
                        &mut issues,
                    );
                    let Some(clip_list) = z_array(
                        track.get_or_undefined("children"),
                        &path_with(&track_path, Value::String("children".into())),
                        &mut issues,
                    ) else {
                        continue;
                    };
                    for (clip_index, clip) in clip_list.iter().enumerate() {
                        let clip_path = path_with(
                            &path_with(&track_path, Value::String("children".into())),
                            Value::Number(clip_index.into()),
                        );
                        if !z_object(clip, &clip_path, &mut issues) {
                            continue;
                        }
                        z_string_prefix(
                            clip.get_or_undefined("OTIO_SCHEMA"),
                            "Clip.",
                            "Invalid OTIO schema for clip",
                            path_with(&clip_path, Value::String("OTIO_SCHEMA".into())),
                            &mut issues,
                        );
                        z_string(
                            clip.get_or_undefined("name"),
                            &path_with(&clip_path, Value::String("name".into())),
                            &mut issues,
                        );
                        let source_range_path =
                            path_with(&clip_path, Value::String("source_range".into()));
                        let source_range = clip.get_or_undefined("source_range");
                        if !z_object(source_range, &source_range_path, &mut issues) {
                            continue;
                        }
                        for part in ["start_time", "duration"] {
                            let part_path =
                                path_with(&source_range_path, Value::String(part.into()));
                            let part_value = source_range.get_or_undefined(part);
                            if !z_object(part_value, &part_path, &mut issues) {
                                continue;
                            }
                            z_number(
                                part_value.get_or_undefined("value"),
                                &path_with(&part_path, Value::String("value".into())),
                                &mut issues,
                            );
                            z_number(
                                part_value.get_or_undefined("rate"),
                                &path_with(&part_path, Value::String("rate".into())),
                                &mut issues,
                            );
                        }
                    }
                }
            }
        }
    }
    if !issues.is_empty() {
        return Err(EdlError::Zod(issues));
    }
    let strip_prefix =
        |schema: &str, prefix: &str| schema.strip_prefix(prefix).unwrap_or(schema).to_owned();
    let ratio = |v: &JsVal| {
        v.get_or_undefined("value").as_f64().unwrap_or(f64::NAN)
            / v.get_or_undefined("rate").as_f64().unwrap_or(f64::NAN)
    };
    let mut out = Vec::new();
    for track in data
        .get_or_undefined("tracks")
        .get_or_undefined("children")
        .as_arr()
        .into_iter()
        .flatten()
    {
        let track_schema = track
            .get_or_undefined("OTIO_SCHEMA")
            .as_str()
            .unwrap_or_default();
        for clip in track
            .get_or_undefined("children")
            .as_arr()
            .into_iter()
            .flatten()
        {
            let start = ratio(
                clip.get_or_undefined("source_range")
                    .get_or_undefined("start_time"),
            );
            let duration = ratio(
                clip.get_or_undefined("source_range")
                    .get_or_undefined("duration"),
            );
            out.push(segment(
                start,
                Some(start + duration),
                Some(
                    clip.get_or_undefined("name")
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                ),
                Some(BTreeMap::from([
                    ("otioTrack".to_owned(), strip_prefix(track_schema, "Track.")),
                    (
                        "otioClip".to_owned(),
                        strip_prefix(
                            clip.get_or_undefined("OTIO_SCHEMA")
                                .as_str()
                                .unwrap_or_default(),
                            "Clip.",
                        ),
                    ),
                ])),
            ));
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// DJI GPS (the GPS map reads these from DJI subtitle tracks)
// ---------------------------------------------------------------------------------------------

/// `parseDjiGps1` result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DjiGps1 {
    pub f: String,
    pub ss: f64,
    pub iso: f64,
    pub ev: f64,
    pub dzoom: Option<f64>,
    pub lng: f64,
    pub lat: f64,
    pub alt: f64,
    pub distance: f64,
    pub height: f64,
    pub horizontal_speed: f64,
    pub vertical_speed: f64,
}

static DJI1_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^[{JS_WS}]*([^,]+),[{JS_WS}]*SS[{JS_WS}]+([^,]+),[{JS_WS}]*ISO[{JS_WS}]+([^,]+),[{JS_WS}]*EV[{JS_WS}]+([^,]+)(?:,[{JS_WS}]*DZOOM[{JS_WS}]+([^,]+))?,[{JS_WS}]*GPS[{JS_WS}]+\(([^,]+),[{JS_WS}]*([^,]+),[{JS_WS}]*([^,]+)\),[{JS_WS}]*D[{JS_WS}]+([^m]+)m,[{JS_WS}]*H[{JS_WS}]+([^m]+)m,[{JS_WS}]*H\.S[{JS_WS}]+([^m]+)m/s,[{JS_WS}]*V\.S[{JS_WS}]+([^m]+)m/s[{JS_WS}]*$"
    ))
    .expect("valid regex")
});

/// `parseDjiGps1`: the telemetry line of older DJI firmwares (`F/2.8, SS …, GPS (lng, lat, alt), …`);
/// `None` when the first line does not match.
pub fn parse_dji_gps1(lines: &[String]) -> Option<DjiGps1> {
    let m = DJI1_RE.captures(lines.first()?)?;
    let float = |i: usize| js_parse_float(&m[i]).unwrap_or(f64::NAN);
    Some(DjiGps1 {
        f: m[1].to_owned(),
        ss: float(2),
        iso: js_parse_int_10(&m[3]).unwrap_or(f64::NAN),
        ev: float(4),
        dzoom: m
            .get(5)
            .map(|g| js_parse_float(g.as_str()).unwrap_or(f64::NAN)),
        lng: float(6),
        lat: float(7),
        alt: float(8),
        distance: float(9),
        height: float(10),
        horizontal_speed: float(11),
        vertical_speed: float(12),
    })
}

/// `parseDjiGps2` result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DjiGps2 {
    /// `None` when the altitude is not a number.
    pub altitude: Option<f64>,
    pub lat: f64,
    pub lng: f64,
}

static DJI2_PAIRS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([^\s:\[\]]+\s*:\s*[^\s\]]+)+").expect("valid regex"));

/// `parseDjiGps2`: the third line of a DJI Air 3 subtitle (`<font>` HTML block) holds `latitude`,
/// `longitude` and `abs_alt` pairs. `Ok(None)` when the line has no pairs.
pub fn parse_dji_gps2(lines: &[String]) -> Result<Option<DjiGps2>, EdlError> {
    let xml = xml_parse(&lines.join("\n"), true)?;
    let Some(XmlVal::Str(font)) = xml.get("font") else {
        return Err(EdlError::Invariant(String::new()));
    };
    let Some(line) = font.split('\n').nth(2) else {
        return Err(EdlError::Invariant(String::new()));
    };
    let pairs: Vec<&str> = DJI2_PAIRS_RE.find_iter(line).map(|m| m.as_str()).collect();
    if pairs.is_empty() {
        return Ok(None);
    }
    let mut records: BTreeMap<String, String> = BTreeMap::new();
    for matched in pairs {
        let parts: Vec<&str> = matched.split(':').collect();
        if parts.len() != 2 {
            continue;
        }
        records.insert(js_trim(parts[0]).to_owned(), js_trim(parts[1]).to_owned());
    }
    let record = |name: &str| {
        records
            .get(name)
            .map(|v| js_parse_float(v).unwrap_or(f64::NAN))
            .unwrap_or(f64::NAN)
    };
    let altitude = record("abs_alt");
    let lat = record("latitude");
    let lng = record("longitude");
    if lat.is_nan() || lng.is_nan() {
        return Err(EdlError::Invariant(String::new()));
    }
    Ok(Some(DjiGps2 {
        altitude: (!altitude.is_nan()).then_some(altitude),
        lat,
        lng,
    }))
}

// ---------------------------------------------------------------------------------------------
// Export
// ---------------------------------------------------------------------------------------------

fn tags_column_names(segments: &[Segment]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for seg in segments {
        if let Some(tags) = &seg.tags {
            for key in tags.keys() {
                if !names.contains(key) {
                    names.push(key.clone());
                }
            }
        }
    }
    // lodash sortBy: code-unit order, stable.
    names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    names
}

/// `csv-stringify` defaults: quote a value holding the delimiter, a quote or LF; `""` escapes a quote; LF
/// after every record.
pub fn csv_stringify(rows: &[Vec<String>], delimiter: &str) -> String {
    let mut out = String::new();
    for row in rows {
        for (i, value) in row.iter().enumerate() {
            if !value.is_empty() {
                let should_quote =
                    value.contains(delimiter) || value.contains('"') || value.contains('\n');
                let quoted_value = if value.contains('"') {
                    value.replace('"', "\"\"")
                } else {
                    value.clone()
                };
                if should_quote {
                    out.push('"');
                    out.push_str(&quoted_value);
                    out.push('"');
                } else {
                    out.push_str(&quoted_value);
                }
            }
            if i + 1 != row.len() {
                out.push_str(delimiter);
            }
        }
        out.push('\n');
    }
    out
}

/// `segmentToColumns`: `Start,End,Name` plus one column per tag name (sorted), every segment a row.
fn segment_to_columns(
    segments: &[Segment],
    format_time: &dyn Fn(Option<f64>) -> String,
) -> Vec<Vec<String>> {
    let tag_names = tags_column_names(segments);
    let mut rows = vec![["Start", "End", "Name"]
        .into_iter()
        .map(str::to_owned)
        .chain(tag_names.iter().cloned())
        .collect::<Vec<_>>()];
    for seg in segments {
        let mut row = vec![
            format_time(Some(seg.start)),
            format_time(seg.end),
            seg.name.clone(),
        ];
        for key in &tag_names {
            row.push(
                seg.tags
                    .as_ref()
                    .and_then(|t| t.get(key))
                    .cloned()
                    .unwrap_or_default(),
            );
        }
        rows.push(row);
    }
    rows
}

fn format_csv(
    segments: &[Segment],
    format_time: &dyn Fn(Option<f64>) -> String,
    delimiter: &str,
) -> String {
    csv_stringify(&segment_to_columns(segments, format_time), delimiter)
}

/// `formatCsvSeconds`: seconds as JavaScript prints them; a marker's end is the literal `undefined`.
pub fn format_csv_seconds(cut_segments: &[Segment]) -> String {
    format_csv(
        cut_segments,
        &|t| {
            t.map(js_number_to_string)
                .unwrap_or_else(|| "undefined".into())
        },
        ",",
    )
}

/// `formatCsvHuman`: `HH:MM:SS.mmm`, empty for a marker's end.
pub fn format_csv_human(cut_segments: &[Segment]) -> String {
    format_csv(cut_segments, &safe_format_duration, ",")
}

/// `formatTsvHuman`: `formatCsvHuman` with tabs.
pub fn format_tsv_human(cut_segments: &[Segment]) -> String {
    format_csv(cut_segments, &safe_format_duration, "\t")
}

/// `formatCsvFrames`: frame numbers from `get_frame_count` (empty for markers or without a frame rate).
pub fn format_csv_frames(
    cut_segments: &[Segment],
    get_frame_count: &dyn Fn(f64) -> Option<f64>,
) -> String {
    format_csv(
        cut_segments,
        &|t| {
            t.and_then(get_frame_count)
                .map(js_number_to_string)
                .unwrap_or_default()
        },
        ",",
    )
}

/// `safeFormatDuration`: `formatDuration` with `undefined` meaning empty.
fn safe_format_duration(seconds: Option<f64>) -> String {
    seconds
        .map(|s| format_duration(Some(s), true, false, false, None))
        .unwrap_or_default()
}

/// `formatYouTube`: `M:SS name` lines (hours only when needed, no fraction).
pub fn format_youtube(segments: &[Segment]) -> String {
    segments
        .iter()
        .map(|segment| {
            let time_str = format_duration(Some(segment.start), false, true, false, None);
            if segment.name.is_empty() {
                time_str
            } else {
                format!("{time_str} {}", segment.name)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// ---------------------------------------------------------------------------------------------
// Dispatch (edlStore.ts readEdlFile, getImportProjectType)
// ---------------------------------------------------------------------------------------------

/// `getImportProjectType`: the import type for a dropped or opened file, chosen by its name.
pub fn get_import_project_type(file_path: &str) -> Option<EdlFileType> {
    if file_path.ends_with("Summary.txt") {
        return Some(EdlFileType::DvAnalyzerSummaryTxt);
    }
    let lower = file_path.to_lowercase();
    let types = [
        ("csv", EdlFileType::Csv),
        ("pbf", EdlFileType::Pbf),
        ("edl", EdlFileType::Edl),
        ("cue", EdlFileType::Cue),
        ("xml", EdlFileType::Xmeml),
        ("fcpxml", EdlFileType::Fcpxml),
        ("otio", EdlFileType::Otio),
    ];
    types
        .iter()
        .find(|(ext, _)| lower.ends_with(&format!(".{ext}")))
        .map(|(_, t)| *t)
}

/// `readEdlFile` on file contents instead of a path: the bytes of a project/EDL file are parsed according
/// to `file_type` (`fps`, the detected frame rate, is required by the frame-number based formats). Text
/// formats that LosslessCut trims (`csv`, `csv-frames`, `cutlist`, `edl`, `dv-analyzer-summary-txt`) are
/// trimmed here too.
/// The text of a `.cue` file. `cue-parser` reads it with the charset `chardet` found in it: a
/// `UTF-16 LE` as UTF-16, an `ISO-8859-*` as latin1, anything else as UTF-8. A byte-order mark
/// decides first, then valid UTF-8, then latin1 — which is what chardet resolves to for every
/// case but a UTF-16 file without a mark and multi-byte Asian charsets.
/// ponytail: no chardetng; add it when a `.cue` in UTF-16 without BOM or GB18030 shows up
pub fn decode_cue(bytes: &[u8]) -> String {
    let utf16 = |body: &[u8], big: bool| {
        let units: Vec<u16> = body.chunks_exact(2).map(|c| if big { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) }).collect();
        String::from_utf16_lossy(&units)
    };
    if let Some(body) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(body, false);
    }
    if let Some(body) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(body, true);
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => text.trim_start_matches('\u{feff}').to_owned(),
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    }
}

pub fn read_edl_file_bytes(
    file_type: EdlFileType,
    bytes: &[u8],
    fps: Option<f64>,
) -> Result<Vec<Segment>, EdlError> {
    let text = String::from_utf8_lossy(bytes);
    match file_type {
        EdlFileType::Csv => parse_csv(js_trim(&text), parse_csv_time),
        EdlFileType::CsvFrames => {
            let fps = fps.ok_or_else(|| {
                EdlError::Invariant("The loaded media has an unknown framerate".into())
            })?;
            parse_csv(js_trim(&text), |s| get_frame_val_parser(fps, s))
        }
        EdlFileType::Edl => {
            let fps = fps.ok_or_else(|| {
                EdlError::Invariant("The loaded media has an unknown framerate".into())
            })?;
            parse_edl(js_trim(&text), fps)
        }
        EdlFileType::Cutlist => parse_cutlist(js_trim(&text)),
        EdlFileType::Xmeml => parse_xmeml(&text),
        EdlFileType::Fcpxml => parse_fcpxml(&text),
        EdlFileType::DvAnalyzerSummaryTxt => Ok(parse_dv_analyzer_summary_txt(js_trim(&text))),
        EdlFileType::Cue => parse_cuesheet(&parse_cue(&decode_cue(bytes))?),
        EdlFileType::Pbf => Ok(parse_pbf(bytes)),
        EdlFileType::Srt => Ok(parse_srt_to_segments(&text)),
        EdlFileType::Otio => {
            let data: Value =
                serde_json::from_str(&text).map_err(|e| EdlError::Syntax(e.to_string()))?;
            parse_otio(&data)
        }
        EdlFileType::Llc => crate::project::read_llc_segments(&text),
    }
}
