use std::collections::HashMap;
use std::path::Path;

pub const SUPPORTED_LOCALES: &[(&str, &str)] = &[
    ("en", "English"),
    ("da", "Dansk"),
    ("de", "Deutsch"),
    ("fr", "Français"),
    ("it", "Italiano"),
    ("ja", "日本語"),
];

#[derive(Clone, Debug)]
pub struct I18n {
    locale: String,
    strings: HashMap<String, String>,
}

impl Default for I18n {
    fn default() -> Self {
        Self::new_english()
    }
}

impl I18n {
    pub fn new_english() -> Self {
        let mut s = HashMap::new();
        for &(k, v) in DEFAULT_EN_STRINGS {
            s.insert(k.to_string(), v.to_string());
        }
        Self {
            locale: "en".to_string(),
            strings: s,
        }
    }

    pub fn load_for_locale(locale: &str, jimage_path: Option<&Path>) -> Self {
        let mut i18n = Self::new_english();
        i18n.locale = locale.to_string();
        if let Some(jimg) = jimage_path {
            let entry = if locale == "en" {
                "net/rptools/tokentool/i18n/TokenTool.properties".to_string()
            } else {
                format!("net/rptools/tokentool/i18n/TokenTool_{locale}.properties")
            };
            if let Ok(Some(bytes)) = crate::jimage::extract_jimage_entry(jimg, &entry) {
                let text = String::from_utf8_lossy(&bytes);
                i18n.parse_properties(&text);
            }
        }
        i18n
    }

    pub fn parse_properties(&mut self, text: &str) {
        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                let key = k.trim().to_string();
                let val = unescape_java_property(v.trim_start());
                self.strings.insert(key, val);
            }
        }
    }

    pub fn locale(&self) -> &str {
        &self.locale
    }

    pub fn get<'a>(&'a self, key: &'a str) -> &'a str {
        self.strings
            .get(key)
            .map(String::as_str)
            .unwrap_or(key)
    }

    /// Strips JavaFX mnemonic underscores (`_File` -> `File`).
    pub fn menu(&self, key: &str) -> String {
        self.get(key).replace('_', "")
    }
}

fn unescape_java_property(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('u') => {
                    let mut hex = String::with_capacity(4);
                    for _ in 0..4 {
                        if let Some(h) = chars.next() {
                            hex.push(h);
                        }
                    }
                    if let Ok(code) = u32::from_str_radix(&hex, 16) {
                        if let Some(ch) = char::from_u32(code) {
                            out.push(ch);
                        }
                    }
                }
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

const DEFAULT_EN_STRINGS: &[(&str, &str)] = &[
    ("TokenTool.stage.title", "TokenTool (Rust)"),
    ("Credits.stage.title", "About TokenTool"),
    ("Credits.label.Credits", "Credits"),
    ("Credits.label.Contributors", "Contributors"),
    ("ManageOverlays.stage.title", "Manage Overlays"),
    ("ManageOverlays.label.Directory", "Directory"),
    ("ManageOverlays.label.Overlays", "Overlays"),
    ("ManageOverlays.label.Details", "Details"),
    ("ManageOverlays.button.Restore_Default_Overlays", "Restore Default Overlays"),
    ("menu.title.file", "File"),
    ("menu.title.file.open.pdf", "Open PDF"),
    ("menu.title.file.manage.overlays", "Manage Overlays"),
    ("menu.title.file.save.as", "Save As"),
    ("menu.title.file.exit", "Exit"),
    ("menu.title.edit", "Edit"),
    ("menu.title.edit.capture.screen", "Capture Screen"),
    ("menu.title.edit.copy.image", "Copy Image"),
    ("menu.title.edit.paste.image", "Paste Image"),
    ("menu.title.help", "Help"),
    ("menu.title.help.reset", "Reset Settings"),
    ("menu.title.help.about", "About TokenTool"),
    ("options.pane.naming", "Save Options"),
    ("options.pane.background.title", "Background Options"),
    ("options.pane.portrait.title", "Portrait Options"),
    ("options.pane.overlay", "Overlay Options"),
    ("options.pane.overlay.checkbox.use_as_base", "Send to Back"),
    ("options.pane.overlay.checkbox.clip_portrait", "Clip Portrait"),
    ("options.pane.overlay.slider.Opacity", "Opacity"),
    ("options.pane.portrait.label.Background_Color", "Background Color"),
    ("options.pane.portrait.button.remove_Background_Color", "Remove Background Color"),
    ("options.pane.portrait.button.add_Background_Image", "Change Background Image"),
    ("options.pane.portrait.button.remove_Background_Image", "Remove Background Image"),
    ("options.pane.portrait.button.add_Portrait_Image", "Change Portrait Image"),
    ("options.pane.portrait.button.remove_Portrait_Image", "Remove Portrait Image"),
    ("options.pane.portrait.label.effects", "Portrait Effects"),
    ("options.pane.portrait.label.Opacity", "Opacity"),
    ("options.pane.portrait.label.Gaussian_Blur", "Gaussian Blur"),
    ("options.pane.portrait.label.Glow", "Glow"),
    ("controls.token.filenameLabel.text", "Token Filename"),
    ("controls.useFileNumberingCheckbox.text", "Use File Numbering"),
    ("controls.filenameSuffixLabel.text", "Filename Suffix #"),
    ("controls.tokenSaveFormat.text", "Format"),
    ("controls.portrait.filenameLabel.text", "Portrait Filename"),
    ("controls.useTokenNameCheckbox.text", "Use Token Name +"),
    ("controls.portraitNameSuffixLabel.text", "Portrait Suffix"),
    ("controls.save_portrait.text", "Save Portrait on Drag & Drop"),
    ("controls.use_background.text", "Use Background Options"),
    ("controls.dragAsTokenCheckbox.text", "Export as .rptok Token"),
    ("controls.layers.menu.item.background", "Background"),
    ("controls.layers.menu.item.portrait", "Portrait"),
    ("controls.layers.menu.layer.text", " Layer"),
    ("controls.pdfMinDimension.text", "Min Size"),
    ("pdfviewer.button.save_all_from_page", "Save Page"),
    ("pdfviewer.button.save_all_from_pdf", "Save All"),
    ("RegionSelector.button.Capture", "Capture"),
];
