# Gradespace Sheets

A spreadsheet for your own computer: it opens and saves Excel workbooks (.xlsx, .xlsm, .xlsb),
OpenDocument spreadsheets and CSV, with formulas, charts, PivotTables, conditional formatting,
macros and printing. It runs as a desktop app on macOS, Windows and Linux, and has a
command-line tool, `gridcraft-cli`.

Gradespace Sheets is based on GridCraft by the ArtCraft team. The spreadsheet engine, the
interface, the file handling and almost all of the code are theirs: see
[storytold/gridcraft](https://github.com/storytold/gridcraft). This fork is maintained by
Gradespace Ltd and is not affiliated with or endorsed by the ArtCraft team.

## What this fork changes

- **Gradespace names and look.** Our name, icon and the Gradespace colours in the light and dark
  themes. Files it saves name Gradespace Sheets as the application that wrote them.
- **No upstream services.** It never asks upstream's servers for updates (new versions come from
  Gradespace), and it offers no links to upstream's website or chat.
- **Your settings carry over.** On first start it copies the settings of an earlier GridCraft
  installation on macOS or Windows, and leaves that installation's own folder as it was.

## Status

Early. Version 0.20.0 follows upstream's stable release 0.20.0. Builds are not yet signed for
distribution: a build made with `scripts/gs-mac-app.sh` runs only on the Mac that built it. The
Windows installer and the Linux packages are built unsigned on GitHub, to check the packaging
(`.github/workflows/gs-installers.yml`).

Not rebranded yet, so do not use them: upstream's own Mac packaging and Nightly scripts
(`packaging/macos/`, `packaging/nightly-*`) and the DMG background. They still carry upstream's
names, ids and links.

## Build

Needs a current stable Rust toolchain.

```sh
cargo build --release -p gridcraft -p gridcraft-cli
scripts/gs-mac-app.sh            # assembles dist/Gradespace Sheets.app on a Mac
```

Crate, binary and environment-variable names keep upstream's `gridcraft` spelling so that
upstream releases merge cleanly.

## Following upstream

This fork follows upstream's stable releases. After merging one:

```sh
python3 scripts/gs-rebrand.py    # rename the product in any new strings
python3 scripts/gs-packaging.py  # our names and ids in the Windows and Linux packaging
scripts/gs-brand-check.sh        # fails if a name, logo or link of upstream's came back
```

Upstream's tests include some that depend on the fonts and language data installed on the
machine, so compare a failing test with an untouched checkout of the same upstream tag before
treating it as a regression.

## Licence

MIT or Apache-2.0, at your choice, the same as upstream: see [LICENSE-MIT](LICENSE-MIT),
[LICENSE-APACHE](LICENSE-APACHE), [NOTICE](NOTICE) and [ATTRIBUTION.md](ATTRIBUTION.md).

Copyright (c) 2026 ArtCraft Team and the GridCraft contributors. Gradespace changes copyright
(c) 2026 Gradespace Ltd.

The names "GridCraft" and "ArtCraft" and their logos belong to the ArtCraft team and are used
here only to state where this software comes from (see
[docs/brand/LICENSE-brand.txt](docs/brand/LICENSE-brand.txt)). "Gradespace" is a name of
Gradespace Ltd.
