use crate::compositor::compose_token_for_export_with_masks;
use crate::encode::{encode_image_bytes_with_options, encode_image_bytes_with_quality, EncodeError};
use crate::model::{
    LayerTransform, LoadedOverlay, OutputImageFormat, PortraitMasks, TokenComposition,
    FACTION_TINT_SWATCHES,
};
use crate::naming::clean_file_name;
use crate::overlay::atomic_write_bytes;
use image::RgbaImage;
#[cfg(not(target_arch = "wasm32"))]
use rayon::prelude::*;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

#[derive(Clone)]
pub struct BatchInputItem {
    pub name: String,
    pub portrait: RgbaImage,
    pub transform: LayerTransform,
    pub masks: Option<PortraitMasks>,
}

#[derive(Clone, Debug)]
pub enum BatchOutputTarget {
    Directory(PathBuf),
    ZipArchive(PathBuf),
}

#[allow(clippy::too_many_arguments)]
fn render_swarm_items(
    base_comp: &TokenComposition,
    overlay: Option<&LoadedOverlay>,
    background: Option<&RgbaImage>,
    portrait: Option<&RgbaImage>,
    masks: Option<&PortraitMasks>,
    unclipped_canvas_size: (u32, u32),
    base_name: &str,
    format: OutputImageFormat,
    count: usize,
    use_letters: bool,
    cycle_tints: bool,
) -> Result<Vec<(String, Vec<u8>)>, EncodeError> {
    let n = count.clamp(1, 50);
    let clean_base = clean_file_name(base_name);
    let stem = if clean_base.is_empty() {
        "token".to_string()
    } else {
        clean_base
    };

    // Active faction swatches (skip index 0 which is "None")
    let tint_palette: Vec<[u8; 4]> = FACTION_TINT_SWATCHES
        .iter()
        .skip(1)
        .map(|&(_, c)| c)
        .collect();

    let render_one = |idx: usize| -> Result<(String, Vec<u8>), EncodeError> {
        let label = if use_letters {
            let c = (b'A' + (idx % 26) as u8) as char;
            if idx >= 26 {
                format!("{c}{}", idx / 26 + 1)
            } else {
                c.to_string()
            }
        } else {
            (idx + 1).to_string()
        };

        let mut comp = base_comp.clone();
        comp.badge.enabled = true;
        comp.badge.text = label.clone();
        if cycle_tints && !tint_palette.is_empty() {
            comp.overlay_tint.tint_color = tint_palette[idx % tint_palette.len()];
            comp.overlay_tint.hue_shift_deg = 0.0;
        }

        let img = compose_token_for_export_with_masks(
            &comp,
            overlay,
            background,
            portrait,
            masks,
            unclipped_canvas_size,
        );
        let bytes = encode_image_bytes_with_quality(&img, format, comp.export_quality)?;
        let fname = format!("{stem}_{label}.{}", format.extension());
        Ok((fname, bytes))
    };

    #[cfg(not(target_arch = "wasm32"))]
    let rendered: Result<Vec<(String, Vec<u8>)>, EncodeError> =
        (0..n).into_par_iter().map(render_one).collect();
    #[cfg(target_arch = "wasm32")]
    let rendered: Result<Vec<(String, Vec<u8>)>, EncodeError> = (0..n).map(render_one).collect();
    rendered
}

/// Export N numbered (`1..=N`) or lettered (`A..=Z`) swarm variants into an in-memory `.zip` buffer.
#[allow(clippy::too_many_arguments)]
pub fn export_swarm_zip_bytes(
    base_comp: &TokenComposition,
    overlay: Option<&LoadedOverlay>,
    background: Option<&RgbaImage>,
    portrait: Option<&RgbaImage>,
    masks: Option<&PortraitMasks>,
    unclipped_canvas_size: (u32, u32),
    base_name: &str,
    format: OutputImageFormat,
    count: usize,
    use_letters: bool,
    cycle_tints: bool,
) -> Result<(usize, Vec<u8>), EncodeError> {
    let rendered = render_swarm_items(
        base_comp,
        overlay,
        background,
        portrait,
        masks,
        unclipped_canvas_size,
        base_name,
        format,
        count,
        use_letters,
        cycle_tints,
    )?;
    let n = rendered.len();
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut cursor);
        let opts = zip_options_for_format(format);
        for (fname, bytes) in &rendered {
            zip.start_file(fname, opts)?;
            zip.write_all(bytes)?;
        }
        zip.finish()?;
    }
    Ok((n, cursor.into_inner()))
}

/// Export N numbered (`1..=N`) or lettered (`A..=Z`) swarm variants of the active token in parallel,
/// optionally cycling border tint colors across faction swatches.
#[allow(clippy::too_many_arguments)]
pub fn export_swarm_variants(
    base_comp: &TokenComposition,
    overlay: Option<&LoadedOverlay>,
    background: Option<&RgbaImage>,
    portrait: Option<&RgbaImage>,
    masks: Option<&PortraitMasks>,
    unclipped_canvas_size: (u32, u32),
    out_dir: &Path,
    base_name: &str,
    format: OutputImageFormat,
    count: usize,
    use_letters: bool,
    cycle_tints: bool,
) -> Result<Vec<PathBuf>, EncodeError> {
    fs::create_dir_all(out_dir)?;
    let rendered = render_swarm_items(
        base_comp,
        overlay,
        background,
        portrait,
        masks,
        unclipped_canvas_size,
        base_name,
        format,
        count,
        use_letters,
        cycle_tints,
    )?;

    let mut written = Vec::with_capacity(rendered.len());
    let mut used_lower = std::collections::HashSet::<String>::new();
    for (fname, bytes) in rendered {
        let ext = format.extension();
        let base_stem = fname
            .strip_suffix(&format!(".{ext}"))
            .unwrap_or(&fname)
            .to_string();
        let mut candidate = fname;
        let mut suffix = 2usize;
        while used_lower.contains(&candidate.to_ascii_lowercase())
            || out_dir.join(&candidate).exists()
        {
            candidate = format!("{base_stem}_{suffix}.{ext}");
            suffix += 1;
        }
        used_lower.insert(candidate.to_ascii_lowercase());
        let p = out_dir.join(candidate);
        atomic_write_bytes(&p, &bytes)?;
        written.push(p);
    }
    Ok(written)
}

fn zip_options_for_format(format: OutputImageFormat) -> SimpleFileOptions {
    let method = match format {
        OutputImageFormat::Png
        | OutputImageFormat::Webp
        | OutputImageFormat::Jpg
        | OutputImageFormat::Gif => zip::CompressionMethod::Stored,
        _ => zip::CompressionMethod::Deflated,
    };
    SimpleFileOptions::default().compression_method(method)
}

fn render_batch_items(
    items: &[BatchInputItem],
    base_comp: &TokenComposition,
    overlay: Option<&LoadedOverlay>,
    background: Option<&RgbaImage>,
    format: OutputImageFormat,
) -> Result<Vec<(String, Vec<u8>)>, EncodeError> {
    render_batch_items_with_options(
        items,
        base_comp,
        overlay,
        background,
        format,
        [255, 255, 255],
        (base_comp.overlay_width, base_comp.overlay_height),
    )
}

fn render_batch_items_with_options(
    items: &[BatchInputItem],
    base_comp: &TokenComposition,
    overlay: Option<&LoadedOverlay>,
    background: Option<&RgbaImage>,
    format: OutputImageFormat,
    jpg_matte_rgb: [u8; 3],
    unclipped_canvas_size: (u32, u32),
) -> Result<Vec<(String, Vec<u8>)>, EncodeError> {
    let render_one = |item: &BatchInputItem| -> Result<(String, Vec<u8>), EncodeError> {
        let mut comp = base_comp.clone();
        comp.portrait_transform = item.transform;
        let img = compose_token_for_export_with_masks(
            &comp,
            overlay,
            background,
            Some(&item.portrait),
            item.masks.as_ref(),
            unclipped_canvas_size,
        );
        let bytes = encode_image_bytes_with_options(
            &img,
            format,
            comp.export_quality,
            jpg_matte_rgb,
        )?;
        let stem = clean_file_name(&item.name);
        let base = if stem.is_empty() {
            "token".to_string()
        } else {
            stem
        };
        Ok((base, bytes))
    };

    #[cfg(not(target_arch = "wasm32"))]
    let rendered: Result<Vec<(String, Vec<u8>)>, EncodeError> =
        items.par_iter().map(render_one).collect();
    #[cfg(target_arch = "wasm32")]
    let rendered: Result<Vec<(String, Vec<u8>)>, EncodeError> =
        items.iter().map(render_one).collect();
    rendered
}

/// Batch-process multiple portraits directly into an in-memory `.zip` buffer (Desktop & WebAssembly).
pub fn run_batch_export_zip_bytes(
    items: &[BatchInputItem],
    base_comp: &TokenComposition,
    overlay: Option<&LoadedOverlay>,
    background: Option<&RgbaImage>,
    format: OutputImageFormat,
) -> Result<(usize, Vec<u8>), EncodeError> {
    let rendered = render_batch_items(items, base_comp, overlay, background, format)?;
    let mut used_names = HashSet::new();
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut cursor);
        let opts = zip_options_for_format(format);
        for (base, bytes) in &rendered {
            let unique = deduplicate_name(base, format.extension(), &mut used_names);
            zip.start_file(unique, opts)?;
            zip.write_all(bytes)?;
        }
        zip.finish()?;
    }
    Ok((rendered.len(), cursor.into_inner()))
}

/// Parallel batch-process multiple portraits into a folder or `.zip` archive using `rayon`.
pub fn run_batch_export(
    items: &[BatchInputItem],
    base_comp: &TokenComposition,
    overlay: Option<&LoadedOverlay>,
    background: Option<&RgbaImage>,
    format: OutputImageFormat,
    target: &BatchOutputTarget,
) -> Result<usize, EncodeError> {
    run_batch_export_with_options(
        items,
        base_comp,
        overlay,
        background,
        format,
        target,
        true,
        [255, 255, 255],
        (base_comp.overlay_width, base_comp.overlay_height),
    )
}

/// Streaming batch export with overwrite control, JPG matte color, and unclipped canvas dimensions.
#[allow(clippy::too_many_arguments)]
pub fn run_batch_export_with_options(
    items: &[BatchInputItem],
    base_comp: &TokenComposition,
    overlay: Option<&LoadedOverlay>,
    background: Option<&RgbaImage>,
    format: OutputImageFormat,
    target: &BatchOutputTarget,
    overwrite: bool,
    jpg_matte_rgb: [u8; 3],
    unclipped_canvas_size: (u32, u32),
) -> Result<usize, EncodeError> {
    let mut used_names = HashSet::new();
    let mut count = 0usize;

    let render_one = |item: &BatchInputItem| -> Result<(String, Vec<u8>), EncodeError> {
        let mut comp = base_comp.clone();
        comp.portrait_transform = item.transform;
        let img = compose_token_for_export_with_masks(
            &comp,
            overlay,
            background,
            Some(&item.portrait),
            item.masks.as_ref(),
            unclipped_canvas_size,
        );
        let bytes =
            encode_image_bytes_with_options(&img, format, comp.export_quality, jpg_matte_rgb)?;
        let stem = clean_file_name(&item.name);
        let base = if stem.is_empty() {
            "token".to_string()
        } else {
            stem
        };
        Ok((base, bytes))
    };

    match target {
        BatchOutputTarget::Directory(dir) => {
            fs::create_dir_all(dir)?;
            for chunk in items.chunks(8) {
                #[cfg(not(target_arch = "wasm32"))]
                let rendered: Result<Vec<(String, Vec<u8>)>, EncodeError> =
                    chunk.par_iter().map(render_one).collect();
                #[cfg(target_arch = "wasm32")]
                let rendered: Result<Vec<(String, Vec<u8>)>, EncodeError> =
                    chunk.iter().map(render_one).collect();
                for (base, bytes) in rendered? {
                    let unique = deduplicate_name_fs(
                        base.as_str(),
                        format.extension(),
                        &mut used_names,
                        if overwrite { None } else { Some(dir.as_path()) },
                    );
                    atomic_write_bytes(&dir.join(unique), &bytes)?;
                    count += 1;
                }
            }
        }
        BatchOutputTarget::ZipArchive(zip_path) => {
            if let Some(parent) = zip_path.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent)?;
                }
            }
            let tmp_path = zip_path.with_extension("zip.tmp");
            let file = File::create(&tmp_path)?;
            let mut zip = ZipWriter::new(file);
            let opts = zip_options_for_format(format);
            for chunk in items.chunks(8) {
                #[cfg(not(target_arch = "wasm32"))]
                let rendered: Result<Vec<(String, Vec<u8>)>, EncodeError> =
                    chunk.par_iter().map(render_one).collect();
                #[cfg(target_arch = "wasm32")]
                let rendered: Result<Vec<(String, Vec<u8>)>, EncodeError> =
                    chunk.iter().map(render_one).collect();
                for (base, bytes) in rendered? {
                    let unique = deduplicate_name(&base, format.extension(), &mut used_names);
                    zip.start_file(unique, opts)?;
                    zip.write_all(&bytes)?;
                    count += 1;
                }
            }
            zip.finish()?;
            if let Err(e) = fs::rename(&tmp_path, zip_path) {
                // Fallback if destination already exists on Windows
                let _ = fs::remove_file(zip_path);
                if fs::rename(&tmp_path, zip_path).is_err() {
                    let _ = fs::remove_file(&tmp_path);
                    return Err(EncodeError::Io(e));
                }
            }
        }
    }

    Ok(count)
}

fn deduplicate_name(base: &str, ext: &str, used: &mut HashSet<String>) -> String {
    deduplicate_name_fs(base, ext, used, None)
}

fn deduplicate_name_fs(
    base: &str,
    ext: &str,
    used: &mut HashSet<String>,
    existing_dir: Option<&Path>,
) -> String {
    let first = format!("{base}.{ext}");
    let first_key = first.to_ascii_lowercase();
    let exists_on_disk = |name: &str| existing_dir.map(|d| d.join(name).exists()).unwrap_or(false);
    if !used.contains(&first_key) && !exists_on_disk(&first) {
        used.insert(first_key);
        return first;
    }
    for n in 2..100_000 {
        let cand = format!("{base}_{n}.{ext}");
        let key = cand.to_ascii_lowercase();
        if !used.contains(&key) && !exists_on_disk(&cand) {
            used.insert(key);
            return cand;
        }
    }
    format!("{base}_dup.{ext}")
}
