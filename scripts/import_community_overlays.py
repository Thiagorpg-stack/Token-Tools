"""Import and validate open-source VTT community overlay packs into ~/.tokentool-rptools/overlays/Community/.

Sources (all public GitHub repositories):
  - MrPrimate/tokenizer (OMFG Normal & Silver/Desaturated, TheGreatNacho, Foundry defaults)
  - jcolson/token_frames (Benjosity, pdzoch, pngwing, EldritchImp, Drehatlas, gus-uktena, MTVExtreme, Jinker)
  - MeFoDy/dnd-tokenizer (Themed fantasy/seasonal borders)
  - MarcRamis/tokn (Forgotten Realms deity & fantasy borders)
  - TuringHuang/rpg-token-borders (MIT SVG borders -> rasterized to 512x512 PNG if Edge/Chrome headless is available)
"""

import argparse
import html
import os
import shutil
import subprocess
import tempfile
from pathlib import Path
from PIL import Image


def git_shallow_clone(url: str, dest: Path) -> bool:
    print(f"==> Cloning {url} ...")
    res = subprocess.run(
        [
            "git",
            "clone",
            "-c",
            "core.symlinks=false",
            "--depth",
            "1",
            "--quiet",
            url,
            str(dest),
        ],
        capture_output=True,
        text=True,
    )
    if res.returncode != 0:
        print(f"  [WARN] Clone failed for {url}: {res.stderr.strip()}")
        return False
    return True


def is_valid_overlay_image(path: Path) -> bool:
    try:
        with Image.open(path) as im:
            im = im.convert("RGBA")
            w, h = im.size
            if w < 96 or h < 96:
                return False
            aspect = max(w, h) / max(1, min(w, h))
            if aspect > 1.55:
                return False
            # Ensure image actually has non-transparent artwork AND isn't a solid opaque rectangle with zero transparency
            extrema = im.getextrema()
            alpha_min, alpha_max = extrema[3]
            if alpha_max < 128:
                return False
            return True
    except Exception:
        return False


def copy_validated(src: Path, dst_dir: Path, dst_name: str | None = None) -> bool:
    if src.is_symlink() or not src.is_file():
        return False
    if not is_valid_overlay_image(src):
        return False
    dst_dir.mkdir(parents=True, exist_ok=True)
    name = dst_name or src.name
    target = dst_dir / name
    if target.exists():
        stem = target.stem
        suffix = target.suffix
        idx = 2
        while (dst_dir / f"{stem}_{idx}{suffix}").exists():
            idx += 1
        target = dst_dir / f"{stem}_{idx}{suffix}"
    shutil.copy2(src, target)
    return True


def find_headless_browser() -> Path | None:
    candidates = [
        Path(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"),
        Path(r"C:\Program Files\Microsoft\Edge\Application\msedge.exe"),
        Path(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
        Path(r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe"),
    ]
    for c in candidates:
        if c.is_file():
            return c
    return None


def rasterize_svg_with_browser(browser: Path, svg_path: Path, out_png: Path, size: int = 512) -> bool:
    """Render an SVG safely via <img> inside an isolated headless browser profile (zero SVG script execution!)."""
    if svg_path.is_symlink() or not svg_path.is_file():
        return False
    with tempfile.TemporaryDirectory(prefix="tokentool_svg_") as td:
        td_path = Path(td)
        profile_dir = td_path / "profile"
        profile_dir.mkdir(parents=True, exist_ok=True)
        local_svg = td_path / "frame.svg"
        shutil.copy2(svg_path, local_svg)
        safe_uri = html.escape(local_svg.as_uri(), quote=True)
        # Loading SVG inside <img> disables all embedded JavaScript and external fetches per SVG/HTML spec.
        page_html = (
            f"<!doctype html><html><body style='margin:0;padding:0;background:transparent;"
            f"width:{size}px;height:{size}px;overflow:hidden;'>"
            f"<img src='{safe_uri}' style='width:{size}px;height:{size}px;display:block;object-fit:contain;'/>"
            f"</body></html>"
        )
        html_file = td_path / "render.html"
        html_file.write_text(page_html, encoding="utf-8")
        out_png.parent.mkdir(parents=True, exist_ok=True)
        res = subprocess.run(
            [
                str(browser),
                "--headless=new",
                f"--user-data-dir={profile_dir}",
                "--no-first-run",
                "--disable-extensions",
                "--disable-sync",
                "--disable-gpu",
                "--proxy-server=http://127.0.0.1:0",
                "--default-background-color=00000000",
                "--hide-scrollbars",
                f"--window-size={size},{size}",
                f"--screenshot={out_png}",
                html_file.as_uri(),
            ],
            capture_output=True,
            text=True,
            timeout=25,
        )
        if res.returncode != 0 or not out_png.is_file():
            return False
    return is_valid_overlay_image(out_png)


def main():
    parser = argparse.ArgumentParser(description="Import community VTT overlay packs into TokenTool.")
    parser.add_argument(
        "--dest",
        type=Path,
        default=Path.home() / ".tokentool-rptools" / "overlays" / "Community",
        help="Destination folder inside TokenTool overlays directory",
    )
    parser.add_argument(
        "--include-pngwing",
        action="store_true",
        help="Include Sourced_From_pngwing frames (skipped by default due to unclear licensing)",
    )
    args = parser.parse_args()
    dest_root: Path = args.dest
    dest_root.mkdir(parents=True, exist_ok=True)

    counts: dict[str, int] = {}

    def bump(pack: str, ok: bool):
        if ok:
            counts[pack] = counts.get(pack, 0) + 1

    with tempfile.TemporaryDirectory(prefix="tokentool_community_") as tmp_str:
        tmp = Path(tmp_str)

        # 1. MrPrimate/tokenizer (OMFG Normal, OMFG Desaturated/Silver, TheGreatNacho, Foundry defaults)
        repo1 = tmp / "tokenizer"
        if git_shallow_clone("https://github.com/MrPrimate/tokenizer.git", repo1):
            img_root = repo1 / "img"
            for name in ("default-frame-pc.png", "default-frame-npc.png"):
                bump("Tokenizer_Foundry", copy_validated(img_root / name, dest_root / "Tokenizer_Foundry"))
            for p in sorted((img_root / "thegreatnacho").glob("*")):
                bump("Tokenizer_TheGreatNacho", copy_validated(p, dest_root / "Tokenizer_TheGreatNacho"))
            for mode, pack_name in [
                ("normal", "Tokenizer_OMFG_Color"),
                ("desaturated", "Tokenizer_OMFG_Silver_Tintable"),
            ]:
                base = img_root / "omfg" / mode
                if base.is_dir():
                    for p in sorted(base.rglob("*.png")):
                        bump(pack_name, copy_validated(p, dest_root / pack_name))

        # 2. jcolson/token_frames (skip Sourced_From_TokenTool duplicates and solid bg-*.webp files)
        repo2 = tmp / "token_frames"
        if git_shallow_clone("https://github.com/jcolson/token_frames.git", repo2):
            pack_map = {
                "Sourced_From_Benjosity": "Benjosity",
                "Sourced_From_pdzoch": "Pdzoch",
                "Sourced_From_EldritchImp": "EldritchImp",
                "Sourced_From_Drehatlas": "Drehatlas",
                "Sourced_From_gus-uktena": "GusUktena",
                "Sourced_From_MTVExtreme": "MTVExtreme",
                "Sourced_From_Jinker": "Jinker",
            }
            if args.include_pngwing:
                pack_map["Sourced_From_pngwing"] = "Pngwing"
            for src_sub, out_pack in pack_map.items():
                tf_dir = repo2 / src_sub / "token_frames"
                if not tf_dir.is_dir():
                    continue
                for p in sorted(tf_dir.glob("*")):
                    lname = p.name.lower()
                    if lname.startswith("bg-") or lname.startswith("bg_"):
                        continue
                    if p.suffix.lower() not in (".png", ".webp", ".psd", ".jpg", ".jpeg"):
                        continue
                    bump(out_pack, copy_validated(p, dest_root / out_pack))

        # 3. MeFoDy/dnd-tokenizer (6 themed frames)
        repo3 = tmp / "dnd_tokenizer"
        if git_shallow_clone("https://github.com/MeFoDy/dnd-tokenizer.git", repo3):
            assets_dir = repo3 / "src" / "assets"
            if assets_dir.is_dir():
                for p in sorted(assets_dir.glob("*.png")):
                    bump("DnD_Themed", copy_validated(p, dest_root / "DnD_Themed"))

        # 4. MarcRamis/tokn (6 deity/fantasy frames)
        repo4 = tmp / "tokn"
        if git_shallow_clone("https://github.com/MarcRamis/tokn.git", repo4):
            tok_dir = repo4 / "frontend" / "src" / "assets" / "tokens"
            if tok_dir.is_dir():
                for p in sorted(tok_dir.glob("*.png")):
                    bump("Faerun_Deities", copy_validated(p, dest_root / "Faerun_Deities"))

        # 5. TuringHuang/rpg-token-borders (MIT SVG borders -> 512x512 RGBA PNGs via headless Edge/Chrome)
        repo5 = tmp / "rpg_token_borders"
        browser = find_headless_browser()
        if browser and git_shallow_clone("https://github.com/TuringHuang/rpg-token-borders.git", repo5):
            borders_dir = repo5 / "borders"
            if borders_dir.is_dir():
                for cat_dir in sorted(borders_dir.iterdir()):
                    if not cat_dir.is_dir():
                        continue
                    pack_name = f"Vectors_{cat_dir.name.capitalize()}"
                    for svg in sorted(cat_dir.glob("*.svg")):
                        out_png = dest_root / pack_name / f"{svg.stem}.png"
                        ok = rasterize_svg_with_browser(browser, svg, out_png, 512)
                        if not ok and out_png.exists():
                            out_png.unlink()
                        bump(pack_name, ok)

    total = sum(counts.values())
    print("\n========================================================")
    print(f"  IMPORTED {total} COMMUNITY OVERLAYS -> {dest_root}")
    print("========================================================")
    for pack, cnt in sorted(counts.items()):
        print(f"  {pack:<34} : {cnt}")


if __name__ == "__main__":
    main()
