#!/usr/bin/env bash
# Render dmg-background.html → dmg-background.png (640×400) and dmg-background@2x.png (1280×800) with headless Edge (from WSL).
set -euo pipefail
cd "$(dirname "$0")"
T=$(wslpath -u "$(cmd.exe /c 'echo %TEMP%' 2>/dev/null | tr -d '\r')")/siftshot-dmg
mkdir -p "$T" && cp dmg-background.html "$T/"
EDGE="/mnt/c/Program Files (x86)/Microsoft/Edge/Application/msedge.exe"
for s in 1 2; do
  "$EDGE" --headless=new --disable-gpu --hide-scrollbars --force-device-scale-factor=$s --window-size=640,400 \
    --screenshot="$(wslpath -w "$T/bg$s.png")" "file:///$(wslpath -w "$T/dmg-background.html" | tr '\\' /)" >/dev/null 2>&1
done
cp "$T/bg1.png" dmg-background.png && cp "$T/bg2.png" dmg-background@2x.png
echo rendered
