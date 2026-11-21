#!/usr/bin/env bash
# Build Siftshot for Windows and package it with Velopack (installer + update feed), from WSL/Linux.
#
#   scripts/package.sh [version]        # default: the app's Cargo.toml version
#
# Install id "SiftshotApp" (→ %LOCALAPPDATA%\SiftshotApp): "Siftshot" would share a folder with siftshot's data
# (%LOCALAPPDATA%\siftshot; Windows paths ignore case) and io.github.siftshot holds the WebView2 profile.
# Output: target/velopack/Releases/  (SiftshotApp-win-Setup.exe, the .nupkg, deltas, releases.win.json …)
# Publishing later = upload that folder's files to a GitHub release (see docs/adr/0002).
# Needs: mingw-w64 cross toolchain, node (frontend), .NET SDK + `dotnet tool install -g vpk`.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
VERSION=${1:-$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml")}
T=x86_64-pc-windows-gnu
export DOTNET_ROOT=${DOTNET_ROOT:-$HOME/.dotnet}
VPK=${VPK:-$HOME/.dotnet/tools/vpk}

cd "$ROOT/app/frontend" && /usr/bin/env node node_modules/vite/bin/vite.js build >/dev/null
cd "$ROOT"
cargo build -q --release --target $T --bin siftshot
cp target/$T/release/siftshot.exe target/$T/release/siftshot-cli.tmp
cargo build -q --release --target $T -p siftshot-app

P=target/velopack/pack
rm -rf "$P" && mkdir -p "$P"
cp target/$T/release/Siftshot.exe target/$T/release/WebView2Loader.dll "$P"/
mv target/$T/release/siftshot-cli.tmp "$P"/siftshot-cli.exe

"$VPK" "[win]" pack \
  --packId SiftshotApp --packVersion "$VERSION" --packTitle Siftshot --packAuthors "siftshot contributors" \
  --packDir "$P" --mainExe Siftshot.exe --icon app/icons/icon.ico \
  --splashImage app/installer/splash.png --splashProgressColor "#F0B23E" \
  --runtime win-x64 --framework webview2 --outputDir target/velopack/Releases
ls -la target/velopack/Releases
