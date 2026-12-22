#!/usr/bin/env python3
"""Builds assets/emoji/noto-emoji.bin: the Noto Color Emoji images (2D, 72 px) in a single embedded file.

Usage: tools/pack_emoji.py <googlefonts/noto-emoji repository> <output.bin>   (needs Pillow and fonttools)

The images are reduced to 256 colors to make them smaller. The flags come from the font NotoColorEmoji-flagsonly.ttf
(waved flags, with their shadow), the others from 2D/png/72.
Format: "SIEM", u32 number of entries, then for each entry u8 length of the key, key (UTF-8), u32 offset, u32 size;
then the PNG files. Key = code points in lower case hexadecimal separated by "-", without U+FE0F.
"""
import io, os, re, struct, sys
from PIL import Image
from fontTools.ttLib import TTFont

repo, out = sys.argv[1], sys.argv[2]
SIDE = 72

def key(code_points):
    return "-".join(f"{c:x}" for c in code_points if c != 0xFE0F)

def encode(image):
    image = image.convert("RGBA")
    if image.size != (SIDE, SIDE):
        # Fits in the square without distortion, centered.
        k = min(SIDE / image.width, SIDE / image.height)
        image = image.resize((max(1, round(image.width * k)), max(1, round(image.height * k))), Image.LANCZOS)
        square = Image.new("RGBA", (SIDE, SIDE), (0, 0, 0, 0))
        square.paste(image, ((SIDE - image.width) // 2, (SIDE - image.height) // 2))
        image = square
    reduced = image.quantize(256, method=Image.Quantize.FASTOCTREE, dither=Image.Dither.NONE)
    buffer = io.BytesIO(); reduced.save(buffer, "PNG", optimize=True)
    return buffer.getvalue()

items = {}
d = os.path.join(repo, "2D/png/72")
for f in sorted(os.listdir(d)):
    m = re.fullmatch(r"emoji_u([0-9a-f_]+)\.png", f)
    if not m: continue
    code_points = [int(x, 16) for x in m.group(1).split("_")]
    if code_points[0] >= 0xE000 and code_points[0] < 0xF900 or code_points[0] >= 0xF0000: continue  # private use areas
    if code_points[0] < 0xA9 and 0x20E3 not in code_points: continue  # digits, # and * alone: text
    items[key(code_points)] = encode(Image.open(os.path.join(d, f)))

font = TTFont(os.path.join(repo, "2D/fonts/NotoColorEmoji-flagsonly.ttf"))
code_point_of = {g: c for c, g in font.getBestCmap().items()}
bitmaps = font["CBDT"].strikeData[0]
gsub = font["GSUB"].table
flag_count = 0
for lookup in gsub.LookupList.Lookup:
    for subtable in lookup.SubTable:
        subtable = getattr(subtable, "ExtSubTable", subtable)
        for first, ligatures in getattr(subtable, "ligatures", {}).items():
            for ligature in ligatures:
                try: code_points = [code_point_of[first]] + [code_point_of[c] for c in ligature.Component]
                except KeyError: continue
                if ligature.LigGlyph in bitmaps:
                    items[key(code_points)] = encode(Image.open(io.BytesIO(bitmaps[ligature.LigGlyph].imageData))); flag_count += 1

# England, Scotland, Wales: missing from the font of the flags, taken from region-flags.
for code, sub in (("GB-ENG", "gbeng"), ("GB-SCT", "gbsct"), ("GB-WLS", "gbwls")):
    f = os.path.join(repo, "third_party/region-flags/png", code + ".png")
    items[key([0x1F3F4] + [0xE0000 + ord(c) for c in sub] + [0xE007F])] = encode(Image.open(f))
    flag_count += 1

keys = sorted(items)
head = b"SIEM" + struct.pack("<I", len(keys))
index_size = sum(1 + len(k) + 8 for k in keys)
offset, index, blob = len(head) + index_size, b"", b""
for k in keys:
    index += bytes([len(k)]) + k.encode() + struct.pack("<II", offset + len(blob), len(items[k]))
    blob += items[k]
os.makedirs(os.path.dirname(out), exist_ok=True)
open(out, "wb").write(head + index + blob)
print(f"{len(keys)} emojis including {flag_count} flags, {len(head) + len(index) + len(blob)} bytes")
