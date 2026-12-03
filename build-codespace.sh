#!/usr/bin/env bash
# MINT Browser 0.7.0 — GitHub Codespaces/Linux build and validation
set -Eeuo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT"

echo "== MINT Browser 0.7.0 / Codespaces build =="

if [[ ! -f Cargo.toml ]]; then
  echo "ERROR: Cargo.toml not found. Run from the extracted project."
  exit 1
fi

if ! command -v cargo >/dev/null 2>&1; then
  echo "Rust toolchain not found; installing rustup..."
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
  # shellcheck disable=SC1091
  source "$HOME/.cargo/env"
fi

if ! command -v zip >/dev/null 2>&1; then
  sudo apt-get update
  sudo apt-get install -y zip
fi

rustup toolchain install stable
rustup default stable
rustup component add rustfmt

echo
echo "[1/5] Toolchain"
rustc --version
cargo --version

echo
echo "[2/5] Formatting check"
cargo fmt --all -- --check

echo
echo "[3/5] Compile all targets"
cargo check --all-targets

echo
echo "[4/5] Tests"
cargo test --all-targets

echo
echo "[5/5] Optimized Linux binaries"
cargo build --release --bins

DIST="$ROOT/dist-codespace-linux"
rm -rf "$DIST"
mkdir -p "$DIST/bin"

for name in mint-browser mint-setup mint-native-host mint-profile mint-monitor; do
  bin="$ROOT/target/release/$name"
  if [[ -x "$bin" ]]; then
    cp "$bin" "$DIST/bin/"
  else
    echo "ERROR: expected binary missing: $bin"
    exit 1
  fi
done

for file in README.md OPTIMIZATION_0.7.0.md AUDIT_AND_FIXES-0.7.0.md \
            mint.ini.example mint-low-ram.ini.example adblock-allow.txt.example; do
  [[ ! -f "$file" ]] || cp "$file" "$DIST/"
done

if [[ -d extension ]]; then
  cp -R extension "$DIST/"
fi

(
  cd "$ROOT"
  rm -f mint-browser-0.7.0-codespace-linux.zip
  zip -qr mint-browser-0.7.0-codespace-linux.zip dist-codespace-linux
)

echo
echo "SUCCESS"
echo "Linux binaries: $ROOT/$DIST/bin"
echo "Package:        $ROOT/mint-browser-0.7.0-codespace-linux.zip"
echo
echo "NOTE: This produces Linux ELF binaries, NOT Windows .exe files."
echo "For Windows, run build-release.ps1 on a Windows runner/host."
