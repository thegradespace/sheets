#!/usr/bin/env python3
"""Builds Gradespace Sheets' UI icons (crates/ui-egui/icons/*.svg) in one style: soft duotone.

Adapted from Gradespace Write's scripts/gs-ui-icons.py, so both apps draw one icon family. Most icons are Phosphor
Icons duotone (MIT, https://phosphoricons.com), adapted: the outline takes the interface ink (currentColor), and
Phosphor's fill layer (raised to 30 %) becomes the `accent` part, which the app tints with the theme's accent.
Small control glyphs (chevrons, check, close, plus, minus) use Phosphor's regular weight, which is the duotone
outline without its fill: at 10 px a filled triangle or a tinted square behind a check reads as noise. Where
Phosphor has nothing that fits, the icon is drawn here on the same 256 grid: 16-unit strokes with round caps and
joins, turned into filled outlines as Phosphor's are, and the same 30 % accent fill. A few icons get a badge
(plus, check, cross, arrow) in the bottom-right corner, cut out of the base icon. Colour that carries meaning (a
delete cross, a spelling tick) stays a `fixed` part in its own colour.

Not built here: icons drawn on the sheet (`icons::paint_on_sheet`) and the few `Icon`s listed in MAPPING.md as
kept in code; `crates/ui-egui/src/icons.rs` draws those.

    uv run --with skia-pathops --with fonttools scripts/gs-ui-icons.py PHOSPHOR_CORE_DIR

writes the icons, `crates/ui-egui/icons/MAPPING.md`, the include table `crates/ui-egui/src/icons/svg_table.rs`
and the icon rows of ATTRIBUTION.md.
"""

import re
import sys
from pathlib import Path

import pathops
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.svgLib.path import parse_path

ROOT = Path(__file__).resolve().parent.parent
ICONS = ROOT / "crates/ui-egui/icons"
TABLE = ROOT / "crates/ui-egui/src/icons/svg_table.rs"
GREEN, RED = "#2E8B57", "#D13B3B"
SOFT = "0.3"  # our fill opacity (Phosphor draws 0.2; 0.3 reads in dark mode)

# ---------------------------------------------------------------------------------------------------------------
# Paths


def path_of(d, dx=0.0, dy=0.0, scale=1.0):
    path = pathops.Path()
    pen = path.getPen()
    if dx or dy or scale != 1.0:
        pen = TransformPen(pen, (scale, 0, 0, scale, dx, dy))
    parse_path(d, pen)
    path.fillType = pathops.FillType.WINDING
    return path


def d_of(path):
    pen = SVGPathPen(None, ntos=lambda v: ("%.2f" % v).rstrip("0").rstrip("."))
    path.draw(pen)
    return pen.getCommands()


def stroked(d, width=16.0):
    path = path_of(d)
    path.stroke(width, pathops.LineCap.ROUND_CAP, pathops.LineJoin.ROUND_JOIN, 4)
    path.convertConicsToQuads()
    return pathops.simplify(path, fix_winding=True)


def union(paths):
    out = pathops.Path()
    for p in paths:
        out = pathops.op(out, p, pathops.PathOp.UNION, fix_winding=True)
    return out


def minus(a, b):
    return pathops.op(a, b, pathops.PathOp.DIFFERENCE, fix_winding=True)


def rect(x, y, w, h, r=8):
    return (f"M{x + r} {y} H{x + w - r} A{r} {r} 0 0 1 {x + w} {y + r} V{y + h - r} A{r} {r} 0 0 1 {x + w - r} {y + h} "
            f"H{x + r} A{r} {r} 0 0 1 {x} {y + h - r} V{y + r} A{r} {r} 0 0 1 {x + r} {y} Z")


def circle(cx, cy, r):
    return f"M{cx - r} {cy} A{r} {r} 0 1 0 {cx + r} {cy} A{r} {r} 0 1 0 {cx - r} {cy} Z"


# An icon is a list of parts: (kind, path, colour, opacity); kind is "accent", "ink" or "fixed".


def phosphor(name, dx=0.0, dy=0.0, scale=1.0, weight="duotone"):
    text = (PHOSPHOR / weight / (f"{name}-duotone.svg" if weight == "duotone" else f"{name}.svg")).read_text()
    parts = []
    for attrs in re.findall(r"<path ([^>]*)/>", text):
        d = re.search(r'\bd="([^"]*)"', attrs).group(1)
        kind = "accent" if 'opacity="0.2"' in attrs else "ink"
        parts.append([kind, path_of(d, dx, dy, scale), None, SOFT if kind == "accent" else None])
    return parts


def drawn(strokes, fills=(), fixed=()):
    """Strokes in the ink, fills in the soft accent, fixed (d, colour, stroke?) parts."""
    parts = [["accent", union([path_of(f) for f in fills]), None, SOFT]] if fills else []
    parts.append(["ink", union([stroked(s) for s in strokes]), None, None])
    for d, colour, is_stroke in fixed:
        parts.append(["fixed", stroked(d) if is_stroke else path_of(d), colour, None])
    return parts


BADGE = (192, 192)
BADGE_GLYPHS = {
    "plus": ["M192 164 V220", "M164 192 H220"],
    "minus": ["M164 192 H220"],
    "check": ["M166 194 L184 212 L218 174"],
    "x": ["M170 170 L214 214", "M214 170 L170 214"],
    "right": ["M164 192 H218", "M196 170 L218 192 L196 214"],
    "left": ["M220 192 H166", "M188 170 L166 192 L188 214"],
    "up": ["M192 220 V166", "M170 188 L192 166 L214 188"],
    "down": ["M192 164 V218", "M170 196 L192 218 L214 196"],
}


def badge(parts, glyph, colour=None):
    """`parts` with a round hole in the bottom-right corner and `glyph` drawn in it, in the ink or `colour`."""
    hole = path_of(circle(*BADGE, 60))
    out = [[k, minus(p, hole), c, o] for k, p, c, o in parts]
    mark = union([stroked(s) for s in BADGE_GLYPHS[glyph]]) if glyph != "dot" else path_of(circle(*BADGE, 30))
    out.append(["fixed" if colour else "ink", mark, colour, None])
    return out


# ---------------------------------------------------------------------------------------------------------------
# Our own drawings, on the 256 grid

PAGE = rect(48, 32, 160, 192, 12)


def dots(points, r=10):
    return [["ink", union([path_of(circle(x, y, r)) for x, y in points]), None, None]]


def page_break():
    return drawn(
        ["M48 100 V44 A12 12 0 0 1 60 32 H196 A12 12 0 0 1 208 44 V100", "M48 156 V212 A12 12 0 0 0 60 224 H196 A12 12 0 0 0 208 212 V156",
         "M32 128 H64", "M112 128 H144", "M192 128 H224"],
        ["M48 100 V44 A12 12 0 0 1 60 32 H196 A12 12 0 0 1 208 44 V100 Z", "M48 156 V212 A12 12 0 0 0 60 224 H196 A12 12 0 0 0 208 212 V156 Z"],
    )


def decimals(more):
    """Increase or Decrease Decimal: a point and two zeros under an arrow that runs left (more) or right (fewer)."""
    arrow = ["M200 64 H64", "M92 36 L64 64 L92 92"] if more else ["M56 64 H192", "M164 36 L192 64 L164 92"]
    zeros = [rect(88, 128, 56, 88, 28), rect(168, 128, 56, 88, 28)]
    return drawn(arrow + zeros, zeros) + dots([(48, 204)], 14)


DRAWN = {
    # The bottom border under a faint grid, as the Borders button's default.
    "borders": lambda: drawn([rect(40, 40, 176, 176, 12), "M40 216 H216"], [rect(40, 40, 176, 176, 12)]) + dots(
        [(128, 76), (128, 108), (128, 148), (128, 180), (76, 128), (108, 128), (148, 128), (180, 128)], 8),
    "borderThick": lambda: [["accent", path_of(rect(40, 40, 176, 176, 12)), None, SOFT],
                            ["ink", minus(path_of(rect(28, 28, 200, 200, 20)), path_of(rect(60, 60, 136, 136, 4))), None, None]],
    # The letter A; the ribbon draws the chosen colour as a bar under it.
    "fontColor": lambda: drawn(["M72 184 L128 48 L184 184", "M94 132 H162"], ["M94 132 L128 48 L162 132 Z"]),
    "wrap": lambda: drawn(["M40 64 H216", "M40 128 H176 A36 36 0 0 1 176 200 H120", "M148 172 L120 200 L148 228", "M40 200 H80"],
                          [rect(32, 104, 152, 48, 12)]),
    "comma": lambda: [["ink", union([path_of(circle(128, 120, 26)), stroked("M150 124 Q152 176 108 208", 24)]), None, None]],
    "decimalMore": lambda: decimals(True),
    "decimalFewer": lambda: decimals(False),
    "pageBreak": page_break,
    "margins": lambda: drawn([PAGE, "M88 32 V224", "M168 32 V224", "M48 72 H208", "M48 184 H208"], [rect(88, 72, 80, 112, 0)]),
    "header": lambda: drawn([PAGE, "M48 84 H208", "M80 124 H176", "M80 156 H176", "M80 188 H144"], [rect(48, 32, 160, 52, 12)]),
    "footer": lambda: drawn([PAGE, "M48 172 H208", "M80 68 H176", "M80 100 H176", "M80 132 H144"], [rect(48, 172, 160, 52, 12)]),
}


# ---------------------------------------------------------------------------------------------------------------
# Every icon: a Phosphor name, or a function building its parts. MAPPING.md is written from this table. The key
# is the file name and, with "gs." before it, the icon's id; `crates/ui-egui/src/icons.rs` names an `Icon`'s file.


def P(name, how=None):
    return ("phosphor", name, how)


def R(name):
    """Phosphor's regular weight: the outline alone, for small control glyphs."""
    return ("regular", name, None)


def B(base, glyph, colour=None):
    return ("badge", base, (glyph, colour))


def D(note=""):
    return ("drawn", None, note)


MAP = {
    # Clipboard and font
    "paste": P("clipboard"), "cut": P("scissors"), "copy": P("copy"), "formatPainter": P("paint-brush-household"),
    "bold": P("text-b"), "italic": P("text-italic"), "underline": P("text-underline"), "strike": P("text-strikethrough"),
    "borders": D("bottom border under a dotted grid"), "borderAll": P("grid-four"), "borderNone": P("selection"),
    "borderOutside": P("square"), "borderThick": D("thick outside border"), "fill": P("paint-bucket"),
    "fontColor": D("letter A; the ribbon draws the colour bar"),
    # Alignment and number
    "alignTop": P("align-top"), "alignMiddle": P("align-center-vertical"), "alignBottom": P("align-bottom"),
    "alignLeft": P("text-align-left"), "alignCenter": P("text-align-center"), "alignRight": P("text-align-right"),
    "orientation": P("angle"), "indentDec": P("text-outdent"), "indentInc": P("text-indent"), "wrap": D("lines with a return arrow"),
    "merge": P("arrows-in-line-horizontal"), "currency": P("currency-dollar"),
    "currencyPound": P("currency-gbp"), "currencyEuro": P("currency-eur"), "currencyNaira": P("currency-ngn"),
    "percent": P("percent"), "comma": D("a comma"),
    "decimalMore": D("arrow left over .00"), "decimalFewer": D("arrow right over .00"),
    # Styles, cells, editing
    "condFormat": P("chart-bar-horizontal"), "formatTable": P("rows"), "cellStyles": P("swatches"),
    "insert": B("table", "plus"), "delete": B("table", "x", RED), "format": P("paint-brush-broad"),
    "sum": P("sigma"), "fillDown": P("arrow-fat-line-down"), "eraser": P("eraser"), "sortFilter": P("arrows-down-up"),
    "find": P("magnifying-glass"), "zoom": P("magnifying-glass-plus"), "undo": P("arrow-u-up-left"), "redo": P("arrow-u-up-right"),
    "save": P("floppy-disk"), "home": P("house"), "more": P("dots-three"),
    "chevronDown": R("caret-down"), "chevronUp": R("caret-up"), "chevronLeft": R("caret-left"), "chevronRight": R("caret-right"),
    "close": R("x"), "check": R("check"), "plus": R("plus"), "minus": R("minus"),
    # Form controls
    "checkbox": P("check-square"), "button": P("cursor-click"), "slider": P("sliders-horizontal"), "spin": P("caret-up-down"),
    "function": P("function"),
    # Views and pages
    "normal": P("grid-nine"), "pageLayout": P("article"), "pageBreak": D("a page cut by a dashed line"), "paper": P("file"),
    "sheet": P("table"), "sheetList": P("list-bullets"),
    # Insert
    "table": B("table", "plus"), "pivotTable": B("table", "right"), "chart": P("chart-bar"), "chartLine": P("chart-line"),
    "chartPie": P("chart-pie-slice"), "chartScatter": P("chart-scatter"), "sparkline": P("chart-line-up"), "picture": P("image"),
    "shapes": P("shapes"), "link": P("link"), "comment": P("chat-centered"), "note": P("note"), "textBox": P("textbox"),
    "wordArt": P("flag-banner"), "icons": P("smiley"), "symbol": P("at"), "equation": P("radical"),
    # Formulas and data
    "name": P("tag"), "trace": P("flow-arrow"), "calc": P("calculator"), "filter": P("funnel"), "sortAsc": P("sort-ascending"),
    "sortDesc": P("sort-descending"), "duplicates": B("copy", "x", RED), "textColumns": P("text-columns"), "validation": P("list-checks"),
    "group": P("plus-square"), "ungroup": P("minus-square"), "subtotal": B("rows", "plus"),
    # Review, view, page layout
    "lock": P("lock"), "spell": B("text-aa", "check", GREEN), "freeze": P("snowflake"), "theme": P("palette"),
    "margins": D("a page with its margins"), "orient": P("device-rotate"), "sheetRtl": B("table", "left"), "printArea": P("frame-corners"),
    "gridlines": P("grid-nine"),
    # Automate, File and chrome
    "script": P("code"), "pen": P("pen"), "share": P("export"), "settings": P("gear"), "appearance": P("circle-half"),
    "book": P("table"), "folder": P("folder"),
    "fnRecent": P("star"), "fnFinancial": P("coins"), "fnLogical": P("question"), "fnText": P("text-aa"), "fnDateTime": P("clock"),
    "fnLookup": P("magnifying-glass"), "fnMath": P("math-operations"), "fnMore": P("dots-three-circle"),
    "header": D("a page with its top band"), "footer": D("a page with its bottom band"), "pageNumber": P("number-square-one"),
    "pageCount": P("hash"), "calendar": P("calendar-blank"), "clock": P("clock"), "fileName": P("file-text"),
    "back": P("arrow-circle-left"), "newFile": P("file-plus"), "openFolder": P("folder-open"), "info": P("info"), "warning": P("warning"), "help": P("question"), "history": P("clock-counter-clockwise"), "assistant": P("robot"), "print": P("printer"),
    "account": P("user-circle"), "quickAnalysis": P("presentation-chart"), "macro": P("file-code"),
    "relative": P("arrow-elbow-down-right"), "collapse": P("arrows-in-simple"), "expand": P("arrows-out-simple"), "play": P("play"),
    "step": P("arrow-line-down"), "continue": P("skip-forward"), "runTo": P("arrow-line-right"),
}
# Gradespace's rule: no sparkle, magic or four-point-star icon of any kind.
BANNED = {"sparkle", "magic-wand", "star-four", "lightning-a", "shooting-star"}
# `Icon`s drawn in code, and why (MAPPING.md lists them).
KEPT = {
    "Record": "a ring round the recording dot, in the theme's recording red, which follows light and dark",
    "StopSquare": "the macro debugger's Stop, a square in the theme's recording red",
}


def build(name):
    kind, base, how = MAP[name]
    if kind == "phosphor":
        return phosphor(base)
    if kind == "regular":
        return phosphor(base, weight="regular")
    if kind == "badge":
        return badge(phosphor(base), *how)
    return DRAWN[name]()


def svg(parts):
    rows = []
    for kind, path, colour, opacity in parts:
        d = d_of(path)
        if not d:
            continue
        cls = {"accent": ' class="accent"', "fixed": ' class="fixed"', "ink": ""}[kind]
        fill = colour or ("#1E6FD9" if kind == "accent" else "currentColor")
        op = f' opacity="{opacity}"' if opacity else ""
        rows.append(f'  <path d="{d}" fill="{fill}"{cls}{op}/>')
    return '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" width="20" height="20">\n' + "\n".join(rows) + "\n</svg>\n"


def main():
    global PHOSPHOR
    PHOSPHOR = Path(sys.argv[1]) / "assets"
    for name, (kind, base, _) in MAP.items():
        assert base not in BANNED, name
    ICONS.mkdir(exist_ok=True)
    for old in ICONS.glob("*.svg"):
        if old.stem not in MAP:
            old.unlink()
    names = sorted(MAP)
    for name in names:
        (ICONS / f"{name}.svg").write_text(svg(build(name)))
    write_table(names)
    write_mapping(names)
    write_attribution(names)


def source_of(name):
    kind, base, how = MAP[name]
    if kind == "drawn":
        return "drawn" + (f" ({how})" if how else ""), "Gradespace Ltd, original"
    if kind == "badge":
        glyph, colour = how
        return f"`{base}` with a {glyph} badge" + (" in a fixed colour" if colour else ""), "Phosphor Icons (MIT), adapted"
    if kind == "regular":
        return f"`{base}` (regular weight)", "Phosphor Icons (MIT), adapted"
    return f"`{base}`", "Phosphor Icons (MIT), adapted"


def write_table(names):
    rows = ["//! Generated by `scripts/gs-ui-icons.py`: one row per file in `crates/ui-egui/icons/`, the icon's id and its",
            "//! document. Do not edit by hand.", "", "pub(super) static TABLE: &[(&str, &[u8])] = &["]
    rows += [f'    ("gs.{n}", include_bytes!("../../icons/{n}.svg")),' for n in names]
    rows.append("];")
    TABLE.parent.mkdir(exist_ok=True)
    TABLE.write_text("\n".join(rows) + "\n")


def write_mapping(names):
    rows = ["# Icon mapping", "",
            "Each UI icon file, and where its drawing comes from. Built by `scripts/gs-ui-icons.py` (soft duotone: Phosphor Icons",
            "duotone, MIT, adapted; our own drawings on the same 256 grid). Licence: `LICENSE-phosphor.txt`.", "",
            "| Icon | Phosphor | Source |", "| --- | --- | --- |"]
    for name in names:
        how, who = source_of(name)
        rows.append(f"| `{name}` | {how} | {who} |")
    rows += ["", "## Kept in code", "",
             "These `Icon`s are still drawn in `crates/ui-egui/src/icons.rs`. So is every icon placed on the sheet",
             "(`icons::paint_on_sheet`: chart and table buttons, cell pictures, the filter arrow), which keeps the light colours.", "",
             "| Icon | Why |", "| --- | --- |"]
    rows += [f"| `{k}` | {v} |" for k, v in KEPT.items()]
    (ICONS / "MAPPING.md").write_text("\n".join(rows) + "\n")


ROW = re.compile(r"\| `crates/ui-egui/icons/([^`]+)\.svg` \|")


def write_attribution(names):
    path = ROOT / "ATTRIBUTION.md"
    lines = [l for l in path.read_text().splitlines() if not ROW.match(l)]
    rows = []
    for name in names:
        how, who = source_of(name)
        if who.startswith("Phosphor"):
            rows.append(f"| `crates/ui-egui/icons/{name}.svg` | Phosphor Icons, adapted by Gradespace Ltd | https://github.com/phosphor-icons/core "
                        f"(2.1.1, {how}) | MIT (licence text in crates/ui-egui/icons/LICENSE-phosphor.txt) | soft duotone UI icon |")
        else:
            rows.append(f"| `crates/ui-egui/icons/{name}.svg` | Gradespace Ltd | original, drawn in `scripts/gs-ui-icons.py` | MIT OR Apache-2.0 | soft duotone UI icon |")
    # The icon rows close the table: after its last row.
    at = max(i for i, l in enumerate(lines) if l.startswith("| ")) + 1
    lines[at:at] = rows
    path.write_text("\n".join(lines) + "\n")


if __name__ == "__main__":
    main()
