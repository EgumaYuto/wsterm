#!/usr/bin/env python3
# /// script
# dependencies = ["fonttools==4.60.1"]
# ///
"""Write assets/icons.ttf, a font with only the icons of Lucide (https://lucide.dev) that cabostty uses.

Usage: uv run scripts/icons.py

Also copies the license of Lucide to licenses/lucide.txt, and prints the code points for src/ui/icons.rs.
"""

import base64
import hashlib
import io
import json
import tarfile
import urllib.request
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont

ROOT = Path(__file__).resolve().parent.parent
# After changing the version, copy `dist.integrity` from https://registry.npmjs.org/lucide-static/<version>.
VERSION = "1.95.0"
INTEGRITY = "sha512-V6qNSrEYPU6ANk/NTuSy1WLvlpJ9SJr5Bm4G1SniJpW4IgGmb3V8EzyIwbgOe7ROBgizwpSIArF/RVx2OmVetw=="
# Names as on https://lucide.dev/icons.
ICONS = [
    "chevron-down",
    "chevron-right",
    "folder",
    "folder-open",
    "folder-plus",
    "layers-2",
    "plus",
    "square-terminal",
    "terminal",
    "x",
]


def main():
    url = f"https://registry.npmjs.org/lucide-static/-/lucide-static-{VERSION}.tgz"
    with urllib.request.urlopen(url) as response:
        package = response.read()
    integrity = "sha512-" + base64.b64encode(hashlib.sha512(package).digest()).decode()
    if integrity != INTEGRITY:
        raise SystemExit(f"{url} has the wrong digest: {integrity}")
    with tarfile.open(fileobj=io.BytesIO(package)) as tar:
        font, points, license_text = (
            tar.extractfile(f"package/{name}").read() for name in ("font/lucide.ttf", "font/codepoints.json", "LICENSE")
        )
    points = json.loads(points)

    # Without the time of the change, the same icons always give the same file. The font has the same bounds for all
    # icons, and real ones would move them to the left, since the side bearings stay as they are.
    font = TTFont(io.BytesIO(font), recalcTimestamp=False, recalcBBoxes=False)
    # Ligatures that turn names into icons. fontTools cannot read this table.
    del font["GSUB"]
    subsetter = subset.Subsetter()
    subsetter.populate(unicodes=[points[name] for name in ICONS])
    subsetter.subset(font)
    font.save(ROOT / "assets/icons.ttf")
    (ROOT / "licenses/lucide.txt").write_bytes(license_text)

    for name in ICONS:
        print(f"{name}: \\u{{{points[name]:x}}}")


main()
