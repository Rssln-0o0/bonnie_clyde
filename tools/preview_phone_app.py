"""Draws the Co-op phone app as the mod lays it out, to look at without the game.

    $env:GTA6COOP_DUMP = "$env:TEMP\\phone_ops.txt"
    cargo test -p gta6coop the_phone_app_stays_on_the_glass
    python tools\\preview_phone_app.py $env:TEMP\\phone_ops.txt preview.png

The test writes the drawing (a 3440x1440 window, the phone at
0.670,0.445,0.130,0.485); this draws it with Pillow and the Windows fonts
ViceHook's drawTextFont uses, cropped round the phone.
"""

import re
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

W, H = 3440, 1440
FONTS = {0: "seguisb.ttf", 2: "bahnschrift.ttf", 3: "bahnschrift.ttf"}
ICON = Path(__file__).resolve().parent.parent / "mods" / "gta6coop" / "assets" / "phone_icon.png"


def colour(v):
    v = int(v)
    return ((v >> 24) & 255, (v >> 16) & 255, (v >> 8) & 255, v & 255)


def font(index, size_px):
    try:
        return ImageFont.truetype(FONTS.get(index, "seguisb.ttf"), max(6, round(size_px)))
    except OSError:
        return ImageFont.load_default()


def nums(s):
    return [float(n) for n in re.findall(r"-?\d+(?:\.\d+)?(?:e-?\d+)?", s)]


def main(ops_path, out_path):
    img = Image.new("RGBA", (W, H), (70, 90, 70, 255))
    layer = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    d = ImageDraw.Draw(layer)
    box = [W, H, 0, 0]
    for line in Path(ops_path).read_text(encoding="utf-8").splitlines():
        if line.startswith("Poly("):
            *pts, c = nums(line)
            xy = [(pts[i] * W, pts[i + 1] * H) for i in range(0, len(pts), 2)]
            d.polygon(xy, fill=colour(c))
            xs, ys = [p[0] for p in xy], [p[1] for p in xy]
            box = [min(box[0], *xs), min(box[1], *ys), max(box[2], *xs), max(box[3], *ys)]
        elif line.startswith("Line("):
            x1, y1, x2, y2, width, c = nums(line)
            d.line([(x1 * W, y1 * H), (x2 * W, y2 * H)], fill=colour(c), width=max(1, round(width * H)))
        elif line.startswith("Text("):
            m = re.match(r'Text\("((?:[^"\\]|\\.)*)", (.*)\)$', line)
            text = m.group(1).replace('\\"', '"')
            x, y, size, c, align, f = nums(m.group(2))
            fnt = font(int(f), size * H)
            anchor = {0: "la", 1: "ma", 2: "ra"}[int(align)]
            d.text((x * W, y * H), text, font=fnt, fill=colour(c), anchor=anchor)
        elif line.startswith("Icon("):
            x, y, w, h = nums(line)
            icon = Image.open(ICON).convert("RGBA").resize((round(w * W), round(h * H)), Image.LANCZOS)
            layer.alpha_composite(icon, (round(x * W), round(y * H)))
    img.alpha_composite(layer)
    pad = 40
    crop = img.crop((int(box[0]) - pad, int(box[1]) - pad, int(box[2]) + pad, int(box[3]) + pad))
    crop = crop.resize((crop.width * 2, crop.height * 2), Image.LANCZOS)
    crop.save(out_path)
    print(f"{out_path}: {crop.width}x{crop.height}")


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
