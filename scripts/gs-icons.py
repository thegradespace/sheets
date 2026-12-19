#!/usr/bin/env python3
"""Regenerate every app icon from assets/app-icon/gridcraft.svg (the Gradespace Sheets icon).

  python3 scripts/gs-icons.py /path/to/render.py

Needs Pillow, Chrome (through the given render.py, which renders HTML to a PNG of an exact size)
and, for the .icns, macOS's iconutil. The outputs are committed, so builds never need these tools.
File names keep upstream's (gridcraft.*), because build scripts and packaging look for them. The
icon is the Gradespace family's: the ring and bar on the app's own colour (#17804A), with a grid.
"""
import pathlib, shutil, subprocess, sys, tempfile
from PIL import Image

ROOT = pathlib.Path(__file__).resolve().parent.parent
DIR = ROOT / "assets" / "app-icon"
ID = "com.gradespace.sheets"
render_py = sys.argv[1]
svg = (DIR / "gridcraft.svg").read_text()
# macOS icons sit on Apple's grid: an 824/1024 body with a transparent margin.
mac_svg = svg.replace('viewBox="0 0 512 512"', 'viewBox="-62.136 -62.136 636.272 636.272"')
assert mac_svg != svg

def render(source, out):
    with tempfile.TemporaryDirectory() as tmp:
        html = pathlib.Path(tmp) / "icon.html"
        # Only the first match: the <svg> element's own size, not the tile's rectangle.
        html.write_text("<!doctype html><html><body style='margin:0;background:transparent'>"
                        + source.replace('width="512" height="512"', 'width="1024" height="1024"', 1) + "</body></html>")
        subprocess.run([sys.executable, render_py, str(html), "-o", str(out), "--size", "1024x1024", "--transparent"],
                       check=True, stdout=subprocess.DEVNULL)
    return Image.open(out).convert("RGBA")

with tempfile.TemporaryDirectory() as tmp:
    tmp = pathlib.Path(tmp)
    tile = render(svg, tmp / "tile.png")
    mac = render(mac_svg, tmp / "mac.png")
    size = lambda im, s: im.resize((s, s), Image.LANCZOS)
    tile.save(DIR / "gridcraft-1024.png")
    # The runtime Dock icon on macOS, on Apple's grid.
    size(mac, 512).save(DIR / "gridcraft-macos-512.png")
    for s in (16, 24, 32, 48, 64, 128, 256, 512):
        d = DIR / "hicolor" / f"{s}x{s}" / "apps"
        d.mkdir(parents=True, exist_ok=True)
        size(tile, s).save(d / f"{ID}.png")
    shutil.copy(DIR / "gridcraft.svg", DIR / "hicolor" / "scalable" / "apps" / f"{ID}.svg")
    tile.save(DIR / "gridcraft.ico", sizes=[(s, s) for s in (16, 20, 24, 32, 40, 48, 64, 128, 256)])
    iconset = tmp / "gridcraft.iconset"
    iconset.mkdir()
    for s in (16, 32, 128, 256, 512):
        size(mac, s).save(iconset / f"icon_{s}x{s}.png")
        size(mac, s * 2).save(iconset / f"icon_{s}x{s}@2x.png")
    subprocess.run(["iconutil", "-c", "icns", "-o", str(DIR / "gridcraft.icns"), str(iconset)], check=True)
    # The Nightly files (gridcraft-nightly.*) are upstream's and left alone: this fork ships no
    # Nightly, and upstream's packaging/nightly-icons.py checks them against their provenance.
print("icons written to", DIR)
