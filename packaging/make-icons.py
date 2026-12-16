"""Make app-tauri/icons/icon.ico (a square Windows icon).

If app-tauri/icons/icon.png exists (the wide banner checked into the full
local tree), fit it onto a 256x256 canvas. The GitHub repo only carries text
files, so in CI the png is absent: draw a simple branded placeholder instead
(blue square, white "S"). Either way write a multi-size .ico for NSIS and the
exe. Needs Pillow (CI installs it); app-tauri/build.rs writes a plain blue
placeholder when icon.ico is missing, so local `cargo run` needs no Pillow.
"""

from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "app-tauri" / "icons" / "icon.png"
DST = ROOT / "app-tauri" / "icons" / "icon.ico"
SIDE = 256
BG = (0x16, 0x18, 0x1D, 255)
BLUE = (0x2F, 0x6F, 0xDE, 255)


def from_banner() -> Image.Image:
    img = Image.open(SRC).convert("RGBA")
    canvas = Image.new("RGBA", (SIDE, SIDE), BG)
    w, h = img.size
    scale = min(SIDE / w, SIDE / h)
    nw, nh = max(1, round(w * scale)), max(1, round(h * scale))
    resized = img.resize((nw, nh), Image.LANCZOS)
    canvas.alpha_composite(resized, ((SIDE - nw) // 2, (SIDE - nh) // 2))
    return canvas


def placeholder() -> Image.Image:
    canvas = Image.new("RGBA", (SIDE, SIDE), BLUE)
    draw = ImageDraw.Draw(canvas)
    try:
        font = ImageFont.truetype("arial.ttf", 176)
    except OSError:
        font = ImageFont.load_default()
    draw.text((SIDE / 2, SIDE / 2 + 10), "S", font=font, fill=(255, 255, 255, 255), anchor="mm")
    return canvas


def main() -> int:
    canvas = from_banner() if SRC.exists() else placeholder()
    DST.parent.mkdir(parents=True, exist_ok=True)
    canvas.save(DST, format="ICO", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
    print("wrote", DST, "(banner)" if SRC.exists() else "(placeholder)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
