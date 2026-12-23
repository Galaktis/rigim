"""Puts the PNG files of a folder on one picture, each with its name: a quick look at every
visualization (from screenshots.sh), or at a before and an after side by side.

    python tools/contact-sheet.py <folder> <out.png> [<columns>] [<name-suffix>]

`name-suffix` keeps only the files whose name ends with it (for example "-20" for the
screenshots taken at 20 s). Needs Pillow.
"""
import sys
from pathlib import Path

from PIL import Image, ImageDraw

WIDTH = 480


def main() -> int:
    if len(sys.argv) < 3:
        print(__doc__)
        return 2
    folder, out = Path(sys.argv[1]), sys.argv[2]
    columns = int(sys.argv[3]) if len(sys.argv) > 3 else 5
    suffix = sys.argv[4] if len(sys.argv) > 4 else ""
    files = sorted(folder.glob(f"*{suffix}.png"))
    if not files:
        print(f"no PNG in {folder}")
        return 1
    tiles = []
    for file in files:
        image = Image.open(file).convert("RGB")
        image = image.resize((WIDTH, round(image.height * WIDTH / image.width)), Image.LANCZOS)
        ImageDraw.Draw(image).text((6, 4), file.stem, fill=(255, 255, 255))
        tiles.append(image)
    height = max(tile.height for tile in tiles)
    rows = (len(tiles) + columns - 1) // columns
    sheet = Image.new("RGB", (columns * WIDTH, rows * height))
    for i, tile in enumerate(tiles):
        sheet.paste(tile, ((i % columns) * WIDTH, (i // columns) * height))
    sheet.save(out)
    print(f"{out}: {len(tiles)} pictures, {sheet.width}x{sheet.height}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
