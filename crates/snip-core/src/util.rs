//! Small helpers shared across the crate. The `js_*` functions reproduce JavaScript number semantics so
//! that parsing behaves exactly like LosslessCut's TypeScript (`parseFloat`, `parseInt`, `toFixed`).

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::ffprobe::AudioChannelInfo;

/// JavaScript `parseFloat`: the longest numeric prefix, `None` for NaN. Also accepts `Infinity`.
pub fn js_parse_float(s: &str) -> Option<f64> {
    let s = s.trim_start();
    let bytes = s.as_bytes();
    let mut i = 0;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    let rest = &s[i..];
    if rest.starts_with("Infinity") {
        return Some(if bytes.first() == Some(&b'-') { f64::NEG_INFINITY } else { f64::INFINITY });
    }
    let mut j = i;
    let mut seen_digit = false;
    let mut seen_dot = false;
    while j < bytes.len() {
        let b = bytes[j];
        if b.is_ascii_digit() {
            seen_digit = true;
        } else if b == b'.' && !seen_dot {
            seen_dot = true;
        } else {
            break;
        }
        j += 1;
    }
    if !seen_digit {
        return None;
    }
    // Exponent, only when followed by (optional sign and) digits.
    if j < bytes.len() && (bytes[j] == b'e' || bytes[j] == b'E') {
        let mut k = j + 1;
        if k < bytes.len() && (bytes[k] == b'+' || bytes[k] == b'-') {
            k += 1;
        }
        if k < bytes.len() && bytes[k].is_ascii_digit() {
            while k < bytes.len() && bytes[k].is_ascii_digit() {
                k += 1;
            }
            j = k;
        }
    }
    s[..j].parse::<f64>().ok()
}

/// JavaScript `parseInt(s, 10)` (with the `0x` prefix handled as in JS when no radix is given).
pub fn js_parse_int(s: &str) -> Option<f64> {
    let s = s.trim_start();
    let (sign, rest) = match s.as_bytes().first() {
        Some(b'-') => (-1.0, &s[1..]),
        Some(b'+') => (1.0, &s[1..]),
        _ => (1.0, s),
    };
    let (radix, digits) = if rest.len() > 2 && (rest.starts_with("0x") || rest.starts_with("0X")) {
        (16, &rest[2..])
    } else {
        (10, rest)
    };
    let end = digits
        .find(|c: char| !c.is_digit(radix))
        .unwrap_or(digits.len());
    if end == 0 {
        return None;
    }
    u128::from_str_radix(&digits[..end], radix).ok().map(|n| sign * n as f64)
}

/// JavaScript `Number.prototype.toFixed(digits)` (2 ≤ digits ≤ 20 as used here, 6 for ffmpeg args).
pub fn js_to_fixed(value: f64, digits: usize) -> String {
    if value.is_nan() {
        return "NaN".into();
    }
    if value.is_infinite() {
        return if value > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    format!("{value:.digits$}")
}

/// LosslessCut `formatFfmpegNumber`: six decimals, always with a decimal point.
pub fn format_ffmpeg_number(time: f64) -> String {
    js_to_fixed(time, 6)
}

/// `parseRatio("16/9")`; `None` unless exactly two non-negative integer parts with a positive denominator.
pub fn parse_ratio(s: &str) -> Option<f64> {
    let mut parts = s.split('/');
    let num = js_parse_int(parts.next()?);
    let den = js_parse_int(parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let (num, den) = (num?, den?);
    (den > 0.0).then(|| num / den)
}

/// LosslessCut `filenamify`: every character that is not a unicode letter, number, space, dot, underscore
/// or hyphen becomes `_`.
pub fn filenamify(name: &str) -> String {
    static INVALID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{N} ._-]").expect("valid regex"));
    INVALID.replace_all(name, "_").into_owned()
}

fn char_utf8_len(c: char) -> usize {
    c.len_utf8()
}

/// `char.length` in JavaScript: UTF-16 code units.
fn char_utf16_len(c: char) -> usize {
    c.len_utf16()
}

/// Truncate a file name to `max_length` (UTF-8 bytes, or UTF-16 units when `utf16`), keeping its
/// extension and cutting out the middle. LosslessCut `truncateFileName`.
pub fn truncate_file_name(name: &str, max_length: usize, utf16: bool) -> String {
    let len = |c: char| if utf16 { char_utf16_len(c) } else { char_utf8_len(c) };
    let length = |s: &str| s.chars().map(len).sum::<usize>();
    if length(name) <= max_length {
        return name.to_owned();
    }
    const ELLIPSIS: &str = "\u{2026}";
    let ext_index = name.rfind('.');
    let ext = match ext_index {
        Some(i) if i > 0 && name.len() - i <= 10 => &name[i..],
        _ => "",
    };
    let stem = &name[..name.len() - ext.len()];
    let chars: Vec<char> = stem.chars().collect();
    let budget = max_length.saturating_sub(length(ext) + length(ELLIPSIS));
    let take = |source: &[char], max: usize| -> String {
        let mut out = String::new();
        let mut used = 0;
        for &c in source {
            used += len(c);
            if used > max {
                break;
            }
            out.push(c);
        }
        out
    };
    let head = take(&chars, budget / 2);
    let mut reversed = chars.clone();
    reversed.reverse();
    let tail = take(&reversed, budget - length(&head));
    let tail: String = tail.chars().rev().collect();
    format!("{head}{ELLIPSIS}{tail}{ext}")
}

/// True for channel layouts ffprobe describes as `N channels (A+B+…)`, which swresample rejects.
pub fn has_custom_channel_layout(channel_layout: Option<&str>) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d+ channels \(").expect("valid regex"));
    channel_layout.is_some_and(|l| RE.is_match(l))
}

/// `channelmap=0|1|…` to turn a custom channel layout into a plain `N channels` one.
pub fn get_fix_channel_layout_filter(info: &AudioChannelInfo) -> Option<String> {
    let channels = info.channels?;
    if channels <= 0 || !has_custom_channel_layout(info.channel_layout.as_deref()) {
        return None;
    }
    Some(format!("channelmap={}", (0..channels).map(|i| i.to_string()).collect::<Vec<_>>().join("|")))
}

/// `extname` of Node's path module: the extension with its dot, empty when none.
pub fn extname(path: &str) -> String {
    let name = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match name.rfind('.') {
        Some(0) | None => String::new(),
        Some(i) => name[i..].to_owned(),
    }
}

/// Node `path.parse(p).name`: the base name without its extension.
pub fn file_name_without_ext(path: &str) -> String {
    let name = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = extname(&name);
    name[..name.len() - ext.len()].to_owned()
}

pub fn basename(path: &str) -> String {
    Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

pub fn dirname(path: &str) -> String {
    let dir = Path::new(path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    if dir.is_empty() { ".".into() } else { dir }
}

/// Node `path.join(a, b)` for the common absolute/relative cases: joins with the separator and normalizes.
pub fn path_join(a: &str, b: &str) -> String {
    if b.is_empty() {
        return normalize_path(a);
    }
    if a.is_empty() {
        return normalize_path(b);
    }
    normalize_path(&format!("{a}/{b}"))
}

/// Node `path.normalize` for POSIX-style paths (collapses `//`, resolves `.` and `..` segments lexically).
pub fn normalize_path(p: &str) -> String {
    let absolute = p.starts_with('/');
    let mut out: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if out.last().is_some_and(|s| *s != "..") {
                    out.pop();
                } else if !absolute {
                    out.push("..");
                }
            }
            s => out.push(s),
        }
    }
    let joined = out.join("/");
    if absolute { format!("/{joined}") } else if joined.is_empty() { ".".into() } else { joined }
}

/// An ordered string map that keeps the order of the JSON it came from (JavaScript object order),
/// with non-string values stringified the way LosslessCut's `String(value)` would.
pub type Tags = indexmap::IndexMap<String, String>;

/// `Option<Tags>`: `null` or a missing value gives `None`.
pub fn de_tags_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Tags>, D::Error> {
    let raw = Option::<serde_json::Map<String, Value>>::deserialize(d)?;
    Ok(raw.map(|raw| stringify_tags(raw)))
}

/// `Option<BTreeMap<String, String>>` with the same leniency.
pub fn de_btree_tags_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<std::collections::BTreeMap<String, String>>, D::Error> {
    Ok(Option::<serde_json::Map<String, Value>>::deserialize(d)?.map(|raw| stringify_tags(raw).into_iter().collect()))
}

fn stringify_tags(raw: serde_json::Map<String, Value>) -> Tags {
    raw.into_iter()
        .filter_map(|(k, v)| match v {
            Value::Null => None,
            Value::String(s) => Some((k, s)),
            Value::Bool(b) => Some((k, b.to_string())),
            Value::Number(n) => Some((k, n.to_string())),
            other => Some((k, other.to_string())),
        })
        .collect()
}

/// Deserializes a JSON string, number or null into an optional string (numbers are stringified).
pub fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Null => None,
        Value::String(s) => Some(s),
        other => Some(other.to_string()),
    })
}

/// Deserializes a JSON number, numeric string, null or `N/A` into an optional float, as `parseFloat` would.
pub fn de_f64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Null => None,
        Value::String(s) => js_parse_float(&s),
        Value::Number(n) => n.as_f64(),
        _ => None,
    })
}

/// Deserializes a JSON integer, numeric string, null or `N/A` into an optional unsigned integer, as `parseInt` would.
pub fn de_u32<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    Ok(js_parse_int(&match Value::deserialize(d)? {
        Value::Null => return Ok(None),
        Value::String(s) => s,
        other => other.to_string(),
    })
    .and_then(|n| (n >= 0.0 && n <= u32::MAX as f64).then_some(n as u32)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn js_number_semantics() {
        assert_eq!(js_parse_float("12.5abc"), Some(12.5));
        assert_eq!(js_parse_float("N/A"), None);
        assert_eq!(js_parse_float("1e3x"), Some(1000.0));
        assert_eq!(js_parse_int("0x10"), Some(16.0));
        assert_eq!(js_parse_int("12abc"), Some(12.0));
        assert_eq!(js_to_fixed(1.0, 6), "1.000000");
        assert_eq!(js_to_fixed(-0.0000001, 6), "-0.000000");
        // budget = 10 - 4 (.mp4) - 3 (ellipsis) = 3: head 1 char, tail 2 chars
        assert_eq!(truncate_file_name("abcdefghijklmnop.mp4", 10, false), "a\u{2026}op.mp4");
        assert_eq!(filenamify("a/b:c"), "a_b_c");
        assert_eq!(extname("/x/.hidden"), "");
        assert_eq!(path_join("/a/b", "../c"), "/a/c");
        assert_eq!(normalize_path("a//b/./c/"), "a/b/c");
    }
}
