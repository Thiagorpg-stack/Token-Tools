# TokenTool (Rust Reconstruction)

A pure-Rust desktop & CLI reconstruction of **RPTools TokenTool v2.2.1**, preserving full compatibility with existing `~/.tokentool-rptools/overlays/` libraries (all 183 shipped `.psd`, `.png`, and `.jpg` overlays) while fixing every quirk identified during reverse engineering.

## Workspace Layout

| Crate | Purpose |
|---|---|
| `crates/tokentool-core` | Pure-Rust PSD/raster overlay decoder, magenta chroma-keyer, compositor (`Normal` / `Send to Back`, clip masking, `Glow` + `GaussianBlur`), inclusive `auto_crop`, naming/numbering, config/cache persistence, and WebP/PNG/JPG/GIF/TIFF + MapTool `.rptok` encoders. |
| `crates/tokentool-assets` | Native JDK 16 JImage (`runtime/lib/modules`) extractor for default overlays and 6 locale `.properties` bundles, plus procedural demo fallbacks. |
| `crates/tokentool-pdf` | Hybrid PDF engine: runtime `pdfium.dll` page rendering via `pdfium-render` + pure-Rust `lopdf` recursive XObject/Form/Annotation image extraction (`DCTDecode`, `FlateDecode`, `SMask` alpha), cross-page MD5 deduplication, and fallback artwork sheet rendering. |
| `crates/tokentool-platform` | Native Win32 OLE/COM drag-out (`IDataObject` / `IDropSource` / `DoDragDrop`), atomic clipboard copy (`CF_HDROP` + `CF_DIB`) and paste (file/image/URL), native file dialogs (`rfd`), and HiDPI multi-monitor GDI screen capture (`BitBlt` / `GetDIBits`). |
| `crates/tokentool-app` | `egui` / `eframe` multi-viewport GUI (main editor, Manage Overlays, PDF Viewer, transparent Region Selector) + headless `tokentool render` CLI. |

## Building, Testing, and Running (Windows)

Use the included PowerShell wrapper [`build.ps1`](build.ps1), which automatically configures Rust's bundled LLVM linker (`gcc-ld/ld.lld.exe`) and `llvm-ar.exe` (as `dlltool.exe`) with zero external MinGW/MSVC requirements:

```powershell
# Run all workspace unit & integration tests
.\build.ps1 test --workspace

# Build optimized release binary -> target\release\tokentool.exe
.\build.ps1 build --release

# Launch GUI
.\target\release\tokentool.exe

# Headless CLI batch rendering
.\target\release\tokentool.exe render `
  --overlay "$env:USERPROFILE\.tokentool-rptools\overlays\Round\Gears\Gear, Chrome.psd" `
  --portrait path\to\hero.png `
  --out hero_token.webp `
  --size 256
```

CLI flags: `--portrait`, `--background`, `--overlay`, `--out` (`.webp`, `.png`, `.jpg`, `.gif`, `.tif`, or `.rptok`), `--size <px>`, `--scale <f64>`, `--base` (Send to Back), `--unclipped`.

## Optional PDFium Vector/Text Page Rendering

Embedded artwork extraction (`lopdf`) works out of the box with zero external DLLs. To enable full vector/text page rendering inside the PDF Viewer window, place a matching x64 `pdfium.dll` next to `tokentool.exe` (from [pdfium-binaries](https://github.com/bblanchon/pdfium-binaries/releases)).

## Bugs Fixed Compared to Java TokenTool v2.2.1

1. **`auto_crop` 1 px truncation**: Computes inclusive bounds `max - min + 1` instead of dropping the right-most column and bottom-most row.
2. **Magenta chroma-key threshold**: Evaluates tolerance in integer `[0..255]` channel space instead of comparing `1` against normalized `[0.0..1.0]` floats.
3. **Oversized/empty PSD layers**: Native 8-bit RGB PSD decoder strictly clips layers to canvas bounds (fixing `Chain Link, Blue.psd` 131x131 on 128x128, `Leaves, Large.psd` y=1..576 on 575x575, and `Blank.psd` 0x0 empty mask).
4. **HiDPI multi-monitor screen capture**: Converts logical viewport rect to physical desktop pixels for GDI `BitBlt`.
5. **Dropped overlay filename collision**: Generates unique non-clobbering filenames (`dropped_overlay_1.png`, etc.) instead of overwriting `draggedImage.png`.
6. **Persistent disk thumbnail cache**: Caches resized 100px thumbnails keyed by path + size + mtime under `~/.tokentool-rptools/cache/thumbs/`.
7. **Thread-safe PDF extraction**: Uses `AtomicBool` cancellation and deduplicates raw streams by MD5 across pages.
8. **Revived MapTool `.rptok` export**: Content-addressed ZIP archive (`content.xml`, `properties.xml`, `thumbnail`, deduplicated `assets/<md5>.png`).
