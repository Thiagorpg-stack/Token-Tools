<p align="center">
  <img src="crates/tokentool-app/assets/brand/logo.svg" width="76" alt="TokenTool Logo" />
</p>

<h1 align="center">TokenTool</h1>

<p align="center">
  <strong>Fast, 100% local RPG &amp; Virtual Tabletop Token Studio for Windows x64 and WebAssembly.</strong>
</p>

---

## Purpose

**TokenTool** turns character artwork, screenshots, and RPG book PDFs into game-ready static and animated tokens for Virtual Tabletops (**Foundry VTT**, **Fantasy Grounds Unity**, **Roll20**, **Owlbear Rodeo**, **MapTool**) and **300 DPI printable miniature sheets** for physical tables.

Rebuilt from the ground up in pure Rust as a modern successor to RPTools TokenTool, it runs **100% offline and locally**—both as a portable **Windows x64 Desktop + CLI** executable and inside **any modern browser via WebAssembly**—with no Java runtime, no installer, and zero artwork uploaded to external servers.

<details>
<summary><strong>🇧🇷 Português (Brasil) — Finalidade e Como Usar</strong></summary>

### Finalidade
O **TokenTool** transforma ilustrações, capturas de tela e artes de PDFs de RPG em tokens estáticos e animados prontos para mesas virtuais (**Foundry VTT**, **Fantasy Grounds Unity**, **Roll20**, **Owlbear Rodeo**, **MapTool**) e **folhas de impressão em 300 DPI** (tokens planos e miniaturas dobráveis de papel) para mesas presenciais. Roda **100% local e offline** no **Windows x64 (GUI + CLI)** ou **direto no navegador (WebAssembly)**, sem Java, sem instalador e com interface completa em **Português (Brasil)** (*Help → Language*).

### Instalação Rápida
Baixe a versão mais recente em [**Releases**](https://github.com/Thiagorpg-stack/Token-Tools/releases/latest):
- **Windows Desktop (`TokenTool-v*-windows-x64.zip`):** extraia e abra `tokentool.exe`.
- **Navegador (`TokenTool-v*-web.zip`):** execute `Launch_TokenTool_Web.bat` para abrir localmente em `http://127.0.0.1:8080`, ou hospede os arquivos estáticos no Cloudflare Pages / GitHub Pages.

### Como Usar (4 Passos)
1. **Importe a arte:** arraste uma imagem para a janela, cole (`Ctrl+V`), capture uma região da tela (`Ctrl+R`) ou extraia imagens de um PDF na aba **Lote & PDF** (`Ctrl+Shift+B`).
2. **Escolha e personalize a moldura:** selecione uma das **24 molduras procedurais inclusas** (ou suas molduras `.psd`/`.png`/`.webp` em `~/.tokentool-rptools/overlays/`), use **Smart Frame** (`Head` / `Bust` / `Full`) para centralizar o rosto automaticamente e ajuste cor da borda, sombra interna e badges (`1`, `A`, `★`).
3. **Recorte de fundo, Pop-Out 3D e Animações *(opcional)*:** remova o fundo com **Smart Cutout**, **Auto-BG**, **Varinha Mágica** ou **IA ONNX local**, pinte áreas de **Pop-Out** ou abra o **Estúdio de Animação (`Ctrl+Shift+A`)** para aplicar **8 presets de RPG** (*Chefe Flamejante*, *Mago Arcano*, *Tempestade*, *Bárbaro em Fúria*, *Lich Gélido*, *Espectro Etéreo*, *Aura de Paladino*, *Glitch Cyberpunk*), empilhar camadas de **Movimento + VFX** ou importar retratos/molduras animadas (`.webp`/`.png`/`.gif`) e **Sprite Sheets**.
4. **Exporte:** arraste o token pronto direto para o VTT/pasta, copie (`Ctrl+C`) ou salve em **WebM (VP8 + Alfa — nativo para Foundry VTT, Fantasy Grounds Unity e Roll20)**, **WebP** (com/sem perdas ou animado), **PNG / APNG**, **GIF**, **JPG**, **Foundry Dynamic Ring**, **`.rptok`**, **Swarm** (`1..N`) ou **PDF 300 DPI** (`Ctrl+Shift+P`).

</details>

---

## Quick Start

Download the latest archive from [**GitHub Releases**](https://github.com/Thiagorpg-stack/Token-Tools/releases/latest):

| Edition | Package | How to Run |
| :--- | :--- | :--- |
| **Windows x64 (GUI + CLI)** | `TokenTool-v*-windows-x64.zip` | Unzip anywhere and run `tokentool.exe`. Settings and custom frames live in `%USERPROFILE%\.tokentool-rptools\`. |
| **Browser (WebAssembly)** | `TokenTool-v*-web.zip` | Double-click `Launch_TokenTool_Web.bat` to run locally at `http://127.0.0.1:8080`, or host the static files on any web server. |

Out of the box, TokenTool includes **24 royalty-free procedural frames**, full **English & Português (Brasil)** localization (*Help → Language*), and drop-in compatibility with existing TokenTool `.psd`, `.png`, `.webp`, and `.jpg` overlay collections.

---

## How to Use

### Basic Token Workflow
1. **Load Artwork:** Drag and drop an image onto the canvas, paste from the clipboard (`Ctrl+V`), capture a screen region (`Ctrl+R` on Desktop), or extract illustrations directly from an RPG PDF.
2. **Frame & Position:** Select a frame from the library, pan/zoom on the canvas (or click **Smart Frame**: `Head` / `Bust` / `Full`), and customize border HSL tint, faction color swatches, inner bevel shadow, tone grading, or numbered badges.
3. **Cutout & 3D Pop-Out *(Optional)*:** Use **Smart Cutout**, **Auto-BG**, **Magic Wand**, or **Local ONNX AI** to remove backgrounds, then brush or lasso **Pop-Out** regions so weapons, horns, or capes break cleanly in front of the ring.
4. **Preview & Export:** Check VTT battlemap scale (`1×1` to `6×6` grid presets), then drag the token directly out of the preview (Desktop), copy (`Ctrl+C`), or export to your target format:
   - **Standard & VTT Formats:** WebM (VP8 + Alpha for Foundry VTT, Fantasy Grounds Unity & Roll20), WebP (lossy, lossless, and animated with alpha), PNG / APNG, JPG (custom matte), GIF, TIFF, **Foundry VTT Dynamic Ring** subject textures, and **MapTool `.rptok`**.
   - **Swarm Variants:** One-click numbered (`1..N`) or lettered (`A..Z`) encounter packs with optional faction color cycling.

### Integrated Workspaces

| Workspace | Shortcut | Purpose |
| :--- | :--- | :--- |
| **Create** | — | Main token canvas, frame library, border tinting, badges, VTT grid preview, and `.ttproj` / `.ttstyle` presets. |
| **Cutout & FX** | — | Background removal (Smart Cutout, Auto-BG, Magic Wand, ONNX AI), 3D Pop-Out masking, and portrait color grading. |
| **Frames** | `Ctrl+Shift+F` | Browse/manage overlay folders or design custom vector frames in **Procedural Frame Studio** (saves real 2-layer `.psd` frames). |
| **Batch & PDF** | `Ctrl+Shift+B` | Extract embedded artwork from PDFs and batch-convert entire folders of portraits into a directory or `.zip`. |
| **Print** | `Ctrl+Shift+P` | Generate **300 DPI** A4, A3, or US Letter PDFs for flat cut-out tokens and **folded paper standees** with cut/fold guides. |
| **Animate** | `Ctrl+Shift+A` | Render seamless looping **WebM (VP8 + Alpha)**, **Animated WebP**, **GIF**, and **APNG** tokens with **stackable Motion + VFX layers** (*Spin*, *Float*, *Breathing*, *Heartbeat/Rage*, *Ghost*, *Mirror Clones* × *Pulse Aura*, *Shimmer*, *Hue Cycle*, *Fire Ring*, *Embers/Snow*, *Lightning*, *Frost*, *Arcane Runes*, *Shockwave*, *Glitch*), **8 1-click RPG presets**, and animated **GIF / WebP / APNG / Sprite Sheet** portraits & animated overlays. |

### Animated Token Export Formats (100% Pure Rust — No FFmpeg Required)

| Format | Codec / Alpha | Best Used For |
| :--- | :--- | :--- |
| **WebM (`.webm`)** *(default)* | VP8 + Alpha (`AlphaMode=1`) | **Foundry VTT** (map canvas tokens), **Fantasy Grounds Unity** (requires VP8), **Roll20** |
| **Animated WebP (`.webp`)** | Lossy or Lossless RGBA | **Foundry VTT** character sheets/portraits, **Alchemy VTT**, web |
| **Animated GIF (`.gif`)** | 256-color transparent | Universal compatibility, Discord, Roll20 |
| **APNG (`.png`)** | Lossless 32-bit RGBA | OBS overlays, Discord, high-fidelity web graphics |

---

## Command-Line Interface (CLI)

The Windows executable doubles as a fast headless CLI for scripts and pipelines (`tokentool --help` or `tokentool <command> --help` for full options):

```powershell
# Single token with faction tint, inner shadow, badge, smart cutout & head auto-framing
tokentool render --portrait hero.png --overlay frame.psd --tint 220,45,45,180 `
  --inner-shadow 0.55 --badge 1 --smart-bg --smart-frame --size 256 --out hero.webp

# Parallel batch conversion (folder -> folder or .zip)
tokentool batch --input portraits\ --overlay frame.psd --size 256 --format webp `
  --smart-frame --out encounter_tokens.zip

# 300 DPI printable token sheet or folded paper standees PDF
tokentool print --input tokens\ --mode standees --paper a4 --size-mm 25.4 `
  --copies 2 --silhouette-back --out standees.pdf

# Animated looping WebM (VP8 + Alpha), WebP, GIF, or APNG token (presets, stacked Motion + VFX, or animated media)
tokentool animate --portrait hero.png --overlay frame.psd --preset blazing-boss `
  --frames 16 --fps 16 --size 280 --out hero_boss.webm
tokentool animate --portrait hero.png --overlay frame.psd --motion breathing `
  --vfx lightning --frames 16 --fps 16 --size 280 --out hero_storm.webm
tokentool animate --portrait hero.png --animated-overlay fire_border.webp `
  --size 280 --out hero_anim_frame.webm
tokentool animate --sprite-sheet hero_walk.png --sprite-grid 4x2 --overlay frame.psd `
  --fps 12 --size 280 --out hero_walk.webm
```

---

## Optional Add-Ons

- **PDFium Full-Page Rendering (Desktop):** Embedded PDF image extraction and printable PDF export work out of the box with zero extra files. To also render full vector/text PDF pages inside the PDF Viewer, place an x64 `pdfium.dll` (from [pdfium-binaries](https://github.com/bblanchon/pdfium-binaries/releases)) next to `tokentool.exe`.
- **Neural ONNX Background Removal:** Offline Smart Cutout works immediately without downloads. For neural segmentation (`U2NetP`, `IS-Net`, or `RMBG-1.4` — *note: `RMBG-1.4` is licensed for personal/non-commercial use*), download the SHA-256 verified weights inside *Cutout & FX*. Desktop uses an isolated local Python `onnxruntime` worker; Browser runs inside a dedicated WebGPU/WASM Web Worker.

---

## Building from Source

The included PowerShell scripts use Rust's bundled LLVM linker—no external MSVC or MinGW installation is required on Windows:

```powershell
# Run unit & integration tests
.\build.ps1 test --workspace

# Build native Windows x64 release binary -> target\release\tokentool.exe
.\build.ps1 build --release --bin tokentool

# Build or serve the WebAssembly edition -> dist-web\
.\build_web.ps1 build
.\build_web.ps1 serve-dist -Open

# Package portable Windows & Web release ZIPs + SHA256SUMS.txt -> release\
.\package_release.ps1
```

Static web builds in `dist-web/` use relative `./` paths and include security/caching `_headers`, ready for direct upload or automated deployment via [`.github/workflows/deploy-cloudflare-pages.yml`](.github/workflows/deploy-cloudflare-pages.yml).

### Architecture

| Crate | Role |
| :--- | :--- |
| `tokentool-core` | PSD/raster overlays, procedural frames, compositor, Pop-Out & AI cutout, auto-framing, batch/animation engines, and VTT encoders (`.webm`, `.webp`, `.png`/APNG, `.jpg`, `.gif`, `.tif`, `.rptok`). |
| `tokentool-pdf` | Bounded PDF artwork extractor (`SMask` alpha + deduplication), optional `pdfium` page preview, and 300 DPI printable sheet/standee generator. |
| `tokentool-platform` | Win32 drag-and-drop, alpha-preserving clipboard, HiDPI screen region capture, verified downloads, and Browser IndexedDB / Web Worker bridges. |
| `tokentool-assets` | Built-in procedural frame packs, English & `pt_BR` localization bundles, and legacy TokenTool JImage asset discovery. |
| `tokentool-app` | Single-context `egui` / `eframe` desktop & WebAssembly studio plus headless CLI subcommands. |

---

## License

Released under the [MIT License](LICENSE). UI workflow icons adapted from Adobe Spectrum CSS Workflow Icons ([Apache-2.0](crates/tokentool-app/assets/icons/LICENSE-SPECTRUM-ICONS.txt)).
