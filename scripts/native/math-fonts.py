#!/usr/bin/env python3
"""Writes the fonts that the native apps set math in: KaTeX's, as the npm
package has them, but each a family of its own.

KaTeX's fonts say of themselves neither that they are bold nor that they are
slanted, so a system can't tell the faces of a family apart. GPUI also leaves
out a font without an "m" on Linux, which many of these are: it gets one here
that shows nothing. Their licence, the OFL, wants another name for what was
changed.

    pip install fonttools
    npm ci
    python3 scripts/native/math-fonts.py
"""

from pathlib import Path

from fontTools.ttLib import TTFont

ROOT = Path(__file__).resolve().parents[2]
PACKAGE = ROOT / "node_modules/katex/dist/fonts"
OUT = ROOT / "apps/gpui/assets/fonts"
# What `MathFont::name` in crates/fleetify-content/src/math.rs says.
FAMILY = "FleetifyMath"


def rename(font: TTFont, name: str, of: str) -> None:
    names = font["name"]
    texts = {1: name, 2: "Regular", 3: name, 4: name, 6: name, 10: f"Made from {of}."}
    for name_id in (16, 17, 21, 22):
        names.removeNames(nameID=name_id)
    for name_id, text in texts.items():
        names.removeNames(nameID=name_id)
        names.setName(text, name_id, 3, 1, 0x409)
        names.setName(text, name_id, 1, 0, 0)
    font["OS/2"].usWeightClass = 400


def has_an_m(font: TTFont) -> None:
    space = font.getBestCmap()[ord(" ")]
    for table in font["cmap"].tables:
        if table.isUnicode():
            table.cmap.setdefault(ord("m"), space)


def licence(copyrights: list[str]) -> str:
    """The text of the OFL, which Geist has too, under these fonts' names."""
    geist = (OUT / "LICENSE").read_text()
    text = geist[geist.index("-----------") :]
    return "\n\n".join(copyrights) + (
        "\n\nFleetify's copies have other names, and an \"m\" where one was missing"
        "\n(scripts/native/math-fonts.py)."
        "\n\nThis Font Software is licensed under the SIL Open Font License, Version 1.1."
        "\nThis license is copied below, and is also available with a FAQ at:"
        "\nhttp://scripts.sil.org/OFL\n\n\n" + text
    )


def main() -> None:
    copyrights = []
    for path in sorted(PACKAGE.glob("KaTeX_*.ttf")):
        of = path.stem
        name = of.removeprefix("KaTeX_").replace("-Regular", "").replace("-", "")
        font = TTFont(path, recalcTimestamp=False)
        # Up to where the text of the licence starts.
        said = font["name"].getDebugName(13).split("\n\n")[0]
        if said not in copyrights:
            copyrights.append(said)
        has_an_m(font)
        rename(font, f"{FAMILY}-{name}", of)
        font.save(OUT / f"Math-{name}.ttf")
    (OUT / "LICENSE-Math").write_text(licence(copyrights))


if __name__ == "__main__":
    main()
