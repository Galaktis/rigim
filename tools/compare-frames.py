"""Compares two folders of PNG frames (from record-frames.sh), frame by frame.

    python tools/compare-frames.py <dir-a> <dir-b> [<dir-a> <dir-b> ...]

A recording's first frame is skipped (it can differ from run to run). Frames count as the same
picture when no pixel differs by more than NOISE/255: two runs of one build differ by 1/255 on
a few pixels where particles add up. Exits with 1 if any pair of folders differs beyond that,
so a script stops there. Needs Pillow.
"""
import sys
from pathlib import Path

from PIL import Image, ImageChops

NOISE = 3


def compare(a: Path, b: Path) -> bool:
    names = sorted(p.name for p in a.glob("*.png"))[1:]
    other = {p.name for p in b.glob("*.png")}
    if not names or len(names) != len(other) - 1:
        print(f"{a} against {b}: {len(names)} frames against {max(len(other) - 1, 0)}: DIFFERENT")
        return False
    identical = 0
    worst = (0, 0, 0, "")
    for name in names:
        if name not in other:
            continue
        x = Image.open(a / name).convert("RGB")
        y = Image.open(b / name).convert("RGB")
        if x.size != y.size:
            print(f"{a} against {b}: {name} is {x.size} against {y.size}: DIFFERENT")
            return False
        histogram = ImageChops.difference(x, y).convert("L").histogram()
        changed = sum(histogram[1:])
        if changed == 0:
            identical += 1
            continue
        visible = sum(histogram[NOISE + 1:])
        most = max(i for i, n in enumerate(histogram) if n)
        worst = max(worst, (visible, changed, most, name))
    visible, changed, most, name = worst
    same = visible == 0
    verdict = "SAME" if same else "DIFFERENT"
    print(f"{a.name} against {b.name}: {len(names)} frames, {identical} identical: {verdict}")
    if changed:
        share = 100.0 * visible / (x.width * x.height)
        print(f"  worst frame {name}: {changed} pixels differ, by up to {most}/255; "
              f"{visible} ({share:.2f}%) by more than {NOISE}/255")
    return same


def main() -> int:
    paths = [Path(p) for p in sys.argv[1:]]
    if not paths or len(paths) % 2:
        print(__doc__)
        return 2
    results = [compare(a, b) for a, b in zip(paths[::2], paths[1::2])]
    return 0 if all(results) else 1


if __name__ == "__main__":
    sys.exit(main())
