#!/usr/bin/env python3
"""Give the Windows installer and the Linux packages Gradespace's names and ids.

Upstream's packaging names the product, its maker, its links, its Windows upgrade
identity and its app id. A fork must not ship under any of those: the Windows
upgrade code in particular would make our installer replace upstream's program.

Run again after merging an upstream release:

    python3 scripts/gs-packaging.py          # change files
    python3 scripts/gs-packaging.py --check  # only report what is left

It renames files that carry the app id, then rewrites text. The program files keep
their names (gridcraft, gridcraft-cli), as on the Mac. The Mac bundle
(packaging/macos/Info.plist.in, package.sh) is kept by hand.
"""

import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

OLD_ID = "ai.storyteller.gridcraft"
NEW_ID = "com.gradespace.sheets"
OLD_UPGRADE = "5511327B-F305-41BE-92D0-EB84944E7C4D"
# Made once for Gradespace Sheets. Never change it after a release: Windows uses it to find
# the copy to update. Not upstream's, and not another Gradespace app's.
NEW_UPGRADE = "073B1E1F-25BA-4BC6-A653-D97E942836D0"
SOURCE = "https://github.com/thegradespace/sheets"

# Applied to every tracked text file: the app id is one identity across code and packaging.
# Not the Nightly channel's ids (ai.storyteller.gridcraft.nightly, .nightly-v1): upstream's shared
# library derives them from the app's machine name for its launcher, and this fork ships no Nightly.
OLD_ID_RE = re.compile(r"ai\.storyteller\.gridcraft(?!\.nightly|\\\.nightly)")
EVERYWHERE = [
    ('developer id="ai.storyteller"', 'developer id="com.gradespace"'),
]

# Applied only under packaging/windows and packaging/linux, in this order.
PACKAGING = [
    # Components: our own GUIDs, made once. The files they stand for live in our folder, not
    # upstream's, and Windows counts a component's users by GUID across every installed product,
    # so sharing upstream's would let one uninstall break the other. Never change them after a release.
    ("0507D4B6-12FF-4882-84E1-59083E74A4EB", "FCA084F2-79B6-40E1-A1E6-87DBF67D4C62"),
    (OLD_UPGRADE, NEW_UPGRADE),
    ("Learning Machines LLC", "Gradespace Ltd"),
    ("https://getartcraft.com/apps/gridcraft", SOURCE),
    ("https://discord.gg/artcraft", SOURCE + "/issues"),
    ("https://raw.githubusercontent.com/storytold/gridcraft/", "https://raw.githubusercontent.com/thegradespace/sheets/"),
    ("https://github.com/storytold/gridcraft", SOURCE),
    ("ghcr.io/storytold/gridcraft", "ghcr.io/thegradespace/sheets"),
    ("storytold/gridcraft", "thegradespace/sheets"),
    ("${GITHUB_ACTOR:-storytold}", "${GITHUB_ACTOR:-thegradespace}"),
    ("GridCraft maintainers <gridcraft@storyteller.ai>", "Gradespace Sheets maintainers <support@thegradespace.com>"),
    ("<gridcraft@storyteller.ai>", "<support@thegradespace.com>"),
    # The Flatpak may read the suite launcher's shared data folder; ours has no launcher yet, and
    # the folder is named after the suite.
    ("xdg-data/ArtCraft/versions", "xdg-data/Gradespace/versions"),
    ("ArtCraft Launcher", "Gradespace Suite"),
    ("GridCraft Nightly", "Gradespace Sheets Nightly"),
    # The app colour in the metainfo's branding is the icon's green.
    ("GridCraft green #1f9d55 / ink #147a40", "Gradespace Sheets green #17804A / ink #0B4A2A"),
]
# File-type ids must be one word. The registry key is the product's name as written, spaces and
# all: upstream's installer check looks for "Software\<name>". Identifiers spelt "Gridcraft"
# (WiX ids such as GridcraftExe) are not shown to anyone and keep their names.
PACKAGING_RE = [
    (re.compile(r"(Software\\+)GradespaceSheets\b(?!\.)"), r"\1Gradespace Sheets"),
    (re.compile(r"\bGridCraft\.(?=[A-Z])"), "GradespaceSheets."),
    (re.compile(r"\bGridCraft\b"), "Gradespace Sheets"),
    (re.compile(r"\bArtCraft\b"), "Gradespace"),
    # "Gradespace" is longer than eight letters, so the installer stores the folder as
    # "short|long". Upstream's check compared the whole field, which only worked for "ArtCraft".
    (re.compile(r"(\$\w+\['CraftSuiteFolder'\]\[1\]) -ne 'Gradespace'"), r"(\1 -split '\\|')[-1] -ne 'Gradespace'"),
]

PACKAGING_DIRS = ("packaging/windows/", "packaging/linux/")
# storytold/craft-* are upstream's own libraries, which we still fetch from them. Nightly scripts
# (this fork ships no Nightly) keep upstream's names, and the Nightly ids are upstream's library's.
LEFT = re.compile(r"GridCraft|ArtCraft(?!Launcher)|getartcraft|discord\.gg/artcraft|storytold(?!/craft-)|Learning Machines|ai\.storyteller(?!\.gridcraft\.nightly)|storyteller\.ai|" + OLD_UPGRADE)


def tracked() -> list[str]:
    out = subprocess.run(["git", "ls-files"], cwd=ROOT, check=True, capture_output=True, text=True).stdout
    return [line for line in out.splitlines() if line]


def rename_files(check: bool) -> int:
    count = 0
    for name in tracked():
        if OLD_ID not in name:
            continue
        count += 1
        if not check:
            subprocess.run(["git", "mv", name, name.replace(OLD_ID, NEW_ID)], cwd=ROOT, check=True)
    return count


def rewrite(name: str, text: str) -> str:
    text = OLD_ID_RE.sub(NEW_ID, text)
    for old, new in EVERYWHERE:
        text = text.replace(old, new)
    if name.startswith(PACKAGING_DIRS):
        for old, new in PACKAGING:
            text = text.replace(old, new)
        for pattern, new in PACKAGING_RE:
            text = pattern.sub(new, text)
    return text


def main() -> int:
    check = "--check" in sys.argv
    renamed = rename_files(check)
    changed = 0
    left: list[str] = []
    me = "scripts/gs-packaging.py"
    for name in tracked():
        path = ROOT / name
        if name == me or not path.is_file():
            continue
        try:
            raw = path.read_bytes()
            text = raw.decode("utf-8")
        except (UnicodeDecodeError, OSError):
            continue
        new = rewrite(name, text)
        if new != text:
            changed += 1
            if not check:
                # Keep the file's own line endings (some Windows scripts use CRLF).
                path.write_bytes(new.encode("utf-8"))
        if name.startswith(PACKAGING_DIRS) and "nightly" not in name:
            for number, line in enumerate(new.splitlines(), 1):
                if LEFT.search(line):
                    left.append(f"{name}:{number}: {line.strip()[:140]}")
    verb = "would change" if check else "changed"
    print(f"{verb}: {changed} file(s); files to rename: {renamed}; upstream names left in Windows and Linux packaging: {len(left)}")
    for line in left:
        print("  " + line)
    return 1 if (check and (changed or renamed)) else 0


if __name__ == "__main__":
    sys.exit(main())
