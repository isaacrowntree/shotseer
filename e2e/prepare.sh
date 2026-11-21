#!/usr/bin/env bash
# Prepare the Windows UI end-to-end run from WSL.
#
#   e2e/prepare.sh                   # synthetic fixture card (default)
#   e2e/prepare.sh /mnt/h            # or: a small fixture card from a real Sony card (read-only)
#
# Creates %TEMP%\siftshot-e2e\ with:
#   card\      16 RAW+JPEG pairs + 3 clip stubs (real XML + THMBNL, first 2 MB of the MP4)
#   drivers\   tauri-driver.exe + msedgedriver.exe matching the installed WebView2
#   Siftshot.exe
# Then run:  SIFTSHOT_E2E=1 cargo test -p siftshot-e2e --release -- --nocapture
set -euo pipefail
CARD=${1:-}
ROOT=$(cd "$(dirname "$0")/.." && pwd)
WIN_TEMP=$(cmd.exe /c 'echo %TEMP%' 2>/dev/null | tr -d '\r')
W=$(wslpath -u "$WIN_TEMP\\siftshot-e2e")
mkdir -p "$W"/drivers

if [ -z "$CARD" ]; then
  # Synthetic card (default): anyone can run the UI test, no camera needed.
  (cd "$ROOT" && cargo run -q --release --example fixture_card -- "$W/card")
  rm -f "$W/real-card"
else
  # From a real Sony card (read-only): a spread of shots plus three clip stubs. Enables the checks that
  # need real photos (AI search finding portraits).
  rm -rf "$W"/card; mkdir -p "$W"/card/DCIM/100MSDCF "$W"/card/M4ROOT/CLIP "$W"/card/M4ROOT/THMBNL
  mapfile -t raws < <(find "$CARD"/DCIM -maxdepth 2 -iname '*.ARW' | sort)
  n=${#raws[@]}; step=$(( n / 16 > 0 ? n / 16 : 1 ))
  for ((i = 0; i < n && i / step < 16; i += step)); do
    s=${raws[$i]%.*}; cp -n "$s".ARW "$W"/card/DCIM/100MSDCF/; [ -f "$s".JPG ] && cp -n "$s".JPG "$W"/card/DCIM/100MSDCF/ || true
  done
  for c in $(find "$CARD"/M4ROOT/CLIP -iname '*.MP4' | sort | head -3); do
    b=$(basename "$c" .MP4)
    cp -n "$CARD/M4ROOT/CLIP/${b}M01.XML" "$W"/card/M4ROOT/CLIP/
    cp -n "$CARD/M4ROOT/THMBNL/${b}T01.JPG" "$W"/card/M4ROOT/THMBNL/
    head -c 2000000 "$c" > "$W/card/M4ROOT/CLIP/$b.MP4"
  done
  touch "$W/real-card"
fi

# Drivers: msedgedriver must match the WebView2 runtime exactly.
V=$(powershell.exe -NoProfile -Command "(Get-ItemProperty 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}').pv" | tr -d '\r')
if ! "$W"/drivers/msedgedriver.exe --version 2>/dev/null | grep -q "$V"; then
  curl -fsSL -o "$W"/drivers/e.zip "https://msedgedriver.microsoft.com/$V/edgedriver_win64.zip"
  python3 -c "import zipfile,sys; zipfile.ZipFile(sys.argv[1]).extract('msedgedriver.exe', sys.argv[2])" "$W"/drivers/e.zip "$W"/drivers
fi
if [ ! -f "$W"/drivers/tauri-driver.exe ]; then
  cargo install -q tauri-driver --locked --target x86_64-pc-windows-gnu --root "$W/drivers/td"
  cp "$W"/drivers/td/bin/tauri-driver.exe "$W"/drivers/
fi

(cd "$ROOT" && cargo build --release -p siftshot-app --target x86_64-pc-windows-gnu)
cp "$ROOT"/target/x86_64-pc-windows-gnu/release/Siftshot.exe "$W"/
echo "ready: $W ($(ls "$W"/card/DCIM/100MSDCF | wc -l) photo files)"
