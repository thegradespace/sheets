#!/usr/bin/env bash
# Checks that this fork presents itself as Gradespace Sheets, not as upstream's product.
#
# Upstream's brand terms (docs/brand/LICENSE-brand.txt) require forks to remove the ArtCraft and
# GridCraft names and logos from what users see, and allow the plain statement of origin
# "based on GridCraft by the ArtCraft team". This script checks the parts a grep can see; the
# tests `brand::` (run here too unless GS_BRAND_SKIP_TESTS=1) check the text the running
# interface shows in every language and that the theme file is valid.
#
# Not checked, on purpose: crate, binary, file and environment-variable names (gridcraft-*,
# GRIDCRAFT_*), comments, developer docs and the Nightly channel's scripts (this fork ships no
# Nightly). They are code identifiers or not shipped, and renaming them would make every upstream
# release a conflict.
#
#   scripts/gs-brand-check.sh        exit 0 = clean, 1 = something still carries upstream's brand
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
fail=0
bad() { echo "FAIL  $*"; fail=1; }
ok() { echo "ok    $*"; }

# 1. Upstream's logo files are gone, and nothing builds them in.
if compgen -G "docs/brand/artcraft-*" >/dev/null; then bad "upstream logo files remain in docs/brand/"; else ok "no upstream logo files"; fi
if git grep -qE 'docs/brand/artcraft' -- '*.rs' '*.html' '*.md' '*.sh' ':!ATTRIBUTION.md' ':!scripts/gs-brand-check.sh'; then bad "something still refers to upstream's logo files"; else ok "nothing refers to upstream's logo files"; fi

# 2. The app icon is ours.
if grep -q "Gradespace Sheets" assets/app-icon/gridcraft.svg && cmp -s assets/app-icon/gridcraft.svg assets/app-icon/hicolor/scalable/apps/com.gradespace.sheets.svg; then
  ok "app icon is the Gradespace Sheets icon"; else bad "assets/app-icon/gridcraft.svg is not the Gradespace Sheets icon (run scripts/gs-icons.py)"; fi

# 3. No string in the sources still carries upstream's product names where our renaming tool
#    would change it (it skips comments, translation keys and catalogs, byte strings, the origin and
#    copyright lines, and lines marked `brand-ok:`), and nothing points people at upstream's
#    website or chat.
if left=$(python3 scripts/gs-rebrand.py --check); then ok "no string names upstream's product"; else bad "strings still name upstream's product: run scripts/gs-rebrand.py"; echo "$left" | head -20 | sed 's/^/        /'; fi
links=$(git grep -nE '"[^"]*(getartcraft\.com|discord\.gg/artcraft)[^"]*"' -- '*.rs' ':!crates/ui-egui/src/i18n/*' \
  | grep -vE '^[^:]+/(tests?|benches)/|^[^:]+/[a-z_]*tests?\.rs:' | grep -vE '^[^:]+:[0-9]+:\s*//' | grep -v 'brand-ok:' || true)
if [ -n "$links" ]; then bad "links to upstream's website or chat remain:"; echo "$links" | cut -c1-200 | sed 's/^/        /'; else ok "no link to upstream's website or chat"; fi
if grep -q 'pub const COMMUNITY_CHAT: bool = false;' crates/ui-egui/src/brand.rs && ! grep -qi 'discord' apps/gridcraft/src/native_menu.rs crates/ui-egui/src/dialogs/about.rs; then
  ok "no community chat menu item or link"; else bad "upstream's Discord is still offered"; fi

# 4. The updater cannot contact upstream: the desktop app never starts a check at start-up, and
#    every check is answered locally.
if grep -q 'app.start_update_check()' apps/gridcraft/src/main.rs; then bad "apps/gridcraft starts upstream's update check at start"; else ok "start-up update check is off"; fi
if grep -q 'fn gradespace_check' crates/ui-egui/src/updates_ui.rs && grep -q 'with_source(gradespace_check())' crates/ui-egui/src/updates_ui.rs; then
  ok "update checks are answered locally"; else bad "update checks still ask upstream's servers"; fi

# 5. The Mac bundle is ours, and the packaging scripts build the bundle the plist describes.
plist=packaging/macos/Info.plist.in
if grep -q '<string>Gradespace Sheets</string>' "$plist" && grep -q '<string>com.gradespace.sheets</string>' "$plist" && ! grep -q 'ai.storyteller' "$plist" \
  && grep -q '<string>GradespaceSheets</string>' "$plist"; then
  ok "Mac bundle is named Gradespace Sheets (com.gradespace.sheets)"; else bad "$plist still carries upstream's name or id"; fi
if grep -q 'Contents/MacOS/Gradespace Sheets"' packaging/macos/package.sh scripts/gs-mac-app.sh && grep -q 'GradespaceSheets.icns' packaging/macos/package.sh \
  && ! grep -qE 'GridCraft\.app|dmg/background\.tiff' packaging/macos/package.sh; then
  ok "Mac packaging uses the bundle's names and not upstream's DMG background"; else bad "packaging/macos/package.sh does not match Info.plist.in, or still ships upstream's DMG background"; fi

# 6. Settings live in our own folder; the old one is only copied from.
if grep -q 'Application Support/Gradespace Sheets' apps/gridcraft/src/app_dirs.rs && grep -q 'fn adopt_upstream_settings' apps/gridcraft/src/app_dirs.rs \
  && grep -q 'app_dirs::adopt_upstream_settings()' apps/gridcraft/src/main.rs; then
  ok "settings folder is Gradespace Sheets' own, and the old one is copied, not moved"; else bad "settings folder is still upstream's"; fi

# 7. The origin is stated, as upstream's terms ask, and the copyright notices are kept.
if grep -q 'based on GridCraft by the ArtCraft team' crates/ui-egui/src/brand.rs && grep -q 'crate::brand::ORIGIN' crates/ui-egui/src/dialogs/about.rs \
  && grep -q 'ArtCraft Team and the GridCraft contributors' LICENSE-MIT NOTICE; then
  ok "origin is stated and upstream's copyright kept"; else bad "the statement of origin or upstream's copyright notice is missing"; fi

# 8. The other places people meet the name before the app opens.
if grep -q '^# Gradespace Sheets' README.md && ! grep -qE 'artcraft-logo|getartcraft\.com|discord\.gg' README.md; then ok "README presents Gradespace Sheets"; else bad "README.md still presents upstream's product"; fi
if grep -q '<title>Gradespace Sheets</title>' apps/gridcraft-web/index.html && ! grep -q 'GridCraft' apps/gridcraft-web/index.html; then ok "browser page is titled Gradespace Sheets"; else bad "apps/gridcraft-web/index.html is still titled for upstream"; fi
if ! grep -q '^description = "GridCraft' apps/gridcraft/Cargo.toml apps/gridcraft-cli/Cargo.toml apps/gridcraft-web/Cargo.toml; then
  ok "the programs describe Gradespace Sheets"; else bad "a program's description still names upstream's product"; fi
if grep -q '"CompanyName", "Gradespace Ltd"' apps/gridcraft/build.rs && ! grep -q 'Learning Machines' apps/gridcraft/build.rs; then
  ok "Windows program names Gradespace Ltd"; else bad "Windows version resource still names upstream's company"; fi
if grep -q 'brand::theme()' crates/ui-egui/src/framework.rs && grep -q '0x24, 0x1A, 0xD0' crates/ui-egui/src/theme.rs; then
  ok "the interface uses the Gradespace colours"; else bad "the Gradespace theme is not applied"; fi

# 9. Windows and Linux packaging.
if python3 scripts/gs-packaging.py --check >/dev/null 2>&1; then ok "Windows and Linux packaging carry our names, links, upgrade code and app id"; else bad "Windows or Linux packaging still has upstream names (run scripts/gs-packaging.py)"; fi

# 10. No sparkle or magic-wand icons (Gradespace's rule).
if git grep -nE '"(sparkles|sparkle|wand_sparkles|wand-sparkles|wand)"|✨|✦|✧' -- '*.rs' '*.svg' | grep -q .; then
  bad "a sparkle or magic-wand icon is used"; else ok "no sparkle or magic-wand icons"; fi

# 11. The theme file parses as JSON (the test below checks it is a valid theme).
if python3 -c 'import json,sys; json.load(open(sys.argv[1]))' crates/ui-egui/src/gradespace-theme.json 2>/dev/null; then ok "theme file is JSON"; else bad "crates/ui-egui/src/gradespace-theme.json does not parse"; fi

# 12. What the running interface shows.
if [ "${GS_BRAND_SKIP_TESTS:-0}" != 1 ]; then
  log="${TMPDIR:-/tmp}/gs-brand-test.log"
  if cargo test -q -p gridcraft-ui-egui --lib brand:: >"$log" 2>&1 && grep -qE 'test result: ok\. [1-9]' "$log"; then ok "interface text and theme tests pass"; else bad "interface text tests fail or did not run (see $log)"; fi
fi

[ "$fail" = 0 ] && echo "brand check: clean" || echo "brand check: NOT clean"
exit "$fail"
