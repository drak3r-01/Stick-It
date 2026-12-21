"""Makes the reduced Inter fonts embedded in Stick-It (assets/fonts).

Usage: python tools/subset_fonts.py <folder with the Inter 4.0 .otf files>
Needs: pip install fonttools
"""
import sys
from pathlib import Path

from fontTools import subset

OUTPUT = Path(__file__).parent.parent / "assets" / "fonts"

LATIN = [(0x20, 0x7E), (0xA0, 0x24F), (0x1E00, 0x1EFF), (0x2000, 0x206F), (0x20A0, 0x20BF)]
GREEK_AND_CYRILLIC = [(0x370, 0x3FF), (0x400, 0x4FF)]
SYMBOLS = [(0x2100, 0x215F), (0x2190, 0x21FF), (0x2200, 0x22FF), (0x25A0, 0x25FF), (0x2605, 0x2606), (0x2713, 0x2717)]

# The text of the notes uses the first four, the interface uses Medium and SemiBold.
FONTS = {
    "Regular": LATIN + GREEK_AND_CYRILLIC + SYMBOLS,
    "Bold": LATIN + GREEK_AND_CYRILLIC + SYMBOLS,
    "Italic": LATIN + GREEK_AND_CYRILLIC + SYMBOLS,
    "BoldItalic": LATIN + GREEK_AND_CYRILLIC + SYMBOLS,
    "Medium": LATIN,
    "SemiBold": LATIN,
}


def main(source: Path) -> None:
    for weight, ranges in FONTS.items():
        options = subset.Options()
        options.layout_features = ["kern"]
        options.hinting = False
        options.name_IDs = ["*"]  # copyright and license
        options.notdef_outline = True
        font = subset.load_font(source / f"Inter-{weight}.otf", options)
        subsetter = subset.Subsetter(options)
        subsetter.populate(unicodes=[code for start, end in ranges for code in range(start, end + 1)])
        subsetter.subset(font)
        output = OUTPUT / f"Inter-{weight}.otf"
        subset.save_font(font, output, options)
        print(f"{output.name}: {output.stat().st_size // 1024} KB")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
