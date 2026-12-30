//! Translations: LosslessCut's `locales/*/translation.json` (i18next format, the English text is the key),
//! embedded. `t` looks the key up in the current language and falls back to the key itself.

use std::sync::{LazyLock, Mutex, OnceLock};

use indexmap::IndexMap;
use cpui::Ui;
use serde_json::Value;

type Strings = IndexMap<String, Value>;

/// `langNames`: the selectable languages, by locale directory.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("en", "English"),
    ("cs", "Čeština"),
    ("de", "Deutsch"),
    ("es", "Español"),
    ("fr", "Français"),
    ("it", "Italiano"),
    ("nl", "Nederlands"),
    ("nb_NO", "Norsk (bokmål)"),
    ("nn", "Norsk (nynorsk)"),
    ("pl", "Polski"),
    ("pt", "Português"),
    ("pt_BR", "Português do Brasil"),
    ("sl", "Slovenščina"),
    ("sk", "Slovenčina"),
    ("fi", "Suomi"),
    ("ru", "Русский"),
    ("uk", "Українська"),
    ("tr", "Türkçe"),
    ("vi", "Tiếng Việt"),
    ("ja", "日本語"),
    ("zh_Hant", "繁體中文"),
    ("zh_Hans", "简体中文"),
    ("ko", "한국어"),
    ("ta", "தமிழ்"),
    ("lt", "Lietuvių"),
    ("hu", "Magyar"),
];

macro_rules! locale {
    ($($code:ident),* $(,)?) => {
        /// The embedded JSON of each language, by locale code.
        pub const LOCALES: &[(&str, &str)] = &[$((stringify!($code), include_str!(concat!("../locales/", stringify!($code), "/translation.json")))),*];
    };
}

locale!(en, cs, de, es, fr, it, nl, nb_NO, nn, pl, pt, pt_BR, sl, sk, fi, ru, uk, tr, vi, ja, zh_Hant, zh_Hans, ko, ta, lt, hu);

/// `mapLang`: an OS locale tag to one of LosslessCut's locale codes.
pub fn map_lang(lng: &str) -> String {
    let base = lng.split(['-', '_']).next().unwrap_or(lng);
    match lng {
        "de-AT" | "de-CH" | "de-DE" | "de-LI" => return "de".into(),
        "es-419" | "es-AR" | "es-CL" | "es-CO" | "es-CR" | "es-ES" | "es-HN" | "es-MX" | "es-PE" | "es-US" | "es-UY" | "es-VE" => return "es".into(),
        "fr-CA" | "fr-CH" | "fr-FR" => return "fr".into(),
        "nb" | "no" | "nb-NO" => return "nb_NO".into(),
        "zh" | "zh-CN" | "zh-Hans" | "zh-Hans-CN" => return "zh_Hans".into(),
        "zh-TW" | "zh-HK" | "zh-Hant" | "zh-Hant-TW" => return "zh_Hant".into(),
        "pt-BR" => return "pt_BR".into(),
        "pt-PT" => return "pt".into(),
        "it-CH" | "it-IT" => return "it".into(),
        _ => {}
    }
    let direct = LANGUAGES.iter().find(|(code, _)| *code == lng).map(|(code, _)| (*code).to_owned());
    direct.or_else(|| {
        let with_region = LANGUAGES.iter().find(|(code, _)| *code == lng.replace('-', "_")).map(|(code, _)| (*code).to_owned());
        with_region.or_else(|| LANGUAGES.iter().find(|(code, _)| *code == base).map(|(code, _)| (*code).to_owned()))
    }).unwrap_or_else(|| "en".into())
}

static CURRENT: OnceLock<Mutex<String>> = OnceLock::new();

fn load(code: &str) -> Strings {
    let text = LOCALES.iter().find(|(c, _)| *c == code).map(|(_, t)| *t).unwrap_or(LOCALES[0].1);
    serde_json::from_str(text).unwrap_or_default()
}
macro_rules! tables {
    ($($code:ident),* $(,)?) => {
        /// The parsed strings of a language, loaded on first use and kept for the process.
        fn table(code: &str) -> Option<&'static Strings> {
            match code {
                $( stringify!($code) => {
                    static T: OnceLock<Strings> = OnceLock::new();
                    Some(T.get_or_init(|| load(stringify!($code))))
                }, )*
                _ => None,
            }
        }
    };
}

fn current_code() -> String {
    CURRENT.get_or_init(|| Mutex::new("en".into())).lock().expect("language").clone()
}

tables!(en, cs, de, es, fr, it, nl, nb_NO, nn, pl, pt, pt_BR, sl, sk, fi, ru, uk, tr, vi, ja, zh_Hant, zh_Hans, ko, ta, lt, hu);
/// Switches the language (an OS locale tag or a locale code).
pub fn set_language(lng: &str) {
    let code = map_lang(lng);
    *CURRENT.get_or_init(|| Mutex::new("en".into())).lock().expect("language") = code;
}

pub fn language() -> String {
    current_code()
}

/// The display name of a locale code, in that language.
pub fn language_name(code: &str) -> &str {
    LANGUAGES.iter().find(|(c, _)| *c == code).map(|(_, n)| *n).unwrap_or(code)
}
fn lookup(code: &str, key: &str) -> Option<String> {
    let value = table(code)?.get(key)?;
    match value {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

/// `t(key)`: the text in the current language, English when untranslated, the key when unknown.
pub fn t(key: &str) -> String {
    let code = current_code();
    lookup(&code, key).or_else(|| lookup("en", key)).unwrap_or_else(|| key.to_owned())
}

/// A translation without its `<n>…</n>` link parts (the docs they led to are gone).
pub fn without_links(text: &str) -> String {
    static TAG: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"<\d+>[^<]*</\d+>").expect("valid regex"));
    TAG.replace_all(text, "").into_owned()
}

/// Replaces `{{name}}` placeholders (i18next interpolation, no escaping).
pub fn interpolate(text: &str, vars: &[(&str, &dyn std::fmt::Display)]) -> String {
    let mut out = text.to_owned();
    for (name, value) in vars {
        out = out.replace(&format!("{{{{{name}}}}}"), &value.to_string());
    }
    out
}

/// `t(key, vars)`.
#[macro_export]
macro_rules! tr {
    ($key:literal $(, $name:ident = $value:expr)* $(,)?) => {{
        $crate::i18n::interpolate(&$crate::i18n::t($key), &[$((stringify!($name), &$value as &dyn std::fmt::Display)),*])
    }};
    ($key:expr) => { $crate::i18n::t(&$key) };
}

/// `t(key, { count })` with i18next plurals: `key_one` / `key_other`.
pub fn tp(key: &str, count: i64, vars: &[(&str, &dyn std::fmt::Display)]) -> String {
    let plural = if count == 1 { format!("{key}_one") } else { format!("{key}_other") };
    let code = current_code();
    let text = lookup(&code, &plural).or_else(|| lookup("en", &plural)).unwrap_or_else(|| key.to_owned());
    interpolate(&text, vars)
}

/// Splits a translation that contains `<n>…</n>` markup (react-i18next `Trans` components) into text and
/// tagged parts, so the caller can render each part with its own widget.
pub fn trans_parts(text: &str) -> Vec<(Option<usize>, String)> {
    static TAG: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"</?(\d+)>").expect("valid regex"));
    let mut parts: Vec<(Option<usize>, String)> = Vec::new();
    let mut open: Option<usize> = None;
    let mut last = 0;
    for mat in TAG.captures_iter(text) {
        let whole = mat.get(0).expect("match");
        let (start, end) = (whole.start(), whole.end());
        let idx: usize = mat[1].parse().unwrap_or(0);
        if start > last {
            parts.push((open, text[last..start].to_owned()));
        }
        let closing = whole.as_str().starts_with("</");
        if closing && start == last {
            // nothing between the tags: the tagged part is a component's place, kept empty
            parts.push((open, String::new()));
        }
        open = if closing { None } else { Some(idx) };
        last = end;
    }
    if last < text.len() {
        parts.push((open, text[last..].to_owned()));
    }
    // an empty tagged part stays: it is where a component goes (`<0></0> to show advanced view`)
    parts.retain(|(tag, s)| tag.is_some() || !s.is_empty());
    parts
}

/// How the `<n>…</n>` tagged part of a `Trans` string is drawn. react-i18next renders a component
/// there; LosslessCut's are `<b>` words, `<kbd>` actions and link buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tagged {
    Bold,
    Code,
    Link,
}

/// A translated string with `<n>…</n>` markup as rich text: `tagged` says how the part with that
/// index is drawn, the rest is text (muted when `muted`). Returns the index of a link that was clicked.
pub fn trans_rich(ui: &mut Ui<'_>, text: &str, muted: bool, tagged: impl Fn(usize) -> Tagged) -> Option<usize> {
    let parts = trans_parts(text);
    let rich = ui.rich_text(|t| {
        for (tag, part) in &parts {
            match tag.map(&tagged) {
                Some(Tagged::Bold) => {
                    t.bold(part);
                }
                Some(Tagged::Code) => {
                    t.code(part);
                }
                Some(Tagged::Link) => {
                    t.link(part, tag.expect("tagged"));
                }
                None => {
                    t.text(part);
                }
            }
        }
    });
    if muted {
        rich.muted().clicked_key()
    } else {
        rich.clicked_key()
    }
}

/// `<p>…</p>` paragraphs of a `Trans` string (`openSendReportDialog`), each without its tags.
pub fn trans_paragraphs(text: &str) -> Vec<String> {
    text.split("<p>").map(|p| p.trim_start_matches("<p>").trim_end_matches("</p>").trim()).filter(|p| !p.is_empty()).map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One test: the current language is process-global, so the cases must not run in parallel.
    #[test]
    fn looks_up_and_falls_back() {
        set_language("en");
        assert_eq!(t("Open"), "Open");
        assert_eq!(t("nonexistent key"), "nonexistent key");
        set_language("zh-Hans");
        assert_eq!(language(), "zh_Hans");
        assert_eq!(t("Open"), "打开");
        assert_eq!(map_lang("nb"), "nb_NO");
        assert_eq!(map_lang("pt-BR"), "pt_BR");
        assert_eq!(map_lang("sv-SE"), "en");
        set_language("en");
        assert_eq!(interpolate("Max {{n}} items", &[("n", &5)]), "Max 5 items");
        // The English strings of LosslessCut: both plural forms read "frames".
        assert_eq!(tp("{{numFrames}} frames", 1, &[("numFrames", &1)]), "1 frames");
        assert_eq!(tp("{{numFrames}} frames", 2, &[("numFrames", &2)]), "2 frames");
        assert_eq!(tp("nonexistent plural", 1, &[]), "nonexistent plural");
        assert_eq!(trans_parts("Press <1>Ctrl</1> or <3>Alt</3>"), vec![(None, "Press ".into()), (Some(1), "Ctrl".into()), (None, " or ".into()), (Some(3), "Alt".into())]);
        // an empty tag is a component's place; an empty text is nothing
        assert_eq!(trans_parts("<0></0> to show advanced view"), vec![(Some(0), "".into()), (None, " to show advanced view".into())]);
        assert_eq!(trans_paragraphs("<p>One <1>x</1></p><p>Two</p>"), vec!["One <1>x</1>".to_owned(), "Two".to_owned()]);
    }
}
