//! Output paths and file names: LosslessCut `src/renderer/src/util.ts` (`getOutDir`, `getOutPath`,
//! `getSuffixedOutPath`, `getHtml5ifiedPath`, `findExistingHtml5FriendlyFile`, `resolvePathIfNeeded`).
//! Paths are POSIX/Windows strings handled the way Node's `path` module does (see `util.rs`).

use regex::Regex;

use crate::util::{dirname, file_name_without_ext, normalize_path, path_join};

/// `html5ifiedPrefix`.
pub const HTML5IFIED_PREFIX: &str = "html5ified-";

/// `html5dummySuffix`.
pub const HTML5_DUMMY_SUFFIX: &str = "dummy";

/// `getFileDir`: the directory of the file, `None` without a file.
pub fn get_file_dir(file_path: Option<&str>) -> Option<String> {
    file_path.filter(|p| !p.is_empty()).map(dirname)
}

/// `getOutDir`: the custom output directory, else the input file's directory, else nothing.
pub fn get_out_dir(custom_out_dir: Option<&str>, file_path: Option<&str>) -> Option<String> {
    custom_out_dir
        .map(str::to_owned)
        .or_else(|| get_file_dir(file_path))
}

/// `getOutPath`: `join(getOutDir(...), fileName)`; `None` without a file path, even with a custom out dir.
pub fn get_out_path(
    custom_out_dir: Option<&str>,
    file_path: Option<&str>,
    file_name: &str,
) -> Option<String> {
    file_path?;
    let out_dir = get_out_dir(custom_out_dir, file_path)?;
    Some(path_join(&out_dir, file_name))
}

/// `getSuffixedFileName`: `<name without extension>-<suffix>` (LosslessCut prints `undefined` without a file).
pub fn get_suffixed_file_name(file_path: Option<&str>, name_suffix: &str) -> String {
    let base = match file_path {
        Some(p) if !p.is_empty() => file_name_without_ext(p),
        _ => "undefined".into(),
    };
    format!("{base}-{name_suffix}")
}

/// `getSuffixedOutPath`.
pub fn get_suffixed_out_path(
    custom_out_dir: Option<&str>,
    file_path: Option<&str>,
    name_suffix: &str,
) -> Option<String> {
    let file_path = file_path?;
    get_out_path(
        custom_out_dir,
        Some(file_path),
        &get_suffixed_file_name(Some(file_path), name_suffix),
    )
}

/// `getHtml5ifiedPath`: `<base>-html5ified-<mode>.<ext>`, `mp4` on Mac for the modes that encode video,
/// `mkv` otherwise. `mode` is the `Html5ifyMode` string.
pub fn get_html5ified_path(
    custom_out_dir: Option<&str>,
    file_path: &str,
    mode: &str,
    is_mac: bool,
) -> Option<String> {
    let ext = if is_mac && matches!(mode, "slowest" | "slow" | "slow-audio") {
        "mp4"
    } else {
        "mkv"
    };
    get_suffixed_out_path(
        custom_out_dir,
        Some(file_path),
        &format!("{HTML5IFIED_PREFIX}{mode}.{ext}"),
    )
}

/// The order `findExistingHtml5FriendlyFile` prefers the preview files in.
const HTML5IFY_SUFFIXES: [&str; 7] = [
    "slowest",
    "slow-audio",
    "slow",
    "fast-audio-remux",
    "fast-audio",
    "fast",
    HTML5_DUMMY_SUFFIX,
];

/// `findExistingHtml5FriendlyFile`: the existing preview file to reuse, given the out directory's
/// entries (`readdir`). Returns its path and whether it is a dummy (FFmpeg-assisted playback) file.
/// `None` when there is none, or neither a custom out dir nor a file path.
pub fn find_existing_html5_friendly_file(
    dir_entries: &[String],
    custom_out_dir: Option<&str>,
    fp: &str,
) -> Option<(String, bool)> {
    let prefix = get_suffixed_file_name(Some(fp), HTML5IFIED_PREFIX);
    let out_dir = get_out_dir(custom_out_dir, Some(fp))?;
    let html5ified: Vec<&String> = dir_entries
        .iter()
        .filter(|entry| entry.starts_with(&prefix))
        .collect();

    let mut matches: Vec<(&String, Option<&str>)> = Vec::new();
    for suffix in HTML5IFY_SUFFIXES {
        let re = Regex::new(&format!(r"{}\..*$", regex::escape(suffix))).expect("valid regex");
        if let Some(entry) = html5ified
            .iter()
            .copied()
            .find(|entry| re.is_match(&entry.replacen(&prefix, "", 1)))
        {
            matches.push((entry, Some(suffix)));
        }
    }
    // non-suffix matches too, e.g. a custom html5ified- file with none of the suffixes above (last priority)
    let non_matches: Vec<(&String, Option<&str>)> = html5ified
        .iter()
        .copied()
        .filter(|entry| !matches.iter().any(|(m, _)| m == entry))
        .map(|entry| (entry, None))
        .collect();
    matches.extend(non_matches);
    let (entry, suffix) = *matches.first()?;
    Some((
        path_join(&out_dir, entry),
        suffix == Some(HTML5_DUMMY_SUFFIX),
    ))
}

/// Node `path.resolve(p)`: an absolute path, normalized; a relative one is taken from `cwd`.
pub fn resolve_path(p: &str, cwd: &str) -> String {
    if p.starts_with('/') {
        normalize_path(p)
    } else {
        path_join(cwd, p)
    }
}

/// `resolvePathIfNeeded`: relative paths from the command line are resolved against `cwd`; absolute
/// paths are returned untouched.
pub fn resolve_path_if_needed(in_path: &str, cwd: &str) -> String {
    if in_path.starts_with('/') {
        in_path.to_owned()
    } else {
        resolve_path(in_path, cwd)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        assert_eq!(
            get_out_dir(Some("/o"), Some("/a/b.mp4")).as_deref(),
            Some("/o")
        );
        assert_eq!(get_out_dir(None, Some("/a/b.mp4")).as_deref(), Some("/a"));
        assert_eq!(get_out_dir(None, None), None);
        assert_eq!(
            get_out_path(None, Some("/a/b.mp4"), "c/d.mp4").as_deref(),
            Some("/a/c/d.mp4")
        );
        assert_eq!(
            get_suffixed_out_path(None, Some("/a/b.c.mp4"), "x.mkv").as_deref(),
            Some("/a/b.c-x.mkv")
        );
        assert_eq!(get_suffixed_file_name(None, "x"), "undefined-x");
        assert_eq!(
            get_html5ified_path(None, "/a/b.mp4", "slow", true).as_deref(),
            Some("/a/b-html5ified-slow.mp4")
        );
        assert_eq!(
            get_html5ified_path(None, "/a/b.mp4", "slow", false).as_deref(),
            Some("/a/b-html5ified-slow.mkv")
        );
        assert_eq!(resolve_path_if_needed("/x//y/../z", "/cwd"), "/x//y/../z");
        assert_eq!(resolve_path("x/../y", "/cwd"), "/cwd/y");
        assert_eq!(resolve_path_if_needed("x/y", "/cwd"), "/cwd/x/y");
    }

    #[test]
    fn existing_html5ified() {
        let entries = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            find_existing_html5_friendly_file(
                &entries(&["b-html5ified-dummy.mkv", "b-html5ified-slow-audio.mkv"]),
                None,
                "/a/b.mp4"
            ),
            Some(("/a/b-html5ified-slow-audio.mkv".into(), false))
        );
        assert_eq!(
            find_existing_html5_friendly_file(
                &entries(&["b-html5ified-dummy.mkv"]),
                None,
                "/a/b.mp4"
            ),
            Some(("/a/b-html5ified-dummy.mkv".into(), true))
        );
        assert_eq!(
            find_existing_html5_friendly_file(&entries(&["c.mp4"]), None, "/a/b.mp4"),
            None
        );
        assert_eq!(
            find_existing_html5_friendly_file(
                &entries(&["b-html5ified-x.mkv", "b-html5ified-fast.mkv"]),
                None,
                "/a/b.mp4"
            ),
            Some(("/a/b-html5ified-fast.mkv".into(), false))
        );
    }
}
