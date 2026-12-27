#!/usr/bin/env python3
"""Writes the Geist files the GPUI app ships: one TTF for each weight.

GPUI draws every weight of a variable font as its default one on Linux
(docs/native/adr/0009-design-and-motion-tokens.md), and the npm package the
React UI uses has only variable files, one for each script. This cuts each of
those at a weight and puts the scripts back together.

    pip install fonttools brotli
    npm ci
    python3 scripts/native/geist-fonts.py
"""

import shutil
import tempfile
from pathlib import Path

from fontTools.merge import Merger
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

ROOT = Path(__file__).resolve().parents[2]
PACKAGE = ROOT / "node_modules/@fontsource-variable/geist"
OUT = ROOT / "apps/gpui/assets/fonts"
# Not "Geist": an installed Geist would be used in its place.
FAMILY = "Geist Static"
# The first one decides the metrics and names.
SCRIPTS = ["latin", "latin-ext", "cyrillic", "cyrillic-ext", "vietnamese"]
WEIGHTS = {400: "Regular", 500: "Medium", 600: "SemiBold", 700: "Bold"}


def cut(script: str, weight: int, to: Path) -> Path:
    font = TTFont(PACKAGE / f"files/geist-{script}-wght-normal.woff2")
    font.flavor = None
    font = instancer.instantiateVariableFont(font, {"wght": weight})
    path = to / f"{script}-{weight}.ttf"
    font.save(path)
    return path


def rename(font: TTFont, weight: int, style: str) -> None:
    names = font["name"]
    full = f"{FAMILY} {style}"
    for name in list(names.names):
        text = {
            1: FAMILY if weight in (400, 700) else full,
            2: style if weight in (400, 700) else "Regular",
            3: full,
            4: full,
            6: full.replace(" ", ""),
            16: FAMILY,
            17: style,
        }.get(name.nameID)
        if text:
            names.setName(text, name.nameID, name.platformID, name.platEncID, name.langID)
    for name_id, text in ((16, FAMILY), (17, style)):
        names.setName(text, name_id, 3, 1, 0x409)
    font["OS/2"].usWeightClass = weight


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as scratch:
        for weight, style in WEIGHTS.items():
            cuts = [str(cut(script, weight, Path(scratch))) for script in SCRIPTS]
            font = Merger().merge(cuts)
            rename(font, weight, style)
            # The same bytes each time.
            font["head"].modified = font["head"].created
            font.recalcTimestamp = False
            font.save(OUT / f"Geist-{weight}.ttf")
    shutil.copyfile(PACKAGE / "LICENSE", OUT / "LICENSE")


if __name__ == "__main__":
    main()
