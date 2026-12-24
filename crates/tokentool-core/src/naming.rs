use crate::model::{DEFAULT_TOKEN_NAME, OutputImageFormat};
use percent_encoding::percent_decode_str;
use regex::Regex;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Exact sanitization pattern from `AppConstants.VALID_FILE_NAME_REPLACEMENT_PATTERN`.
fn sanitize_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[^a-zA-Z0-9._ `~!@#$%^&()\-=+\[\]{}',]").unwrap())
}

/// Exact URL basename extraction regex from `FileSaveUtil.searchURL`.
fn url_image_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"([\w-]+)\.(?i:psd|png|gif|jpg|jpeg|bmp|webp)").unwrap())
}

/// URL-decodes UTF-8 and replaces invalid filename characters with `_`.
pub fn clean_file_name(raw: &str) -> String {
    let decoded = percent_decode_str(raw).decode_utf8_lossy();
    let cleaned = sanitize_regex().replace_all(&decoded, "_").into_owned();
    // Prevent path traversal or trailing dots/spaces on Windows
    cleaned
        .trim_matches(|c: char| c == '/' || c == '\\')
        .to_string()
}

/// Extracts an image stem from a URL (matching `FileSaveUtil.searchURL`).
pub fn search_url(url: &str) -> String {
    if let Some(caps) = url_image_regex().captures(url) {
        if let Some(m) = caps.get(1) {
            return clean_file_name(m.as_str());
        }
    }
    let last_segment = url
        .split('?')
        .next()
        .unwrap_or(url)
        .rsplit('/')
        .next()
        .unwrap_or(DEFAULT_TOKEN_NAME);
    let stem = Path::new(last_segment)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(DEFAULT_TOKEN_NAME);
    let cleaned = clean_file_name(stem);
    if cleaned.is_empty() {
        DEFAULT_TOKEN_NAME.to_string()
    } else {
        cleaned
    }
}

/// Formats a numbered stem (`<base>_<zero_padded_num>`) and returns `(formatted_stem, next_suffix_str)`.
pub fn format_numbered_stem(base_name: &str, suffix_text: &str) -> (String, String) {
    let base = if base_name.trim().is_empty() {
        DEFAULT_TOKEN_NAME
    } else {
        base_name
    };
    let width = suffix_text.len().max(1);
    let current: u64 = suffix_text.trim().parse().unwrap_or(0);
    let stem = format!("{base}_{current:0width$}");
    let next_suffix = format!("{:0width$}", current + 1);
    (stem, next_suffix)
}

/// Build an output filename in `dir` according to SaveOptions rules, optionally incrementing `suffix_text`.
pub fn build_output_path(
    dir: &Path,
    base_name: &str,
    format: OutputImageFormat,
    use_numbering: bool,
    suffix_text: &mut String,
    increment: bool,
) -> PathBuf {
    let ext = format.extension();
    let cleaned_base = clean_file_name(base_name);
    let stem = if use_numbering {
        let (numbered, next) = format_numbered_stem(&cleaned_base, suffix_text);
        if increment {
            *suffix_text = next;
        }
        numbered
    } else if cleaned_base.trim().is_empty() {
        DEFAULT_TOKEN_NAME.to_string()
    } else {
        cleaned_base
    };

    let file_name = if stem
        .to_ascii_lowercase()
        .ends_with(&format!(".{ext}"))
    {
        stem
    } else {
        format!("{stem}.{ext}")
    };
    dir.join(file_name)
}

/// Generate a non-colliding unique path in `dir` (fixes Java v2.2.1's hardcoded `somefilename.png` bug!).
pub fn unique_file_path(dir: &Path, preferred_stem: &str, ext: &str) -> PathBuf {
    let clean_stem = {
        let c = clean_file_name(preferred_stem);
        if c.is_empty() {
            "overlay".to_string()
        } else {
            c
        }
    };
    let ext = ext.trim_start_matches('.');
    let candidate = dir.join(format!("{clean_stem}.{ext}"));
    if !candidate.exists() {
        return candidate;
    }
    for i in 1..10_000u32 {
        let next = dir.join(format!("{clean_stem}_{i}.{ext}"));
        if !next.exists() {
            return next;
        }
    }
    dir.join(format!("{clean_stem}_new.{ext}"))
}
