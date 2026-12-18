#!/usr/bin/env python3
"""Construit assets/emoji/noto-emoji.bin : les emojis Noto Color Emoji (2D, 72 px) en un seul fichier embarqué.

Usage : tools/pack_emoji.py <dépôt googlefonts/noto-emoji> <sortie.bin>   (nécessite Pillow et fonttools)

Les images sont quantifiées sur 256 couleurs pour réduire la taille ; les drapeaux viennent de la police
NotoColorEmoji-flagsonly.ttf (drapeaux ondulés, avec leur ombre), le reste de 2D/png/72.
Format : "SIEM", u32 nombre d'entrées, puis par entrée u8 longueur de clé, clé (UTF-8), u32 décalage, u32 taille ;
puis les PNG. Clé = points de code en hexadécimal minuscule séparés par « - », sans U+FE0F.
"""
import io, os, re, struct, sys
from PIL import Image
from fontTools.ttLib import TTFont

repo, out = sys.argv[1], sys.argv[2]
SIDE = 72

def key(cps): return "-".join(f"{c:x}" for c in cps if c != 0xFE0F)

def encode(im):
    im = im.convert("RGBA")
    if im.size != (SIDE, SIDE):
        # Rentre dans le carré sans déformer, centré.
        k = min(SIDE / im.width, SIDE / im.height)
        im = im.resize((max(1, round(im.width * k)), max(1, round(im.height * k))), Image.LANCZOS)
        sq = Image.new("RGBA", (SIDE, SIDE), (0, 0, 0, 0))
        sq.paste(im, ((SIDE - im.width) // 2, (SIDE - im.height) // 2))
        im = sq
    q = im.quantize(256, method=Image.Quantize.FASTOCTREE, dither=Image.Dither.NONE)
    b = io.BytesIO(); q.save(b, "PNG", optimize=True)
    return b.getvalue()

items = {}
d = os.path.join(repo, "2D/png/72")
for f in sorted(os.listdir(d)):
    m = re.fullmatch(r"emoji_u([0-9a-f_]+)\.png", f)
    if not m: continue
    cps = [int(x, 16) for x in m.group(1).split("_")]
    if cps[0] >= 0xE000 and cps[0] < 0xF900 or cps[0] >= 0xF0000: continue  # zones privées
    if cps[0] < 0xA9 and 0x20E3 not in cps: continue  # chiffres, # et * seuls : du texte
    items[key(cps)] = encode(Image.open(os.path.join(d, f)))

font = TTFont(os.path.join(repo, "2D/fonts/NotoColorEmoji-flagsonly.ttf"))
rev = {g: c for c, g in font.getBestCmap().items()}
bitmaps = font["CBDT"].strikeData[0]
gsub = font["GSUB"].table
nflags = 0
for lk in gsub.LookupList.Lookup:
    for st in lk.SubTable:
        st = getattr(st, "ExtSubTable", st)
        for first, ligs in getattr(st, "ligatures", {}).items():
            for lig in ligs:
                try: cps = [rev[first]] + [rev[c] for c in lig.Component]
                except KeyError: continue
                if lig.LigGlyph in bitmaps:
                    items[key(cps)] = encode(Image.open(io.BytesIO(bitmaps[lig.LigGlyph].imageData))); nflags += 1

# Angleterre, Écosse, pays de Galles : absents de la police des drapeaux, on prend les images de region-flags.
for code, sub in (("GB-ENG", "gbeng"), ("GB-SCT", "gbsct"), ("GB-WLS", "gbwls")):
    f = os.path.join(repo, "third_party/region-flags/png", code + ".png")
    items[key([0x1F3F4] + [0xE0000 + ord(c) for c in sub] + [0xE007F])] = encode(Image.open(f))
    nflags += 1

keys = sorted(items)
head = b"SIEM" + struct.pack("<I", len(keys))
idx_size = sum(1 + len(k) + 8 for k in keys)
off, idx, blob = len(head) + idx_size, b"", b""
for k in keys:
    idx += bytes([len(k)]) + k.encode() + struct.pack("<II", off + len(blob), len(items[k]))
    blob += items[k]
os.makedirs(os.path.dirname(out), exist_ok=True)
open(out, "wb").write(head + idx + blob)
print(f"{len(keys)} emojis dont {nflags} drapeaux, {len(head) + len(idx) + len(blob)} octets")
