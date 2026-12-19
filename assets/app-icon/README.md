# Gradespace Sheets app icon

The Gradespace family's icon on the app's own colour: the white Gradespace ring and bar on a green
tile (`#17804A` to `#0B4A2A`), with a grid inside the ring, drawn in a pale green (`#C4F0D6`).
It is original geometry written by hand for this repository (`gridcraft.svg`); every other file
here is rendered from it by `scripts/gs-icons.py`. The file names keep upstream's `gridcraft`
spelling because the build scripts and packaging look for them.

The interface itself keeps the Gradespace blue accent; the green is the icon's only.

The Nightly files (`gridcraft-nightly.*`, `nightly-provenance.json`) are upstream's: this fork
ships no Nightly.

## Geometry

A 512 × 512 viewBox, clipped to a rounded square with `rx=112`. Windows and Linux use the full
tile. The macOS icons (`.icns`, `gridcraft-macos-512.png`) sit on Apple's grid: an 824/1024
body with a transparent margin.

## Files

| File | Use |
|---|---|
| `gridcraft.svg` | Canonical artwork; also `hicolor/scalable` |
| `gridcraft-1024.png` | 1024 px render of the full tile |
| `gridcraft-macos-512.png` | Runtime Dock icon on macOS (for `apps/gridcraft` to embed) |
| `gridcraft.icns` | macOS bundle icon (`CFBundleIconFile`) |
| `gridcraft.ico` | Windows exe icon, 16–256 px (embedded by `apps/gridcraft/build.rs`) |
| `hicolor/<size>/apps/com.gradespace.sheets.png` | Linux icon theme, 16–512 px; the 256 px one is also the runtime window icon on Windows and Linux |
| `hicolor/scalable/apps/com.gradespace.sheets.svg` | Linux scalable icon |
| `LICENSE.txt` | MIT OR Apache-2.0 |

The app ID is `com.gradespace.sheets`. It's used for the hicolor icon names, the Wayland app
ID and `packaging/linux/com.gradespace.sheets.desktop`.

## Regenerate

Edit `gridcraft.svg`, then run `packaging/icons.sh`. It needs `resvg`, and `iconutil` for the
`.icns` (macOS only). It packs the `.ico` with `cargo xtask ico`.

## Nightly channel

The nightly (`nightly-v1`) derivatives keep the artwork, geometry and the Mac padding unchanged and
change only the field colour: `#1f9d55` in the stable icon, `#14532d` in
`gridcraft-nightly.svg`. There is no letter, badge or crescent; the app and the Launcher name the
channel in text (`GridCraft Nightly`, the `ai.storyteller.gridcraft.nightly-v1` window id).

`gridcraft-nightly.svg` is the vector master. `packaging/nightly-icons.py` renders every frame from
it at its own size (never an upscale) and packs the nine-frame ICO and the eleven-slot ICNS; it
uses `resvg` when present, else a headless Chrome. Each output's SHA-256, the palette and the
method are recorded in [`nightly-provenance.json`](nightly-provenance.json), and
`python3 packaging/nightly-icons.py --check` verifies the committed files still match it.
