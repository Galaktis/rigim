"""Draws the Rigim icon: five cuneiform wedges (a head and a stem each), tall as the bars of a
spectrum, in the colors of the five voices (bass line violet, kick ember, melody gold, snare
ivory, hats sky blue). No tile: the shape fills the frame, so it stays readable at 16 px.

Writes assets/icon.png (256 px, for the window), assets/icon.ico (16 to 256 px, for the
executable) and assets/icon.svg. Run from anywhere: python tools/icon.py (needs Pillow).
"""
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
# Drawn at this size, then scaled down for each size of the icon.
K = 1024
# Positions on a 16-unit grid (the 16 px icon is drawn with these units as pixels).
FOOT = 15.0
FIRST_X = 2.2
STEP_X = 2.9
# A wedge's head is a triangle pointing down; its stem a blade from under the head to the foot.
HEAD_HALF_WIDTH = 1.25
HEAD_HEIGHT = 2.4
STEM_HALF_WIDTH = 0.42
STEM_STARTS = 1.2
# (name, height, color), left to right.
WEDGES = (
    ("bass line", 7.0, "#8a55ff"),
    ("kick", 11.5, "#ff5a1f"),
    ("melody", 14.0, "#ffb02e"),
    ("snare", 9.5, "#f3c890"),
    ("hats", 5.5, "#45c8ff"),
)


def shapes(index: int, height: float) -> tuple:
    """The head and the stem of a wedge, as lists of points on the grid."""
    cx = FIRST_X + index * STEP_X
    top = FOOT - height
    head = [(cx - HEAD_HALF_WIDTH, top), (cx + HEAD_HALF_WIDTH, top), (cx, top + HEAD_HEIGHT)]
    stem = [(cx - STEM_HALF_WIDTH, top + STEM_STARTS), (cx + STEM_HALF_WIDTH, top + STEM_STARTS), (cx, FOOT)]
    return head, stem


def png() -> Image.Image:
    u = K / 16
    img = Image.new("RGBA", (K, K), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    for index, (_, height, color) in enumerate(WEDGES):
        for shape in shapes(index, height):
            d.polygon([(x * u, y * u) for x, y in shape], fill=color)
    return img


def svg() -> str:
    def points(shape: list) -> str:
        return " ".join(f"{x:.2f},{y:.2f}" for x, y in shape)

    lines = [
        "<!-- Rigim: five cuneiform wedges, tall as a spectrum, in the colors of the five voices -->",
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">',
    ]
    for index, (name, height, color) in enumerate(WEDGES):
        head, stem = shapes(index, height)
        lines.append(f'  <g fill="{color}"><!-- {name} -->')
        lines.append(f'    <polygon points="{points(head)}"/>')
        lines.append(f'    <polygon points="{points(stem)}"/>')
        lines.append("  </g>")
    lines.append("</svg>")
    return "\n".join(lines) + "\n"


def main() -> None:
    assets = ROOT / "assets"
    assets.mkdir(exist_ok=True)
    big = png()
    big.resize((256, 256), Image.LANCZOS).save(assets / "icon.png")
    # Each size scaled down from the big drawing (Pillow would otherwise resize the 256 px one).
    sizes = (16, 20, 24, 32, 40, 48, 64, 128, 256)
    frames = [big.resize((s, s), Image.LANCZOS) for s in sizes]
    frames[-1].save(assets / "icon.ico", sizes=[(s, s) for s in sizes], append_images=frames[:-1])
    (assets / "icon.svg").write_text(svg(), encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
