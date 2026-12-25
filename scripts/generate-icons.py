#!/usr/bin/env python3
"""Generate all unified oDoT application icons from `assets/icons/app-icon.svg`.

Outputs are written into `assets/icons/app/` so Web, iOS PWA, Windows, and future
Linux desktop builds all consume one single source of truth without duplicate icon trees.

Requirements: Python 3 + Pillow + PyMuPDF (`fitz`).
"""

from __future__ import annotations

import shutil
from pathlib import Path

import fitz  # PyMuPDF
from PIL import Image, ImageDraw

REPO_ROOT = Path(__file__).resolve().parent.parent
SRC_SVG = REPO_ROOT / "assets" / "icons" / "app-icon.svg"
OUT_DIR = REPO_ROOT / "assets" / "icons" / "app"

BG_WHITE = (255, 255, 255, 255)
TILE_BORDER = (229, 233, 239, 255)  # #e5e9ef (--border-card)


def render_svg_rgba(svg_bytes: bytes, size: int) -> Image.Image:
    """Render SVG bytes to a crisp RGBA Pillow Image at `size x size` via 2x supersampling."""
    doc = fitz.open(stream=svg_bytes, filetype="svg")
    try:
        page = doc[0]
        target = size * 2 if size <= 256 else size
        scale = target / page.rect.width
        pix = page.get_pixmap(matrix=fitz.Matrix(scale, scale), alpha=True)
        img = Image.frombytes("RGBA", (pix.width, pix.height), pix.samples)
        if target != size:
            img = img.resize((size, size), Image.Resampling.LANCZOS)
        return img
    finally:
        doc.close()


def render_opaque_square(svg_bytes: bytes, size: int, pad_ratio: float) -> Image.Image:
    """Render onto a full-bleed opaque white canvas (required for iOS & Android maskable PWA)."""
    canvas = Image.new("RGBA", (size, size), BG_WHITE)
    inner = max(1, round(size * (1.0 - 2.0 * pad_ratio)))
    fg = render_svg_rgba(svg_bytes, inner)
    offset = (size - inner) // 2
    canvas.alpha_composite(fg, (offset, offset))
    return canvas


def render_rounded_tile(
    svg_bytes: bytes,
    size: int,
    pad_ratio: float = 0.13,
    radius_ratio: float = 0.22,
    border: bool = True,
) -> Image.Image:
    """Render onto an anti-aliased white rounded-square tile for desktop OS icons/tray."""
    ss = 4 if size <= 64 else 2
    big = size * ss
    tile = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    draw = ImageDraw.Draw(tile)
    radius = max(2, round(big * radius_ratio))
    outline = TILE_BORDER if border and size >= 32 else None
    outline_w = max(1, round(big * 0.012)) if outline else 0
    draw.rounded_rectangle(
        [0, 0, big - 1, big - 1],
        radius=radius,
        fill=BG_WHITE,
        outline=outline,
        width=outline_w,
    )
    tile = tile.resize((size, size), Image.Resampling.LANCZOS)

    inner = max(1, round(size * (1.0 - 2.0 * pad_ratio)))
    fg = render_svg_rgba(svg_bytes, inner)
    offset = (size - inner) // 2
    tile.alpha_composite(fg, (offset, offset))
    return tile


def main() -> None:
    if not SRC_SVG.is_file():
        raise FileNotFoundError(f"Missing master SVG source: {SRC_SVG}")

    OUT_DIR.mkdir(parents=True, exist_ok=True)
    svg_bytes = SRC_SVG.read_bytes()

    # 1. Vector favicon (exact copy of master SVG, transparent background)
    shutil.copyfile(SRC_SVG, OUT_DIR / "favicon.svg")

    # 2. Web / iOS / Android PWA icons (opaque white canvas per Apple HIG & W3C maskable spec)
    render_opaque_square(svg_bytes, 180, pad_ratio=0.14).save(OUT_DIR / "apple-touch-icon.png")
    render_opaque_square(svg_bytes, 192, pad_ratio=0.14).save(OUT_DIR / "icon-192.png")
    render_opaque_square(svg_bytes, 512, pad_ratio=0.14).save(OUT_DIR / "icon-512.png")
    render_opaque_square(svg_bytes, 512, pad_ratio=0.20).save(OUT_DIR / "maskable-512.png")

    # 3. Desktop (Windows / Linux / Tauri) icons: crisp white rounded-square tile
    render_rounded_tile(svg_bytes, 32, pad_ratio=0.11, border=True).save(OUT_DIR / "32x32.png")
    render_rounded_tile(svg_bytes, 128, pad_ratio=0.13, border=True).save(OUT_DIR / "128x128.png")
    render_rounded_tile(svg_bytes, 256, pad_ratio=0.13, border=True).save(OUT_DIR / "128x128@2x.png")
    render_rounded_tile(svg_bytes, 512, pad_ratio=0.13, border=True).save(OUT_DIR / "icon.png")

    # 4. Multi-resolution Windows ICO (embeds individually rendered sharp frames)
    ico_sizes = [16, 24, 32, 48, 64, 128, 256]
    ico_frames = [
        render_rounded_tile(
            svg_bytes,
            s,
            pad_ratio=0.10 if s <= 24 else (0.11 if s <= 32 else 0.13),
            border=(s >= 32),
        )
        for s in ico_sizes
    ]
    ico_frames[-1].save(
        OUT_DIR / "icon.ico",
        format="ICO",
        append_images=ico_frames[:-1],
    )

    print(f"Generated unified app icons in {OUT_DIR}:")
    for p in sorted(OUT_DIR.iterdir()):
        print(f"  - {p.name} ({p.stat().st_size} bytes)")


if __name__ == "__main__":
    main()
