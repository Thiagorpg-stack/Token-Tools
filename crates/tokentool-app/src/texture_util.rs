use egui::{ColorImage, TextureHandle, TextureOptions};
use image::RgbaImage;

pub fn rgba_to_texture(ctx: &egui::Context, name: &str, img: &RgbaImage) -> TextureHandle {
    let (w, h) = img.dimensions();
    let color = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw());
    ctx.load_texture(name, color, TextureOptions::LINEAR)
}
