use flate2::read::ZlibDecoder;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use thiserror::Error;
use tokentool_core::storage::is_newer_version;

const JIMAGE_MAGIC: u32 = 0xCAFE_DADA;
const COMPRESSED_MAGIC: u32 = 0xCAFE_FAFA;
const OVERLAY_PREFIX: &str = "net/rptools/tokentool/overlays/";
const MAX_JIMAGE_FILE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_JIMAGE_ENTRY_BYTES: usize = 32 * 1024 * 1024;
const MAX_JIMAGE_EXTRACT_FILES: usize = 2048;
const MAX_JIMAGE_EXTRACT_TOTAL_BYTES: u64 = 256 * 1024 * 1024;
const MAX_JIMAGE_ATTRS: usize = 16;
const MAX_DECOMPRESS_ROUNDS: usize = 8;

#[derive(Debug, Error)]
pub enum JImageError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Invalid JImage file: {0}")]
    InvalidFormat(String),
}

struct JImageEntry {
    module: String,
    rel_path: String,
    offset: usize,
    compressed: usize,
    uncompressed: usize,
}

fn read_u32_le(buf: &[u8], off: usize) -> Result<u32, JImageError> {
    let slice: [u8; 4] = buf
        .get(off..off + 4)
        .ok_or_else(|| JImageError::InvalidFormat("unexpected EOF".into()))?
        .try_into()
        .unwrap();
    Ok(u32::from_le_bytes(slice))
}

fn read_u64_le(buf: &[u8], off: usize) -> Result<u64, JImageError> {
    let slice: [u8; 8] = buf
        .get(off..off + 8)
        .ok_or_else(|| JImageError::InvalidFormat("unexpected EOF".into()))?
        .try_into()
        .unwrap();
    Ok(u64::from_le_bytes(slice))
}

fn read_cstr(strings: &[u8], off: usize) -> String {
    if off >= strings.len() {
        return String::new();
    }
    let slice = &strings[off..];
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..end]).into_owned()
}

fn decompress_resource(raw: &[u8], strings: &[u8]) -> Result<Vec<u8>, JImageError> {
    if raw.len() > MAX_JIMAGE_ENTRY_BYTES {
        return Err(JImageError::InvalidFormat("entry exceeds size limit".into()));
    }
    let mut cur = raw.to_vec();
    let mut rounds = 0usize;
    while cur.len() >= 29 {
        if rounds >= MAX_DECOMPRESS_ROUNDS {
            return Err(JImageError::InvalidFormat("too many compression layers".into()));
        }
        rounds += 1;
        // JImage CompressedResourceHeader uses the same endianness as the JImage file header (LE on x86_64).
        let magic = read_u32_le(&cur, 0)?;
        if magic != COMPRESSED_MAGIC {
            break;
        }
        let csize = usize::try_from(read_u64_le(&cur, 4)?)
            .map_err(|_| JImageError::InvalidFormat("compressed size overflow".into()))?;
        let _usize = read_u64_le(&cur, 12)?;
        let name_off = read_u32_le(&cur, 20)? as usize;
        let _cfg_off = read_u32_le(&cur, 24)? as usize;
        let is_term = cur[28];
        let name = read_cstr(strings, name_off);
        let payload_end = 29usize
            .checked_add(csize)
            .ok_or_else(|| JImageError::InvalidFormat("compressed payload offset overflow".into()))?;
        let payload = cur
            .get(29..payload_end)
            .ok_or_else(|| JImageError::InvalidFormat("truncated compressed payload".into()))?;
        if name == "zip" {
            let mut dec = ZlibDecoder::new(payload).take((MAX_JIMAGE_ENTRY_BYTES as u64) + 1);
            let mut out = Vec::new();
            dec.read_to_end(&mut out)?;
            if out.len() > MAX_JIMAGE_ENTRY_BYTES {
                return Err(JImageError::InvalidFormat("decompressed entry exceeds size limit".into()));
            }
            cur = out;
        } else {
            return Err(JImageError::InvalidFormat(format!(
                "unsupported JImage decompressor '{name}'"
            )));
        }
        if is_term != 0 {
            break;
        }
    }
    Ok(cur)
}

fn parse_jimage(
    data: &[u8],
    module_filter: &str,
) -> Result<(usize, usize, usize, Vec<JImageEntry>), JImageError> {
    if data.len() < 28 {
        return Err(JImageError::InvalidFormat("file too small".into()));
    }
    let magic = read_u32_le(data, 0)?;
    if magic != JIMAGE_MAGIC {
        return Err(JImageError::InvalidFormat(format!(
            "bad magic: {magic:#x}"
        )));
    }
    let tbl_len = read_u32_le(data, 16)? as usize;
    let loc_size = read_u32_le(data, 20)? as usize;
    let str_size = read_u32_le(data, 24)? as usize;

    let tbl_bytes = tbl_len
        .checked_mul(4)
        .ok_or_else(|| JImageError::InvalidFormat("table size overflow".into()))?;
    let offsets_base = 28usize
        .checked_add(tbl_bytes)
        .ok_or_else(|| JImageError::InvalidFormat("header offset overflow".into()))?;
    let loc_base = offsets_base
        .checked_add(tbl_bytes)
        .ok_or_else(|| JImageError::InvalidFormat("header offset overflow".into()))?;
    let str_base = loc_base
        .checked_add(loc_size)
        .ok_or_else(|| JImageError::InvalidFormat("header offset overflow".into()))?;
    let res_base = str_base
        .checked_add(str_size)
        .ok_or_else(|| JImageError::InvalidFormat("header offset overflow".into()))?;
    if res_base > data.len() {
        return Err(JImageError::InvalidFormat("header exceeds file length".into()));
    }

    let locations = &data[loc_base..loc_base + loc_size];
    let strings = &data[str_base..str_base + str_size];

    let mut seen = std::collections::HashSet::new();
    let mut entries = Vec::new();

    for i in 0..tbl_len {
        let loff = read_u32_le(data, offsets_base + i * 4)? as usize;
        if !seen.insert(loff) {
            continue;
        }
        let mut p = loff;
        let mut attrs = [0usize; 8];
        let mut present = [false; 8];
        let mut attr_count = 0usize;
        while p < loc_size && attr_count < MAX_JIMAGE_ATTRS {
            let b = locations[p];
            p += 1;
            if b == 0 {
                break;
            }
            attr_count += 1;
            let kind = (b >> 3) as usize;
            let len = ((b & 0x7) + 1) as usize;
            if p + len > loc_size {
                break;
            }
            let mut val = 0u64;
            for &byte in &locations[p..p + len] {
                val = (val << 8) | (byte as u64);
            }
            p += len;
            if kind < 8 {
                attrs[kind] = usize::try_from(val)
                    .map_err(|_| JImageError::InvalidFormat("attribute value overflow".into()))?;
                present[kind] = true;
            }
        }
        let module = if present[1] {
            read_cstr(strings, attrs[1])
        } else {
            String::new()
        };
        if module != module_filter {
            continue;
        }
        let parent = if present[2] {
            read_cstr(strings, attrs[2])
        } else {
            String::new()
        };
        let base = if present[3] {
            read_cstr(strings, attrs[3])
        } else {
            String::new()
        };
        let ext = if present[4] {
            read_cstr(strings, attrs[4])
        } else {
            String::new()
        };
        let mut rel = String::new();
        if !parent.is_empty() {
            rel.push_str(&parent);
            rel.push('/');
        }
        rel.push_str(&base);
        if !ext.is_empty() {
            rel.push('.');
            rel.push_str(&ext);
        }
        entries.push(JImageEntry {
            module,
            rel_path: rel,
            offset: attrs[5],
            compressed: attrs[6],
            uncompressed: attrs[7],
        });
    }

    Ok((str_base, str_size, res_base, entries))
}

fn extract_entry_bytes(
    data: &[u8],
    res_base: usize,
    strings: &[u8],
    e: &JImageEntry,
) -> Result<Vec<u8>, JImageError> {
    let start = res_base
        .checked_add(e.offset)
        .ok_or_else(|| JImageError::InvalidFormat("entry offset overflow".into()))?;
    if e.compressed > 0 {
        let end = start
            .checked_add(e.compressed)
            .ok_or_else(|| JImageError::InvalidFormat("entry size overflow".into()))?;
        let raw = data
            .get(start..end)
            .ok_or_else(|| JImageError::InvalidFormat("entry out of bounds".into()))?;
        decompress_resource(raw, strings)
    } else {
        if e.uncompressed > MAX_JIMAGE_ENTRY_BYTES {
            return Err(JImageError::InvalidFormat("entry exceeds size limit".into()));
        }
        let end = start
            .checked_add(e.uncompressed)
            .ok_or_else(|| JImageError::InvalidFormat("entry size overflow".into()))?;
        Ok(data
            .get(start..end)
            .ok_or_else(|| JImageError::InvalidFormat("entry out of bounds".into()))?
            .to_vec())
    }
}

fn is_windows_reserved_name(segment: &str) -> bool {
    let stem = segment.split('.').next().unwrap_or(segment).trim_end();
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

/// Safely join a relative slash-separated JImage path inside `target_dir`, blocking `..`,
/// backslashes, drive prefixes (`C:/...`), root prefixes, reserved Windows names, trailing
/// dots/spaces, symlinks, and empty/null segments (CRIT-SEC-02).
fn safe_join_rel(target_dir: &Path, dest_rel: &str) -> Option<PathBuf> {
    if dest_rel.is_empty() || dest_rel.contains('\\') || dest_rel.contains('\0') {
        return None;
    }
    let mut out = target_dir.to_path_buf();
    let mut count = 0usize;
    for part in dest_rel.split('/') {
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.contains(':')
            || part.ends_with('.')
            || part.ends_with(' ')
            || is_windows_reserved_name(part)
        {
            return None;
        }
        let mut comps = Path::new(part).components();
        match (comps.next(), comps.next()) {
            (Some(std::path::Component::Normal(os)), None) => {
                out.push(os);
                // Reject symlinks anywhere along the resolved target path
                if let Ok(meta) = fs::symlink_metadata(&out) {
                    if meta.file_type().is_symlink() {
                        return None;
                    }
                }
                count += 1;
            }
            _ => return None,
        }
    }
    if count == 0 {
        None
    } else {
        Some(out)
    }
}

fn read_jimage_bounded(jimage_path: &Path) -> Result<Vec<u8>, JImageError> {
    tokentool_core::read_file_bounded(jimage_path, MAX_JIMAGE_FILE_BYTES)
        .map_err(|e| JImageError::InvalidFormat(e.to_string()))
}

/// Extract a single file from the `net.rptools.tokentool` module inside a JDK JImage.
pub fn extract_jimage_entry(
    jimage_path: &Path,
    rel_path: &str,
) -> Result<Option<Vec<u8>>, JImageError> {
    let data = read_jimage_bounded(jimage_path)?;
    extract_jimage_entry_from_bytes(&data, rel_path)
}

/// Extract a single file from an already-loaded JImage byte buffer (avoids reading 100MB 3x).
pub fn extract_jimage_entry_from_bytes(
    data: &[u8],
    rel_path: &str,
) -> Result<Option<Vec<u8>>, JImageError> {
    let (str_base, str_size, res_base, entries) = parse_jimage(data, "net.rptools.tokentool")?;
    let strings = &data[str_base..str_base + str_size];
    for e in entries {
        if e.rel_path == rel_path && e.module == "net.rptools.tokentool" {
            let bytes = extract_entry_bytes(data, res_base, strings, &e)?;
            return Ok(Some(bytes));
        }
    }
    Ok(None)
}

/// Extract versioned default overlays (`v2`, `v2_1`, ...) newer than `since_version` into `target_dir`.
pub fn extract_overlays_from_jimage(
    jimage_path: &Path,
    target_dir: &Path,
    since_version: &str,
) -> Result<usize, JImageError> {
    let data = read_jimage_bounded(jimage_path)?;
    let (str_base, str_size, res_base, entries) = parse_jimage(&data, "net.rptools.tokentool")?;
    let strings = &data[str_base..str_base + str_size];
    fs::create_dir_all(target_dir)?;

    let mut installed = 0usize;
    let mut total_bytes = 0u64;
    for e in entries {
        if installed >= MAX_JIMAGE_EXTRACT_FILES {
            break;
        }
        if !e.rel_path.starts_with(OVERLAY_PREFIX) || e.rel_path.ends_with('/') {
            continue;
        }
        let sub = &e.rel_path[OVERLAY_PREFIX.len()..];
        let Some(slash) = sub.find('/') else {
            continue;
        };
        // Guard against slash == 0 or non-ASCII leading byte (BUG-06)
        let Some(ver_raw) = sub.strip_prefix('v').or_else(|| sub.strip_prefix('V')) else {
            continue;
        };
        let Some((ver_part, dest_rel)) = ver_raw.split_once('/') else {
            continue;
        };
        if slash == 0 || ver_part.is_empty() {
            continue;
        }
        let version_token = ver_part.replace('_', ".");
        if !is_newer_version(&version_token, since_version) {
            continue;
        }
        let Some(dest_path) = safe_join_rel(target_dir, dest_rel) else {
            continue;
        };
        let bytes = extract_entry_bytes(&data, res_base, strings, &e)?;
        total_bytes = total_bytes.saturating_add(bytes.len() as u64);
        if total_bytes > MAX_JIMAGE_EXTRACT_TOTAL_BYTES {
            return Err(JImageError::InvalidFormat(
                "total extracted JImage overlay size exceeds safety limit".into(),
            ));
        }
        if let Some(parent) = dest_path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&dest_path, bytes)?;
        installed += 1;
    }
    Ok(installed)
}
