#!/usr/bin/env bash
# Builds Printery.app as a native Apple Silicon (arm64) app. Run on your Mac:
#   bash build-mac.sh             # build
#   bash build-mac.sh --install   # build, copy to /Applications and open it
set -euo pipefail
cd "$(dirname "$0")"
TARGET=aarch64-apple-darwin

[[ "$(uname -s)" == "Darwin" ]] || { echo "Run this on a Mac."; exit 1; }

# 1. Apple's command-line tools (compiler and linker).
if ! xcode-select -p >/dev/null 2>&1; then
  echo "→ Installing Xcode Command Line Tools. A dialog will open; run this script again when it finishes."
  xcode-select --install || true
  exit 1
fi

# 2. Rust.
[[ -f "$HOME/.cargo/env" ]] && source "$HOME/.cargo/env"
if ! command -v cargo >/dev/null 2>&1; then
  echo "→ Installing Rust…"
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
  source "$HOME/.cargo/env"
fi
rustup target add "$TARGET" >/dev/null

# 3. Tauri's bundler, which turns the binary into Printery.app (one-time, a few minutes).
if ! cargo tauri --version >/dev/null 2>&1; then
  echo "→ Installing tauri-cli…"
  cargo install tauri-cli --version "^2" --locked
fi

# 4. Build.
echo "→ Building Printery for Apple Silicon…"
cargo tauri build --target "$TARGET" --bundles app

APP="target/$TARGET/release/bundle/macos/Printery.app"
BIN="$(find "$APP/Contents/MacOS" -type f -perm +111 | head -1)"
echo
echo "✓ Built $APP"
echo "  Architecture: $(lipo -archs "$BIN")  (arm64 = native Apple Silicon, no Rosetta)"

# Your Epson driver must be arm64 too, or printing will still need Rosetta.
if [[ -d /Library/Printers/EPSON ]]; then
  echo
  echo "Epson driver programs by architecture (look for arm64 on every line):"
  find /Library/Printers/EPSON -type f -perm +111 -exec lipo -archs {} \; 2>/dev/null | sort | uniq -c | sed 's/^/  /'
fi

if [[ "${1:-}" == "--install" ]]; then
  rm -rf /Applications/Printery.app
  cp -R "$APP" /Applications/
  echo
  echo "✓ Installed /Applications/Printery.app"
  open /Applications/Printery.app
else
  echo
  echo "  Open it:    open \"$APP\""
  echo "  Install it: bash build-mac.sh --install"
fi
