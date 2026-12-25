use egui::load::SizedTexture;
use egui::{Color32, ColorImage, Image, TextureHandle, TextureOptions, Vec2};
use std::collections::HashMap;

/// 54 monochrome solid workflow silhouettes from `@adobe/spectrum-css-workflow-icons` (Apache 2.0),
/// pre-rasterized at 36x36 (2x HiDPI for 18px UI icons) as pure-white alpha masks for dynamic tinting.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AppIcon {
    Add,
    Check,
    Clip,
    Close,
    Copy,
    Delete,
    Disk,
    Doc,
    Drag,
    Edit,
    Eraser,
    Eye,
    Film,
    FlipH,
    FlipV,
    Float,
    FolderAdd,
    Glow,
    Head,
    Hue,
    Image,
    Lasso,
    Layers,
    Lock,
    Move,
    Next,
    Open,
    Paste,
    Pause,
    Play,
    PopOut,
    Prev,
    Print,
    Redo,
    Refresh,
    Restore,
    RotL,
    RotR,
    RotateAnim,
    Save,
    Search,
    Settings,
    ShapeCircle,
    ShapeDiam,
    ShapeHex,
    ShapeOct,
    ShapeShield,
    ShapeSq,
    Shimmer,
    Snip,
    Star,
    Undo,
    Wand,
    Zip,
}

impl AppIcon {
    fn png_bytes(self) -> &'static [u8] {
        match self {
            Self::Add => include_bytes!("../assets/icons/add.png"),
            Self::Check => include_bytes!("../assets/icons/check.png"),
            Self::Clip => include_bytes!("../assets/icons/clip.png"),
            Self::Close => include_bytes!("../assets/icons/close.png"),
            Self::Copy => include_bytes!("../assets/icons/copy.png"),
            Self::Delete => include_bytes!("../assets/icons/delete.png"),
            Self::Disk => include_bytes!("../assets/icons/disk.png"),
            Self::Doc => include_bytes!("../assets/icons/doc.png"),
            Self::Drag => include_bytes!("../assets/icons/drag.png"),
            Self::Edit => include_bytes!("../assets/icons/edit.png"),
            Self::Eraser => include_bytes!("../assets/icons/eraser.png"),
            Self::Eye => include_bytes!("../assets/icons/eye.png"),
            Self::Film => include_bytes!("../assets/icons/film.png"),
            Self::FlipH => include_bytes!("../assets/icons/flip_h.png"),
            Self::FlipV => include_bytes!("../assets/icons/flip_v.png"),
            Self::Float => include_bytes!("../assets/icons/float.png"),
            Self::FolderAdd => include_bytes!("../assets/icons/folder_add.png"),
            Self::Glow => include_bytes!("../assets/icons/glow.png"),
            Self::Head => include_bytes!("../assets/icons/head.png"),
            Self::Hue => include_bytes!("../assets/icons/hue.png"),
            Self::Image => include_bytes!("../assets/icons/image.png"),
            Self::Lasso => include_bytes!("../assets/icons/lasso.png"),
            Self::Layers => include_bytes!("../assets/icons/layers.png"),
            Self::Lock => include_bytes!("../assets/icons/lock.png"),
            Self::Move => include_bytes!("../assets/icons/move.png"),
            Self::Next => include_bytes!("../assets/icons/next.png"),
            Self::Open => include_bytes!("../assets/icons/open.png"),
            Self::Paste => include_bytes!("../assets/icons/paste.png"),
            Self::Pause => include_bytes!("../assets/icons/pause.png"),
            Self::Play => include_bytes!("../assets/icons/play.png"),
            Self::PopOut => include_bytes!("../assets/icons/popout.png"),
            Self::Prev => include_bytes!("../assets/icons/prev.png"),
            Self::Print => include_bytes!("../assets/icons/print.png"),
            Self::Redo => include_bytes!("../assets/icons/redo.png"),
            Self::Refresh => include_bytes!("../assets/icons/refresh.png"),
            Self::Restore => include_bytes!("../assets/icons/restore.png"),
            Self::RotL => include_bytes!("../assets/icons/rot_l.png"),
            Self::RotR => include_bytes!("../assets/icons/rot_r.png"),
            Self::RotateAnim => include_bytes!("../assets/icons/rotate_anim.png"),
            Self::Save => include_bytes!("../assets/icons/save.png"),
            Self::Search => include_bytes!("../assets/icons/search.png"),
            Self::Settings => include_bytes!("../assets/icons/settings.png"),
            Self::ShapeCircle => include_bytes!("../assets/icons/shape_circle.png"),
            Self::ShapeDiam => include_bytes!("../assets/icons/shape_diam.png"),
            Self::ShapeHex => include_bytes!("../assets/icons/shape_hex.png"),
            Self::ShapeOct => include_bytes!("../assets/icons/shape_oct.png"),
            Self::ShapeShield => include_bytes!("../assets/icons/shape_shield.png"),
            Self::ShapeSq => include_bytes!("../assets/icons/shape_sq.png"),
            Self::Shimmer => include_bytes!("../assets/icons/shimmer.png"),
            Self::Snip => include_bytes!("../assets/icons/snip.png"),
            Self::Star => include_bytes!("../assets/icons/star.png"),
            Self::Undo => include_bytes!("../assets/icons/undo.png"),
            Self::Wand => include_bytes!("../assets/icons/wand.png"),
            Self::Zip => include_bytes!("../assets/icons/zip.png"),
        }
    }

    fn debug_name(self) -> &'static str {
        match self {
            Self::Add => "ico_add",
            Self::Check => "ico_check",
            Self::Clip => "ico_clip",
            Self::Close => "ico_close",
            Self::Copy => "ico_copy",
            Self::Delete => "ico_delete",
            Self::Disk => "ico_disk",
            Self::Doc => "ico_doc",
            Self::Drag => "ico_drag",
            Self::Edit => "ico_edit",
            Self::Eraser => "ico_eraser",
            Self::Eye => "ico_eye",
            Self::Film => "ico_film",
            Self::FlipH => "ico_flip_h",
            Self::FlipV => "ico_flip_v",
            Self::Float => "ico_float",
            Self::FolderAdd => "ico_folder_add",
            Self::Glow => "ico_glow",
            Self::Head => "ico_head",
            Self::Hue => "ico_hue",
            Self::Image => "ico_image",
            Self::Lasso => "ico_lasso",
            Self::Layers => "ico_layers",
            Self::Lock => "ico_lock",
            Self::Move => "ico_move",
            Self::Next => "ico_next",
            Self::Open => "ico_open",
            Self::Paste => "ico_paste",
            Self::Pause => "ico_pause",
            Self::Play => "ico_play",
            Self::PopOut => "ico_popout",
            Self::Prev => "ico_prev",
            Self::Print => "ico_print",
            Self::Redo => "ico_redo",
            Self::Refresh => "ico_refresh",
            Self::Restore => "ico_restore",
            Self::RotL => "ico_rot_l",
            Self::RotR => "ico_rot_r",
            Self::RotateAnim => "ico_rotate_anim",
            Self::Save => "ico_save",
            Self::Search => "ico_search",
            Self::Settings => "ico_settings",
            Self::ShapeCircle => "ico_shape_circle",
            Self::ShapeDiam => "ico_shape_diam",
            Self::ShapeHex => "ico_shape_hex",
            Self::ShapeOct => "ico_shape_oct",
            Self::ShapeShield => "ico_shape_shield",
            Self::ShapeSq => "ico_shape_sq",
            Self::Shimmer => "ico_shimmer",
            Self::Snip => "ico_snip",
            Self::Star => "ico_star",
            Self::Undo => "ico_undo",
            Self::Wand => "ico_wand",
            Self::Zip => "ico_zip",
        }
    }
}

/// Official Arcane Forge Ring brand emblem (128x128 RGBA PNG), used for the native
/// window/taskbar icon, Row-1 chrome bar badge, and About modal.
const BRAND_LOGO_PNG: &[u8] = include_bytes!("../assets/brand/icon_128.png");

/// Decode the embedded brand emblem into an `egui::IconData` for native window chrome & taskbar.
#[cfg(not(target_arch = "wasm32"))]
pub fn brand_viewport_icon() -> egui::IconData {
    let decoded = image::load_from_memory_with_format(BRAND_LOGO_PNG, image::ImageFormat::Png)
        .expect("embedded brand logo PNG is valid")
        .to_rgba8();
    let (width, height) = decoded.dimensions();
    egui::IconData {
        rgba: decoded.into_raw(),
        width,
        height,
    }
}

#[derive(Default)]
pub struct IconAtlas {
    textures: HashMap<AppIcon, TextureHandle>,
    brand_texture: Option<TextureHandle>,
}

impl IconAtlas {
    pub fn brand_texture(&mut self, ctx: &egui::Context) -> &TextureHandle {
        self.brand_texture.get_or_insert_with(|| {
            let decoded =
                image::load_from_memory_with_format(BRAND_LOGO_PNG, image::ImageFormat::Png)
                    .expect("embedded brand logo PNG is valid")
                    .to_rgba8();
            let size = [decoded.width() as usize, decoded.height() as usize];
            let color_img = ColorImage::from_rgba_unmultiplied(size, decoded.as_raw());
            ctx.load_texture("brand_arcane_forge_ring", color_img, TextureOptions::LINEAR)
        })
    }

    pub fn brand_image(&mut self, ctx: &egui::Context, size: f32) -> Image<'static> {
        let id = self.brand_texture(ctx).id();
        Image::from_texture(SizedTexture::new(id, Vec2::splat(size)))
    }

    pub fn texture(&mut self, ctx: &egui::Context, icon: AppIcon) -> &TextureHandle {
        self.textures.entry(icon).or_insert_with(|| {
            let decoded = image::load_from_memory_with_format(
                icon.png_bytes(),
                image::ImageFormat::Png,
            )
            .expect("embedded Spectrum PNG icon is valid")
            .to_rgba8();
            let size = [decoded.width() as usize, decoded.height() as usize];
            let color_img = ColorImage::from_rgba_unmultiplied(size, decoded.as_raw());
            ctx.load_texture(icon.debug_name(), color_img, TextureOptions::LINEAR)
        })
    }

    pub fn texture_id(&mut self, ctx: &egui::Context, icon: AppIcon) -> egui::TextureId {
        self.texture(ctx, icon).id()
    }

    pub fn image(
        &mut self,
        ctx: &egui::Context,
        icon: AppIcon,
        size: f32,
        tint: Color32,
    ) -> Image<'static> {
        let id = self.texture_id(ctx, icon);
        Image::from_texture(SizedTexture::new(id, Vec2::splat(size))).tint(tint)
    }
}
