//! Project files (`.llc`), ported from LosslessCut `src/renderer/src/types.ts` (the zod schemas),
//! `edlStore.ts` (`loadLlcProject`, `saveLlcProject`, `isLlcProjectPath`, the `llc` branch of `readEdlFile`)
//! and `hooks/useSegmentsAutoSave.ts` (`getEdlFilePath`). Project files are JSON5, so the `json5` package's
//! reader and writer are reproduced here too.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::edl::{
    js_number_to_string, js_obj_set, js_to_number_str, z_array, z_boolean, z_literal, z_number,
    z_object, z_record_strings, z_string, EdlError, JsVal, ZodIssue,
};
use crate::segments::{map_saveable_segments, Segment};
use crate::util::{basename, dirname, file_name_without_ext, path_join};

/// The `nameSuffix` of the project file: `<media name>-proj.llc`.
pub const PROJECT_SUFFIX: &str = "proj.llc";

/// One stored segment (`llcProjectV2Schema`): `end` absent means a marker; `tags` and `selected` are
/// optional as far as the schema is concerned (a project written by LosslessCut always has `selected`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlcSegment {
    pub start: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<f64>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<bool>,
}

/// A project file as written since schema v2 (`LlcProject` in types.ts).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlcProject {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_file_name: Option<String>,
    pub cut_segments: Vec<LlcSegment>,
}

/// A v1 project file (`llcProjectV1Schema`), where `start` was optional and `selected` did not exist.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlcProjectV1 {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_file_name: Option<String>,
    pub cut_segments: Vec<LlcSegmentV1>,
}

/// One v1 segment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlcSegmentV1 {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<f64>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<BTreeMap<String, String>>,
}

impl LlcProject {
    /// `JSON5.stringify(project, null, 2)`: the text of a project file.
    pub fn to_text(&self) -> String {
        json5_stringify(&llc_project_to_js_val(self), Some(2))
    }
}

// ---------------------------------------------------------------------------------------------
// JSON5.parse
// ---------------------------------------------------------------------------------------------

fn is_space_separator(c: char) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\p{Zs}$").expect("valid regex"));
    RE.is_match(c.encode_utf8(&mut [0u8; 4]))
}

fn is_id_start(c: char) -> bool {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[\p{ID_Start}$_]$").expect("valid regex"));
    c.is_ascii_alphabetic() || RE.is_match(c.encode_utf8(&mut [0u8; 4]))
}

fn is_id_continue(c: char) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[\p{ID_Continue}$_\u{200C}\u{200D}]$").expect("valid regex")
    });
    c.is_ascii_alphanumeric() || RE.is_match(c.encode_utf8(&mut [0u8; 4]))
}

/// The character as JSON5 spells it in error messages.
fn format_char(c: char) -> String {
    match c {
        '\u{0000}' => "\\0".into(),
        '\u{0008}' => "\\b".into(),
        '\t' => "\\t".into(),
        '\u{000B}' => "\\v".into(),
        '\u{000C}' => "\\f".into(),
        '\n' => "\\n".into(),
        '\r' => "\\r".into(),
        '"' => "\\\"".into(),
        '\'' => "\\'".into(),
        '\\' => "\\\\".into(),
        '\u{2028}' => "\\u2028".into(),
        '\u{2029}' => "\\u2029".into(),
        c if c < ' ' => format!("\\x{:02x}", c as u32),
        c => c.to_string(),
    }
}

enum Token {
    Punct(char),
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Ident(String),
    Eof,
}

#[derive(Clone, Copy, PartialEq)]
enum Lex {
    Default,
    Comment,
    MultiLineComment,
    MultiLineCommentAsterisk,
    SingleLineComment,
    Value,
    IdentifierNameStartEscape,
    IdentifierName,
    IdentifierNameEscape,
    Sign,
    Zero,
    DecimalInteger,
    DecimalPointLeading,
    DecimalPoint,
    DecimalFraction,
    DecimalExponent,
    DecimalExponentSign,
    DecimalExponentInteger,
    Hexadecimal,
    HexadecimalInteger,
    String,
}

#[derive(Clone, Copy, PartialEq)]
enum Parse {
    Start,
    BeforePropertyName,
    AfterPropertyName,
    BeforePropertyValue,
    AfterPropertyValue,
    BeforeArrayValue,
    AfterArrayValue,
    End,
}

struct Json5Parser<'a> {
    chars: &'a [char],
    i: usize,
    line: usize,
    column: usize,
    parse_state: Parse,
    root: Option<JsVal>,
    /// Open containers with the key they will be stored under once closed.
    stack: Vec<(JsVal, String)>,
    key: String,
}

impl<'a> Json5Parser<'a> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.i).copied()
    }

    fn read(&mut self) -> Option<char> {
        let c = self.peek();
        match c {
            Some('\n') => {
                self.line += 1;
                self.column = 0;
            }
            Some(c) => self.column += c.len_utf16(),
            None => self.column += 1,
        }
        if c.is_some() {
            self.i += 1;
        }
        c
    }

    fn invalid_char(&self, c: Option<char>) -> EdlError {
        EdlError::Syntax(match c {
            None => format!(
                "JSON5: invalid end of input at {}:{}",
                self.line, self.column
            ),
            Some(c) => format!(
                "JSON5: invalid character '{}' at {}:{}",
                format_char(c),
                self.line,
                self.column
            ),
        })
    }

    /// `invalidChar(read())`
    fn bad_read(&mut self) -> EdlError {
        let c = self.read();
        self.invalid_char(c)
    }

    fn invalid_eof(&self) -> EdlError {
        EdlError::Syntax(format!(
            "JSON5: invalid end of input at {}:{}",
            self.line, self.column
        ))
    }

    fn invalid_identifier(&self) -> EdlError {
        EdlError::Syntax(format!(
            "JSON5: invalid identifier character at {}:{}",
            self.line,
            self.column.saturating_sub(5)
        ))
    }

    fn literal(&mut self, s: &str) -> Result<(), EdlError> {
        for expected in s.chars() {
            if self.peek() != Some(expected) {
                return Err(self.bad_read());
            }
            self.read();
        }
        Ok(())
    }

    /// Reads four hex digits (`\uXXXX`).
    fn unicode_escape(&mut self) -> Result<char, EdlError> {
        let mut buffer = String::new();
        for _ in 0..4 {
            match self.peek() {
                Some(c) if c.is_ascii_hexdigit() => buffer.push(self.read().expect("checked")),
                _ => return Err(self.bad_read()),
            }
        }
        char::from_u32(u32::from_str_radix(&buffer, 16).expect("hex digits"))
            .ok_or_else(|| self.invalid_char(self.peek()))
    }

    /// `escape()`: the escape sequence after a backslash, as text (line continuations are empty).
    fn string_escape(&mut self) -> Result<String, EdlError> {
        Ok(match self.peek() {
            Some('b') => {
                self.read();
                "\u{08}".into()
            }
            Some('f') => {
                self.read();
                "\u{0C}".into()
            }
            Some('n') => {
                self.read();
                "\n".into()
            }
            Some('r') => {
                self.read();
                "\r".into()
            }
            Some('t') => {
                self.read();
                "\t".into()
            }
            Some('v') => {
                self.read();
                "\u{0B}".into()
            }
            Some('0') => {
                self.read();
                if self.peek().is_some_and(|c| c.is_ascii_digit()) {
                    return Err(self.bad_read());
                }
                "\0".into()
            }
            Some('x') => {
                self.read();
                let mut hex = String::new();
                for _ in 0..2 {
                    match self.peek() {
                        Some(c) if c.is_ascii_hexdigit() => hex.push(self.read().expect("checked")),
                        _ => return Err(self.bad_read()),
                    }
                }
                char::from_u32(u32::from_str_radix(&hex, 16).expect("hex digits"))
                    .expect("two hex digits")
                    .to_string()
            }
            Some('u') => {
                self.read();
                self.unicode_escape()?.to_string()
            }
            Some('\n') | Some('\u{2028}') | Some('\u{2029}') => {
                self.read();
                String::new()
            }
            Some('\r') => {
                self.read();
                if self.peek() == Some('\n') {
                    self.read();
                }
                String::new()
            }
            Some('1'..='9') | None => return Err(self.bad_read()),
            Some(_) => self.read().expect("checked").to_string(),
        })
    }

    fn number(&self, sign: f64, buffer: &str) -> Token {
        Token::Num(sign * js_to_number_str(buffer))
    }

    /// One `lex()`.
    fn lex(&mut self) -> Result<Token, EdlError> {
        let mut lex_state = Lex::Default;
        let mut buffer = String::new();
        let mut double_quote = false;
        let mut sign = 1.0;
        loop {
            let c = self.peek();
            lex_state = match lex_state {
                Lex::Default => match c {
                    Some(
                        '\t' | '\u{0B}' | '\u{0C}' | ' ' | '\u{00A0}' | '\u{FEFF}' | '\n' | '\r'
                        | '\u{2028}' | '\u{2029}',
                    ) => {
                        self.read();
                        continue;
                    }
                    Some('/') => {
                        self.read();
                        Lex::Comment
                    }
                    None => {
                        self.read();
                        return Ok(Token::Eof);
                    }
                    Some(c) if is_space_separator(c) => {
                        self.read();
                        continue;
                    }
                    // The lexer follows the parser: `lexStates[parseState]()`.
                    Some(_) => match self.parse_state {
                        Parse::Start => Lex::Value,
                        Parse::BeforePropertyName => return self.before_property_name(),
                        Parse::AfterPropertyName => {
                            return if c == Some(':') {
                                self.read();
                                Ok(Token::Punct(':'))
                            } else {
                                Err(self.bad_read())
                            }
                        }
                        Parse::BeforePropertyValue => Lex::Value,
                        Parse::AfterPropertyValue => return self.after_value('}'),
                        Parse::BeforeArrayValue => {
                            if c == Some(']') {
                                self.read();
                                return Ok(Token::Punct(']'));
                            }
                            Lex::Value
                        }
                        Parse::AfterArrayValue => return self.after_value(']'),
                        Parse::End => return Err(self.bad_read()),
                    },
                },
                Lex::Comment => match c {
                    Some('*') => {
                        self.read();
                        Lex::MultiLineComment
                    }
                    Some('/') => {
                        self.read();
                        Lex::SingleLineComment
                    }
                    _ => return Err(self.bad_read()),
                },
                Lex::MultiLineComment => match c {
                    Some('*') => {
                        self.read();
                        Lex::MultiLineCommentAsterisk
                    }
                    None => return Err(self.bad_read()),
                    Some(_) => {
                        self.read();
                        Lex::MultiLineComment
                    }
                },
                Lex::MultiLineCommentAsterisk => match c {
                    Some('*') => {
                        self.read();
                        Lex::MultiLineCommentAsterisk
                    }
                    Some('/') => {
                        self.read();
                        Lex::Default
                    }
                    None => return Err(self.bad_read()),
                    Some(_) => {
                        self.read();
                        Lex::MultiLineComment
                    }
                },
                Lex::SingleLineComment => match c {
                    Some('\n' | '\r' | '\u{2028}' | '\u{2029}') => {
                        self.read();
                        Lex::Default
                    }
                    None => {
                        self.read();
                        return Ok(Token::Eof);
                    }
                    Some(_) => {
                        self.read();
                        Lex::SingleLineComment
                    }
                },
                Lex::Value => match c {
                    Some('{') => return Ok(Token::Punct(self.read().expect("checked"))),
                    Some('[') => return Ok(Token::Punct(self.read().expect("checked"))),
                    Some('n') => {
                        self.read();
                        self.literal("ull")?;
                        return Ok(Token::Null);
                    }
                    Some('t') => {
                        self.read();
                        self.literal("rue")?;
                        return Ok(Token::Bool(true));
                    }
                    Some('f') => {
                        self.read();
                        self.literal("alse")?;
                        return Ok(Token::Bool(false));
                    }
                    Some('-') => {
                        self.read();
                        sign = -1.0;
                        Lex::Sign
                    }
                    Some('+') => {
                        self.read();
                        Lex::Sign
                    }
                    Some('.') => {
                        buffer = self.read().expect("checked").to_string();
                        Lex::DecimalPointLeading
                    }
                    Some('0') => {
                        buffer = self.read().expect("checked").to_string();
                        Lex::Zero
                    }
                    Some('1'..='9') => {
                        buffer = self.read().expect("checked").to_string();
                        Lex::DecimalInteger
                    }
                    Some('I') => {
                        self.read();
                        self.literal("nfinity")?;
                        return Ok(Token::Num(f64::INFINITY));
                    }
                    Some('N') => {
                        self.read();
                        self.literal("aN")?;
                        return Ok(Token::Num(f64::NAN));
                    }
                    Some(q @ ('"' | '\'')) => {
                        double_quote = self.read() == Some('"');
                        let _ = q;
                        Lex::String
                    }
                    _ => return Err(self.bad_read()),
                },
                Lex::IdentifierNameStartEscape | Lex::IdentifierNameEscape => {
                    if c != Some('u') {
                        return Err(self.bad_read());
                    }
                    self.read();
                    let u = self.unicode_escape()?;
                    let ok = match u {
                        '$' | '_' => true,
                        '\u{200C}' | '\u{200D}' => lex_state == Lex::IdentifierNameEscape,
                        _ if lex_state == Lex::IdentifierNameStartEscape => is_id_start(u),
                        _ => is_id_continue(u),
                    };
                    if !ok {
                        return Err(self.invalid_identifier());
                    }
                    buffer.push(u);
                    Lex::IdentifierName
                }
                Lex::IdentifierName => match c {
                    Some('$' | '_' | '\u{200C}' | '\u{200D}') => {
                        buffer.push(self.read().expect("checked"));
                        Lex::IdentifierName
                    }
                    Some('\\') => {
                        self.read();
                        Lex::IdentifierNameEscape
                    }
                    Some(c) if is_id_continue(c) => {
                        buffer.push(self.read().expect("checked"));
                        Lex::IdentifierName
                    }
                    _ => return Ok(Token::Ident(buffer)),
                },
                Lex::Sign => match c {
                    Some('.') => {
                        buffer = self.read().expect("checked").to_string();
                        Lex::DecimalPointLeading
                    }
                    Some('0') => {
                        buffer = self.read().expect("checked").to_string();
                        Lex::Zero
                    }
                    Some('1'..='9') => {
                        buffer = self.read().expect("checked").to_string();
                        Lex::DecimalInteger
                    }
                    Some('I') => {
                        self.read();
                        self.literal("nfinity")?;
                        return Ok(Token::Num(sign * f64::INFINITY));
                    }
                    Some('N') => {
                        self.read();
                        self.literal("aN")?;
                        return Ok(Token::Num(f64::NAN));
                    }
                    _ => return Err(self.bad_read()),
                },
                Lex::Zero => match c {
                    Some('.') => {
                        buffer.push(self.read().expect("checked"));
                        Lex::DecimalPoint
                    }
                    Some('e') | Some('E') => {
                        buffer.push(self.read().expect("checked"));
                        Lex::DecimalExponent
                    }
                    Some('x') | Some('X') => {
                        buffer.push(self.read().expect("checked"));
                        Lex::Hexadecimal
                    }
                    _ => return Ok(self.number(sign, &buffer)),
                },
                Lex::DecimalInteger => match c {
                    Some('.') => {
                        buffer.push(self.read().expect("checked"));
                        Lex::DecimalPoint
                    }
                    Some('e') | Some('E') => {
                        buffer.push(self.read().expect("checked"));
                        Lex::DecimalExponent
                    }
                    Some(c) if c.is_ascii_digit() => {
                        buffer.push(self.read().expect("checked"));
                        Lex::DecimalInteger
                    }
                    _ => return Ok(self.number(sign, &buffer)),
                },
                Lex::DecimalPointLeading => {
                    if c.is_some_and(|c| c.is_ascii_digit()) {
                        buffer.push(self.read().expect("checked"));
                        Lex::DecimalFraction
                    } else {
                        return Err(self.bad_read());
                    }
                }
                Lex::DecimalPoint => match c {
                    Some('e') | Some('E') => {
                        buffer.push(self.read().expect("checked"));
                        Lex::DecimalExponent
                    }
                    Some(c) if c.is_ascii_digit() => {
                        buffer.push(self.read().expect("checked"));
                        Lex::DecimalFraction
                    }
                    _ => return Ok(self.number(sign, &buffer)),
                },
                Lex::DecimalFraction => match c {
                    Some('e') | Some('E') => {
                        buffer.push(self.read().expect("checked"));
                        Lex::DecimalExponent
                    }
                    Some(c) if c.is_ascii_digit() => {
                        buffer.push(self.read().expect("checked"));
                        Lex::DecimalFraction
                    }
                    _ => return Ok(self.number(sign, &buffer)),
                },
                Lex::DecimalExponent => match c {
                    Some('+') | Some('-') => {
                        buffer.push(self.read().expect("checked"));
                        Lex::DecimalExponentSign
                    }
                    Some(c) if c.is_ascii_digit() => {
                        buffer.push(self.read().expect("checked"));
                        Lex::DecimalExponentInteger
                    }
                    _ => return Err(self.bad_read()),
                },
                Lex::DecimalExponentSign => {
                    if c.is_some_and(|c| c.is_ascii_digit()) {
                        buffer.push(self.read().expect("checked"));
                        Lex::DecimalExponentInteger
                    } else {
                        return Err(self.bad_read());
                    }
                }
                Lex::DecimalExponentInteger => {
                    if c.is_some_and(|c| c.is_ascii_digit()) {
                        buffer.push(self.read().expect("checked"));
                        Lex::DecimalExponentInteger
                    } else {
                        return Ok(self.number(sign, &buffer));
                    }
                }
                Lex::Hexadecimal => {
                    if c.is_some_and(|c| c.is_ascii_hexdigit()) {
                        buffer.push(self.read().expect("checked"));
                        Lex::HexadecimalInteger
                    } else {
                        return Err(self.bad_read());
                    }
                }
                Lex::HexadecimalInteger => {
                    if c.is_some_and(|c| c.is_ascii_hexdigit()) {
                        buffer.push(self.read().expect("checked"));
                        Lex::HexadecimalInteger
                    } else {
                        return Ok(self.number(sign, &buffer));
                    }
                }
                Lex::String => match c {
                    Some('\\') => {
                        self.read();
                        buffer.push_str(&self.string_escape()?);
                        Lex::String
                    }
                    Some('"') => {
                        if double_quote {
                            self.read();
                            return Ok(Token::Str(buffer));
                        }
                        buffer.push(self.read().expect("checked"));
                        Lex::String
                    }
                    Some('\'') => {
                        if !double_quote {
                            self.read();
                            return Ok(Token::Str(buffer));
                        }
                        buffer.push(self.read().expect("checked"));
                        Lex::String
                    }
                    Some('\n') | Some('\r') => return Err(self.bad_read()),
                    None => return Err(self.bad_read()),
                    Some(_) => {
                        buffer.push(self.read().expect("checked"));
                        Lex::String
                    }
                },
            };
        }
    }

    /// `beforePropertyName()`: `$`, `_`, an escape, `}`, a quote or an identifier start.
    fn before_property_name(&mut self) -> Result<Token, EdlError> {
        match self.peek() {
            Some('$') | Some('_') => {
                let buffer = self.read().expect("checked").to_string();
                self.identifier_name(buffer)
            }
            Some('\\') => {
                self.read();
                if self.peek() != Some('u') {
                    return Err(self.bad_read());
                }
                self.read();
                let u = self.unicode_escape()?;
                if !matches!(u, '$' | '_') && !is_id_start(u) {
                    return Err(self.invalid_identifier());
                }
                self.identifier_name(u.to_string())
            }
            Some('}') => Ok(Token::Punct(self.read().expect("checked"))),
            Some(q @ ('"' | '\'')) => {
                let double_quote = self.read() == Some('"');
                let _ = q;
                self.string_token(double_quote)
            }
            Some(c) if is_id_start(c) => {
                let buffer = self.read().expect("checked").to_string();
                self.identifier_name(buffer)
            }
            _ => Err(self.bad_read()),
        }
    }

    /// `identifierName()` with the first character already read.
    fn identifier_name(&mut self, mut buffer: String) -> Result<Token, EdlError> {
        loop {
            match self.peek() {
                Some('$' | '_' | '\u{200C}' | '\u{200D}') => {
                    buffer.push(self.read().expect("checked"))
                }
                Some('\\') => {
                    self.read();
                    if self.peek() != Some('u') {
                        return Err(self.bad_read());
                    }
                    self.read();
                    let u = self.unicode_escape()?;
                    if !matches!(u, '$' | '_' | '\u{200C}' | '\u{200D}') && !is_id_continue(u) {
                        return Err(self.invalid_identifier());
                    }
                    buffer.push(u);
                }
                Some(c) if is_id_continue(c) => buffer.push(self.read().expect("checked")),
                _ => return Ok(Token::Ident(buffer)),
            }
        }
    }

    /// `string()` with the opening quote already read.
    fn string_token(&mut self, double_quote: bool) -> Result<Token, EdlError> {
        let mut buffer = String::new();
        loop {
            match self.peek() {
                Some('\\') => {
                    self.read();
                    buffer.push_str(&self.string_escape()?);
                }
                Some('"') => {
                    if double_quote {
                        self.read();
                        return Ok(Token::Str(buffer));
                    }
                    buffer.push(self.read().expect("checked"));
                }
                Some('\'') => {
                    if !double_quote {
                        self.read();
                        return Ok(Token::Str(buffer));
                    }
                    buffer.push(self.read().expect("checked"));
                }
                Some('\n') | Some('\r') => return Err(self.bad_read()),
                None => return Err(self.bad_read()),
                Some(_) => buffer.push(self.read().expect("checked")),
            }
        }
    }

    /// `afterPropertyValue()` / `afterArrayValue()`: `,` or the closing bracket.
    fn after_value(&mut self, closing: char) -> Result<Token, EdlError> {
        match self.peek() {
            Some(',') => Ok(Token::Punct(self.read().expect("checked"))),
            Some(c) if c == closing => Ok(Token::Punct(self.read().expect("checked"))),
            _ => Err(self.bad_read()),
        }
    }

    /// Attaches a finished value to the innermost open container, or makes it the root.
    fn attach(&mut self, key: String, value: JsVal) {
        match self.stack.last_mut() {
            None => self.root = Some(value),
            Some((JsVal::Arr(items), _)) => items.push(value),
            Some((JsVal::Obj(fields), _)) => js_obj_set(fields, key, value),
            _ => unreachable!("only containers are on the stack"),
        }
    }

    /// `push()`: a container becomes current (it is attached when it closes); a primitive is attached
    /// right away.
    fn push(&mut self, token: Token) {
        let value = match token {
            Token::Punct('{') => JsVal::Obj(Vec::new()),
            Token::Punct('[') => JsVal::Arr(Vec::new()),
            Token::Null => JsVal::Null,
            Token::Bool(b) => JsVal::Bool(b),
            Token::Num(n) => JsVal::Num(n),
            Token::Str(s) => JsVal::Str(s),
            Token::Punct(_) | Token::Ident(_) | Token::Eof => return,
        };
        let is_array = matches!(value, JsVal::Arr(_));
        if matches!(value, JsVal::Obj(_) | JsVal::Arr(_)) {
            self.stack.push((value, std::mem::take(&mut self.key)));
            self.parse_state = if is_array {
                Parse::BeforeArrayValue
            } else {
                Parse::BeforePropertyName
            };
        } else {
            let key = std::mem::take(&mut self.key);
            self.attach(key, value);
            self.parse_state = self.current_state();
        }
    }

    /// `pop()`: the current container is closed and attached to its parent.
    fn pop(&mut self) {
        let (container, key) = self
            .stack
            .pop()
            .expect("a closing bracket closes a container");
        self.attach(key, container);
        self.parse_state = self.current_state();
    }

    fn current_state(&self) -> Parse {
        match self.stack.last() {
            None => Parse::End,
            Some((JsVal::Arr(_), _)) => Parse::AfterArrayValue,
            _ => Parse::AfterPropertyValue,
        }
    }
}

/// `JSON5.parse`: comments, trailing commas, unquoted keys, single quotes, `NaN`/`Infinity`, hexadecimal
/// and leading-dot numbers are accepted; errors carry the `JSON5: … at line:column` text of the package.
pub fn json5_parse(text: &str) -> Result<JsVal, EdlError> {
    let chars: Vec<char> = text.chars().collect();
    let mut p = Json5Parser {
        chars: &chars,
        i: 0,
        line: 1,
        column: 0,
        parse_state: Parse::Start,
        root: None,
        stack: Vec::new(),
        key: String::new(),
    };
    loop {
        let token = p.lex()?;
        let is_eof = matches!(token, Token::Eof);
        match p.parse_state {
            Parse::Start => {
                if matches!(token, Token::Eof) {
                    return Err(p.invalid_eof());
                }
                p.push(token);
            }
            Parse::BeforePropertyName => match token {
                Token::Ident(s) | Token::Str(s) => {
                    p.key = s;
                    p.parse_state = Parse::AfterPropertyName;
                }
                Token::Punct(_) => p.pop(),
                Token::Eof => return Err(p.invalid_eof()),
                _ => {}
            },
            Parse::AfterPropertyName => {
                if matches!(token, Token::Eof) {
                    return Err(p.invalid_eof());
                }
                p.parse_state = Parse::BeforePropertyValue;
            }
            Parse::BeforePropertyValue => {
                if matches!(token, Token::Eof) {
                    return Err(p.invalid_eof());
                }
                p.push(token);
            }
            Parse::BeforeArrayValue => {
                if matches!(token, Token::Eof) {
                    return Err(p.invalid_eof());
                }
                if matches!(token, Token::Punct(']')) {
                    p.pop();
                } else {
                    p.push(token);
                }
            }
            Parse::AfterPropertyValue => match token {
                Token::Eof => return Err(p.invalid_eof()),
                Token::Punct(',') => p.parse_state = Parse::BeforePropertyName,
                Token::Punct('}') => p.pop(),
                _ => {}
            },
            Parse::AfterArrayValue => match token {
                Token::Eof => return Err(p.invalid_eof()),
                Token::Punct(',') => p.parse_state = Parse::BeforeArrayValue,
                Token::Punct(']') => p.pop(),
                _ => {}
            },
            Parse::End => {}
        }
        if is_eof {
            break;
        }
    }
    p.root.take().ok_or_else(|| p.invalid_eof())
}

// ---------------------------------------------------------------------------------------------
// JSON5.stringify
// ---------------------------------------------------------------------------------------------

/// `quoteString`: the quote needing the fewest escapes wins (ties go to `'`).
fn quote_string(value: &str) -> String {
    let mut single = 0.1f64;
    let mut double = 0.2f64;
    let mut product = String::new();
    for (index, c) in value.chars().enumerate() {
        match c {
            '\'' => single += 1.0,
            '"' => double += 1.0,
            '\0' if value
                .chars()
                .nth(index + 1)
                .is_some_and(|c| c.is_ascii_digit()) =>
            {
                product.push_str("\\x00");
                continue;
            }
            _ => {}
        }
        let replacement = match c {
            '\'' | '"' => None,
            '\\' => Some("\\\\"),
            '\u{08}' => Some("\\b"),
            '\u{0C}' => Some("\\f"),
            '\n' => Some("\\n"),
            '\r' => Some("\\r"),
            '\t' => Some("\\t"),
            '\u{0B}' => Some("\\v"),
            '\0' => Some("\\0"),
            '\u{2028}' => Some("\\u2028"),
            '\u{2029}' => Some("\\u2029"),
            _ => None,
        };
        if let Some(replacement) = replacement {
            product.push_str(replacement);
            continue;
        }
        if c < ' ' {
            product.push_str(&format!("\\x{:02x}", c as u32));
            continue;
        }
        product.push(c);
    }
    let (quote_char, escaped) = if single < double {
        ('\'', "\\'")
    } else {
        ('"', "\\\"")
    };
    format!(
        "{quote_char}{}{quote_char}",
        product.replace(quote_char, escaped)
    )
}

fn is_identifier_key(key: &str) -> bool {
    let mut chars = key.chars();
    chars.next().is_some_and(is_id_start) && chars.all(is_id_continue)
}

/// `JSON5.stringify(value, space)`: identifier-like keys unquoted, strings in the quote that needs the
/// fewest escapes, `undefined` properties omitted, `NaN`/`Infinity` written as words.
pub fn json5_stringify(value: &JsVal, space: Option<usize>) -> String {
    let gap = " ".repeat(space.unwrap_or(0).min(10));
    fn write(value: &JsVal, gap: &str, indent: &str, out: &mut String) -> bool {
        match value {
            JsVal::Undefined => return false,
            JsVal::Null => out.push_str("null"),
            JsVal::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            JsVal::Num(n) => out.push_str(&js_number_to_string(*n)),
            JsVal::Str(s) => out.push_str(&quote_string(s)),
            JsVal::Arr(items) => {
                let parts: Vec<String> = items
                    .iter()
                    .map(|item| {
                        let mut buffer = String::new();
                        if write(item, gap, &format!("{indent}{gap}"), &mut buffer) {
                            buffer
                        } else {
                            "null".into()
                        }
                    })
                    .collect();
                write_container(out, '[', ']', &parts, gap, indent);
            }
            JsVal::Obj(fields) => {
                let parts: Vec<String> = fields
                    .iter()
                    .filter_map(|(key, val)| {
                        let mut buffer = String::new();
                        write(val, gap, &format!("{indent}{gap}"), &mut buffer).then(|| {
                            let key_text = if is_identifier_key(key) {
                                key.clone()
                            } else {
                                quote_string(key)
                            };
                            format!(
                                "{key_text}:{}{buffer}",
                                if gap.is_empty() { "" } else { " " }
                            )
                        })
                    })
                    .collect();
                write_container(out, '{', '}', &parts, gap, indent);
            }
        }
        true
    }
    fn write_container(
        out: &mut String,
        open: char,
        close: char,
        parts: &[String],
        gap: &str,
        indent: &str,
    ) {
        if parts.is_empty() {
            out.push(open);
            out.push(close);
        } else if gap.is_empty() {
            out.push(open);
            out.push_str(&parts.join(","));
            out.push(close);
        } else {
            // JSON5 writes a trailing comma after the last member of a multi-line container.
            out.push_str(&format!(
                "{open}\n{indent}{gap}{},\n{indent}{close}",
                parts.join(&format!(",\n{indent}{gap}"))
            ));
        }
    }
    let mut out = String::new();
    write(value, &gap, "", &mut out);
    out
}

// ---------------------------------------------------------------------------------------------
// Schemas
// ---------------------------------------------------------------------------------------------

fn path(keys: &[&str]) -> Vec<Value> {
    keys.iter().map(|k| Value::String((*k).into())).collect()
}

fn with(path: &[Value], key: Value) -> Vec<Value> {
    let mut p = path.to_vec();
    p.push(key);
    p
}

fn tags_from_record(value: &JsVal) -> Option<BTreeMap<String, String>> {
    match value {
        JsVal::Obj(fields) => Some(
            fields
                .iter()
                .filter(|(k, _)| k != "__proto__")
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_owned()))
                .collect(),
        ),
        _ => None,
    }
}

/// `llcProjectV2Schema.parse`.
pub fn llc_project_v2_schema_parse(json: &JsVal) -> Result<LlcProject, EdlError> {
    match validate_llc(json, 2) {
        Err(issues) => Err(EdlError::Zod(issues)),
        Ok(segments) => Ok(LlcProject {
            version: 2,
            media_file_name: json
                .get("mediaFileName")
                .and_then(JsVal::as_str)
                .map(str::to_owned),
            cut_segments: segments.iter().map(llc_segment_from_v2).collect(),
        }),
    }
}

/// `llcProjectV1Schema.parse`.
pub fn llc_project_v1_schema_parse(json: &JsVal) -> Result<LlcProjectV1, EdlError> {
    match validate_llc(json, 1) {
        Err(issues) => Err(EdlError::Zod(issues)),
        Ok(segments) => Ok(LlcProjectV1 {
            version: 1,
            media_file_name: json
                .get("mediaFileName")
                .and_then(JsVal::as_str)
                .map(str::to_owned),
            cut_segments: segments.iter().map(llc_segment_from_v1).collect(),
        }),
    }
}

fn llc_segment_from_v2(seg: &JsVal) -> LlcSegment {
    LlcSegment {
        start: seg.get_or_undefined("start").as_f64().unwrap_or(f64::NAN),
        end: seg.get("end").and_then(JsVal::as_f64),
        name: seg
            .get_or_undefined("name")
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        tags: seg.get("tags").and_then(tags_from_record),
        selected: seg.get("selected").and_then(|v| match v {
            JsVal::Bool(b) => Some(*b),
            _ => None,
        }),
    }
}

fn llc_segment_from_v1(seg: &JsVal) -> LlcSegmentV1 {
    LlcSegmentV1 {
        start: seg.get("start").and_then(JsVal::as_f64),
        end: seg.get("end").and_then(JsVal::as_f64),
        name: seg
            .get_or_undefined("name")
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        tags: seg.get("tags").and_then(tags_from_record),
    }
}

/// Walks `llcProjectV{1,2}Schema` over `json`: issues are collected in schema order; the segments are
/// returned when everything is valid.
fn validate_llc(json: &JsVal, schema_version: u32) -> Result<Vec<JsVal>, Vec<ZodIssue>> {
    let mut issues = Vec::new();
    let mut segments: Option<Vec<JsVal>> = None;
    if z_object(json, &[], &mut issues) {
        z_literal(
            json.get_or_undefined("version"),
            &path(&["version"]),
            &mut issues,
            schema_version as f64,
        );
        let media_file_name = json.get_or_undefined("mediaFileName");
        if !matches!(media_file_name, JsVal::Undefined) {
            z_string(media_file_name, &path(&["mediaFileName"]), &mut issues);
        }
        if let Some(list) = z_array(
            json.get_or_undefined("cutSegments"),
            &path(&["cutSegments"]),
            &mut issues,
        ) {
            for (index, segment) in list.iter().enumerate() {
                let segment_path = with(&path(&["cutSegments"]), index.into());
                if !z_object(segment, &segment_path, &mut issues) {
                    continue;
                }
                let start = segment.get_or_undefined("start");
                if schema_version == 2 || !matches!(start, JsVal::Undefined) {
                    z_number(start, &with(&segment_path, "start".into()), &mut issues);
                }
                let end = segment.get_or_undefined("end");
                if !matches!(end, JsVal::Undefined) {
                    z_number(end, &with(&segment_path, "end".into()), &mut issues);
                }
                z_string(
                    segment.get_or_undefined("name"),
                    &with(&segment_path, "name".into()),
                    &mut issues,
                );
                let tags = segment.get_or_undefined("tags");
                if !matches!(tags, JsVal::Undefined) {
                    z_record_strings(tags, &with(&segment_path, "tags".into()), &mut issues);
                }
                if schema_version == 2 {
                    let selected = segment.get_or_undefined("selected");
                    if !matches!(selected, JsVal::Undefined) {
                        z_boolean(
                            selected,
                            &with(&segment_path, "selected".into()),
                            &mut issues,
                        );
                    }
                }
            }
            segments = Some(list.clone());
        }
    }
    if issues.is_empty() {
        Ok(segments.unwrap_or_default())
    } else {
        Err(issues)
    }
}

/// The `doLoad` of `loadLlcProject`: the v2 schema first; on a validation error the v1 schema, whose
/// segments are migrated (`start` defaults to 0). Errors propagate (the v1 error when both fail).
pub fn load_llc_project(json: &JsVal) -> Result<LlcProject, EdlError> {
    match llc_project_v2_schema_parse(json) {
        Ok(project) => Ok(project),
        Err(EdlError::Zod(_)) => {
            let v1 = llc_project_v1_schema_parse(json)?;
            Ok(LlcProject {
                version: 2,
                media_file_name: v1.media_file_name,
                cut_segments: v1
                    .cut_segments
                    .into_iter()
                    .map(|seg| LlcSegment {
                        start: seg.start.unwrap_or(0.0),
                        end: seg.end,
                        name: seg.name,
                        tags: seg.tags,
                        selected: None,
                    })
                    .collect(),
            })
        }
        Err(other) => Err(other),
    }
}

/// `loadLlcProject(path)` on text: `JSON5.parse` then [`load_llc_project`].
pub fn deserialize_llc_project(text: &str) -> Result<LlcProject, EdlError> {
    load_llc_project(&json5_parse(text)?)
}

fn llc_segment_to_js_val(seg: &LlcSegment) -> JsVal {
    let mut fields: Vec<(String, JsVal)> = vec![("start".into(), JsVal::Num(seg.start))];
    if let Some(end) = seg.end {
        fields.push(("end".into(), JsVal::Num(end)));
    }
    fields.push(("name".into(), JsVal::Str(seg.name.clone())));
    if let Some(tags) = &seg.tags {
        fields.push((
            "tags".into(),
            JsVal::Obj(
                tags.iter()
                    .map(|(k, v)| (k.clone(), JsVal::Str(v.clone())))
                    .collect(),
            ),
        ));
    }
    if let Some(selected) = seg.selected {
        fields.push(("selected".into(), JsVal::Bool(selected)));
    }
    JsVal::Obj(fields)
}

fn llc_project_to_js_val(project: &LlcProject) -> JsVal {
    let mut fields: Vec<(String, JsVal)> =
        vec![("version".into(), JsVal::Num(project.version as f64))];
    if let Some(name) = &project.media_file_name {
        fields.push(("mediaFileName".into(), JsVal::Str(name.clone())));
    }
    fields.push((
        "cutSegments".into(),
        JsVal::Arr(
            project
                .cut_segments
                .iter()
                .map(llc_segment_to_js_val)
                .collect(),
        ),
    ));
    JsVal::Obj(fields)
}

/// `saveLlcProject`'s file content: `{version: 2, mediaFileName: basename(media), cutSegments:
/// mapSaveableSegments(cutSegments)}` as `JSON5.stringify(…, null, 2)`.
pub fn save_llc_project_text(media_file_path: &str, cut_segments: &[Segment]) -> String {
    LlcProject {
        version: 2,
        media_file_name: Some(basename(media_file_path)),
        cut_segments: map_saveable_segments(cut_segments)
            .into_iter()
            .map(|seg| LlcSegment {
                start: seg.start,
                end: seg.end,
                name: seg.name,
                tags: seg.tags,
                selected: Some(seg.selected),
            })
            .collect(),
    }
    .to_text()
}

/// `isLlcProjectPath`.
pub fn is_llc_project_path(path: &str) -> bool {
    path.to_lowercase().ends_with(".llc")
}

/// `getEdlFilePath(fp, cod)` of `useSegmentsAutoSave`: `<dir>/<media name>-proj.llc` where `<dir>` is the
/// custom working directory when given, else the media file's directory.
pub fn llc_project_path(media_path: &str, custom_out_dir: Option<&str>) -> String {
    let dir = custom_out_dir
        .map(str::to_owned)
        .unwrap_or_else(|| dirname(media_path));
    path_join(
        &dir,
        &format!("{}-{PROJECT_SUFFIX}", file_name_without_ext(media_path)),
    )
}

/// The `llc` branch of `readEdlFile`: the stored segments (`selected` defaults to `true` as
/// `createSegment` does when the file predates it).
pub fn read_llc_segments(text: &str) -> Result<Vec<Segment>, EdlError> {
    let project = deserialize_llc_project(text)?;
    Ok(project
        .cut_segments
        .into_iter()
        .map(|seg| Segment {
            start: seg.start,
            end: seg.end,
            name: seg.name,
            tags: seg.tags,
            selected: seg.selected.unwrap_or(true),
            ..Segment::default()
        })
        .collect())
}
