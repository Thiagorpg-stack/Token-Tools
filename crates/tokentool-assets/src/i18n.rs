use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

pub const SUPPORTED_LOCALES: &[(&str, &str)] = &[
    ("en", "English"),
    ("pt_BR", "Português (Brasil)"),
];

#[derive(Clone, Debug)]
pub struct I18n {
    locale: String,
    strings: Arc<HashMap<String, String>>,
}

impl Default for I18n {
    fn default() -> Self {
        Self::new_english()
    }
}

fn normalize_locale(locale: &str) -> String {
    let lower = locale.trim().to_ascii_lowercase().replace('-', "_");
    match lower.as_str() {
        "pt" | "pt_br" => "pt_BR".to_string(),
        _ => "en".to_string(),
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
            strings: Arc::new(s),
        }
    }

    pub fn load_for_locale(locale: &str, jimage_path: Option<&Path>) -> Self {
        let canonical = normalize_locale(locale);
        let mut i18n = Self::new_english();
        i18n.locale = canonical.clone();

        if canonical == "pt_BR" {
            let map = Arc::make_mut(&mut i18n.strings);
            for &(k, v) in DEFAULT_PT_BR_STRINGS {
                map.insert(k.to_string(), v.to_string());
            }
            return i18n;
        }

        // Do not overwrite modern DEFAULT_EN_STRINGS with legacy JavaFX TokenTool.properties.
        // Only consult JImage for non-EN/non-PT_BR locale overrides.
        let raw_lower = locale.trim().to_ascii_lowercase().replace('-', "_");
        if raw_lower != "en" && raw_lower != "en_us" && raw_lower != "en_gb" && !raw_lower.is_empty() {
            if let Some(jimg) = jimage_path {
                let entry = format!("net/rptools/tokentool/i18n/TokenTool_{raw_lower}.properties");
                if let Ok(Some(bytes)) = crate::jimage::extract_jimage_entry(jimg, &entry) {
                    let text = String::from_utf8_lossy(&bytes);
                    i18n.parse_properties(&text);
                }
            }
        }
        i18n
    }

    pub fn parse_properties(&mut self, text: &str) {
        let map = Arc::make_mut(&mut self.strings);
        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                let key = k.trim().to_string();
                let val = unescape_java_property(v.trim_start());
                map.insert(key, val);
            }
        }
    }

    pub fn locale(&self) -> &str {
        &self.locale
    }

    pub fn is_pt_br(&self) -> bool {
        self.locale == "pt_BR"
    }

    pub fn get<'a>(&'a self, key: &'a str) -> &'a str {
        self.strings
            .get(key)
            .map(String::as_str)
            .unwrap_or(key)
    }

    /// Look up a UI label or i18n key; returns the translated text when available,
    /// falling back cleanly to the input English string.
    #[inline]
    pub fn t<'a>(&'a self, text_or_key: &'a str) -> &'a str {
        self.get(text_or_key)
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

const DEFAULT_PT_BR_STRINGS: &[(&str, &str)] = &[
    // Legacy property keys
    ("TokenTool.stage.title", "TokenTool (Rust)"),
    ("Credits.stage.title", "Sobre o TokenTool"),
    ("Credits.label.Credits", "Créditos"),
    ("Credits.label.Contributors", "Contribuidores"),
    ("ManageOverlays.stage.title", "Gerenciar Molduras"),
    ("ManageOverlays.label.Directory", "Diretório"),
    ("ManageOverlays.label.Overlays", "Molduras"),
    ("ManageOverlays.label.Details", "Detalhes"),
    ("ManageOverlays.button.Restore_Default_Overlays", "Restaurar Molduras Padrão"),
    ("menu.title.file", "Arquivo"),
    ("menu.title.file.open.pdf", "Abrir PDF"),
    ("menu.title.file.manage.overlays", "Gerenciar Molduras"),
    ("menu.title.file.save.as", "Salvar como"),
    ("menu.title.file.exit", "Sair"),
    ("menu.title.edit", "Editar"),
    ("menu.title.edit.capture.screen", "Capturar Tela"),
    ("menu.title.edit.copy.image", "Copiar Imagem"),
    ("menu.title.edit.paste.image", "Colar Imagem"),
    ("menu.title.help", "Ajuda"),
    ("menu.title.help.reset", "Redefinir Configurações"),
    ("menu.title.help.about", "Sobre o TokenTool"),
    ("options.pane.naming", "Opções de Salvamento"),
    ("options.pane.background.title", "Opções de Fundo"),
    ("options.pane.portrait.title", "Opções de Retrato"),
    ("options.pane.overlay", "Opções de Moldura"),
    ("options.pane.overlay.checkbox.use_as_base", "Enviar para Trás"),
    ("options.pane.overlay.checkbox.clip_portrait", "Recortar Retrato"),
    ("options.pane.overlay.slider.Opacity", "Opacidade"),
    ("options.pane.portrait.label.Background_Color", "Cor de Fundo"),
    ("options.pane.portrait.button.remove_Background_Color", "Remover Cor de Fundo"),
    ("options.pane.portrait.button.add_Background_Image", "Trocar Imagem de Fundo"),
    ("options.pane.portrait.button.remove_Background_Image", "Remover Imagem de Fundo"),
    ("options.pane.portrait.button.add_Portrait_Image", "Trocar Imagem do Retrato"),
    ("options.pane.portrait.button.remove_Portrait_Image", "Remover Imagem do Retrato"),
    ("options.pane.portrait.label.effects", "Efeitos do Retrato"),
    ("options.pane.portrait.label.Opacity", "Opacidade"),
    ("options.pane.portrait.label.Gaussian_Blur", "Desfoque Gaussiano"),
    ("options.pane.portrait.label.Glow", "Brilho / Aura"),
    ("controls.token.filenameLabel.text", "Nome do Arquivo do Token"),
    ("controls.useFileNumberingCheckbox.text", "Usar numeração de arquivo"),
    ("controls.filenameSuffixLabel.text", "Sufixo numérico #"),
    ("controls.tokenSaveFormat.text", "Formato"),
    ("controls.portrait.filenameLabel.text", "Nome do Arquivo do Retrato"),
    ("controls.useTokenNameCheckbox.text", "Usar nome do token +"),
    ("controls.portraitNameSuffixLabel.text", "Sufixo do Retrato"),
    ("controls.save_portrait.text", "Salvar retrato ao arrastar e soltar"),
    ("controls.use_background.text", "Usar opções de fundo"),
    ("controls.dragAsTokenCheckbox.text", "Exportar como token .rptok"),
    ("controls.layers.menu.item.background", "Fundo"),
    ("controls.layers.menu.item.portrait", "Retrato"),
    ("controls.layers.menu.layer.text", " (Camada)"),
    ("controls.pdfMinDimension.text", "Tamanho Mín."),
    ("pdfviewer.button.save_all_from_page", "Salvar Página"),
    ("pdfviewer.button.save_all_from_pdf", "Salvar Tudo"),
    ("RegionSelector.button.Capture", "Capturar"),

    // Row 1 Chrome Bar: Menus, Workspaces, Mode Switch
    ("View", "Exibir"),
    ("Language", "Idioma"),
    ("Open Portrait Image...", "Abrir Imagem de Retrato..."),
    ("Open Background Image...", "Abrir Imagem de Fundo..."),
    ("Procedural Frame Studio  (Ctrl+Shift+F)", "Estúdio de Molduras  (Ctrl+Shift+F)"),
    ("Batch Token Factory  (Ctrl+Shift+B)", "Fábrica em Lote  (Ctrl+Shift+B)"),
    ("Print Sheet & Standees  (Ctrl+Shift+P)", "Folha de Impressão e Standees  (Ctrl+Shift+P)"),
    ("Animated Token Studio  (Ctrl+Shift+A)", "Estúdio de Animação  (Ctrl+Shift+A)"),
    ("Export & VTT Hub...  (Ctrl+E)", "Central de Exportação e VTT...  (Ctrl+E)"),
    ("Export Foundry Dynamic Ring...", "Exportar Anel Dinâmico Foundry..."),
    ("Undo  (Ctrl+Z)", "Desfazer  (Ctrl+Z)"),
    ("Redo  (Ctrl+Y)", "Refazer  (Ctrl+Y)"),
    ("Show Canvas Rulers", "Mostrar Réguas na Tela"),
    ("Battle Map Scale Preview", "Prévia em Escala de Mapa"),
    ("Show Simple Mode Notice Bar", "Mostrar Barra de Aviso do Modo Simples"),
    ("Switch to Simple Mode", "Mudar para Modo Simples"),
    ("Switch to Pro Mode", "Mudar para Modo Pro"),
    ("Create", "Criar"),
    ("Frames", "Molduras"),
    ("Cutout & FX", "Recorte e FX"),
    ("Batch & PDF", "Lote e PDF"),
    ("Print Sheet", "Impressão"),
    ("Animate", "Animar"),
    ("Export...", "Exportar..."),
    ("Open VTT Export Hub & Save Options (Ctrl+E)", "Abrir Central de Exportação VTT e Opções (Ctrl+E)"),
    ("Simple", "Simples"),
    ("Pro", "Pro"),
    ("Simple Mode: Clean beginner workspace", "Modo Simples: área limpa com o essencial"),
    ("Pro Mode: AI Cutout, 3D Pop-Out brushes, grading, badges & swarm", "Modo Pro: Recorte IA, pincéis 3D Pop-Out, ajustes de cor, insígnias e enxame"),

    // Row 3 Simple Mode Notice Bar
    ("Simple Mode", "Modo Simples"),
    ("— showing essential framing & export tools. Need AI cutout, 3D pop-out, grading, badges, or swarm?", "— exibindo enquadramento e exportação essenciais. Precisa de recorte IA, 3D pop-out, cores, insígnias ou enxame?"),
    ("Dismiss notice (re-enable anytime in View menu)", "Ocultar aviso (reative a qualquer momento no menu Exibir)"),

    // Row 2 Context Toolbar
    ("Open", "Abrir"),
    ("Paste", "Colar"),
    ("Snip", "Capturar"),
    ("Load Portrait or Background image from disk", "Carregar imagem de Retrato ou Fundo"),
    ("Paste image or image URL from clipboard (Ctrl+V)", "Colar imagem ou URL da área de transferência (Ctrl+V)"),
    ("Capture screen region directly into canvas (Ctrl+R)", "Capturar região da tela direto para o canvas (Ctrl+R)"),
    ("Undo (Ctrl+Z)", "Desfazer (Ctrl+Z)"),
    ("Redo (Ctrl+Y)", "Refazer (Ctrl+Y)"),
    ("Portrait", "Retrato"),
    ("Background", "Fundo"),
    ("Transform Portrait layer (Ctrl+P)", "Mover/transformar camada do Retrato (Ctrl+P)"),
    ("Transform Background layer (Ctrl+B)", "Mover/transformar camada do Fundo (Ctrl+B)"),
    ("Auto Head", "Auto Rosto"),
    ("Smart-frame portrait head & shoulders inside the border", "Enquadrar rosto e ombros automaticamente dentro da moldura"),
    ("Fill", "Preencher"),
    ("Scale active layer to cover entire frame", "Preencher toda a moldura com a camada ativa"),
    ("Fit", "Ajustar"),
    ("Scale active layer to fit completely inside frame", "Ajustar a camada ativa inteira dentro da moldura"),
    ("Rotate -90°", "Girar -90°"),
    ("Rotate +90°", "Girar +90°"),
    ("Flip Horizontally", "Espelhar Horizontalmente"),
    ("Flip Vertically", "Espelhar Verticalmente"),
    ("Reset active layer transform", "Redefinir transformação da camada ativa"),
    ("Size", "Tamanho"),
    ("Hard", "Dureza"),
    ("Tol", "Tol."),
    ("Contiguous", "Contíguo"),
    ("Clear Pts", "Limpar Pts"),
    ("Toggle Compare Original (unmasked portrait)", "Alternar Comparação com Original (retrato sem máscara)"),
    ("Cancel", "Cancelar"),
    ("Save Back to Batch", "Salvar de Volta no Lote"),
    ("Browse Library", "Biblioteca"),
    ("Procedural Studio", "Estúdio Procedural"),
    ("Manage Folders", "Gerenciar Pastas"),
    ("Back to Create", "Voltar para Criar"),
    ("PDF Drawer", "Painel PDF"),
    ("Toggle docked PDF Rulebook Extractor", "Mostrar/ocultar extrator de imagens de PDF"),
    ("Open PDF...", "Abrir PDF..."),
    ("Add Files...", "Adicionar Arquivos..."),
    ("Add Folder...", "Adicionar Pasta..."),
    ("Clear", "Limpar"),
    ("Add Current Token", "Adicionar Token Atual"),
    ("Add Images...", "Adicionar Imagens..."),
    ("Export 300 DPI PDF...", "Exportar PDF 300 DPI..."),
    ("Play", "Reproduzir"),
    ("Pause", "Pausar"),
    ("Load Animated GIF...", "Carregar GIF Animado..."),
    ("Clear GIF", "Limpar GIF"),
    ("Export WebP...", "Exportar WebP..."),
    ("Export GIF...", "Exportar GIF..."),

    // Modals (About & Reset)
    ("Credits", "Créditos"),
    ("Contributors", "Contribuidores"),
    ("Close", "Fechar"),
    ("Reset Settings?", "Redefinir Configurações?"),
    ("This will reset all saved UI settings back to default. Continue?", "Isso redefinirá todas as configurações salvas da interface para o padrão. Continuar?"),
    ("Reset Defaults", "Redefinir Padrões"),

    // Frame Library Panel
    ("FRAMES", "MOLDURAS"),
    ("Open Procedural Frame Studio (Ctrl+Shift+F)", "Abrir Estúdio de Molduras Procedural (Ctrl+Shift+F)"),
    ("Manage Overlay Folders (Ctrl+M)", "Gerenciar Pastas de Molduras (Ctrl+M)"),
    ("Search frames...", "Buscar molduras..."),
    ("Search all token frames by name or folder...", "Buscar todas as molduras por nome ou pasta..."),
    ("Clear search", "Limpar busca"),
    ("All", "Todas"),
    ("Favs", "Favs"),
    ("Favorites", "Favoritas"),
    ("Recent", "Recentes"),
    ("No frames match this filter.", "Nenhuma moldura corresponde a este filtro."),
    ("Border Tint & Shadow", "Cor e Sombra da Borda"),
    ("Custom Tint", "Cor Personalizada"),
    ("Reset", "Redefinir"),
    ("Inner Shadow", "Sombra Interna"),
    ("Shadow Blur", "Desfoque da Sombra"),
    ("New Procedural Frame", "Nova Moldura Procedural"),
    ("None", "Nenhuma"),
    ("Ally Blue", "Azul Aliado"),
    ("Enemy Red", "Vermelho Inimigo"),
    ("Boss Gold", "Ouro Chefe"),
    ("Poison Green", "Verde Veneno"),
    ("Arcane Purple", "Roxo Arcano"),
    ("Frost Cyan", "Ciano Gélido"),
    ("Shadow Slate", "Cinza Sombrio"),

    // Canvas, Drop Zones, Tool Strip, Footer
    ("ORIGINAL (RAW)", "ORIGINAL (BRUTO)"),
    ("Drop Image or PDF here as PORTRAIT", "Solte Imagem ou PDF aqui como RETRATO"),
    ("Or drop here to set BACKGROUND LAYER", "Ou solte aqui para definir a CAMADA DE FUNDO"),
    ("Reset layer zoom to 100%", "Redefinir zoom da camada para 100%"),
    ("Canvas", "Tela"),
    ("Auto", "Auto"),
    ("Zoom In Viewport (Ctrl++)", "Ampliar Visualização (Ctrl++)"),
    ("Zoom Out Viewport (Ctrl+-)", "Reduzir Visualização (Ctrl+-)"),
    ("Auto-fit frame comfortably to screen (Ctrl+0)", "Ajustar Moldura à Tela — Auto (Ctrl+0)"),
    ("Actual output pixels 100% (Ctrl+1)", "Tamanho Real 1:1 — 100% (Ctrl+1)"),
    ("Right-Drag pan view  •  Ctrl+Wheel zoom  •  Wheel layer  •  Shift+Wheel rotate", "Botão Direito: mover tela  •  Ctrl+Roda: zoom  •  Roda: retrato  •  Shift+Roda: girar"),
    ("Move / Transform (1) — Drag to pan, Scroll to zoom, Shift+Scroll to rotate", "Mover / Transformar (1) — Arraste para mover, Roda p/ zoom, Shift+Roda p/ girar"),
    ("3D Pop-Out (2) — Bring portrait regions OVER the frame (Brush / Polygon / Freehand Lasso)", "3D Pop-Out (2) — Trazer áreas do retrato SOBRE a moldura (Pincel / Polígono / Laço Livre)"),
    ("Clip / Behind Frame (3) — Push regions back BEHIND the frame (Brush / Polygon / Freehand Lasso)", "Recorte / Atrás da Moldura (3) — Empurrar áreas para TRÁS da moldura (Pincel / Polígono / Laço Livre)"),
    ("Pop-Out / Clip Lasso (4) — Trace polygon to bring IN FRONT or send BEHIND the frame", "Laço Pop-Out / Recorte (4) — Trace polígono p/ trazer À FRENTE ou enviar ATRÁS da moldura"),
    ("Magic Wand (5) — Edge-aware color cutout (Shift+Click restores; optional Lasso fence)", "Varinha Mágica (5) — Recorte por cor c/ detecção de bordas (Shift+Clique restaura; Cerca Laço opcional)"),
    ("Eraser (6) — Erase background pixels (Brush / Polygon / Freehand Lasso)", "Borracha (6) — Apagar pixels do fundo (Pincel / Polígono / Laço Livre)"),
    ("Restore (7) — Restore erased pixels (Brush / Polygon / Freehand Lasso)", "Restaurar (7) — Restaurar pixels apagados (Pincel / Polígono / Laço Livre)"),
    ("Paint mask  •  Alt+Wheel or [ / ] size  •  Inner ring = 100% core", "Pintar máscara  •  Alt+Roda ou [ / ] tamanho  •  Anel interno = núcleo 100%"),
    ("Click polygon vertices  •  Right-Click or Enter to fill  •  Esc cancels", "Clique nos vértices do polígono  •  Botão Direito ou Enter p/ preencher  •  Esc cancela"),
    ("Hold Left-Click & trace loop  •  Release to apply", "Segure Botão Esq. e trace o contorno  •  Solte p/ aplicar"),
    ("Click vertices  •  Right-Click/Enter = Pop-Out (Shift = Send Behind)", "Clique nos vértices  •  Botão Dir./Enter = Pop-Out (Shift = Atrás)"),
    ("Draw Lasso fence around target area  •  Right-Click/Enter locks fence", "Trace uma cerca de Laço na área alvo  •  Botão Dir./Enter trava a cerca"),
    ("Click inside cyan fence to Wand-erase (Shift+Click restores, Esc clears fence)", "Clique dentro da cerca ciano p/ apagar (Shift+Clique restaura, Esc limpa cerca)"),
    ("Click background color to erase  •  Shift+Click restores", "Clique na cor de fundo p/ apagar  •  Shift+Clique restaura"),

    // Right Inspector (Create & Cutout/FX)
    ("INSPECTOR", "INSPETOR"),
    ("SIMPLE", "SIMPLES"),
    ("PRO", "PRO"),
    ("CUTOUT & FX", "RECORTE E FX"),
    ("Output Preview", "Prévia do Token"),
    ("Battle Map", "Mapa"),
    ("Dungeon", "Masmorra"),
    ("Grass", "Grama"),
    ("Parchment", "Pergaminho"),
    ("Drag directly to Foundry, Roll20, MapTool, Discord, or Explorer.\nLeft-drag = Token • Right-drag = Portrait", "Arraste direto para Foundry, Roll20, MapTool, Discord ou Explorer.\nBotão Esq. = Token • Botão Dir. = Retrato"),
    ("Download Token  (Ctrl+S)", "Baixar Token  (Ctrl+S)"),
    ("Drag Token Out  (R-Click: Portrait)", "Arrastar Token  (Dir.: Retrato)"),
    ("Download finished token image directly from your browser", "Baixar a imagem final do token direto pelo navegador"),
    ("Drag onto your desktop, Discord, MapTool, or VTT browser window", "Arraste para a área de trabalho, Discord, MapTool ou janela do VTT"),
    ("Copy", "Copiar"),
    ("Copy token image to clipboard (Ctrl+C)", "Copiar imagem do token para a área de transferência (Ctrl+C)"),
    ("Save As...", "Salvar como..."),
    ("Save token to file (Ctrl+S)", "Salvar token em arquivo (Ctrl+S)"),
    ("VTT Grid & Output Size", "Grade VTT e Tamanho"),
    ("Grid px", "Grade px"),
    ("1x1 Med", "1x1 Méd"),
    ("2x2 Lrg", "2x2 Grd"),
    ("3x3 Huge", "3x3 Enor"),
    ("4x4 Garg", "4x4 Imen"),
    ("6x6 Col", "6x6 Col"),
    ("W", "L"),
    ("H", "A"),
    ("Aspect ratio locked (click to unlock)", "Proporção travada (clique para destravar)"),
    ("Aspect ratio unlocked (click to lock)", "Proporção livre (clique para travar)"),
    ("Frame Layer", "Camada da Moldura"),
    ("Opacity", "Opacidade"),
    ("Clip portrait inside frame", "Recortar retrato dentro da moldura"),
    ("Send frame behind portrait (base)", "Enviar moldura para trás do retrato (base)"),
    ("Style Presets (.ttstyle)", "Predefinições de Estilo (.ttstyle)"),
    ("Campaign / faction name...", "Nome da campanha / facção..."),
    ("Pin", "Fixar"),
    ("Save .ttstyle", "Salvar .ttstyle"),
    ("Load .ttstyle", "Carregar .ttstyle"),
    ("Remove preset", "Remover predefinição"),
    ("AI Cutout & 3D Pop-Out", "Recorte IA e Pop-Out 3D"),
    ("Running Smart AI Cutout...", "Executando Recorte IA..."),
    ("1-Click Smart AI Cutout", "Recorte IA em 1 Clique"),
    ("Automatically segments character subject from background (uses local U2NetP ONNX when installed)", "Separa o personagem do fundo automaticamente (usa U2NetP ONNX local quando instalado)"),
    ("Auto 3D Pop-Out", "Pop-Out 3D Auto"),
    ("Break head/helmet/weapon over the top ring border with 3D contact shadow", "Destaca cabeça/elmo/arma sobre o topo da moldura com sombra 3D"),
    ("Quick Corner BG", "Fundo (Cantos)"),
    ("Flood-fill background removal starting from portrait corners", "Remove o fundo uniforme a partir dos cantos do retrato"),
    ("Sensitivity", "Sensibilidade"),
    ("Download U2NetP ONNX", "Baixar U2NetP ONNX"),
    ("Download open-weight u2netp.onnx (~4.7 MB) for high-accuracy offline AI cutouts", "Baixa o modelo aberto u2netp.onnx (~4,7 MB) para recortes de IA offline de alta precisão"),
    ("Focus:", "Foco:"),
    ("Head", "Rosto"),
    ("Bust", "Busto"),
    ("Full", "Corpo"),
    ("Clear Pop-Out", "Limpar Pop-Out"),
    ("Clear Cutout", "Limpar Recorte"),
    ("Mood Presets", "Predefinições de Clima"),
    ("Original", "Original"),
    ("Spectral", "Espectral"),
    ("Petrified", "Petrificado"),
    ("Crimson Rage", "Fúria Carmesim"),
    ("Shadow Invert", "Inverter Sombras"),
    ("Soft Dream", "Sonho Suave"),
    ("Border HSL & Portrait Grading", "Cor da Borda e Ajustes do Retrato"),
    ("BORDER COLOR (HSL)", "COR DA BORDA (HSL)"),
    ("Border Hue", "Matiz da Borda"),
    ("Border Sat", "Sat. da Borda"),
    ("Border Light", "Luz da Borda"),
    ("PORTRAIT GRADING & FX", "COR E EFEITOS DO RETRATO"),
    ("Grayscale", "Preto e Branco"),
    ("Invert", "Inverter"),
    ("Tint", "Matiz"),
    ("Brightness", "Brilho"),
    ("Contrast", "Contraste"),
    ("Saturation", "Saturação"),
    ("Hue Shift", "Deslocar Matiz"),
    ("Gaussian Blur", "Desfoque Gaussiano"),
    ("Glow", "Brilho / Aura"),
    ("Outer Shadow", "Sombra Externa"),
    ("Background & Portrait Files", "Arquivos de Fundo e Retrato"),
    ("BG Fill Color", "Cor de Fundo"),
    ("Load BG...", "Carregar Fundo..."),
    ("Remove BG", "Remover Fundo"),
    ("Load Portrait...", "Carregar Retrato..."),
    ("Remove Portrait", "Remover Retrato"),
    ("New Token", "Novo Token"),
    ("Started a new blank token", "Novo token em branco iniciado"),
    ("Open Project (.ttproj)...", "Abrir Projeto (.ttproj)..."),
    ("Save Project (.ttproj)...", "Salvar Projeto (.ttproj)..."),
    ("Export Area", "Área de Exportação"),
    ("POP-OUT / UNCLIPPED", "POP-OUT / SEM RECORTE"),
    ("+ Print", "+ Folha"),
    (
        "Add current token at 300 DPI directly to the Print Sheet queue",
        "Adiciona o token atual em 300 DPI direto na fila da Folha de Impressão",
    ),
    ("Number copies (1, 2, 3...)", "Numerar cópias (1, 2, 3...)"),
    (
        "Adds a crisp 1..N tracking badge to duplicate copies for tabletop initiative/HP",
        "Adiciona numeração 1..N nas cópias repetidas para controlar iniciativa e PV na mesa",
    ),
    (
        "Low resolution for 300 DPI print at this size. Use a higher-res image or smaller base for crisp printing.",
        "Resolução baixa para impressão 300 DPI neste tamanho. Use uma imagem maior ou base menor para impressão nítida.",
    ),
    ("Auto-download when clicking a preset", "Baixar automaticamente ao clicar no preset"),
    ("Auto-save when clicking a preset", "Salvar automaticamente ao clicar no preset"),
    (
        "Foundry VTT (Optimized: 280px • 16fps)",
        "Foundry VTT (Otimizado: 280px • 16fps)",
    ),
    (
        "Lightweight smooth looping WebP tuned for fast Foundry VTT loading",
        "WebP animado leve e fluido otimizado para carregar rápido no Foundry VTT",
    ),
    ("Est. size", "Tam. est."),
    (
        "Large file for VTT — try Foundry VTT (Optimized) above",
        "Arquivo pesado para VTT — experimente Foundry VTT (Otimizado) acima",
    ),
    ("Brush", "Pincel"),
    ("Polygon", "Polígono"),
    ("Freehand", "Mão Livre"),
    ("Circle", "Círculo"),
    ("Square", "Quadrado"),
    ("Diamond", "Losango"),
    ("Feather", "Suavizar"),
    ("Edge-Aware", "Respeitar Bordas"),
    (
        "Stops flood-fill at strong character outlines to prevent leaks",
        "Trava o preenchimento nas linhas fortes do personagem para evitar vazamentos",
    ),
    ("Lasso Fence", "Cerca Laço"),
    (
        "Draw a polygon boundary so Magic Wand only affects pixels inside it",
        "Desenhe um polígono para a Varinha Mágica atuar somente dentro daquela área",
    ),
    ("Clear Fence", "Limpar Cerca"),
    ("Pop-Out (Front)", "Pop-Out (Frente)"),
    ("Clip (Behind)", "Recortar (Atrás)"),
    ("Pop-Out:", "Pop-Out:"),
    ("Top Arch", "Arco Topo"),
    ("Top & Sides", "Topo e Lados"),
    ("All Outside", "Tudo Fora"),
    (
        "Refine Cutout from Strokes (GrabCut)",
        "Refinar Recorte pelos Traços (GrabCut)",
    ),
    (
        "Uses your Eraser and Restore strokes as Foreground/Background seeds to snap edges cleanly",
        "Usa seus traços de Borracha e Restaurar como guia para ajustar as bordas automaticamente",
    ),
    ("U2NetP (4.7MB)", "U2NetP (4,7MB)"),
    ("RMBG-1.4 HD", "RMBG-1.4 HD"),
    ("Load .onnx...", "Carregar .onnx..."),
    (
        "Download fast U2NetP neural ONNX model (~4.7 MB, cached locally)",
        "Baixa modelo neural rápido U2NetP ONNX (~4,7 MB, salvo localmente)",
    ),
    (
        "Download studio-grade RMBG-1.4 neural ONNX model (~44 MB) — best for painted RPG scenes",
        "Baixa modelo neural de estúdio RMBG-1.4 (~44 MB) — melhor para ilustrações de RPG com cenário",
    ),
    (
        "Load any local .onnx segmentation model from disk",
        "Carrega qualquer modelo .onnx local do seu computador",
    ),
    ("Swap BG ↔ Portrait", "Trocar Fundo ↔ Retrato"),
    ("Use BG as Portrait", "Usar Fundo como Retrato"),
    ("Swapped Background and Portrait layers", "Camadas de Fundo e Retrato trocadas"),
    ("Moved Background image to Portrait layer", "Imagem de Fundo movida para Retrato"),
    ("Badges & Swarm Variants", "Insígnias e Enxame (Variações)"),
    ("Show Number / Nameplate Badge", "Mostrar Insígnia de Número / Nome"),
    ("Text", "Texto"),
    ("Top Left", "Superior Esq."),
    ("Top Right", "Superior Dir."),
    ("Bottom Left", "Inferior Esq."),
    ("Bottom Right", "Inferior Dir."),
    ("Bottom Center", "Inferior Centro"),
    ("Badge Size", "Tamanho da Insígnia"),
    ("Rim", "Borda"),
    ("SWARM GENERATOR (1..N)", "GERADOR DE ENXAME (1..N)"),
    ("Variants", "Variações"),
    ("A-Z Letters", "Letras A-Z"),
    ("Cycle Faction Tints", "Alternar Cores"),

    // Export Hub Drawer
    ("EXPORT & VTT HUB", "CENTRAL DE EXPORTAÇÃO E VTT"),
    ("Close Export Hub (Esc)", "Fechar Central de Exportação (Esc)"),
    ("1-Click VTT Platform Presets", "Predefinições VTT em 1 Clique"),
    ("Foundry VTT", "Foundry VTT"),
    ("Roll20", "Roll20"),
    ("Owlbear Rodeo", "Owlbear Rodeo"),
    ("Foundry Ring", "Anel Foundry"),
    ("MapTool .rptok", "MapTool .rptok"),
    ("Discord Avatar", "Avatar Discord"),
    ("280px WebP • 90% • Crisp HD", "280px WebP • 90% • HD Nítido"),
    ("140px PNG • Lightweight", "140px PNG • Leve"),
    ("256px WebP • Alpha", "256px WebP • Transparência"),
    ("Subject PNG • Dynamic Ring", "Personagem PNG • Anel Dinâmico"),
    ("256px PNG • Packed .rptok", "256px PNG • Pacote .rptok"),
    ("512px PNG • High-Res", "512px PNG • Alta Res."),
    ("Token Output Settings", "Configurações de Saída do Token"),
    ("Format", "Formato"),
    ("Quality", "Qualidade"),
    ("Start Suffix:", "Sufixo Inicial:"),
    ("Auto-crop transparent margins", "Recortar margens transparentes automaticamente"),
    ("Uncheck for intentionally asymmetric frames", "Desmarque para molduras intencionalmente assimétricas"),
    ("Export / drag as MapTool .rptok archive", "Exportar / arrastar como arquivo .rptok do MapTool"),
    ("Packages token and portrait images inside a MapTool-compatible .rptok ZIP", "Empacota token e retrato dentro de um arquivo .rptok compatível com o MapTool"),
    ("Save Token As...  (Ctrl+S)", "Salvar Token como...  (Ctrl+S)"),
    ("Foundry Ring...", "Anel Foundry..."),
    ("Export transparent subject centered for Foundry v12+ Dynamic Token Ring", "Exporta personagem transparente centralizado para o Dynamic Token Ring do Foundry v12+"),
    ("Copy Clipboard", "Copiar"),
    ("Portrait & Drag-Out Rules", "Regras de Retrato e Arrastar"),
    ("Suffix:", "Sufixo:"),
    ("Portrait Format:", "Formato do Retrato:"),

    // Procedural Frame Studio
    ("PRESETS", "MODELOS"),
    ("With Active Portrait", "Com Retrato Ativo"),
    ("Frame Only", "Apenas Moldura"),
    ("LIVE COMPOSITE PREVIEW", "PRÉVIA COMPOSTA AO VIVO"),
    ("LAYER 1 — FRAME OVERLAY", "CAMADA 1 — MOLDURA"),
    ("LAYER 2 — PSD MASK", "CAMADA 2 — MÁSCARA PSD"),
    ("Magenta exterior clips portraits\nautomatically in TokenTool & PSD.", "O exterior magenta recorta retratos\nautomaticamente no TokenTool e PSD."),
    ("Frame Name", "Nome da Moldura"),
    ("Save Custom .psd", "Salvar .psd"),
    ("Write a 2-layer TokenTool PSD into your Custom overlays folder", "Salva um PSD de 2 camadas na sua biblioteca de molduras personalizadas"),
    ("Apply to Canvas", "Aplicar ao Canvas"),
    ("FRAME PARAMETERS", "PARÂMETROS DA MOLDURA"),
    ("Geometry & Shape", "Geometria e Forma"),
    ("Rounded Square", "Quadrado Arredondado"),
    ("Hexagon", "Hexágono"),
    ("Octagon", "Octógono"),
    ("Heater Shield", "Escudo"),
    ("Output Size", "Tamanho de Saída"),
    ("Border Thickness", "Espessura da Borda"),
    ("Corner Radius", "Raio dos Cantos"),
    ("Material & Fill", "Material e Preenchimento"),
    ("Solid", "Sólido"),
    ("Linear Gradient", "Gradiente Linear"),
    ("Radial Gradient", "Gradiente Radial"),
    ("Metallic Bevel", "Chanfro Metálico"),
    ("Neon Glow", "Brilho Neon"),
    ("Primary", "Primária"),
    ("Secondary", "Secundária"),
    ("Gradient / Bevel Angle", "Ângulo do Gradiente / Chanfro"),
    ("Strokes & Detailing", "Contornos e Detalhes"),
    ("Outer Stroke", "Contorno Externo"),
    ("Outer Color", "Cor Externa"),
    ("Inner Stroke", "Contorno Interno"),
    ("Inner Color", "Cor Interna"),
    ("Decorative Double Ring", "Anel Duplo Decorativo"),
    ("Baked Drop Shadow", "Sombra Projetada Embutida"),

    // Manage Overlays
    ("FOLDERS", "PASTAS"),
    ("Delete selected folder", "Excluir pasta selecionada"),
    ("Create new subfolder", "Criar nova subpasta"),
    ("Restore Default Overlays", "Restaurar Molduras Padrão"),
    ("Delete", "Excluir"),
    ("Import Files...", "Importar Arquivos..."),
    ("This folder has no overlays yet. Drag PNG/PSD files here or click Import Files.", "Esta pasta ainda não tem molduras. Arraste arquivos PNG/PSD aqui ou clique em Importar Arquivos."),
    ("LAYER INSPECTOR", "INSPETOR DE CAMADAS"),
    ("OVERLAY LAYER", "CAMADA DA MOLDURA"),
    ("CLIPPING MASK LAYER", "CAMADA DA MÁSCARA DE RECORTE"),
    ("Select an overlay to inspect its visible border layer and magenta clipping mask.", "Selecione uma moldura para inspecionar a camada visível e a máscara magenta de recorte."),
    ("Create New Folder", "Criar Nova Pasta"),
    ("Folder name:", "Nome da pasta:"),
    ("Delete Overlays", "Excluir Molduras"),
    ("Delete Folder", "Excluir Pasta"),
    ("Restore", "Restaurar"),
    ("Restore all default shipped overlays into the library?", "Restaurar todas as molduras padrão originais na biblioteca?"),
    ("(open folder)", "(abrir pasta)"),

    // Batch & PDF Workspace
    ("PDF RULEBOOK EXTRACTOR", "EXTRATOR DE LIVROS PDF"),
    ("Collapse PDF drawer", "Recolher painel de PDF"),
    ("No PDF Rulebook Open", "Nenhum PDF Aberto"),
    ("Open a bestiary, adventure, or character PDF to extract embedded artwork directly into the Batch queue.", "Abra um bestiário, aventura ou ficha em PDF para extrair imagens diretamente para a fila em lote."),
    ("Open PDF File...", "Abrir Arquivo PDF..."),
    ("Previous Page", "Página Anterior"),
    ("Next Page", "Próxima Página"),
    ("Min", "Mín."),
    ("Send Page Art to Batch Queue ->", "Enviar Artes da Página p/ Lote ->"),
    ("No embedded images matching Min px on this page.", "Nenhuma imagem embutida atende ao tamanho mínimo nesta página."),
    ("+Batch", "+Lote"),
    ("BG", "Fundo"),
    ("Download Page ZIP", "Baixar Página (.zip)"),
    ("Save Page", "Salvar Página"),
    ("Export images on this page", "Exportar imagens desta página"),
    ("Save All", "Salvar Tudo"),
    ("Extract unique images from every page of this PDF", "Extrair imagens únicas de todas as páginas deste PDF"),
    ("Exporting All PDF Images", "Exportando Todas as Imagens do PDF"),
    ("LIVE BATCH CONTACT SHEET", "FOLHA DE CONTATO EM LOTE"),
    ("Batch Queue is Empty", "Fila em Lote Vazia"),
    ("Drag & drop portraits here, click Add Files / Add Folder above, or send images from the PDF Rulebook Drawer.", "Arraste e solte retratos aqui, clique em Adicionar Arquivos acima ou envie artes do Extrator de PDF."),
    ("Smart Auto-Frame Head", "Auto-enquadrar Rosto"),
    ("Fine-tune framing in Create canvas", "Ajustar enquadramento no canvas Criar"),
    ("Remove from batch", "Remover do lote"),
    ("SHARED STYLE & EXPORT", "ESTILO COMPARTILHADO E EXPORTAÇÃO"),
    ("Live Shared Style", "Estilo Compartilhado ao Vivo"),
    ("No Frame", "Sem Moldura"),
    ("Apply Saved Style (.ttstyle)", "Aplicar Estilo Salvo (.ttstyle)"),
    ("Choose saved style...", "Escolher estilo salvo..."),
    ("Quick Faction Tint", "Cor Rápida de Facção"),
    ("Batch Framing", "Enquadramento em Lote"),
    ("Auto-Fill Frame (Crop)", "Preencher Moldura Auto (Recorte)"),
    ("Smart Head-Frame All", "Auto-enquadrar Todos os Rostos"),
    ("Batch Export", "Exportação em Lote"),
    ("Download All as ZIP", "Baixar Tudo em ZIP"),
    ("Export All to ZIP...", "Exportar Tudo para ZIP..."),
    ("Export All to Folder...", "Exportar Tudo para Pasta..."),
    ("Send All to Print Sheet", "Enviar Tudo p/ Impressão"),

    // Print Sheet & Standees
    ("PRINT SHEET & STANDEES (300 DPI)", "FOLHA DE IMPRESSÃO E STANDEES (300 DPI)"),
    ("Layout & Paper", "Layout e Papel"),
    ("Flat Tokens", "Tokens Planos"),
    ("Folded Standees", "Standees Dobráveis"),
    ("Paper", "Papel"),
    ("A4 (210 × 297 mm)", "A4 (210 × 297 mm)"),
    ("US Letter (8.5 × 11 in)", "Carta EUA (215,9 × 279,4 mm)"),
    ("Landscape", "Paisagem"),
    ("Default Physical Base Size", "Tamanho Físico Padrão da Base"),
    ("1\" Medium (25.4mm)", "1\" Médio (25,4mm)"),
    ("2\" Large (50.8mm)", "2\" Grande (50,8mm)"),
    ("3\" Huge (76.2mm)", "3\" Enorme (76,2mm)"),
    ("4\" Gargantuan (101.6mm)", "4\" Imenso (101,6mm)"),
    ("Custom Base", "Base Personalizada"),
    ("Cut / Fold Guides", "Guias de Corte / Dobra"),
    ("Silhouette Back", "Verso em Silhueta"),
    ("Print Bleed", "Sangria de Impressão"),
    ("Click Add Current Token or Add Images above to populate your printable sheet.", "Clique em Adicionar Token Atual ou Adicionar Imagens acima para montar sua folha."),
    ("Default", "Padrão"),
    ("Remove token", "Remover token"),
    ("Add Current", "Adicionar Atual"),
    ("Open Last PDF", "Abrir Último PDF"),
    ("Previous page", "Página anterior"),
    ("Next page", "Próxima página"),
    ("Assembly Notes: Print at 100% Actual Size (disable 'Fit to Page'). Use a 1-inch (25.4mm) circle punch or craft knife along the gray cut rings; glue onto washer or chipboard bases.", "Notas de Montagem: Imprima em 100% Tamanho Real (desative 'Ajustar à Página'). Use um furador circular de 25,4mm (1 pol.) ou estilete nas linhas cinzas; cole em arruelas ou bases de papelão."),
    ("Assembly Notes: Print at 100% Actual Size on 200+ gsm cardstock. Cut outer borders, score & fold the red top crease in half, then fold the dark bottom tabs outward and tape or clip into a standee base.", "Notas de Montagem: Imprima em 100% Tamanho Real em papel 200g+. Recorte as bordas externas, vinque e dobre a linha vermelha ao meio, dobre as abas escuras inferiores para fora e prenda na base."),

    // Animation Studio
    ("ANIMATION STUDIO", "ESTÚDIO DE ANIMAÇÃO"),
    ("Timeline", "Linha do Tempo"),
    ("Procedural Loop Effects", "Efeitos Procedurais em Loop"),
    ("Spin Border / Gear", "Girar Borda / Engrenagem"),
    ("Pulsing Arcane Aura", "Aura Arcana Pulsante"),
    ("Metallic Shimmer Sweep", "Brilho Metálico"),
    ("Floating / Hover Idle", "Flutuação Suave"),
    ("Rainbow / Hue Cycle Ring", "Anel Arco-Íris (Ciclo Matiz)"),
    ("Playback & Tuning", "Reprodução e Ajustes"),
    ("Frame Count", "Quadros"),
    ("Frame Rate", "Taxa (FPS)"),
    ("Intensity", "Intensidade"),
    ("Reverse Direction", "Inverter Direção"),
    ("Accent Color", "Cor de Destaque"),
    ("Animated GIF Portrait", "Retrato em GIF Animado"),
    ("Load GIF...", "Carregar GIF..."),
    ("Use Static", "Usar Estático"),
    ("Export Animated Token", "Exportar Token Animado"),
    ("Export Animated WebP...", "Exportar WebP Animado..."),
    ("Lossless RGBA looping WebP for Foundry VTT, Roll20 & Alchemy", "WebP RGBA sem perdas em loop para Foundry VTT, Roll20 e Alchemy"),
    ("Export Animated GIF...", "Exportar GIF Animado..."),

    // Common status messages
    ("Language updated", "Idioma atualizado"),
    ("Switched to Pro Mode", "Alterado para o Modo Pro"),
    ("Undo", "Desfeito"),
    ("Redo", "Refeito"),
    ("Pinned frame to Favorites", "Moldura fixada nos Favoritos"),
    ("Removed frame from Favorites", "Moldura removida dos Favoritos"),
    ("Applied procedural frame to active canvas.", "Moldura procedural aplicada ao canvas."),
    ("Copied token image to clipboard", "Imagem do token copiada para a área de transferência"),
    ("No portrait image loaded", "Nenhuma imagem de retrato carregada"),
    ("Smart-framed portrait head & shoulders (Ctrl+Z to undo)", "Rosto e ombros enquadrados automaticamente (Ctrl+Z p/ desfazer)"),
    ("Browser uses built-in Pure-Rust Smart Cutout", "O navegador usa o Recorte Inteligente nativo em Rust"),
    ("Capture tab, window, or screen directly into canvas (Ctrl+Shift+X)", "Capturar aba, janela ou tela direto no canvas (Ctrl+Shift+X)"),
    ("Pro controls hidden (Cutout, Mood, Grading, Badges)", "Controles Pro ocultos (Recorte, Clima, Cor, Insígnias)"),
    ("Enable Pro Mode", "Ativar Modo Pro"),
    ("Lossless RGBA WebP (full alpha preserved)", "WebP RGBA sem perdas (transparência preservada)"),
    ("Page Margin", "Margem da Página"),
    ("Token Gap", "Espaço entre Tokens"),
    ("PDF contains 0 pages.", "O PDF contém 0 páginas."),
    ("Using imported GIF frame timings. Pick an effect or click Use Static for procedural tuning.", "Usando os tempos do GIF importado. Escolha um efeito ou clique em Usar Estático para ajustes procedurais."),

    // Phase 2-5 additions & dynamic keys
    ("A3 (297 × 420 mm)", "A3 (297 × 420 mm)"),
    ("Move", "Mover"),
    ("Pop-Out", "Pop-Out"),
    ("Clip", "Recorte"),
    ("Lasso", "Laço"),
    ("Wand", "Varinha"),
    ("Erase", "Borracha"),
    ("Token", "Token"),
    ("Personal / non-commercial use", "Uso pessoal / não-comercial"),
    ("Center Pop-Out in Grid", "Centralizar Pop-Out no Grid"),
    (
        "Keep token ring centered in the VTT grid cell when pop-out art extends above/beside the frame",
        "Mantém o anel do token centralizado na célula do grid do VTT quando a arte em Pop-Out ultrapassa a moldura",
    ),
    ("Clean White Pockets", "Limpar Bolsões Brancos"),
    ("Cut Guide Shape", "Forma da Guia de Corte"),
    ("Print Labels", "Imprimir Nomes"),
    ("50mm Calibration Ruler", "Régua de Calibração 50mm"),
    ("Standee Height Ratio", "Proporção de Altura"),
    ("Base Tab Height", "Altura da Base"),
    ("Base Tab Color", "Cor da Base"),
    ("Download All ZIP", "Baixar Tudo ZIP"),
    ("Rename", "Renomear"),
    ("Rename Overlay", "Renomear Moldura"),
    ("New name:", "Novo nome:"),
    ("Move to Folder", "Mover para Pasta"),
    ("Move to...", "Mover para..."),
    ("Overwrite existing files", "Sobrescrever arquivos existentes"),
    ("Apply effect over GIF", "Aplicar efeito sobre o GIF"),
    ("Apply loop effect over GIF", "Aplicar efeito em loop sobre o GIF"),
    ("Lossy or lossless RGBA looping WebP for Foundry VTT, Roll20 & Alchemy", "WebP RGBA com ou sem perdas em loop para Foundry VTT, Roll20 e Alchemy"),
    ("Capture (Enter) | Esc", "Capturar (Enter) | Esc"),
    ("WebP Quality", "Qualidade WebP"),
    ("JPG Matte Background", "Fundo Matte JPG"),
    ("100% = Lossless", "100% = Sem Perdas"),
    ("Warning: JPG removes transparency!", "Aviso: JPG remove transparência!"),
    ("Export Swarm", "Exportar Enxame"),
    ("Warning: scaled down to fit paper (not 1:1)", "Aviso: reduzido para caber no papel (fora de 1:1)"),
    (
        "Foundry / FGU (Optimized: 280px • 16fps)",
        "Foundry / FGU (Otimizado: 280px • 16fps)",
    ),
    (
        "Smooth VP8 + Alpha WebM tuned for Foundry VTT canvas, Fantasy Grounds Unity & Roll20",
        "WebM VP8 + Alfa fluido otimizado para o canvas do Foundry VTT, Fantasy Grounds Unity e Roll20",
    ),
    (
        "Large file for VTT — try Foundry / FGU (Optimized) above",
        "Arquivo pesado para VTT — experimente Foundry / FGU (Otimizado) acima",
    ),
    (
        "VP8 + Alpha • Foundry VTT, Fantasy Grounds Unity & Roll20",
        "VP8 + Alfa • Foundry VTT, Fantasy Grounds Unity e Roll20",
    ),
    (
        "RGBA Animation • Foundry Portraits/Sheets, Alchemy & Web",
        "Animação RGBA • Retratos/Fichas no Foundry, Alchemy e Web",
    ),
    (
        "256-color Alpha • Universal, Discord & Roll20",
        "256 cores + Alfa • Universal, Discord e Roll20",
    ),
    (
        "Lossless RGBA • OBS, Discord & Web",
        "RGBA Sem Perdas • OBS, Discord e Web",
    ),
    ("Export WebM (VP8)...", "Exportar WebM (VP8)..."),
    ("Export APNG...", "Exportar APNG..."),

    // Expanded Animation Studio: Motion + VFX stacking, RPG Presets & Animated Media
    ("RPG Quick Presets", "Presets Rápidos de RPG"),
    ("Motion & VFX Layers", "Camadas (Movimento + VFX)"),
    ("Motion", "Movimento"),
    ("VFX Overlay", "Efeito VFX"),
    ("Static (None)", "Estático (Nenhum)"),
    ("Static", "Estático"),
    ("Spin Border", "Girar Borda"),
    ("Float", "Flutuar"),
    ("Organic Breathing", "Respiração Orgânica"),
    ("Breathing", "Respiração"),
    ("Heartbeat / Rage Pulse", "Batimento / Fúria"),
    ("Heartbeat", "Batimento"),
    ("Ethereal / Ghost Phase", "Espectral / Fantasma"),
    ("Ghost", "Fantasma"),
    ("Mirror Image Clones", "Imagem Espelhada"),
    ("Mirror Clones", "Espelhada"),
    ("Pulse Aura", "Aura Pulsante"),
    ("Shimmer", "Brilho"),
    ("Hue Cycle", "Arco-Íris"),
    ("Fire Ring / Flames", "Anel de Fogo / Chamas"),
    ("Fire Ring", "Anel de Fogo"),
    ("Floating Embers / Particles", "Brasas / Partículas"),
    ("Embers", "Brasas"),
    ("Lightning / Electric Arcs", "Arcos Elétricos / Raios"),
    ("Lightning", "Raios"),
    ("Frost Mist & Ice Crystals", "Névoa e Cristais de Gelo"),
    ("Frost", "Gelo"),
    ("Arcane Rune Circle", "Círculo Rúnico Arcano"),
    ("Arcane Runes", "Runas Arcanas"),
    ("Expanding Shockwave / Aura", "Onda de Choque / Aura"),
    ("Shockwave", "Onda Choque"),
    ("Hologram / Cyberpunk Glitch", "Holograma / Glitch"),
    ("Glitch", "Glitch"),
    ("Blazing Boss", "Chefe Flamejante"),
    ("Arcane Archmage", "Mago Arcano"),
    ("Storm Caller", "Tempestade"),
    ("Raging Barbarian", "Bárbaro em Fúria"),
    ("Frost Lich", "Lich Gélido"),
    ("Spectral Phantom", "Espectro Etéreo"),
    ("Paladin Aura", "Aura de Paladino"),
    ("Cyberpunk Glitch", "Glitch Cyberpunk"),
    ("Fire", "Fogo"),
    ("Arcane", "Arcano"),
    ("Poison", "Veneno"),
    ("Holy", "Sagrado"),
    ("Blood", "Sangue"),
    ("Void", "Vazio"),
    ("Apply Motion & VFX over imported media", "Aplicar Movimento e VFX sobre mídia importada"),
    (
        "Using imported animation timings. Enable the option above to layer Motion & VFX on top.",
        "Usando os tempos da animação importada. Ative a opção acima para combinar Movimento e VFX.",
    ),
    ("Animated Media & Sprite Sheets", "Mídia Animada e Sprite Sheets"),
    ("Animated Portrait (GIF / WebP / APNG)", "Retrato Animado (GIF / WebP / APNG)"),
    ("Animated Frame / Overlay", "Moldura / Borda Animada"),
    ("Load Animated Frame...", "Carregar Moldura..."),
    ("Use Static Frame", "Usar Moldura Estática"),
    ("Sprite Sheet Slicer", "Fatiador de Sprite Sheet"),
    ("Load Sprite Sheet...", "Carregar Sprite Sheet..."),
    ("Target", "Destino"),
    ("Overlay", "Moldura"),
    ("Cols", "Colunas"),
    ("Rows", "Linhas"),
    ("Slice & Apply", "Fatiar e Aplicar"),
    ("Load Animated...", "Carregar Animado..."),
    ("Animated Frame...", "Moldura Animada..."),
    ("Clear Animated", "Limpar Animado"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pt_br_locale_loads_without_jimage_and_translates_core_ui() {
        for code in ["pt_BR", "pt-BR", "pt"] {
            let i18n = I18n::load_for_locale(code, None);
            assert_eq!(i18n.locale(), "pt_BR");
            assert!(i18n.is_pt_br());
            assert_eq!(i18n.menu("menu.title.file"), "Arquivo");
            assert_eq!(i18n.t("Create"), "Criar");
            assert_eq!(i18n.t("Frames"), "Molduras");
            assert_eq!(i18n.t("Simple Mode"), "Modo Simples");
            assert_eq!(i18n.t("Switch to Pro Mode"), "Mudar para Modo Pro");
            assert_eq!(i18n.t("Apply loop effect over GIF"), "Aplicar efeito em loop sobre o GIF");
            assert_eq!(i18n.t("Move to..."), "Mover para...");
            assert_eq!(i18n.t("Rename Overlay"), "Renomear Moldura");
            assert_eq!(i18n.t("New name:"), "Novo nome:");
            assert_eq!(i18n.t("Capture (Enter) | Esc"), "Capturar (Enter) | Esc");
            assert_eq!(i18n.t("Download Token  (Ctrl+S)"), "Baixar Token  (Ctrl+S)");
            assert_eq!(i18n.t("Unmapped Exact Literal"), "Unmapped Exact Literal");
        }

        let en = I18n::load_for_locale("en", None);
        assert_eq!(en.locale(), "en");
        assert!(!en.is_pt_br());
        assert_eq!(en.menu("menu.title.file"), "File");
        assert_eq!(en.t("Create"), "Create");
        assert_eq!(en.t("Frames"), "Frames");
    }

    #[test]
    fn no_duplicate_keys_and_new_pt_br_keys() {
        use std::collections::HashSet;

        let mut seen_pt = HashSet::new();
        let mut dups_pt = Vec::new();
        for &(k, _) in DEFAULT_PT_BR_STRINGS {
            if !seen_pt.insert(k) {
                dups_pt.push(k);
            }
        }
        assert!(dups_pt.is_empty(), "Duplicate PT-BR i18n keys: {dups_pt:?}");

        let mut seen_en = HashSet::new();
        let mut dups_en = Vec::new();
        for &(k, _) in DEFAULT_EN_STRINGS {
            if !seen_en.insert(k) {
                dups_en.push(k);
            }
        }
        assert!(dups_en.is_empty(), "Duplicate EN i18n keys: {dups_en:?}");

        let pt = I18n::load_for_locale("pt_BR", None);
        for key in [
            "WebP Quality",
            "JPG Matte Background",
            "100% = Lossless",
            "Download All ZIP",
            "Overwrite existing files",
            "Rename",
            "Move to Folder",
            "Export WebM (VP8)...",
            "Export APNG...",
            "Foundry / FGU (Optimized: 280px • 16fps)",
            "VP8 + Alpha • Foundry VTT, Fantasy Grounds Unity & Roll20",
            "RPG Quick Presets",
            "Motion & VFX Layers",
            "Blazing Boss",
            "Fire Ring / Flames",
            "Lightning / Electric Arcs",
            "Arcane Rune Circle",
            "Sprite Sheet Slicer",
        ] {
            let tr = pt.t(key);
            assert_ne!(tr, key, "Missing PT-BR translation for '{key}'");
        }
    }
}
