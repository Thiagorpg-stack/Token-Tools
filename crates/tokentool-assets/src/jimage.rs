use flate2::read::ZlibDecoder;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use thiserror::Error;
use tokentool_core::storage::is_newer_version;

const JIMAGE_MAGIC: u32 = 0xCAFE_DADA;
const COMPRESSED_MAGIC: u32 = 0xCAFE_FAFA;
const OVERLAY_PREFIX: &str = "net/rptools/tokentool/overlays/";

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
    let mut cur = raw.to_vec();
    while cur.len() >= 29 {
        // JImage CompressedResourceHeader uses the same endianness as the JImage file header (LE on x86_64).
        let magic = read_u32_le(&cur, 0)?;
        if magic != COMPRESSED_MAGIC {
            break;
        }
        let csize = read_u64_le(&cur, 4)? as usize;
        let _usize = read_u64_le(&cur, 12)? as usize;
        let name_off = read_u32_le(&cur, 20)? as usize;
        let _cfg_off = read_u32_le(&cur, 24)? as usize;
        let is_term = cur[28];
        let name = read_cstr(strings, name_off);
        let payload = cur
            .get(29..29 + csize)
            .ok_or_else(|| JImageError::InvalidFormat("truncated compressed payload".into()))?;
        if name == "zip" {
            let mut dec = ZlibDecoder::new(payload);
            let mut out = Vec::new();
            dec.read_to_end(&mut out)?;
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

    let offsets_base = 28 + tbl_len * 4;
    let loc_base = offsets_base + tbl_len * 4;
    let str_base = loc_base + loc_size;
    let res_base = str_base + str_size;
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
        while p < loc_size {
            let b = locations[p];
            p += 1;
            if b == 0 {
                break;
            }
            let kind = (b >> 3) as usize;
            let len = ((b & 0x7) + 1) as usize;
            if p + len > loc_size {
                break;
            }
            let mut val = 0usize;
            for &byte in &locations[p..p + len] {
                val = (val << 8) | (byte as usize);
            }
            p += len;
            if kind < 8 {
                attrs[kind] = val;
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

/// Extract a single file from the `net.rptools.tokentool` module inside a JDK JImage.
pub fn extract_jimage_entry(
    jimage_path: &Path,
    rel_path: &str,
) -> Result<Option<Vec<u8>>, JImageError> {
    let data = fs::read(jimage_path)?;
    let (str_base, str_size, res_base, entries) = parse_jimage(&data, "net.rptools.tokentool")?;
    let strings = &data[str_base..str_base + str_size];
    for e in entries {
        if e.rel_path == rel_path && e.module == "net.rptools.tokentool" {
            let bytes = if e.compressed > 0 {
                let raw = data
                    .get(res_base + e.offset..res_base + e.offset + e.compressed)
                    .ok_or_else(|| JImageError::InvalidFormat("entry out of bounds".into()))?;
                decompress_resource(raw, strings)?
            } else {
                data.get(res_base + e.offset..res_base + e.offset + e.uncompressed)
                    .ok_or_else(|| JImageError::InvalidFormat("entry out of bounds".into()))?
                    .to_vec()
            };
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
    let data = fs::read(jimage_path)?;
    let (str_base, str_size, res_base, entries) = parse_jimage(&data, "net.rptools.tokentool")?;
    let strings = &data[str_base..str_base + str_size];
    fs::create_dir_all(target_dir)?;

    let mut installed = 0usize;
    for e in entries {
        if !e.rel_path.starts_with(OVERLAY_PREFIX) || e.rel_path.ends_with('/') {
            continue;
        }
        let sub = &e.rel_path[OVERLAY_PREFIX.len()..];
        let Some(slash) = sub.find('/') else {
            continue;
        };
        let version_token = sub[1..slash].replace('_', ".");
        if !is_newer_version(&version_token, since_version) {
            continue;
        }
        let dest_rel = &sub[slash + 1..];
        let dest_path: PathBuf = dest_rel.split('/').fold(target_dir.to_path_buf(), |p, c| p.join(c));
        if let Some(parent) = dest_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let bytes = if e.compressed > 0 {
            let raw = data
                .get(res_base + e.offset..res_base + e.offset + e.compressed)
                .ok_or_else(|| JImageError::InvalidFormat("entry out of bounds".into()))?;
            decompress_resource(raw, strings)?
        } else {
            data.get(res_base + e.offset..res_base + e.offset + e.uncompressed)
                .ok_or_else(|| JImageError::InvalidFormat("entry out of bounds".into()))?
                .to_vec()
        };
        fs::write(&dest_path, bytes)?;
        installed += 1;
    }
    Ok(installed)
}
