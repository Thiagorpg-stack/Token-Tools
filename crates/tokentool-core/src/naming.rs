use crate::model::{DEFAULT_TOKEN_NAME, OutputImageFormat};
use percent_encoding::percent_decode_str;
use regex::Regex;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const MAX_CLEAN_FILENAME_BYTES: usize = 180;

/// Characters disallowed in filenames on Windows/macOS/Linux (preserves Unicode accents like `Dragão`).
#[inline]
fn is_forbidden_filename_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
        )
}

/// Unicode BiDi override/isolate controls that can spoof file extensions (Trojan Source / RTLO).
#[inline]
fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{061C}'
            | '\u{200E}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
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

/// Live-typing sanitizer: strips only OS-forbidden characters (`<>:"/\|?*`, control & BiDi chars)
/// while keeping Unicode letters/accents (`Dragão`, `Ameaça`) and spaces intact during editing.
pub fn strip_invalid_filename_chars(raw: &str) -> String {
    raw.chars()
        .filter(|c| !is_bidi_control(*c))
        .map(|c| if is_forbidden_filename_char(c) { '_' } else { c })
        .collect()
}

/// Exact URL basename extraction regex from `FileSaveUtil.searchURL` (run after percent-decoding).
fn url_image_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"([\w -]+)\.(?i:psd|png|gif|jpg|jpeg|jfif|bmp|webp|tif|tiff)$").unwrap())
}

/// Truncate a string to at most `max_bytes` bytes on a UTF-8 char boundary.
fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// URL-decodes UTF-8, replaces OS-forbidden filename characters with `_` (preserving Unicode accents),
/// strips BiDi controls & trailing Windows dots/spaces, clamps to 180 UTF-8 bytes, blocks `.`/`..`,
/// and neutralizes Windows reserved device names.
pub fn clean_file_name(raw: &str) -> String {
    let decoded = percent_decode_str(raw).decode_utf8_lossy();
    let replaced = strip_invalid_filename_chars(&decoded);
    let trimmed = replaced.trim_start().trim_end_matches([' ', '.']);
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return String::new();
    }
    let capped = truncate_utf8_bytes(trimmed, MAX_CLEAN_FILENAME_BYTES)
        .trim_end_matches([' ', '.']);
    if capped.is_empty() || capped == "." || capped == ".." {
        return String::new();
    }
    if is_windows_reserved_stem(capped) {
        format!("_{capped}")
    } else {
        capped.to_string()
    }
}

/// Extracts an image stem from a URL (decoding percent-encoding BEFORE matching regex so
/// `Red%20Dragon.png` extracts `"Red Dragon"` cleanly).
pub fn search_url(url: &str) -> String {
    let no_frag_query = url
        .split('#')
        .next()
        .unwrap_or(url)
        .split('?')
        .next()
        .unwrap_or(url);
    let last_segment_raw = no_frag_query.rsplit('/').next().unwrap_or(DEFAULT_TOKEN_NAME);
    let last_segment = percent_decode_str(last_segment_raw).decode_utf8_lossy();
    if let Some(caps) = url_image_regex().captures(&last_segment) {
        if let Some(m) = caps.get(1) {
            let cleaned = clean_file_name(m.as_str());
            if !cleaned.is_empty() {
                return cleaned;
            }
        }
    }
    let stem = Path::new(last_segment.as_ref())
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
    let digits: String = suffix_text
        .chars()
        .filter(|c| c.is_ascii_digit())
        .take(8)
        .collect();
    let width = digits.len().clamp(1, 8);
    let current: u64 = digits.parse().unwrap_or(0);
    let stem = format!("{base}_{current:0width$}");
    let next_suffix = format!("{:0width$}", current.saturating_add(1));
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
