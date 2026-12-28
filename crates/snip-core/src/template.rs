//! Output file name templates, ported from LosslessCut `src/renderer/src/util/outputNameTemplate.ts`.
//! A template is a JavaScript template literal evaluated with the context below; see `crate::js`.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::js::eval_string;
use crate::segments::{format_seg_num, get_guaranteed_segments, SegmentToExport};
use crate::timecode::{format_timecode, TimecodeFormat};
use crate::util::{extname, filenamify, normalize_path, truncate_file_name};

/// The host platform, for the `isWindows`/`isMac` checks of the template code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Mac,
    Windows,
    Linux,
}

impl Os {
    fn path_sep(self) -> &'static str {
        match self {
            Os::Windows => "\\",
            _ => "/",
        }
    }
}

pub const MAX_FILE_NAME_LENGTH: usize = 250;

/// `defaultCutFileTemplate`.
pub const DEFAULT_CUT_FILE_TEMPLATE: &str = "${FILENAME}-${CUT_FROM}-${CUT_TO}${SEG_SUFFIX}${EXT}";
/// `defaultCutMergedFileTemplate`.
pub const DEFAULT_CUT_MERGED_FILE_TEMPLATE: &str = "${FILENAME}-cut-merged-${EPOCH_MS}${EXT}";
/// `defaultMergedFileTemplate`.
pub const DEFAULT_MERGED_FILE_TEMPLATE: &str = "${FILENAME}-merged-${EPOCH_MS}${EXT}";

pub const SEG_NUM_VARIABLE: &str = "SEG_NUM";
pub const SEG_NUM_INT_VARIABLE: &str = "SEG_NUM_INT";
pub const SELECTED_SEG_NUM_VARIABLE: &str = "SELECTED_SEG_NUM";
pub const SELECTED_SEG_NUM_INT_VARIABLE: &str = "SELECTED_SEG_NUM_INT";
pub const SEG_SUFFIX_VARIABLE: &str = "SEG_SUFFIX";
pub const EXT_VARIABLE: &str = "EXT";
pub const SEG_TAGS_VARIABLE: &str = "SEG_TAGS";

/// `SourceFile` of the template context; `stats` is Node's `fs.Stats` size and times in ms.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceFile {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stats: Option<FileStats>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileStats {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atime: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mtime: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ctime: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub birthtime: Option<f64>,
}

/// `getTemplateProblems` result.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateProblems {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// `None` when the template failed before the names were checked (TypeScript omits the key then).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_as_input_file_name_warning: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedOutFileNames {
    pub file_names: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_file_names: Option<Vec<String>>,
    pub problems: TemplateProblems,
}

/// `getExtensionForFormat`.
pub fn get_extension_for_format(format: &str) -> String {
    match format {
        "matroska" => "mkv",
        "ipod" => "m4a",
        "adts" => "aac",
        "mpegts" => "ts",
        other => other,
    }
    .to_owned()
}

/// `getOutFileExtension`: keeps the input extension unless a custom format is selected (or mov needs `.mov`).
pub fn get_out_file_extension(
    is_custom_format_selected: bool,
    out_format: &str,
    file_path: &str,
) -> String {
    if !is_custom_format_selected
        && !(out_format == "mov" && extname(file_path).to_lowercase() != ".mov")
    {
        return extname(file_path);
    }
    format!(".{}", get_extension_for_format(out_format))
}

fn format_invalid_char(c: char) -> String {
    match u32::from(c) {
        n if n < 0x20 => format!("U+{n:04X}"),
        _ => c.to_string(),
    }
}

/// Windows paths are handled as POSIX paths with backslashes read as separators.
fn host_path(p: &str, os: Os) -> String {
    match os {
        Os::Windows => p.replace('\\', "/"),
        _ => p.to_owned(),
    }
}

/// `getTemplateProblems`: the first problem of the generated names, in LosslessCut's check order.
pub fn get_template_problems(
    file_names: &[String],
    file_path: &str,
    output_dir: &str,
    safe_output_file_name: bool,
    os: Os,
    is_dev: bool,
) -> TemplateProblems {
    let mut ret = TemplateProblems {
        error: None,
        same_as_input_file_name_warning: Some(false),
    };
    let should_check = os == Os::Windows || is_dev;

    for file_name in file_names {
        if file_path.is_empty() {
            ret.error = Some("No file is loaded".into());
            break;
        }

        let mut invalid_chars: std::collections::BTreeSet<char> = std::collections::BTreeSet::new();
        match os {
            Os::Windows => {
                invalid_chars.extend(['<', '>', ':', '"', '|', '?', '*']);
                invalid_chars.extend((0u32..32).filter_map(char::from_u32));
            }
            Os::Mac => {
                invalid_chars.insert(':');
            }
            Os::Linux => {}
        }
        if safe_output_file_name {
            match os {
                Os::Windows => invalid_chars.extend(['/', '\\']),
                _ => {
                    invalid_chars.insert(os.path_sep().chars().next().unwrap_or('/'));
                }
            }
        }

        let in_path = normalize_path(&host_path(file_path, os));
        let out_path = normalize_path(&host_path(
            &crate::util::path_join(output_dir, file_name),
            os,
        ));

        if crate::util::basename(&host_path(file_path, os)) == *file_name {
            ret.same_as_input_file_name_warning = Some(true);
        }
        if file_name.is_empty() {
            ret.error = Some("At least one resulting file name has no length".into());
            break;
        }
        let matching: std::collections::BTreeSet<char> = file_name
            .chars()
            .filter(|c| invalid_chars.contains(c))
            .collect();
        if !matching.is_empty() {
            let chars = matching
                .iter()
                .map(|c| format!("\"{}\"", format_invalid_char(*c)))
                .collect::<Vec<_>>()
                .join(", ");
            ret.error = Some(format!(
                "At least one resulting file name contains invalid character(s): {chars}"
            ));
            break;
        }
        if out_path == in_path {
            ret.error =
                Some("At least one resulting file name is the same as the input path".into());
            break;
        }
        if should_check && file_name.ends_with(|c: char| c.is_whitespace() || c == '.') {
            ret.error = Some("At least one resulting file name ends with a whitespace character or a dot, which is not allowed.".into());
            break;
        }
        if should_check && out_path.encode_utf16().count() >= 259 {
            ret.error = Some("At least one resulting file name will have a too long path".into());
            break;
        }
    }

    if ret.error.is_none() && file_names.len() > 1 {
        let unique: std::collections::BTreeSet<&String> = file_names.iter().collect();
        if unique.len() != file_names.len() {
            ret.error = Some(format!(
                "Output file name template results in duplicate file names (you are trying to export multiple files with the same name). You can fix this for example by adding the \"{SEG_NUM_VARIABLE}\" variable."
            ));
        }
    }
    ret
}

/// `sanitizeName(name, safe)`: `filenamify` when safe, then cut to `max_label_length` UTF-16 units.
pub fn sanitize_name(name: &str, safe: bool, max_label_length: usize) -> String {
    let s = if safe {
        filenamify(name)
    } else {
        name.to_owned()
    };
    let mut units = 0usize;
    let end = s
        .char_indices()
        .find_map(|(i, c)| {
            units += c.len_utf16();
            (units > max_label_length).then_some(i)
        })
        .unwrap_or(s.len());
    s[..end].to_owned()
}

/// `maybeTruncatePath`: only the last path component is truncated, directories are kept as written.
pub fn maybe_truncate_path(file_name: &str, truncate: bool, os: Os) -> String {
    let sep = os.path_sep();
    let path_segs: Vec<&str> = file_name.split(sep).collect();
    let (last, rest) = path_segs.split_last().unwrap_or((&"", &[][..]));
    let truncated = truncate_file_name(last, MAX_FILE_NAME_LENGTH, os == Os::Windows);
    rest.iter()
        .copied()
        .chain([if truncate { truncated.as_str() } else { last }].into_iter())
        .collect::<Vec<_>>()
        .join(sep)
}

/// `interpolateOutFileName`: the template literal `template` evaluated with `ctx`.
pub fn interpolate_out_file_name(template: &str, ctx: &Value) -> Result<String, String> {
    eval_string(&format!("`{template}`"), ctx).map_err(|e| e.message())
}

/// Tags keep insertion order (JavaScript object order).
pub type OrderedTags = indexmap::IndexMap<String, String>;

/// The `FileNameTemplateContext` of LosslessCut; `None` values are left out (JSON drops `undefined`).
#[derive(Debug, Clone, Default)]
pub struct FileNameTemplateContext {
    pub epoch_ms: f64,
    pub source_files: Vec<SourceFile>,
    pub input_file_name_without_ext: String,
    pub ext: String,
    pub export_count: Option<f64>,
    pub current_file_export_count: Option<f64>,
    pub seg_labels: Vec<String>,
    pub seg_suffix: Option<String>,
    pub seg_num: Option<f64>,
    pub seg_num_padded: Option<String>,
    pub selected_seg_num: Option<f64>,
    pub selected_seg_num_padded: Option<String>,
    pub cut_from: Option<f64>,
    pub cut_from_str: Option<String>,
    pub cut_to: Option<f64>,
    pub cut_to_str: Option<String>,
    pub cut_duration_str: Option<String>,
    pub tags: Option<OrderedTags>,
}

/// Converts the context into the object the template sees (`interpolateOutFileName`'s `context`).
pub fn template_context_to_value(ctx: &FileNameTemplateContext) -> Value {
    fn num(v: f64) -> Value {
        serde_json::Number::from_f64(v)
            .map(Value::Number)
            .unwrap_or(Value::Null)
    }
    let mut m = Map::new();
    m.insert(
        "FILENAME".into(),
        Value::String(ctx.input_file_name_without_ext.clone()),
    );
    m.insert(
        "FILES".into(),
        Value::Array(
            ctx.source_files
                .iter()
                .map(|sf| {
                    let empty = FileStats::default();
                    let st = sf.stats.as_ref().unwrap_or(&empty);
                    let mut f = Map::new();
                    f.insert("path".into(), Value::String(sf.path.clone()));
                    f.insert(
                        "name".into(),
                        Value::String(crate::util::basename(&sf.path)),
                    );
                    for (k, v) in [
                        ("size", st.size),
                        ("atime", st.atime),
                        ("mtime", st.mtime),
                        ("ctime", st.ctime),
                        ("birthtime", st.birthtime),
                    ] {
                        if let Some(v) = v {
                            f.insert(k.into(), num(v));
                        }
                    }
                    Value::Object(f)
                })
                .collect(),
        ),
    );
    m.insert(EXT_VARIABLE.into(), Value::String(ctx.ext.clone()));
    m.insert("EPOCH_MS".into(), num(ctx.epoch_ms));
    let labels = &ctx.seg_labels;
    m.insert(
        "SEG_LABEL".into(),
        if labels.len() == 1 {
            Value::String(labels[0].clone())
        } else {
            Value::Array(labels.iter().cloned().map(Value::String).collect())
        },
    );
    for (k, v) in [
        (
            SEG_SUFFIX_VARIABLE,
            ctx.seg_suffix.clone().map(Value::String),
        ),
        (SEG_NUM_INT_VARIABLE, ctx.seg_num.map(num)),
        (
            SEG_NUM_VARIABLE,
            ctx.seg_num_padded.clone().map(Value::String),
        ),
        (SELECTED_SEG_NUM_INT_VARIABLE, ctx.selected_seg_num.map(num)),
        (
            SELECTED_SEG_NUM_VARIABLE,
            ctx.selected_seg_num_padded.clone().map(Value::String),
        ),
        ("CUT_FROM", ctx.cut_from_str.clone().map(Value::String)),
        ("CUT_FROM_NUM", ctx.cut_from.map(num)),
        ("CUT_TO", ctx.cut_to_str.clone().map(Value::String)),
        ("CUT_TO_NUM", ctx.cut_to.map(num)),
        (
            "CUT_DURATION",
            ctx.cut_duration_str.clone().map(Value::String),
        ),
        (
            "FILE_EXPORT_COUNT",
            ctx.current_file_export_count.map(|c| num(c + 1.0)),
        ),
        ("EXPORT_COUNT", ctx.export_count.map(|c| num(c + 1.0))),
    ] {
        if let Some(v) = v {
            m.insert(k.into(), v);
        }
    }
    if let Some(tags) = &ctx.tags {
        // allow both original case and uppercase
        let mut t = serde_json::Map::new();
        for (k, v) in tags {
            t.insert(k.clone(), Value::String(v.clone()));
            t.insert(k.to_uppercase(), Value::String(v.clone()));
        }
        m.insert(SEG_TAGS_VARIABLE.into(), Value::Object(t));
    }
    Value::Object(m)
}

fn format_tc(seconds: f64) -> String {
    format_timecode(
        TimecodeFormat::TimecodeWithDecimalFraction,
        seconds,
        None,
        false,
        true,
    )
}

fn sanitized_tags(
    tags: Option<std::collections::BTreeMap<String, String>>,
    sanitize: &dyn Fn(&str) -> String,
) -> Option<OrderedTags> {
    tags.map(|t| t.into_iter().map(|(k, v)| (k, sanitize(&v))).collect())
}

type GenerateFn<'a> =
    &'a dyn Fn(&str, &dyn Fn(&str) -> String, bool) -> Result<Vec<String>, String>;

fn generate_with_fallback(
    generate: GenerateFn,
    desired_template: &str,
    default_template: &str,
    safe_output_file_name: bool,
    file_path: &str,
    output_dir: &str,
    max_label_length: usize,
    os: Os,
    is_dev: bool,
) -> GeneratedOutFileNames {
    // Fields that did not come from the source file's name must be sanitized, unless the user opted out.
    let sanitize_name_at =
        |safe: bool| move |name: &str| sanitize_name(name, safe, max_label_length);

    let (original_file_names, problems) = match generate(
        desired_template,
        &sanitize_name_at(safe_output_file_name),
        safe_output_file_name,
    ) {
        Ok(names) => {
            let problems = get_template_problems(
                &names,
                file_path,
                output_dir,
                safe_output_file_name,
                os,
                is_dev,
            );
            (Some(names), problems)
        }
        Err(err) => (
            None,
            TemplateProblems {
                error: Some(format!("Template error: {err}")),
                same_as_input_file_name_warning: None,
            },
        ),
    };

    // Try again with the default template if there was an error (sanitizing may fix even the default template).
    if problems.error.is_some() {
        let file_names =
            generate(default_template, &sanitize_name_at(true), true).unwrap_or_default();
        return GeneratedOutFileNames {
            file_names,
            original_file_names,
            problems,
        };
    }
    GeneratedOutFileNames {
        file_names: original_file_names.unwrap_or_default(),
        original_file_names: None,
        problems,
    }
}

/// `generateCutFileNames` parameters.
#[derive(Debug, Clone)]
pub struct CutFileNamesParams<'a> {
    pub file_duration: Option<f64>,
    pub segments_to_export: Vec<SegmentToExport>,
    pub template: &'a str,
    pub is_custom_format_selected: bool,
    pub file_format: &'a str,
    pub source_file: SourceFile,
    pub output_dir: &'a str,
    pub safe_output_file_name: bool,
    pub max_label_length: usize,
    pub output_file_name_min_zero_padding: usize,
    pub export_count: f64,
    pub current_file_export_count: f64,
}

/// `generateCutFileNames`. `now` is `Date.now()`, called once per generation attempt.
pub fn generate_cut_file_names(
    p: &CutFileNamesParams,
    now: &dyn Fn() -> f64,
    os: Os,
    is_dev: bool,
) -> GeneratedOutFileNames {
    let segments = get_guaranteed_segments(p.segments_to_export.clone(), p.file_duration);
    let ext = get_out_file_extension(
        p.is_custom_format_selected,
        p.file_format,
        &p.source_file.path,
    );
    let max_original_index = segments.iter().map(|s| s.original_index).max().unwrap_or(0);
    let generate = |template: &str,
                    sanitize: &dyn Fn(&str) -> String,
                    safe: bool|
     -> Result<Vec<String>, String> {
        let epoch_ms = now();
        segments
            .iter()
            .enumerate()
            .map(|(i, segment)| {
                let name = segment.name.clone().unwrap_or_default();
                let seg_num_padded = format_seg_num(
                    segment.original_index,
                    max_original_index + 1,
                    p.output_file_name_min_zero_padding,
                );
                let seg_suffix = if !name.is_empty() {
                    format!("-{}", sanitize(&name))
                } else if segments.len() > 1 {
                    format!("-seg{seg_num_padded}")
                } else {
                    String::new()
                };
                let ctx = FileNameTemplateContext {
                    epoch_ms,
                    seg_num: Some((segment.original_index + 1) as f64),
                    seg_num_padded: Some(seg_num_padded),
                    selected_seg_num: Some((i + 1) as f64),
                    selected_seg_num_padded: Some(format_seg_num(
                        i,
                        segments.len(),
                        p.output_file_name_min_zero_padding,
                    )),
                    seg_suffix: Some(seg_suffix),
                    source_files: vec![p.source_file.clone()],
                    input_file_name_without_ext: crate::util::file_name_without_ext(
                        &p.source_file.path,
                    ),
                    ext: ext.clone(),
                    seg_labels: vec![sanitize(&name)],
                    cut_from: Some(segment.start),
                    cut_from_str: Some(format_tc(segment.start)),
                    cut_to: Some(segment.end),
                    cut_to_str: Some(format_tc(segment.end)),
                    cut_duration_str: Some(format_tc(segment.end - segment.start)),
                    tags: sanitized_tags(Some(segment.tags.clone().unwrap_or_default()), sanitize),
                    export_count: Some(p.export_count),
                    current_file_export_count: Some(p.current_file_export_count),
                };
                interpolate_out_file_name(template, &template_context_to_value(&ctx))
                    .map(|n| maybe_truncate_path(&n, safe, os))
            })
            .collect()
    };
    generate_with_fallback(
        &generate,
        p.template,
        DEFAULT_CUT_FILE_TEMPLATE,
        p.safe_output_file_name,
        &p.source_file.path,
        p.output_dir,
        p.max_label_length,
        os,
        is_dev,
    )
}

/// `generateCutMergedFileNames` parameters; `epoch_ms` is `Date.now()` when `None`.
#[derive(Debug, Clone)]
pub struct CutMergedFileNamesParams<'a> {
    pub template: &'a str,
    pub is_custom_format_selected: bool,
    pub file_format: &'a str,
    pub source_file: SourceFile,
    pub output_dir: &'a str,
    pub safe_output_file_name: bool,
    pub max_label_length: usize,
    pub export_count: f64,
    pub current_file_export_count: f64,
    pub seg_labels: Vec<String>,
    pub epoch_ms: Option<f64>,
}

/// `generateCutMergedFileNames`.
pub fn generate_cut_merged_file_names(
    p: &CutMergedFileNamesParams,
    now: &dyn Fn() -> f64,
    os: Os,
    is_dev: bool,
) -> GeneratedOutFileNames {
    let epoch_ms = p.epoch_ms.unwrap_or_else(now);
    let ext = get_out_file_extension(
        p.is_custom_format_selected,
        p.file_format,
        &p.source_file.path,
    );
    let generate = |template: &str,
                    sanitize: &dyn Fn(&str) -> String,
                    safe: bool|
     -> Result<Vec<String>, String> {
        let ctx = FileNameTemplateContext {
            epoch_ms,
            source_files: vec![p.source_file.clone()],
            input_file_name_without_ext: crate::util::file_name_without_ext(&p.source_file.path),
            ext: ext.clone(),
            export_count: Some(p.export_count),
            current_file_export_count: Some(p.current_file_export_count),
            seg_labels: p.seg_labels.iter().map(|l| sanitize(l)).collect(),
            ..FileNameTemplateContext::default()
        };
        interpolate_out_file_name(template, &template_context_to_value(&ctx))
            .map(|n| vec![maybe_truncate_path(&n, safe, os)])
    };
    generate_with_fallback(
        &generate,
        p.template,
        DEFAULT_CUT_MERGED_FILE_TEMPLATE,
        p.safe_output_file_name,
        &p.source_file.path,
        p.output_dir,
        p.max_label_length,
        os,
        is_dev,
    )
}

/// `generateMergedFileNames` parameters.
#[derive(Debug, Clone)]
pub struct MergedFileNamesParams<'a> {
    pub template: &'a str,
    pub is_custom_format_selected: bool,
    pub file_format: &'a str,
    pub source_files: Vec<SourceFile>,
    pub output_dir: &'a str,
    pub safe_output_file_name: bool,
    pub max_label_length: usize,
    pub export_count: f64,
    pub epoch_ms: f64,
}

/// `generateMergedFileNames`. An empty `source_files` is an invariant violation in LosslessCut; here it is an error.
pub fn generate_merged_file_names(
    p: &MergedFileNamesParams,
    os: Os,
    is_dev: bool,
) -> GeneratedOutFileNames {
    let Some(first_file) = p.source_files.first() else {
        return GeneratedOutFileNames {
            file_names: Vec::new(),
            original_file_names: None,
            problems: TemplateProblems {
                error: Some("Template error: Invariant failed".into()),
                same_as_input_file_name_warning: None,
            },
        };
    };
    let ext = get_out_file_extension(p.is_custom_format_selected, p.file_format, &first_file.path);
    let generate = |template: &str,
                    sanitize: &dyn Fn(&str) -> String,
                    safe: bool|
     -> Result<Vec<String>, String> {
        let ctx = FileNameTemplateContext {
            epoch_ms: p.epoch_ms,
            source_files: p.source_files.clone(),
            input_file_name_without_ext: crate::util::file_name_without_ext(&first_file.path),
            ext: ext.clone(),
            export_count: Some(p.export_count),
            seg_labels: p
                .source_files
                .iter()
                .map(|f| sanitize(&crate::util::basename(&f.path)))
                .collect(),
            ..FileNameTemplateContext::default()
        };
        interpolate_out_file_name(template, &template_context_to_value(&ctx))
            .map(|n| vec![maybe_truncate_path(&n, safe, os)])
    };
    generate_with_fallback(
        &generate,
        p.template,
        DEFAULT_MERGED_FILE_TEMPLATE,
        p.safe_output_file_name,
        &first_file.path,
        p.output_dir,
        p.max_label_length,
        os,
        is_dev,
    )
}
