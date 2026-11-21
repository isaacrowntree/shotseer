#!/usr/bin/env bash
# Render splash.html → splash.png with headless Edge (Windows, from WSL), so Segoe UI Variable is used.
set -euo pipefail
cd "$(dirname "$0")"
T=$(wslpath -u "$(cmd.exe /c 'echo %TEMP%' 2>/dev/null | tr -d '\r')")/siftshot-splash
mkdir -p "$T" && cp splash.html "$T/"
"/mnt/c/Program Files (x86)/Microsoft/Edge/Application/msedge.exe" --headless=new --disable-gpu --hide-scrollbars \
  --force-device-scale-factor=1 --window-size=560,340 --screenshot="$(wslpath -w "$T/splash.png")" "file:///$(wslpath -w "$T/splash.html" | tr '\\' /)" >/dev/null 2>&1
cp "$T/splash.png" splash.png
echo "splash.png: $(python3 -c 'import struct;d=open("splash.png","rb").read(24);print(struct.unpack(">II",d[16:24]))')"
