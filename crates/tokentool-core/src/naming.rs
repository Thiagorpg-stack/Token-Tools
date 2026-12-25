use crate::model::{DEFAULT_TOKEN_NAME, OutputImageFormat};
use percent_encoding::percent_decode_str;
use regex::Regex;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Characters disallowed in filenames on Windows/macOS/Linux (preserves Unicode accents like `Dragão`).
#[inline]
fn is_forbidden_filename_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
        )
}

fn is_windows_reserved_stem(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Live-typing sanitizer: strips only OS-forbidden characters (`<>:"/\|?*` and control chars)
/// while keeping Unicode letters/accents (`Dragão`, `Ameaça`) and spaces intact during editing.
pub fn strip_invalid_filename_chars(raw: &str) -> String {
    raw.chars()
        .map(|c| if is_forbidden_filename_char(c) { '_' } else { c })
        .collect()
}

/// Exact URL basename extraction regex from `FileSaveUtil.searchURL`.
fn url_image_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"([\w-]+)\.(?i:psd|png|gif|jpg|jpeg|bmp|webp)").unwrap())
}

/// URL-decodes UTF-8, replaces OS-forbidden filename characters with `_` (preserving Unicode accents),
/// strips trailing Windows dots/spaces, blocks `.`/`..`, and neutralizes Windows reserved device names.
pub fn clean_file_name(raw: &str) -> String {
    let decoded = percent_decode_str(raw).decode_utf8_lossy();
    let replaced = strip_invalid_filename_chars(&decoded);
    let trimmed = replaced.trim_start().trim_end_matches([' ', '.']);
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return String::new();
    }
    if is_windows_reserved_stem(trimmed) {
        format!("_{trimmed}")
    } else {
        trimmed.to_string()
    }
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
    let ext_clean: String = ext
        .trim_start_matches('.')
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    let ext = if ext_clean.is_empty() {
        "png"
    } else {
        ext_clean.as_str()
    };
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
