#!/usr/bin/env bash
# Build Siftshot for macOS and package it (run ON the Mac):
#   Siftshot.app (+ siftshot-cli inside) → Velopack (self-update feed + .pkg) → a drag-to-Applications DMG.
#
#   scripts/package-mac.sh [version]      # default: the app's Cargo.toml version
#
# Output: target/velopack-mac/ (Velopack feed: SiftshotApp-osx-Portable.zip, .pkg, nupkgs, releases.osx.json)
#         target/velopack-mac/Siftshot-<version>.dmg
# Needs: Xcode + Metal toolchain, CMake (uv tool install cmake), cargo tauri, ~/.dotnet + vpk, uv (for dmgbuild).
# Delta updates need `zstd` on PATH (skipped without it). Signing is ad-hoc for now (docs/adr/0002). app/dist must be built first (on the PC; see CLAUDE.md).
set -euo pipefail
export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$HOME/.dotnet/tools:$PATH" DOTNET_ROOT="$HOME/.dotnet" MACOSX_DEPLOYMENT_TARGET=14.0
ROOT=$(cd "$(dirname "$0")/.." && pwd)
VERSION=${1:-$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml")}
cd "$ROOT"
cargo build -q --release --bin siftshot
(cd app && cargo tauri build --bundles app -c '{"build":{"beforeBuildCommand":""},"bundle":{"active":true}}' >/dev/null)
APP=target/release/bundle/macos/Siftshot.app
cp target/release/siftshot "$APP/Contents/MacOS/siftshot-cli"
codesign --force --deep --sign - "$APP"

OUT=target/velopack-mac
mkdir -p "$OUT"
# Rebuilding a version that's already in the feed: start that feed over (Velopack refuses duplicates).
if grep -q "\"Version\": *\"$VERSION\"" "$OUT/releases.osx.json" 2>/dev/null || grep -q "\"Version\":\"$VERSION\"" "$OUT/releases.osx.json" 2>/dev/null; then
  echo "version $VERSION already packed: clearing $OUT"; rm -rf "$OUT"; mkdir -p "$OUT"
fi
vpk pack --packId SiftshotApp --packVersion "$VERSION" --packTitle Siftshot --packAuthors "siftshot contributors" \
  --packDir "$APP" --mainExe Siftshot --bundleId io.github.siftshot --icon "$APP/Contents/Resources/Siftshot.icns" \
  --outputDir "$OUT" --noInst $(command -v zstd >/dev/null || echo "--delta None") > "$OUT/vpk.log" 2>&1 \
  || { grep -E "ERR|FTL" "$OUT/vpk.log"; exit 1; }
grep -E "WRN|Finished" "$OUT/vpk.log" || true

# The DMG holds the Velopack-prepared app (it can update itself from wherever it's dragged).
STAGE=$(mktemp -d)
ditto -x -k "$OUT/SiftshotApp-osx-Portable.zip" "$STAGE"
# Velopack adds UpdateMac + sq.version after signing; seal the bundle again (ad-hoc until Developer ID).
xattr -cr "$STAGE/Siftshot.app"
codesign --force --deep --sign - "$STAGE/Siftshot.app"
codesign --verify --deep --strict "$STAGE/Siftshot.app"
DMG="$OUT/Siftshot-$VERSION.dmg"
rm -f "$DMG"
uvx --quiet dmgbuild -s app/installer/dmg_settings.py -D app="$STAGE/Siftshot.app" -D background=app/installer/dmg-background.png "Siftshot" "$DMG"
rm -rf "$STAGE"
ls -la "$OUT"
