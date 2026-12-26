# TokenTool v1.0.1 — Native & WebAssembly VTT Token Studio

A fast, pure-Rust **Desktop (Windows x64 + CLI)** and **Browser WebAssembly** reconstruction and modernization of **RPTools TokenTool**, shipping out of the box with **24 original royalty-free procedural frames**, full English & Portuguese (`pt_BR`) localization, and full compatibility with existing `~/.tokentool-rptools/overlays/` libraries (`.psd`, `.png`, `.webp`, and `.jpg`).

## Key Features

### Classic TokenTool Core (Bug-Fixed)
- **Full PSD & Raster Overlay Engine**: Native 8-bit RGB PSD decoder & writer (`tokentool-core`), magenta chroma-keying, `Normal` / `Send to Back` compositing, clip masking, portrait `Glow` & `GaussianBlur`, and inclusive `auto_crop`.
- **Native Desktop Workflow**: Zero-flicker single-context `egui` GUI (Windows-safe across Intel/AMD/NVIDIA OpenGL drivers), HiDPI multi-monitor native Win32 region screen capture (`Ctrl+R`), native OLE drag-out, atomic `CF_HDROP` + `CF_DIB` clipboard copy (`Ctrl+C`) & paste (`Ctrl+V`), and localized UI strings.
- **Built-in PDF Artwork Extractor**: Recursive XObject/Form/Annotation artwork extraction with `SMask` alpha and MD5 deduplication (`lopdf`), optional vector/text page rendering (`pdfium.dll`), plus one-click **Send to Batch**.
- **All VTT Output Formats**: Pure-Rust `zenwebp` **Lossy + Lossless** & Animated WebP (with alpha channel and quality slider, `100% = Lossless`), PNG, JPG (with quality slider & configurable matte color), Static & Animated GIF, TIFF, plus revived MapTool **`.rptok`** content-addressed archives.

### Modern VTT Enhancements (Phases 1 & 2)
- **Border Color Tint, Faction Swatches & Inner Ring Shadow**: Live HSL hue/saturation/lightness adjustment, RGBA faction tint overlay (`Enemy`, `Ally`, `NPC`, `Boss`, `Gold`, `Arcane`, `Poison`), and recessed inner-bevel ring shadow on any `.psd` or `.png` frame without duplicating assets.
- **Pop-Out ("3D Frame Break") Brush & Polygon Lasso**: Paint (`Pop-Out` / `Clip`) or trace polygonal shapes (`Lasso`) for weapons, horns, capes, or heads to break cleanly outside the ring and render in front of the overlay, with automatic headroom expansion on export.
- **Built-in Background Removal & Masking**: 1-click **Auto-BG** corner flood-fill removal, **Magic Wand** (contiguous or global with tolerance & feather), **Erase / Restore** feathered brushes, and edge halo decontamination.
- **Portrait Tone Grading, Outer Drop Shadow & Quick Transforms**: Non-destructive Brightness, Contrast, Saturation, Hue Shift, Grayscale, Invert, Color Tint, Outer Drop Shadow, `Fit` / `Fill` / `1:1`, Flip H/V, and ±90° rotation.
- **Multi-Level Undo / Redo**: Full `Ctrl+Z` / `Ctrl+Y` / `Ctrl+Shift+Z` history across transforms, masks, effects, tints, badges, and overlay switches.
- **On-Token Number/Letter Badges & Swarm Variant Exporter**: Crisp anti-aliased corner badges (`1`, `A`, `★`) with custom font/outline/drop-shadow, plus 1-click **Export Swarm** (`1..N` or `A..Z` with optional automatic faction tint cycling).
- **Batch Token Factory (GUI & CLI)**: Parallel `rayon`-accelerated batch studio (`Ctrl+Shift+B`) accepting folders, multi-file picks, drag-and-drop, or PDF extractions with live contact-sheet previews, per-item `Fit`/`Fill`/`Head`/Rename, `Smart Frame All`, and Folder or `.zip` export.
- **VTT Grid-Size Presets & Battle-Map Scale Preview**: 1-click `1×1` through `6×6` presets at `70` (Roll20), `100` (Foundry), `140` (HiDPI), or `256 px/grid`, live life-size preview over Dungeon Stone / Grass / Parchment map tiles, and live estimated export KB readout.
- **Foundry VTT Dynamic Token Ring Exporter**: 1-click subject-texture PNG/WebP export scaled cleanly to Foundry's ~80% subject circle (`File -> Export Foundry Dynamic Ring...` or `--foundry-ring`).
- **Instant Overlay Search, Favorites & Style Presets (`.ttstyle`)**: Live filename/category filtering, persistent `★` favorites, and reusable `.ttstyle` recipes saving border, tint, inner shadow, effects, badge, and export settings.

### Tabletop, Creation, AI & Animation Studios (Phases 3 & 4)
- **Printable Tabletop Token Sheets & Folded Paper Standees (`Ctrl+Shift+P`)**: Export crisp **300 DPI** multi-page A4 or US Letter PDFs directly via `lopdf` — supports flat cut-out tokens (`1"` Medium, `2"` Large, `3"` Huge, `4"` Gargantuan, or custom `mm`, with bleed & vector cut circles) and **Folded Paper Standees** (upright front + 1:1 vertically mirrored back or dark silhouette back + dashed fold creases + base tabs) with a live page-layout preview.
- **Procedural Vector Frame Studio (`Ctrl+Shift+F`)**: Author custom anti-aliased SDF frames (Circle, Rounded Square, Hexagon, Octagon, Diamond, Heater Shield) with Solid, Linear/Radial Gradient, Metallic Bevel, and Neon Glow styles, double rings, strokes, and drop shadows — apply immediately or save as real 2-layer TokenTool-compatible **`.psd`** overlays into `Custom/`.
- **Smart AI Background Cutout (`AI Cutout`)**: Built-in zero-download perceptual foreground segmentation (border-vs-core Lab k-means + bilateral edge-preserving MRF relaxation), plus optional neural ONNX segmentation:
  - **Desktop**: Persistent isolated Python `onnxruntime` worker (`-I -E`, 60s timeout) with mandatory SHA-256 verification and cached model validation (`u2netp.onnx`, `isnet-general-use.onnx`, or `rmbg-1.4-quant.onnx` from a pinned Hugging Face commit).
  - **Browser (WebAssembly)**: Dedicated Web Worker (`ai_worker.js`) preferring local `./models/ort/` with jsDelivr fallback (both **SHA-384** verified), streaming bounded model downloads with mandatory **SHA-256** verification, and WebGPU → WASM fallback.
  - **Model License Notice**: `RMBG-1.4` (`briaai/RMBG-1.4`) is provided for **personal / non-commercial use** only.
- **Smart Face / Head Auto-Framing (`Smart Frame`)**: Multi-cue subject & upper-head localization that automatically zooms and centers full-body RPG art on the character's head & shoulders — available on the canvas toolbar (`Head` / `Bust` / `Full`), inside Batch Factory (`Smart Frame All`), and on the CLI (`--smart-frame`).
- **Animated Token Studio (`Ctrl+Shift+A`)**: Real-time preview & `rayon`-parallel export to standards-compliant **Animated WebP** (`VP8X`/`ANIM`/`ANMF`/`VP8L`) and **Animated GIF** with 5 built-in seamless loop effects (`Spin Border / Gear`, `Pulsing Arcane Aura`, `Metallic Shimmer Sweep`, `Floating / Hover Idle`, `Rainbow / Hue Cycle Ring`) plus animated `.gif` portrait compositing.

## Workspace Layout

| Crate | Purpose |
|---|---|
| `crates/tokentool-core` | Pure-Rust PSD/raster overlay decoder & writer, Procedural Frame Studio, magenta chroma-keyer, compositor (Normal/Base, Pop-Out, HSL tinting, inner/outer shadows, portrait tone grading), background removal & Smart AI Cutout (`bg_remove`, `ai_bg`), Smart Head Auto-Framing (`auto_frame`), Animated Token engine + Animated WebP/GIF encoders (`animate`), badge renderer (`badge`), parallel Swarm & Batch engine (`batch`), `.ttstyle` presets, Foundry Dynamic Ring exporter, and WebP/PNG/JPG/GIF/TIFF/MapTool `.rptok` encoders. |
| `crates/tokentool-assets` | Native JDK 16 JImage (`runtime/lib/modules`) extractor for default overlays and 6 locale `.properties` bundles, plus procedural demo fallbacks. |
| `crates/tokentool-pdf` | Hybrid PDF engine: runtime `pdfium.dll` page rendering via `pdfium-render`, pure-Rust `lopdf` recursive XObject/Form/Annotation image extraction (`DCTDecode`, `FlateDecode`, `SMask` alpha) with MD5 deduplication, AND 300 DPI Printable Token Sheet & Folded Paper Standee PDF generation (`print_sheet`). |
| `crates/tokentool-platform` | Native Win32 OLE/COM drag-out (`IDataObject` / `IDropSource` / `DoDragDrop`), atomic clipboard copy (`CF_HDROP` + `CF_DIB`) and paste (file/image/URL), native file dialogs (`rfd`), native-tls model download (`ureq`), and HiDPI multi-monitor native Win32 layered region screen capture (`BitBlt` / `GetDIBits`). |
| `crates/tokentool-app` | Single-context `egui` / `eframe` GUI (main editor, Manage Overlays, PDF Viewer, Batch Token Factory, Procedural Frame Studio, Print Sheet Studio, Animated Token Studio, Battle-Map Scale Preview) + headless `render`, `batch`, `print`, and `animate` CLIs. |

## Building, Testing, and Running (Windows)

Use the included PowerShell wrapper [`build.ps1`](build.ps1), which automatically configures Rust's bundled LLVM linker (`gcc-ld/ld.lld.exe`) and `llvm-ar.exe` (as `dlltool.exe`) with zero external MinGW/MSVC requirements:

```powershell
# Run all workspace unit & integration tests
.\build.ps1 test --workspace

# Build optimized release binary -> target\release\tokentool.exe (with embedded PE icon & manifest)
.\build.ps1 build --release --bin tokentool

# Launch Native Desktop GUI
.\target\release\tokentool.exe

# Build or serve the 100% local Browser WebAssembly edition -> dist-web\
.\build_web.ps1 check
.\build_web.ps1 build
.\build_web.ps1 serve-dist -Open   # or double-click Launch_TokenTool_Web.bat

# Package official portable Desktop & Web ZIP archives + SHA256SUMS.txt -> release\
.\package_release.ps1
```

### Deploying to Cloudflare Pages (GitHub Actions)
This repository includes [`.github/workflows/deploy-cloudflare-pages.yml`](.github/workflows/deploy-cloudflare-pages.yml) to compile the optimized WebAssembly bundle with Trunk and deploy `dist-web/` (with `_headers` caching & security rules) directly to **Cloudflare Pages** on every push to `main`:
1. Create a Cloudflare Pages project (Direct Upload) named `tokentool` (or any custom name).
2. In GitHub **Settings → Secrets and variables → Actions**, add:
   - Secret **`CLOUDFLARE_API_TOKEN`** (API token with *Account → Cloudflare Pages: Edit* permission)
   - Secret **`CLOUDFLARE_ACCOUNT_ID`** (your Cloudflare Account ID)
   - *(Optional)* Variable **`CLOUDFLARE_PAGES_PROJECT`** (defaults to `tokentool`)
3. Trigger a run via **Actions → Deploy WebAssembly to Cloudflare Pages → Run workflow** (or push to `main`).

Tag pushes (`v*`) also trigger [`.github/workflows/release.yml`](.github/workflows/release.yml) to run tests and publish Windows x64 + Web ZIP bundles to GitHub Releases automatically.

### Headless CLI Examples

```powershell
# Headless CLI single-token rendering (faction tint, inner shadow, badge, smart AI cutout & framing)
.\target\release\tokentool.exe render `
  --overlay "$env:USERPROFILE\.tokentool-rptools\overlays\Round\Gears\Gear, Chrome.psd" `
  --portrait path\to\hero.png `
  --tint 220,45,45,180 `
  --inner-shadow 0.55 `
  --badge 1 `
  --smart-bg `
  --smart-frame `
  --out hero_token.webp `
  --size 256

# Headless CLI parallel batch rendering (to folder or .zip, with smart head auto-framing)
.\target\release\tokentool.exe batch `
  --input path\to\portraits_folder `
  --overlay "$env:USERPROFILE\.tokentool-rptools\overlays\Round\Gears\Gear, Chrome.psd" `
  --size 256 `
  --format webp `
  --smart-frame `
  --out encounter_tokens.zip

# Headless CLI 300 DPI printable token sheet or folded paper standee PDF
.\target\release\tokentool.exe print `
  --input path\to\tokens_folder `
  --mode standees `
  --paper a4 `
  --size-mm 25.4 `
  --copies 2 `
  --silhouette-back `
  --out encounter_standees.pdf

# Headless CLI animated WebP or GIF token
.\target\release\tokentool.exe animate `
  --portrait path\to\hero.png `
  --overlay "$env:USERPROFILE\.tokentool-rptools\overlays\Round\Gears\Gear, Chrome.psd" `
  --effect spin `
  --frames 24 `
  --fps 16 `
  --size 256 `
  --out spinning_hero.webp
```

### CLI Flags
- **`tokentool --help` / `--version`**: Global usage summary and version (`tokentool 1.0.1`); every subcommand also supports `--help`.
- **`tokentool render`**: `--portrait`, `--background`, `--overlay`, `--out` (`.webp`, `.png`, `.jpg`, `.gif`, `.tif`, or `.rptok`), `--size <px>`, `--scale <f64>`, `--tint <r,g,b,a>`, `--inner-shadow <0..1>`, `--badge <text>`, `--grayscale`, `--flip-x`, `--auto-bg`, `--smart-bg`, `--smart-frame`, `--foundry-ring`, `--base` (Send to Back), `--unclipped`.
- **`tokentool batch`**: `--input <dir>`, `--overlay <file>`, `--out <dir|file.zip>`, `--size <px>`, `--format <webp|png|jpg|gif|tif>`, `--tint <r,g,b,a>`, `--fit`, `--smart-frame`.
- **`tokentool print`**: `--input <file|dir>`, `--out <sheet.pdf>`, `--mode <tokens|standees>`, `--paper <a4|letter>`, `--landscape`, `--size-mm <f32>`, `--copies <n>`, `--silhouette-back`, `--color-back`, `--no-guides`.
- **`tokentool animate`**: `--portrait <file>`, `--overlay <file>`, `--out <file.webp|file.gif>`, `--effect <spin|pulse|shimmer|float|hue>`, `--frames <n>`, `--fps <n>`, `--size <px>`, `--color <r,g,b,a>`, `--smart-frame`.
- **`tokentool thumb`**: `--in <overlay>` `--out <thumb.png>` `[--size 100]` — renders crisp thumbnails for `.psd`/`.webp`/`.png` overlays (used by `pack_web_overlays.ps1`).

## Optional Add-Ons

- **PDFium Vector/Text Page Rendering**: Embedded artwork extraction (`lopdf`) and printable PDF export work out of the box with zero DLLs. To enable full vector/text page rendering inside the PDF Viewer window, place a matching x64 `pdfium.dll` next to `tokentool.exe` (from [pdfium-binaries](https://github.com/bblanchon/pdfium-binaries/releases)).
- **Local Neural ONNX Background Removal**: Built-in Smart Cutout works offline with zero downloads. On Desktop, click **Get U2NetP ONNX** (or **RMBG-1.4 HD**, *personal / non-commercial use*) in Portrait Options (saves into `~/.tokentool-rptools/ai/` and runs in a persistent isolated Python `onnxruntime` worker with SHA-256 verification). In the Browser edition, inference runs inside a dedicated `ai_worker.js` Web Worker using SHA-384 verified ONNX Runtime Web and SHA-256 verified model weights.

## Bugs Fixed Compared to Java TokenTool v2.2.1

1. **`auto_crop` 1 px truncation**: Computes inclusive bounds `max - min + 1` instead of dropping the right-most column and bottom-most row.
2. **Magenta chroma-key threshold**: Evaluates tolerance in integer `[0..255]` channel space instead of comparing `1` against normalized `[0.0..1.0]` floats.
3. **Oversized/empty PSD layers**: Native 8-bit RGB PSD decoder strictly clips layers to canvas bounds (fixing `Chain Link, Blue.psd` 131x131 on 128x128, `Leaves, Large.psd` y=1..576 on 575x575, and `Blank.psd` 0x0 empty mask).
4. **HiDPI multi-monitor screen capture**: Native Win32 layered translucent capture window converts desktop coordinates directly in physical pixels for GDI `BitBlt`.
5. **Dropped overlay filename collision**: Generates unique non-clobbering filenames (`dropped_overlay_1.png`, etc.) instead of overwriting `draggedImage.png`.
6. **Persistent disk thumbnail cache**: Caches resized 100px thumbnails keyed by path + size + mtime under `~/.tokentool-rptools/cache/thumbs/`.
7. **Thread-safe PDF extraction**: Uses `AtomicBool` cancellation and deduplicates raw streams by MD5 across pages.
8. **Revived MapTool `.rptok` export**: Content-addressed ZIP archive (`content.xml`, `properties.xml`, `thumbnail`, deduplicated `assets/<md5>.png`).
