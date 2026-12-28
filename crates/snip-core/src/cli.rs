//! Command line: the yargs-parser semantics of `parseCliArgs` (`src/main/index.ts`: `boolean:
//! ['disable-networking']`, `string: ['settings-json', 'config-dir', 'lossy-mode', 'keyboard-action']`, all
//! other yargs-parser defaults), `parseCliKeyboardActionArgs`/`resolveCliFileArgs` (`src/main/util.ts`) and
//! the `--lossy-mode` schema of `index.ts`.

use std::collections::HashMap;
use std::sync::LazyLock;

use indexmap::IndexMap;
use regex::Regex;
use serde_json::{Map, Value};

use crate::config::{js_number_to_string, json5_parse};
use crate::util::{js_parse_float, normalize_path};

/// Flags declared `boolean` in `parseCliArgs`.
pub const BOOL_FLAGS: &[&str] = &["disable-networking"];
/// Flags declared `string` in `parseCliArgs` (never coerced to numbers).
pub const STRING_FLAGS: &[&str] = &[
    "settings-json",
    "config-dir",
    "lossy-mode",
    "keyboard-action",
];

static NEGATIVE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^-([0-9]+(\.[0-9]+)?|\.[0-9]+)$").expect("valid regex"));
static NEGATED_BOOLEAN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^--no-(.+)").expect("valid regex"));
static TRIPLE_DASH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^-{3,}").expect("valid regex"));
static OPTIONS_WITHOUT_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^---+(=|$)").expect("valid regex"));
static EQ_GATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^--.+=").expect("valid regex"));
static EQ_SPLIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^--?([^=]+)=([\s\S]*)$").expect("valid regex"));
static LONG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^--.+").expect("valid regex"));
static LONG_KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^--?(.+)").expect("valid regex"));
static SHORT_DOT_EQ: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^-.\..+=").expect("valid regex"));
static SHORT_EQ_SPLIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^-([^=]+)=([\s\S]*)$").expect("valid regex"));
static SHORT_DOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^-.\..+").expect("valid regex"));
static SHORT_DOT_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^-(.\..+)").expect("valid regex"));
static SHORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^-[^-]+").expect("valid regex"));
static SINGLE_DIGIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^-[0-9]$").expect("valid regex"));
static TRUE_FALSE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(true|false)$").expect("valid regex"));
static SHORT_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^-?[0-9]+(\.[0-9]*)?(e-?[0-9]+)?$").expect("valid regex"));
static NEXT_FLAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(-|--)[^-]").expect("valid regex"));
static HEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^0x[0-9a-f]+$").expect("valid regex"));
static LOOKS_LIKE_NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[-]?(?:\d+(?:\.\d*)?|\.\d+)(e[-+]?\d+)?$").expect("valid regex")
});

/// The result of `parseCliArgs`: the raw yargs-parser argv object (`_` holds the positionals).
#[derive(Clone, Debug, PartialEq)]
pub struct CliArgs {
    pub argv: IndexMap<String, Value>,
}

/// `parseCliArgs(rawArgv)`: `raw_argv` is `process.argv`; `default_app` is true in dev (`electron .`), where
/// the first two entries (`electron`, `index.js`) are dropped instead of just the executable.
pub fn parse_process_argv(raw_argv: &[String], default_app: bool) -> CliArgs {
    let ignore = if default_app { 2 } else { 1 };
    let args: Vec<String> = if raw_argv.len() > ignore {
        raw_argv[ignore..].to_vec()
    } else {
        Vec::new()
    };
    parse_cli(&args)
}

/// `parseCliArgs` on arguments that no longer include the executable.
pub fn parse_cli(args: &[String]) -> CliArgs {
    CliArgs {
        argv: yargs_parse(args, BOOL_FLAGS, STRING_FLAGS),
    }
}

struct Parser<'a> {
    bools: &'a [&'static str],
    strings: &'a [&'static str],
    aliases: HashMap<String, Vec<String>>,
    argv: Map<String, Value>,
}

impl<'a> Parser<'a> {
    /// `checkAllAliases(key, flag)`: the key or any of its aliases is declared.
    fn declared(&self, key: &str, flags: &[&str]) -> bool {
        let mut to_check: Vec<&str> = self
            .aliases
            .get(key)
            .map(|v| v.iter().map(String::as_str).collect())
            .unwrap_or_default();
        to_check.push(key);
        to_check.into_iter().any(|k| flags.contains(&k))
    }

    fn is_bool(&self, key: &str) -> bool {
        self.declared(key, self.bools)
    }

    fn is_string(&self, key: &str) -> bool {
        self.declared(key, self.strings)
    }

    /// `defaultValue(key)`: `''` for string flags, `true` otherwise (no number/array flags are declared).
    fn default_value(&self, key: &str) -> Value {
        if self.is_string(key) {
            Value::String(String::new())
        } else {
            Value::Bool(true)
        }
    }

    /// `maybeCoerceNumber`.
    fn maybe_coerce_number(&self, key: &str, value: Value) -> Value {
        if !self.is_string(key) && !self.is_bool(key) {
            if let Value::String(s) = &value {
                if looks_like_number(s) {
                    if let Some(parsed) = js_parse_float(s) {
                        if parsed.is_finite() && parsed.floor().abs() <= 9_007_199_254_740_991.0 {
                            return number_value(s);
                        }
                    }
                }
            }
        }
        value
    }

    /// `processValue`.
    fn process_value(&self, key: &str, value: Value, strip_quotes: bool) -> Value {
        let value = match &value {
            Value::String(s)
                if strip_quotes
                    && s.len() >= 2
                    && s.starts_with(['\'', '"'])
                    && s.ends_with(s.chars().next().unwrap()) =>
            {
                Value::String(s[1..s.len() - 1].to_owned())
            }
            Value::String(s) if self.is_bool(key) => Value::Bool(s == "true"),
            _ => value,
        };
        self.maybe_coerce_number(key, value)
    }

    fn set_arg(&mut self, key: &str, value: Value, strip_quotes: bool) {
        if key.contains('-') {
            let alias = key.split('.').map(camel_case).collect::<Vec<_>>().join(".");
            add_new_alias(&mut self.aliases, key, &alias);
        }
        let value = self.process_value(key, value, strip_quotes);
        let split_key: Vec<&str> = key.split('.').collect();
        let mut root = Value::Object(std::mem::take(&mut self.argv));
        let is_bool = |k: &str| self.is_bool(k);
        set_key(&mut root, &split_key, value.clone(), &is_bool);
        for x in self.aliases.get(key).cloned().unwrap_or_default() {
            set_key(
                &mut root,
                &x.split('.').collect::<Vec<&str>>(),
                value.clone(),
                &is_bool,
            );
        }
        if split_key.len() > 1 {
            for x in self.aliases.get(split_key[0]).cloned().unwrap_or_default() {
                let mut key_properties: Vec<String> = x.split('.').map(str::to_owned).collect();
                key_properties.extend(split_key[1..].iter().map(|s| s.to_string()));
                let joined = key_properties.join(".");
                if !self.aliases.get(key).is_some_and(|l| l.contains(&joined)) {
                    let refs: Vec<&str> = key_properties.iter().map(String::as_str).collect();
                    set_key(&mut root, &refs, value.clone(), &is_bool);
                }
            }
        }
        self.argv = root.as_object().cloned().unwrap_or_default();
    }

    fn push_positional(&mut self, arg: &str) {
        let value = self.maybe_coerce_number("_", Value::String(arg.to_owned()));
        if let Some(Value::Array(list)) = self.argv.get_mut("_") {
            list.push(value);
        }
    }
}

fn add_new_alias(aliases: &mut HashMap<String, Vec<String>>, key: &str, alias: &str) {
    if aliases.get(key).is_none_or(|v| v.is_empty()) {
        aliases.insert(key.to_owned(), vec![alias.to_owned()]);
    }
    if aliases.get(alias).is_none_or(|v| v.is_empty()) {
        add_new_alias(aliases, alias, key);
    }
}

/// yargs-parser `camelCase` (with camel-case-expansion on every `--kebab-case` flag is also set as `kebabCase`).
pub fn camel_case(input: &str) -> String {
    let is_camel_case = input != input.to_lowercase() && input != input.to_uppercase();
    let s = if is_camel_case {
        input
    } else {
        &input.to_lowercase()
    };
    if !s.contains('-') && !s.contains('_') {
        return s.to_owned();
    }
    let leading = s.chars().take_while(|c| *c == '-').count();
    let mut out = String::new();
    let mut next_upper = false;
    for (i, c) in s.char_indices() {
        if i < leading {
            continue;
        }
        let c = if next_upper {
            next_upper = false;
            c.to_uppercase().next().unwrap_or(c)
        } else {
            c
        };
        if i != 0 && (c == '-' || c == '_') {
            next_upper = true;
        } else if c != '-' && c != '_' {
            out.push(c);
        }
    }
    out
}

/// yargs-parser `looksLikeNumber`.
fn looks_like_number(s: &str) -> bool {
    if HEX.is_match(&s.to_ascii_lowercase()) {
        return true;
    }
    if s.starts_with('0') && !s[1..].starts_with('.') && s.len() > 1 {
        return false;
    }
    LOOKS_LIKE_NUMBER.is_match(s)
}

/// JavaScript `Number(string)` for the strings `looksLikeNumber` accepts.
fn number_value(s: &str) -> Value {
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("0x") {
        let mut v = 0f64;
        for c in lower[2..].chars() {
            v = v * 16.0 + c.to_digit(16).unwrap() as f64;
        }
        return crate::config::js_number_value(v);
    }
    let mut text = s.to_owned();
    if text.starts_with("-.") {
        text = format!("-0.{}", &text[2..]);
    } else if text.starts_with('.') {
        text = format!("0{text}");
    }
    if text.ends_with('.') {
        text.push('0');
    }
    crate::config::js_number_value(text.parse::<f64>().unwrap_or(f64::NAN))
}

/// JavaScript `+ 1` (yargs-parser's `increment` quirk: a value of exactly `1` counts up the existing value).
fn plus_one(existing: &Value) -> Value {
    match existing {
        Value::Number(n) => Value::from(n.as_f64().unwrap_or(f64::NAN) + 1.0),
        Value::String(s) => Value::String(format!("{s}1")),
        Value::Bool(b) => Value::from(if *b { 2.0 } else { 1.0 }),
        Value::Array(items) => Value::String(format!(
            "{}1",
            items.iter().map(js_to_string).collect::<Vec<_>>().join(",")
        )),
        Value::Object(_) => Value::String("[object Object]1".to_owned()),
        Value::Null => Value::from(1.0),
    }
}

/// JavaScript `String(value)` for JSON values.
pub fn js_to_string(v: &Value) -> String {
    match v {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => js_number_to_string(n.as_f64().unwrap_or(f64::NAN)),
        Value::String(s) => s.clone(),
        Value::Array(items) => items.iter().map(js_to_string).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".to_owned(),
    }
}

fn sanitize_key(key: &str) -> String {
    if key == "__proto__" {
        "___proto___".to_owned()
    } else {
        key.to_owned()
    }
}

/// yargs-parser `setKey` with dot-notation on and no array/count flags: intermediate keys become objects
/// (a non-object value there is turned into `[value, {}]`), duplicates become arrays, and a value of
/// exactly `1` increments what is already there.
fn set_key(obj: &mut Value, keys: &[&str], value: Value, is_bool: &dyn Fn(&str) -> bool) {
    let key = sanitize_key(keys[0]);
    if keys.len() > 1 {
        let map = obj.as_object_mut().expect("argv containers are objects");
        let slot = map.entry(key).or_insert(Value::Null);
        if slot.is_null() {
            *slot = Value::Object(Map::new());
        }
        if slot.is_array() {
            slot.as_array_mut()
                .expect("array")
                .push(Value::Object(Map::new()));
        } else if !slot.is_object() {
            *slot = Value::Array(vec![std::mem::take(slot), Value::Object(Map::new())]);
        } else {
            return set_key(slot, &keys[1..], value, is_bool);
        }
        let last = slot
            .as_array_mut()
            .and_then(|a| a.last_mut())
            .expect("pushed object");
        return set_key(last, &keys[1..], value, is_bool);
    }
    let map = obj.as_object_mut().expect("argv containers are objects");
    let existing = map.get(&key).cloned();
    let new_value = if matches!(&value, Value::Number(n) if n.as_f64() == Some(1.0)) {
        match existing {
            None | Some(Value::Null) => Value::from(1.0),
            Some(cur) => plus_one(&cur),
        }
    } else if matches!(existing, Some(Value::Array(_))) {
        let mut list = existing.unwrap().as_array().cloned().unwrap_or_default();
        list.push(value);
        Value::Array(list)
    } else if !matches!(existing, None | Some(Value::Null)) && !is_bool(&keys[keys.len() - 1]) {
        Value::Array(vec![existing.unwrap(), value])
    } else {
        value
    };
    map.insert(key, new_value);
}

/// yargs-parser with the `parseCliArgs` configuration: `bools` are `boolean` flags, `strings` are `string`
/// flags and everything else is the library default (camel-case-expansion, boolean-negation,
/// parse-numbers, dot-notation, duplicate-arguments-array, `--` ends the options). The returned map is the
/// `argv` object (`_` first, then keys in sorted order).
pub fn yargs_parse(
    args: &[String],
    bools: &[&'static str],
    strings: &[&'static str],
) -> IndexMap<String, Value> {
    let mut parser = Parser {
        bools,
        strings,
        aliases: HashMap::new(),
        argv: Map::new(),
    };
    parser.argv.insert("_".to_owned(), Value::Array(Vec::new()));
    let mut not_flags: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let truncated = TRIPLE_DASH.replace(arg, "---").into_owned();
        let next = args.get(i + 1);
        let mut consumed_next = false;
        if OPTIONS_WITHOUT_KEY.is_match(&truncated) {
            parser.push_positional(arg);
        } else if EQ_GATE.is_match(arg) {
            let m = EQ_SPLIT.captures(arg).expect("gate matched");
            parser.set_arg(&m[1], Value::String(m[2].to_owned()), true);
        } else if let Some(m) = NEGATED_BOOLEAN.captures(arg) {
            parser.set_arg(&m[1], Value::Bool(false), false);
        } else if LONG.is_match(arg) {
            let key = LONG_KEY.captures(arg).expect("gate matched")[1].to_owned();
            if next.is_some_and(|n| !n.starts_with('-') || NEGATIVE.is_match(n))
                && !parser.is_bool(&key)
            {
                parser.set_arg(&key, Value::String(next.unwrap().clone()), false);
                consumed_next = true;
            } else if next.is_some_and(|n| TRUE_FALSE.is_match(n)) {
                parser.set_arg(&key, Value::String(next.unwrap().clone()), false);
                consumed_next = true;
            } else {
                let default = parser.default_value(&key);
                parser.set_arg(&key, default, false);
            }
        } else if SHORT_DOT_EQ.is_match(arg) {
            let m = SHORT_EQ_SPLIT.captures(arg).expect("gate matched");
            parser.set_arg(&m[1], Value::String(m[2].to_owned()), false);
        } else if SHORT_DOT.is_match(arg) && !NEGATIVE.is_match(arg) {
            let key = SHORT_DOT_KEY.captures(arg).expect("gate matched")[1].to_owned();
            if next.is_some_and(|n| !n.starts_with('-')) && !parser.is_bool(&key) {
                parser.set_arg(&key, Value::String(next.unwrap().clone()), false);
                consumed_next = true;
            } else {
                let default = parser.default_value(&key);
                parser.set_arg(&key, default, false);
            }
        } else if SHORT.is_match(arg) && !NEGATIVE.is_match(arg) {
            let chars: Vec<char> = arg.chars().collect();
            let letters: Vec<char> = chars[1..chars.len() - 1].to_vec();
            let mut broken = false;
            for j in 0..letters.len() {
                let rest: String = chars[j + 2..].iter().collect();
                if letters.get(j + 1) == Some(&'=') {
                    parser.set_arg(
                        &letters[j].to_string(),
                        Value::String(chars[j + 3..].iter().collect()),
                        false,
                    );
                    broken = true;
                    break;
                }
                if rest == "-" {
                    parser.set_arg(
                        &letters[j].to_string(),
                        Value::String("-".to_owned()),
                        false,
                    );
                    continue;
                }
                if letters[j].is_ascii_alphabetic()
                    && SHORT_NUMBER.is_match(&rest)
                    && !rest.is_empty()
                    && !parser.is_bool(&rest)
                {
                    parser.set_arg(&letters[j].to_string(), Value::String(rest), false);
                    broken = true;
                    break;
                }
                // `letters[j + 1].match(/\W/)`: JS `\w` is ASCII only
                if letters
                    .get(j + 1)
                    .is_some_and(|c| !c.is_ascii_alphanumeric() && *c != '_')
                {
                    parser.set_arg(&letters[j].to_string(), Value::String(rest), false);
                    broken = true;
                    break;
                }
                let key = letters[j].to_string();
                let default = parser.default_value(&key);
                parser.set_arg(&key, default, false);
            }
            let key = chars[chars.len() - 1];
            if !broken && key != '-' {
                let key = key.to_string();
                if next.is_some_and(|n| !NEXT_FLAG.is_match(n) || NEGATIVE.is_match(n))
                    && !parser.is_bool(&key)
                {
                    parser.set_arg(&key, Value::String(next.unwrap().clone()), false);
                    consumed_next = true;
                } else if next.is_some_and(|n| TRUE_FALSE.is_match(n)) {
                    parser.set_arg(&key, Value::String(next.unwrap().clone()), false);
                    consumed_next = true;
                } else {
                    let default = parser.default_value(&key);
                    parser.set_arg(&key, default, false);
                }
            }
        } else if SINGLE_DIGIT.is_match(arg) && parser.bools.iter().any(|b| *b == &arg[1..]) {
            let default = parser.default_value(&arg[1..]);
            parser.set_arg(&arg[1..], default, false);
        } else if arg == "--" {
            not_flags = args[i + 1..].to_vec();
            break;
        } else {
            parser.push_positional(arg);
        }
        i += if consumed_next { 2 } else { 1 };
    }
    // everything after `--` is positional, without number coercion
    if let Some(Value::Array(list)) = parser.argv.get_mut("_") {
        for f in not_flags {
            list.push(Value::String(f));
        }
    }
    parser.argv.into_iter().collect()
}

/// `--lossy-mode`: `z.object({ videoEncoder: z.enum(['libx264','libx265','libsvtav1']) })` parsed from JSON5.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LossyMode {
    Libx264,
    Libx265,
    Libsvtav1,
}

impl LossyMode {
    pub fn video_encoder(&self) -> &'static str {
        match self {
            LossyMode::Libx264 => "libx264",
            LossyMode::Libx265 => "libx265",
            LossyMode::Libsvtav1 => "libsvtav1",
        }
    }
}

/// The module-scope `lossyModeSchema.parse(JSON5.parse(argv.lossyMode))` of `index.ts`, which throws at
/// startup on bad input (the error is zod's `prettifyError` text).
pub fn parse_lossy_mode(json: &str) -> Result<LossyMode, String> {
    let value = json5_parse(json)?;
    let Some(obj) = value.as_object() else {
        return Err(format!(
            "✖ Invalid input: expected object, received {}",
            received_type(&value)
        ));
    };
    match obj.get("videoEncoder") {
        Some(Value::String(s)) => match s.as_str() {
            "libx264" => Ok(LossyMode::Libx264),
            "libx265" => Ok(LossyMode::Libx265),
            "libsvtav1" => Ok(LossyMode::Libsvtav1),
            _ => Err("✖ Invalid option: expected one of \"libx264\"|\"libx265\"|\"libsvtav1\"\n  → at videoEncoder".to_owned()),
        },
        Some(other) => Err(format!("✖ Invalid input: expected string, received {}\n  → at videoEncoder", received_type(other))),
        None => Err("✖ Invalid input\n  → at videoEncoder".to_owned()),
    }
}

fn received_type(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

impl CliArgs {
    /// `argv._`: the positional arguments as parsed (numeric-looking ones are numbers).
    pub fn positionals(&self) -> Vec<Value> {
        self.argv
            .get("_")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    }

    /// `argv._.map(String)`: the files/directories to open (relative paths are resolved by the renderer).
    pub fn files(&self) -> Vec<String> {
        self.positionals().iter().map(js_to_string).collect()
    }

    fn string_flag(&self, key: &str) -> Option<&str> {
        match self.argv.get(key) {
            Some(Value::String(s)) => Some(s.as_str()),
            _ => None,
        }
    }

    /// `argv.settingsJson` (`!= null` check of `init`): absent when the flag was not given or is not a string.
    pub fn settings_json(&self) -> Option<&str> {
        self.string_flag("settingsJson")
    }

    /// `argv.configDir`.
    pub fn config_dir(&self) -> Option<&str> {
        self.string_flag("configDir")
    }

    /// `argv.localesPath`.
    pub fn locales_path(&self) -> Option<&str> {
        self.string_flag("localesPath")
    }

    /// `Boolean(argv.disableNetworking)`.
    pub fn disable_networking(&self) -> bool {
        !matches!(
            self.argv.get("disableNetworking"),
            None | Some(Value::Bool(false))
        )
    }

    /// `port = typeof httpApi === 'number' ? httpApi : 8080` when `httpApi != null` (the flag is not
    /// declared, so `--http-api 8081` is a number, `--http-api` alone is `true`).
    pub fn http_api_port(&self) -> Option<f64> {
        match self.argv.get("httpApi") {
            None => None,
            Some(Value::Number(n)) => Some(n.as_f64().unwrap_or(crate::api::DEFAULT_HTTP_API_PORT)),
            Some(_) => Some(crate::api::DEFAULT_HTTP_API_PORT),
        }
    }

    /// `argv.keyboardAction` (truthy): only honoured by a second instance.
    pub fn keyboard_action(&self) -> Option<&str> {
        self.string_flag("keyboardAction").filter(|s| !s.is_empty())
    }

    /// `argv.lossyMode` (truthy) — the raw JSON5 text.
    pub fn lossy_mode_json(&self) -> Option<&str> {
        self.string_flag("lossyMode").filter(|s| !s.is_empty())
    }

    /// `parseCliKeyboardActionArgs(argv.keyboardAction, argv._, workingDirectory)` for the `second-instance`
    /// handler.
    pub fn parse_keyboard_action_args(
        &self,
        working_directory: &str,
    ) -> Result<Vec<Value>, String> {
        parse_cli_keyboard_action_args(
            self.keyboard_action().unwrap_or_default(),
            &self.positionals(),
            working_directory,
        )
    }
}

/// `resolveCliFileArgs(args, workingDirectory)`: relative paths are resolved against `working_directory`
/// (POSIX `path` semantics). Absolute paths are kept as they are.
pub fn resolve_cli_file_args(args: &[String], working_directory: &str) -> Vec<String> {
    args.iter()
        .map(|arg| {
            if arg.starts_with('/') {
                arg.clone()
            } else {
                normalize_path(&format!("{working_directory}/{arg}"))
            }
        })
        .collect()
}

/// `parseCliKeyboardActionArgs`: every positional is JSON5 (`String(arg)`), and for `openFiles` a single
/// JSON array of paths is resolved against `working_directory` (`z.tuple([z.string().array()])`).
pub fn parse_cli_keyboard_action_args(
    action: &str,
    raw_args: &[Value],
    working_directory: &str,
) -> Result<Vec<Value>, String> {
    let mut args = Vec::with_capacity(raw_args.len());
    for raw in raw_args {
        args.push(match raw {
            // `JSON5.parse(String(number))` is the number itself
            Value::Number(n) => Value::Number(n.clone()),
            other => json5_parse(&js_to_string(other))?,
        });
    }
    if action != "openFiles" {
        return Ok(args);
    }
    if let [Value::Array(paths)] = args.as_slice() {
        if let Some(paths) = string_array(paths) {
            return Ok(vec![Value::Array(
                resolve_cli_file_args(&paths, working_directory)
                    .into_iter()
                    .map(Value::String)
                    .collect(),
            )]);
        }
    }
    Ok(args)
}

/// `openFilesActionArgsSchema` (`z.tuple([z.string().array()])`): exactly one argument, an array of strings.
pub fn is_open_files_args(args: &[Value]) -> bool {
    matches!(args, [Value::Array(paths)] if string_array(paths).is_some())
}

fn string_array(paths: &[Value]) -> Option<Vec<String>> {
    paths
        .iter()
        .map(|p| p.as_str().map(str::to_owned))
        .collect()
}
