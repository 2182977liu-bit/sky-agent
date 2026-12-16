"""Turn app-tauri/icons/icon.png into a square Windows icon (app-tauri/icons/icon.ico).

The checked-in icon.png is a wide banner, not a square app icon, so fit it onto a
256x256 canvas and write a multi-size .ico. Needs Pillow (CI installs it before
running this); app-tauri/build.rs writes a plain blue placeholder when icon.ico
is missing, so local `cargo run` does not need Pillow.
"""

from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "app-tauri" / "icons" / "icon.png"
DST = ROOT / "app-tauri" / "icons" / "icon.ico"
SIDE = 256
BG = (0x16, 0x18, 0x1D, 255)


def main() -> int:
    img = Image.open(SRC).convert("RGBA")
    canvas = Image.new("RGBA", (SIDE, SIDE), BG)
    w, h = img.size
    scale = min(SIDE / w, SIDE / h)
    nw, nh = max(1, round(w * scale)), max(1, round(h * scale))
    resized = img.resize((nw, nh), Image.LANCZOS)
    canvas.alpha_composite(resized, ((SIDE - nw) // 2, (SIDE - nh) // 2))
    canvas.save(DST, format="ICO", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
    print("wrote", DST)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
