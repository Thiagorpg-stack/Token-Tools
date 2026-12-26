use crate::model::OutputImageFormat;
use crate::overlay::atomic_write_bytes;
use image::codecs::gif::GifEncoder;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::codecs::tiff::TiffEncoder;
use image::{ExtendedColorType, Frame, ImageEncoder, Rgb, RgbImage, RgbaImage};
use md5::{Digest, Md5};
use std::io::{Cursor, Write};
use std::path::Path;
use thiserror::Error;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

#[derive(Debug, Error)]
pub enum EncodeError {
    #[error("Image encode error: {0}")]
    Image(#[from] image::ImageError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("ZIP error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("WebP encode error: {0}")]
    Webp(String),
}

/// Flatten RGBA onto opaque RGB (matches Java `writeTokenImage` `TYPE_INT_RGB` fallback for JPEG).
pub fn flatten_rgba_to_rgb(img: &RgbaImage, bg: [u8; 3]) -> RgbImage {
    let (w, h) = img.dimensions();
    let mut rgb = RgbImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let p = img.get_pixel(x, y).0;
            let a = p[3] as f32 / 255.0;
            let inv = 1.0 - a;
            rgb.put_pixel(
                x,
                y,
                Rgb([
                    (p[0] as f32 * a + bg[0] as f32 * inv).round().clamp(0.0, 255.0) as u8,
                    (p[1] as f32 * a + bg[1] as f32 * inv).round().clamp(0.0, 255.0) as u8,
                    (p[2] as f32 * a + bg[2] as f32 * inv).round().clamp(0.0, 255.0) as u8,
                ]),
            );
        }
    }
    rgb
}

pub fn encode_image_bytes(
    img: &RgbaImage,
    format: OutputImageFormat,
) -> Result<Vec<u8>, EncodeError> {
    encode_image_bytes_with_options(img, format, 90, [255, 255, 255])
}

pub fn encode_image_bytes_with_quality(
    img: &RgbaImage,
    format: OutputImageFormat,
    quality: u8,
) -> Result<Vec<u8>, EncodeError> {
    encode_image_bytes_with_options(img, format, quality, [255, 255, 255])
}

/// Encode an RGBA token with explicit quality and JPG matte background color.
/// For `OutputImageFormat::Webp`, `quality == 100` uses lossless VP8L and `quality < 100`
/// uses true lossy VP8 + alpha via pure-Rust `zenwebp`.
pub fn encode_image_bytes_with_options(
    img: &RgbaImage,
    format: OutputImageFormat,
    quality: u8,
    jpg_matte_rgb: [u8; 3],
) -> Result<Vec<u8>, EncodeError> {
    let mut cursor = Cursor::new(Vec::with_capacity(16 * 1024));
    match format {
        OutputImageFormat::Webp => {
            let webp_bytes = if quality >= 100 {
                let cfg = zenwebp::LosslessConfig::new();
                zenwebp::EncodeRequest::lossless(
                    &cfg,
                    img.as_raw(),
                    zenwebp::PixelLayout::Rgba8,
                    img.width(),
                    img.height(),
                )
                .encode()
                .map_err(|e| EncodeError::Webp(e.to_string()))?
            } else {
                let cfg = zenwebp::LossyConfig::new()
                    .with_quality(quality.clamp(10, 99) as f32)
                    .with_method(4);
                zenwebp::EncodeRequest::lossy(
                    &cfg,
                    img.as_raw(),
                    zenwebp::PixelLayout::Rgba8,
                    img.width(),
                    img.height(),
                )
                .encode()
                .map_err(|e| EncodeError::Webp(e.to_string()))?
            };
            return Ok(webp_bytes);
        }
        OutputImageFormat::Png => {
            PngEncoder::new(&mut cursor).write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                ExtendedColorType::Rgba8,
            )?;
        }
        OutputImageFormat::Jpg => {
            let rgb = flatten_rgba_to_rgb(img, jpg_matte_rgb);
            let mut enc = JpegEncoder::new_with_quality(&mut cursor, quality.clamp(10, 100));
            enc.encode_image(&rgb)?;
        }
        OutputImageFormat::Gif => {
            let mut enc = GifEncoder::new(&mut cursor);
            enc.encode_frame(Frame::new(img.clone()))?;
        }
        OutputImageFormat::Tif => {
            TiffEncoder::new(&mut cursor).write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                ExtendedColorType::Rgba8,
            )?;
        }
    }
    Ok(cursor.into_inner())
}

pub fn write_image_file(
    img: &RgbaImage,
    format: OutputImageFormat,
    path: &Path,
) -> Result<(), EncodeError> {
    write_image_file_with_options(img, format, 90, [255, 255, 255], path)
}

pub fn write_image_file_with_quality(
    img: &RgbaImage,
    format: OutputImageFormat,
    quality: u8,
    path: &Path,
) -> Result<(), EncodeError> {
    write_image_file_with_options(img, format, quality, [255, 255, 255], path)
}

pub fn write_image_file_with_options(
    img: &RgbaImage,
    format: OutputImageFormat,
    quality: u8,
    jpg_matte_rgb: [u8; 3],
    path: &Path,
) -> Result<(), EncodeError> {
    let bytes = encode_image_bytes_with_options(img, format, quality, jpg_matte_rgb)?;
    atomic_write_bytes(path, &bytes)?;
    Ok(())
}

/// Encode a MapTool-compatible `.rptok` archive directly into memory bytes (Desktop & WebAssembly).
pub fn encode_rptok_bytes(
    token_name: &str,
    token_img: &RgbaImage,
    portrait_img: Option<&RgbaImage>,
) -> Result<Vec<u8>, EncodeError> {
    let token_png = encode_image_bytes(token_img, OutputImageFormat::Png)?;
    let token_md5 = hex::encode(Md5::digest(&token_png));

    let portrait_entry = if let Some(port) = portrait_img {
        let bytes = encode_image_bytes(port, OutputImageFormat::Png)?;
        let md5 = hex::encode(Md5::digest(&bytes));
        Some((md5, bytes))
    } else {
        None
    };

    let thumb_img = crate::overlay::resize_thumb(token_img, 50);
    let thumb_png = encode_image_bytes(&thumb_img, OutputImageFormat::Png)?;

    let mut cursor = Cursor::new(Vec::with_capacity(token_png.len() + 4096));
    {
        let mut zip = ZipWriter::new(&mut cursor);
        let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

        zip.start_file(format!("assets/{token_md5}.png"), stored)?;
        zip.write_all(&token_png)?;
        zip.start_file(format!("assets/{token_md5}"), deflated)?;
        zip.write_all(
            format!(
                "<net.rptools.maptool.model.Asset>\n  <id><id>{token_md5}</id></id>\n  <name>{}</name>\n  <extension>png</extension>\n</net.rptools.maptool.model.Asset>\n",
                escape_xml(token_name)
            )
            .as_bytes(),
        )?;

        let mut portrait_xml = String::new();
        if let Some((ref pmd5, ref pbytes)) = portrait_entry {
            if pmd5 != &token_md5 {
                zip.start_file(format!("assets/{pmd5}.png"), stored)?;
                zip.write_all(pbytes)?;
                zip.start_file(format!("assets/{pmd5}"), deflated)?;
                zip.write_all(
                    format!(
                        "<net.rptools.maptool.model.Asset>\n  <id><id>{pmd5}</id></id>\n  <name>{} Portrait</name>\n  <extension>png</extension>\n</net.rptools.maptool.model.Asset>\n",
                        escape_xml(token_name)
                    )
                    .as_bytes(),
                )?;
            }
            portrait_xml = format!("  <portraitImage><id>{pmd5}</id></portraitImage>\n");
        }

        zip.start_file("thumbnail", stored)?;
        zip.write_all(&thumb_png)?;

        zip.start_file("properties.xml", deflated)?;
        zip.write_all(
            b"<map>\n  <entry><string>version</string><string>1.14.0</string></entry>\n</map>\n",
        )?;

        let content_xml = format!(
            "<net.rptools.maptool.model.Token>\n  <name>{}</name>\n  <imageAssetMap>\n    <entry><null/><net.rptools.lib.MD5Key><id>{token_md5}</id></net.rptools.lib.MD5Key></entry>\n  </imageAssetMap>\n{portrait_xml}  <width>{}</width>\n  <height>{}</height>\n  <snapToGrid>true</snapToGrid>\n  <isVisible>true</isVisible>\n</net.rptools.maptool.model.Token>\n",
            escape_xml(token_name),
            token_img.width(),
            token_img.height()
        );
        zip.start_file("content.xml", deflated)?;
        zip.write_all(content_xml.as_bytes())?;

        zip.finish()?;
    }
    Ok(cursor.into_inner())
}

/// Optional MapTool-compatible `.rptok` archive writer (reviving TokenTool's legacy `.rptok` export).
pub fn write_rptok_file(
    token_name: &str,
    token_img: &RgbaImage,
    portrait_img: Option<&RgbaImage>,
    path: &Path,
) -> Result<(), EncodeError> {
    let bytes = encode_rptok_bytes(token_name, token_img, portrait_img)?;
    atomic_write_bytes(path, &bytes)?;
    Ok(())
}

/// Escape XML 1.0 text and strip characters forbidden by XML 1.0 (`0x00..=0x08`, `0x0B`, `0x0C`,
/// `0x0E..=0x1F`, `0xFFFE`, `0xFFFF`).
fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let code = c as u32;
        if (code <= 0x08)
            || code == 0x0B
            || code == 0x0C
            || (0x0E..=0x1F).contains(&code)
            || code == 0xFFFE
            || code == 0xFFFF
        {
            continue;
        }
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}
