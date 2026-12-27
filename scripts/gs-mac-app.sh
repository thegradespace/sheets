#!/usr/bin/env bash
# Assemble "Gradespace Sheets.app" from an existing release build, for trying it on this Mac.
#
#   scripts/gs-mac-app.sh [OUT_DIR]      default OUT_DIR: dist/
#
# Needs the release binaries already built (cargo build --release -p gridcraft -p gridcraft-cli).
# By default the app is ad-hoc signed, so it runs on the Mac that built it and nowhere else. Set
# GS_SIGN_IDENTITY="Developer ID Application: ..." to sign it with the Developer ID certificate
# instead. Other Macs still warn until the app is also notarised, which uploads it to Apple and is
# not done here.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/dist}"
TARGET="${CARGO_TARGET_DIR:-$ROOT/target}/release"
APP="$OUT/Gradespace Sheets.app"
VERSION="$(grep -m1 '^version' "$ROOT/Cargo.toml" | sed 's/.*"\(.*\)".*/\1/')"
SHA="$(git -C "$ROOT" rev-parse --short=12 HEAD 2>/dev/null || echo unknown)"

for bin in gridcraft gridcraft-cli; do
  [ -x "$TARGET/$bin" ] || { echo "error: $TARGET/$bin is missing: build it first" >&2; exit 1; }
done

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/Licences"
cp "$TARGET/gridcraft" "$APP/Contents/MacOS/Gradespace Sheets"
cp "$TARGET/gridcraft-cli" "$APP/Contents/MacOS/gridcraft-cli"
cp "$ROOT/assets/app-icon/gridcraft.icns" "$APP/Contents/Resources/GradespaceSheets.icns"
# The fallback fonts built into the app (craft-fonts) are under the SIL Open Font License, which
# asks that its text travels with them: one OFL-<family>.txt for each. The fonts come from
# CRAFT_FONTS_DIR, or from the checkout beside this repository that .cargo/config.toml names.
FONTS="${CRAFT_FONTS_DIR:-}"
if [[ -z "$FONTS" && -d "$ROOT/../craft-fonts/fonts" ]] && grep -qs CRAFT_FONTS_DIR "$ROOT/.cargo/config.toml"; then FONTS="$ROOT/../craft-fonts"; fi
if [[ -n "$FONTS" ]]; then
  for f in "$FONTS"/fonts/*/OFL.txt; do
    if [[ -f "$f" ]]; then cp "$f" "$APP/Contents/Resources/Licences/OFL-$(basename "$(dirname "$f")").txt"; fi
  done
fi
# Every licence the app must carry, in one folder: ours, and that of each package built into it.
python3 "$ROOT/scripts/gs-licences.py" gridcraft,gridcraft-cli "$APP/Contents/Resources/Licences"
sed -e "s/@VERSION@/$VERSION/g" -e "s/@SHORT_VERSION@/${VERSION%%-*}/g" -e "s/@BUILD_SHA@/$SHA/g" \
  "$ROOT/packaging/macos/Info.plist.in" >"$APP/Contents/Info.plist"
plutil -lint "$APP/Contents/Info.plist" >/dev/null
printf 'APPL????' >"$APP/Contents/PkgInfo"
if [ -n "${GS_SIGN_IDENTITY:-}" ]; then
  # Developer ID: hardened runtime and a secure timestamp on every program, inside out, as Apple's
  # notary service requires. This signs only; notarising (the upload to Apple) is a separate step.
  ENT="$ROOT/packaging/macos/entitlements.plist"
  codesign --force --options runtime --timestamp --entitlements "$ENT" --sign "$GS_SIGN_IDENTITY" "$APP/Contents/MacOS/gridcraft-cli"
  codesign --force --options runtime --timestamp --entitlements "$ENT" --sign "$GS_SIGN_IDENTITY" "$APP"
  codesign --verify --strict --deep "$APP"
else
  codesign --force --deep --sign - "$APP" 2>/dev/null
fi
echo "$APP"
