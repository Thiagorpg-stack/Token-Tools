# TokenTool (Rust Reconstruction & Modernization)

A pure-Rust desktop & CLI reconstruction and modernization of **RPTools TokenTool v2.2.1**, preserving full compatibility with existing `~/.tokentool-rptools/overlays/` libraries (all 183+ shipped `.psd`, `.png`, and `.jpg` overlays) while fixing every reverse-engineered quirk and adding modern VTT token authoring features.

## Key Features

### Classic TokenTool Core (Bug-Fixed)
- **Full PSD & Raster Overlay Engine**: Native 8-bit RGB PSD decoder (`tokentool-core`), magenta chroma-keying, `Normal` / `Send to Back` compositing, clip masking, portrait `Glow` & `GaussianBlur`, and inclusive `auto_crop`.
- **Native Desktop Workflow**: Zero-flicker single-context `egui` GUI (Windows-safe across Intel/AMD/NVIDIA OpenGL drivers), HiDPI multi-monitor native Win32 region screen capture (`Ctrl+R`), native OLE drag-out, atomic `CF_HDROP` + `CF_DIB` clipboard copy (`Ctrl+C`) & paste (`Ctrl+V`), and localized UI strings.
- **Built-in PDF Artwork Extractor**: Recursive XObject/Form/Annotation artwork extraction with `SMask` alpha and MD5 deduplication (`lopdf`), optional vector/text page rendering (`pdfium.dll`), plus one-click **Send to Batch**.
- **All VTT Output Formats**: Lossless WebP, PNG, JPG (with quality slider), GIF, TIFF, plus revived MapTool **`.rptok`** content-addressed archives.

### Modern VTT Enhancements
- **Border Color Tint, Faction Swatches & Inner Ring Shadow**: Live HSL hue/saturation/lightness adjustment, RGBA faction tint overlay (`Enemy`, `Ally`, `NPC`, `Boss`, `Gold`, `Arcane`, `Poison`), and recessed inner-bevel ring shadow on any `.psd` or `.png` frame without duplicating assets.
- **Pop-Out ("3D Frame Break") Brush & Polygon Lasso**: Paint (`Pop-Out` / `Clip`) or trace polygonal shapes (`Lasso`) for weapons, horns, capes, or heads to break cleanly outside the ring and render in front of the overlay, with automatic headroom expansion on export.
- **Built-in Background Removal & Masking**: 1-click **Auto-BG** corner flood-fill removal, **Magic Wand** (contiguous or global with tolerance & feather), **Erase / Restore** feathered brushes, and edge halo decontamination.
- **Portrait Tone Grading, Outer Drop Shadow & Quick Transforms**: Non-destructive Brightness, Contrast, Saturation, Hue Shift, Grayscale, Invert, Color Tint, Outer Drop Shadow, `Fit` / `Fill` / `1:1`, Flip H/V, and ±90° rotation.
- **Multi-Level Undo / Redo**: Full `Ctrl+Z` / `Ctrl+Y` / `Ctrl+Shift+Z` history across transforms, masks, effects, tints, badges, and overlay switches.
- **On-Token Number/Letter Badges & Swarm Variant Exporter**: Crisp anti-aliased corner badges (`1`, `A`, `★`) with custom font/outline/drop-shadow, plus 1-click **Export Swarm** (`1..N` or `A..Z` with optional automatic faction tint cycling).
- **Batch Token Factory (GUI & CLI)**: Parallel `rayon`-accelerated batch studio (`Ctrl+Shift+B`) accepting folders, multi-file picks, drag-and-drop, or PDF extractions with live contact-sheet previews, per-item `Fit`/`Fill`/Rename, and Folder or `.zip` export.
- **VTT Grid-Size Presets & Battle-Map Scale Preview**: 1-click `1×1` through `6×6` presets at `70` (Roll20), `100` (Foundry), `140` (HiDPI), or `256 px/grid`, live life-size preview over Dungeon Stone / Grass / Parchment map tiles, and live estimated export KB readout.
- **Foundry VTT Dynamic Token Ring Exporter**: 1-click subject-texture PNG/WebP export scaled cleanly to Foundry's ~80% subject circle (`File -> Export Foundry Dynamic Ring...` or `--foundry-ring`).
- **Instant Overlay Search, Favorites & Style Presets (`.ttstyle`)**: Live filename/category filtering, persistent `★` favorites, and reusable `.ttstyle` recipes saving border, tint, inner shadow, effects, badge, and export settings.

## Workspace Layout

| Crate | Purpose |
|---|---|
| `crates/tokentool-core` | Pure-Rust PSD/raster overlay decoder, magenta chroma-keyer, compositor (Normal/Base, Pop-Out frame break, HSL tinting, inner/outer shadows, portrait tone grading), background removal & masking (`bg_remove`), badge renderer (`badge`), parallel Swarm & Batch engine (`batch`), `.ttstyle` presets, Foundry Dynamic Ring exporter, and WebP/PNG/JPG/GIF/TIFF/MapTool `.rptok` encoders. |
| `crates/tokentool-assets` | Native JDK 16 JImage (`runtime/lib/modules`) extractor for default overlays and 6 locale `.properties` bundles, plus procedural demo fallbacks. |
| `crates/tokentool-pdf` | Hybrid PDF engine: runtime `pdfium.dll` page rendering via `pdfium-render` + pure-Rust `lopdf` recursive XObject/Form/Annotation image extraction (`DCTDecode`, `FlateDecode`, `SMask` alpha), cross-page MD5 deduplication, and fallback artwork sheet rendering. |
| `crates/tokentool-platform` | Native Win32 OLE/COM drag-out (`IDataObject` / `IDropSource` / `DoDragDrop`), atomic clipboard copy (`CF_HDROP` + `CF_DIB`) and paste (file/image/URL), native file dialogs (`rfd`), and HiDPI multi-monitor native Win32 layered region screen capture (`BitBlt` / `GetDIBits`). |
| `crates/tokentool-app` | Single-context `egui` / `eframe` GUI (main editor with quick-action canvas toolbar, Manage Overlays, PDF Viewer, Batch Token Factory, Battle-Map Scale Preview) + headless `tokentool render` & `tokentool batch` CLIs. |

## Building, Testing, and Running (Windows)

Use the included PowerShell wrapper [`build.ps1`](build.ps1), which automatically configures Rust's bundled LLVM linker (`gcc-ld/ld.lld.exe`) and `llvm-ar.exe` (as `dlltool.exe`) with zero external MinGW/MSVC requirements:

```powershell
# Run all workspace unit & integration tests
.\build.ps1 test --workspace

# Build optimized release binary -> target\release\tokentool.exe
.\build.ps1 build --release

# Launch GUI
.\target\release\tokentool.exe

# Headless CLI single-token rendering (with faction tint, inner shadow, badge, auto-BG)
.\target\release\tokentool.exe render `
  --overlay "$env:USERPROFILE\.tokentool-rptools\overlays\Round\Gears\Gear, Chrome.psd" `
  --portrait path\to\hero.png `
  --tint 220,45,45,180 `
  --inner-shadow 0.55 `
  --badge 1 `
  --out hero_token.webp `
  --size 256

# Headless CLI Foundry VTT Dynamic Ring subject export
.\target\release\tokentool.exe render `
  --portrait path\to\hero.png `
  --auto-bg `
  --foundry-ring `
  --size 512 `
  --out hero_foundry_subject.webp

# Headless CLI parallel batch rendering (to folder or .zip)
.\target\release\tokentool.exe batch `
  --input path\to\portraits_folder `
  --overlay "$env:USERPROFILE\.tokentool-rptools\overlays\Round\Gears\Gear, Chrome.psd" `
  --size 256 `
  --format webp `
  --out encounter_tokens.zip
```

### CLI Flags
- **`tokentool render`**: `--portrait`, `--background`, `--overlay`, `--out` (`.webp`, `.png`, `.jpg`, `.gif`, `.tif`, or `.rptok`), `--size <px>`, `--scale <f64>`, `--tint <r,g,b,a>`, `--inner-shadow <0..1>`, `--badge <text>`, `--grayscale`, `--flip-x`, `--auto-bg`, `--foundry-ring`, `--base` (Send to Back), `--unclipped`.
- **`tokentool batch`**: `--input <dir>`, `--overlay <file>`, `--out <dir|file.zip>`, `--size <px>`, `--format <webp|png|jpg|gif|tif>`, `--tint <r,g,b,a>`, `--fit` (default is Fill).

## Optional PDFium Vector/Text Page Rendering

Embedded artwork extraction (`lopdf`) works out of the box with zero external DLLs. To enable full vector/text page rendering inside the PDF Viewer window, place a matching x64 `pdfium.dll` next to `tokentool.exe` (from [pdfium-binaries](https://github.com/bblanchon/pdfium-binaries/releases)).

## Bugs Fixed Compared to Java TokenTool v2.2.1

1. **`auto_crop` 1 px truncation**: Computes inclusive bounds `max - min + 1` instead of dropping the right-most column and bottom-most row.
2. **Magenta chroma-key threshold**: Evaluates tolerance in integer `[0..255]` channel space instead of comparing `1` against normalized `[0.0..1.0]` floats.
3. **Oversized/empty PSD layers**: Native 8-bit RGB PSD decoder strictly clips layers to canvas bounds (fixing `Chain Link, Blue.psd` 131x131 on 128x128, `Leaves, Large.psd` y=1..576 on 575x575, and `Blank.psd` 0x0 empty mask).
4. **HiDPI multi-monitor screen capture**: Native Win32 layered translucent capture window converts desktop coordinates directly in physical pixels for GDI `BitBlt`.
5. **Dropped overlay filename collision**: Generates unique non-clobbering filenames (`dropped_overlay_1.png`, etc.) instead of overwriting `draggedImage.png`.
6. **Persistent disk thumbnail cache**: Caches resized 100px thumbnails keyed by path + size + mtime under `~/.tokentool-rptools/cache/thumbs/`.
7. **Thread-safe PDF extraction**: Uses `AtomicBool` cancellation and deduplicates raw streams by MD5 across pages.
8. **Revived MapTool `.rptok` export**: Content-addressed ZIP archive (`content.xml`, `properties.xml`, `thumbnail`, deduplicated `assets/<md5>.png`).
