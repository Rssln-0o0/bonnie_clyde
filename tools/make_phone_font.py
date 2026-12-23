"""Makes the glyphs the mod draws the Co-op phone app's picture with.

    python tools\\make_phone_font.py

Writes mods/gta6coop/assets/font_regular.glyphs and font_bold.glyphs from
DejaVu Sans and DejaVu Sans Bold, as matplotlib ships them (Bitstream Vera
licence; see ATTRIBUTION.md). The format, little-endian, read by
`mods/gta6coop/src/raster.rs`:

    "GLY1", u16 em size (px), u16 line height (px), u16 glyph count,
    then per glyph: u32 code point, u16 advance (px, x16),
    u16 bitmap width, i16 left bearing (px), and width * line height
    bytes of coverage (0..255), row by row, the line's top at row 0.
"""
import struct
import sys
from pathlib import Path

import matplotlib
from PIL import Image, ImageDraw, ImageFont

SIZE = 40
EXTRA = "…·°×–—‘’“”•←→↑↓"
CHARS = [chr(c) for c in range(32, 127)] + list(EXTRA)
OUT = Path(__file__).resolve().parent.parent / "mods" / "gta6coop" / "assets"


def make(ttf, out):
    font = ImageFont.truetype(ttf, SIZE)
    ascent, descent = font.getmetrics()
    line = ascent + descent
    blob = bytearray(b"GLY1" + struct.pack("<HHH", SIZE, line, len(CHARS)))
    for ch in CHARS:
        left, _, right, _ = font.getbbox(ch, anchor="la")
        width = max(0, right - left)
        image = Image.new("L", (max(1, width), line), 0)
        ImageDraw.Draw(image).text((-left, 0), ch, font=font, fill=255, anchor="la")
        advance = round(font.getlength(ch) * 16)
        blob += struct.pack("<IHHh", ord(ch), advance, width, left)
        if width:
            blob += image.tobytes()
    out.write_bytes(bytes(blob))
    print(f"{out}: {len(CHARS)} glyphs, line {line} px, {len(blob)} bytes")


def main():
    fonts = Path(matplotlib.__file__).parent / "mpl-data" / "fonts" / "ttf"
    make(str(fonts / "DejaVuSans.ttf"), OUT / "font_regular.glyphs")
    make(str(fonts / "DejaVuSans-Bold.ttf"), OUT / "font_bold.glyphs")
    return 0


if __name__ == "__main__":
    sys.exit(main())
