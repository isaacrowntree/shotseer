#!/usr/bin/env bash
# Build Siftshot on this Mac and install it in /Applications: ./build-mac.sh
#
# Until there's a notarised release, this is how Mac users get Siftshot (docs/adr/0013). It checks what the build
# needs and offers to install anything missing (asking first), then runs `cargo xtask mac-install`, which builds the
# app, signs it with a certificate of its own (so macOS remembers its permissions across rebuilds) and installs it.
# Running it again skips what's already there; it's also how you update: git pull && ./build-mac.sh
#
#   --check       only check (and offer to install) the prerequisites
#   --no-install  build and sign into target/ only (target/release/bundle/macos/Siftshot.app)
#   --yes         don't ask (CI): install what's missing, replace and quit an existing copy
#   --cli         also link the `siftshot` command into /usr/local/bin
set -euo pipefail
cd "$(dirname "$0")"

yes=0 check=0 pass=()
for a in "$@"; do
  case "$a" in
    --yes | -y) yes=1 pass+=(--yes) ;;
    --check) check=1 ;;
    --no-install | --cli) pass+=("$a") ;;
    -h | --help) sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "unknown option: $a (try --help)" >&2; exit 2 ;;
  esac
done

say() { printf '\033[1m%s\033[0m\n' "$*"; }
ok() { printf '  ✓ %s\n' "$*"; }
fail() { printf '\n%s\n' "$*" >&2; exit 1; }
# ask "question": yes with --yes; otherwise the answer (Enter = yes).
ask() {
  [ "$yes" = 1 ] && return 0
  local r
  read -r -p "$1 [Y/n] " r </dev/tty || return 1
  [[ -z "$r" || "$r" =~ ^[Yy] ]]
}
# run_or_stop "what it does" command…: ask, then run; a refusal stops the script with what to do by hand.
run_or_stop() {
  local what="$1"; shift
  ask "$what: run \`$*\`?" || fail "Stopped. Run \`$*\` yourself, then ./build-mac.sh again."
  "$@"
}
major() { echo "${1%%.*}"; }

say "Checking this Mac"
[ "$(uname -s)" = Darwin ] || fail "This builds the Mac app; run it on a Mac."
[ "$(sysctl -n hw.optional.arm64 2>/dev/null || echo 0)" = 1 ] ||
  fail "Siftshot needs Apple silicon (M1 or later): its AI runs on MLX, which Intel Macs don't have."
os="$(sw_vers -productVersion)"
[ "$(major "$os")" -ge 14 ] || fail "Siftshot needs macOS 14 or later (this is $os)."
ok "Apple silicon, macOS $os"

say "Checking the build tools"
# Xcode Command Line Tools: the compiler, linker, codesign.
if ! xcode-select -p >/dev/null 2>&1 || ! xcrun clang --version >/dev/null 2>&1; then
  run_or_stop "The Xcode Command Line Tools are missing" xcode-select --install
  fail "Finish the Command Line Tools installer that just opened, then run ./build-mac.sh again."
fi
ok "Developer tools ($(xcode-select -p))"

# The Metal compiler: MLX (the AI) compiles a small kernel library at build time; the rest compiles on first
# use (ADR 0015). It's a separate download that needs Xcode's xcodebuild.
if [ -z "${DEVELOPER_DIR:-}" ] && [[ "$(xcode-select -p)" == */CommandLineTools ]] && [ -d /Applications/Xcode.app ]; then
  export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer # use Xcode without changing xcode-select
fi
if ! xcrun metal --version >/dev/null 2>&1; then
  xcodebuild -version >/dev/null 2>&1 ||
    fail "The Metal toolchain needs Xcode: install it from the App Store (open 'macappstore://apps.apple.com/app/id497799835'), open it once, then run ./build-mac.sh again."
  run_or_stop "The Metal toolchain is missing (about 700 MB)" xcodebuild -downloadComponent MetalToolchain
  xcrun metal --version >/dev/null 2>&1 || fail "The Metal toolchain still isn't found (xcrun metal)."
fi
ok "Metal toolchain"

# Rust (latest stable, via rustup).
# shellcheck source=/dev/null
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
if ! command -v cargo >/dev/null; then
  say "Rust isn't installed. The official installer (https://rustup.rs) is:"
  echo "  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y"
  ask "Run it now?" || fail "Stopped. Install Rust, then run ./build-mac.sh again."
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
  # shellcheck source=/dev/null
  . "$HOME/.cargo/env"
fi
rv="$(rustc --version | cut -d' ' -f2)"
if [ "$(echo "$rv" | cut -d. -f2)" -lt 88 ] && command -v rustup >/dev/null; then
  run_or_stop "Rust $rv is too old (Siftshot builds with the latest stable)" rustup update stable
fi
ok "Rust $(rustc --version | cut -d' ' -f2)"
if ! cargo tauri --version >/dev/null 2>&1; then
  run_or_stop "The Tauri build tool is missing (a few minutes to compile)" cargo install tauri-cli --version '^2' --locked
fi
ok "$(cargo tauri --version)"

# Node 22+ and pnpm: the window's interface.
if ! command -v node >/dev/null; then
  command -v brew >/dev/null || fail "Node.js is missing: install the LTS from https://nodejs.org, then run ./build-mac.sh again."
  run_or_stop "Node.js is missing" brew install node
fi
[ "$(major "$(node --version | tr -d v)")" -ge 22 ] || fail "Node.js $(node --version) is too old: install 22 or later (https://nodejs.org)."
ok "Node $(node --version)"
if ! command -v pnpm >/dev/null; then
  if command -v corepack >/dev/null; then
    run_or_stop "pnpm is missing" corepack enable pnpm
  else
    run_or_stop "pnpm is missing" npm install -g pnpm
  fi
fi
ok "pnpm $(pnpm --version)"

# CMake: builds MLX.
if ! command -v cmake >/dev/null; then
  if command -v brew >/dev/null; then
    run_or_stop "CMake is missing" brew install cmake
  elif command -v uv >/dev/null; then
    run_or_stop "CMake is missing" uv tool install cmake
  elif command -v pip3 >/dev/null; then
    run_or_stop "CMake is missing" pip3 install --user cmake
    PATH="$(python3 -m site --user-base)/bin:$PATH"
  else
    fail "CMake is missing: install it from https://cmake.org/download (or Homebrew), then run ./build-mac.sh again."
  fi
  command -v cmake >/dev/null || fail "CMake was installed but isn't on PATH; open a new terminal and run ./build-mac.sh again."
fi
ok "$(cmake --version | head -1)"

[ "$check" = 1 ] && { say "Everything the build needs is here."; exit 0; }

say "Building Siftshot (the first build takes a while: it compiles MLX; rebuilds are quicker)"
start=$SECONDS
cargo xtask mac-install "${pass[@]+"${pass[@]}"}"
say "Done in $(((SECONDS - start) / 60))m$(((SECONDS - start) % 60))s."
