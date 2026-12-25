use crate::model::OutputImageFormat;
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage, RgbaImage};
use md5::{Digest, Md5};
use std::fs::{self, File};
use std::io::{Cursor, Write};
use std::path::Path;
use thiserror::Error;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

#[derive(Debug, Error)]
pub enum EncodeError {
    #[error("Image encode error: {0}")]
    Image(#[from] image::ImageError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("ZIP error: {0}")]
    Zip(#[from] zip::result::ZipError),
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
    encode_image_bytes_with_quality(img, format, 90)
}

pub fn encode_image_bytes_with_quality(
    img: &RgbaImage,
    format: OutputImageFormat,
    quality: u8,
) -> Result<Vec<u8>, EncodeError> {
    let mut cursor = Cursor::new(Vec::with_capacity(16 * 1024));
    match format {
        OutputImageFormat::Webp => {
            DynamicImage::ImageRgba8(img.clone()).write_to(&mut cursor, ImageFormat::WebP)?;
        }
        OutputImageFormat::Png => {
            DynamicImage::ImageRgba8(img.clone()).write_to(&mut cursor, ImageFormat::Png)?;
        }
        OutputImageFormat::Jpg => {
            let rgb = flatten_rgba_to_rgb(img, [0, 0, 0]);
            let mut enc = JpegEncoder::new_with_quality(&mut cursor, quality.clamp(10, 100));
            enc.encode_image(&rgb)?;
        }
        OutputImageFormat::Gif => {
            DynamicImage::ImageRgba8(img.clone()).write_to(&mut cursor, ImageFormat::Gif)?;
        }
        OutputImageFormat::Tif => {
            DynamicImage::ImageRgba8(img.clone()).write_to(&mut cursor, ImageFormat::Tiff)?;
        }
    }
    Ok(cursor.into_inner())
}

pub fn write_image_file(
    img: &RgbaImage,
    format: OutputImageFormat,
    path: &Path,
) -> Result<(), EncodeError> {
    write_image_file_with_quality(img, format, 90, path)
}

pub fn write_image_file_with_quality(
    img: &RgbaImage,
    format: OutputImageFormat,
    quality: u8,
    path: &Path,
) -> Result<(), EncodeError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let bytes = encode_image_bytes_with_quality(img, format, quality)?;
    fs::write(path, bytes)?;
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
        let opts =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

        zip.start_file(format!("assets/{token_md5}.png"), opts)?;
        zip.write_all(&token_png)?;
        zip.start_file(format!("assets/{token_md5}"), opts)?;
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
                zip.start_file(format!("assets/{pmd5}.png"), opts)?;
                zip.write_all(pbytes)?;
                zip.start_file(format!("assets/{pmd5}"), opts)?;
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

        zip.start_file("thumbnail", opts)?;
        zip.write_all(&thumb_png)?;

        zip.start_file("properties.xml", opts)?;
        zip.write_all(
            b"<map>\n  <entry><string>version</string><string>1.14.0</string></entry>\n</map>\n",
        )?;

        let content_xml = format!(
            "<net.rptools.maptool.model.Token>\n  <name>{}</name>\n  <imageAssetMap>\n    <entry><null/><net.rptools.lib.MD5Key><id>{token_md5}</id></net.rptools.lib.MD5Key></entry>\n  </imageAssetMap>\n{portrait_xml}  <width>{}</width>\n  <height>{}</height>\n  <snapToGrid>true</snapToGrid>\n  <isVisible>true</isVisible>\n</net.rptools.maptool.model.Token>\n",
            escape_xml(token_name),
            token_img.width(),
            token_img.height()
        );
        zip.start_file("content.xml", opts)?;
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
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let mut file = File::create(path)?;
    file.write_all(&bytes)?;
    Ok(())
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
