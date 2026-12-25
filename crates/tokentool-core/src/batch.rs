use crate::compositor::compose_token_for_export_with_masks;
use crate::encode::{encode_image_bytes_with_quality, EncodeError};
use crate::model::{
    LayerTransform, LoadedOverlay, OutputImageFormat, PortraitMasks, TokenComposition,
    FACTION_TINT_SWATCHES,
};
use crate::naming::clean_file_name;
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
        let opts =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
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
    for (fname, bytes) in rendered {
        let p = out_dir.join(fname);
        fs::write(&p, bytes)?;
        written.push(p);
    }
    Ok(written)
}

fn render_batch_items(
    items: &[BatchInputItem],
    base_comp: &TokenComposition,
    overlay: Option<&LoadedOverlay>,
    background: Option<&RgbaImage>,
    format: OutputImageFormat,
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
            (comp.overlay_width, comp.overlay_height),
        );
        let bytes = encode_image_bytes_with_quality(&img, format, comp.export_quality)?;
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
        let opts =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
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
    let rendered = render_batch_items(items, base_comp, overlay, background, format)?;
    let mut used_names = HashSet::new();

    match target {
        BatchOutputTarget::Directory(dir) => {
            fs::create_dir_all(dir)?;
            for (base, bytes) in &rendered {
                let unique = deduplicate_name(base, format.extension(), &mut used_names);
                fs::write(dir.join(unique), bytes)?;
            }
        }
        BatchOutputTarget::ZipArchive(zip_path) => {
            if let Some(parent) = zip_path.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent)?;
                }
            }
            let file = File::create(zip_path)?;
            let mut zip = ZipWriter::new(file);
            let opts =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            for (base, bytes) in &rendered {
                let unique = deduplicate_name(base, format.extension(), &mut used_names);
                zip.start_file(unique, opts)?;
                zip.write_all(bytes)?;
            }
            zip.finish()?;
        }
    }

    Ok(rendered.len())
}

fn deduplicate_name(base: &str, ext: &str, used: &mut HashSet<String>) -> String {
    let first = format!("{base}.{ext}");
    if used.insert(first.clone()) {
        return first;
    }
    for n in 2..100_000 {
        let cand = format!("{base}_{n}.{ext}");
        if used.insert(cand.clone()) {
            return cand;
        }
    }
    format!("{base}_dup.{ext}")
}
