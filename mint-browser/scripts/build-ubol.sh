#!/usr/bin/env bash
set -euo pipefail

PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VERSION_FILE="$PROJECT_ROOT/third_party/ubol-version.txt"
CACHE_ROOT="$PROJECT_ROOT/.cache"
SOURCE_ROOT="$CACHE_ROOT/ubol-home"
PACKAGE_ROOT="$CACHE_ROOT/ubol-package"

for tool in git make node tar; do
  command -v "$tool" >/dev/null 2>&1 || {
    echo "Missing required tool: $tool" >&2
    exit 1
  }
done

VERSION="$(tr -d '\r\n' < "$VERSION_FILE")"
if [[ ! "$VERSION" =~ ^[0-9]{4}\.[0-9]{3,4}\.[0-9]{3,4}$ ]]; then
  echo "Invalid uBlock Origin Lite version pin: $VERSION" >&2
  exit 1
fi

mkdir -p "$CACHE_ROOT"
rm -rf "$SOURCE_ROOT" "$PACKAGE_ROOT"
printf 'Fetching uBlock Origin Lite %s (with pinned submodules)...\n' "$VERSION"
git clone --depth 1 --recurse-submodules --shallow-submodules \
  --branch "$VERSION" \
  https://github.com/uBlockOrigin/uBOL-home.git "$SOURCE_ROOT"

printf 'Building the official Chromium MV3 package...\n'
make -C "$SOURCE_ROOT/uBlock" mv3-chromium

BUILT_EXTENSION="$SOURCE_ROOT/uBlock/dist/build/uBOLite.chromium"
if [[ ! -s "$BUILT_EXTENSION/manifest.json" ]]; then
  echo "The upstream build did not produce uBOLite.chromium/manifest.json" >&2
  exit 1
fi

mkdir -p "$PACKAGE_ROOT/ubol-extension"
cp -a "$BUILT_EXTENSION/." "$PACKAGE_ROOT/ubol-extension/"
cp "$SOURCE_ROOT/LICENSE" "$PACKAGE_ROOT/uBOL-LICENSE.txt"
if [[ -f "$SOURCE_ROOT/uBlock/LICENSE.txt" ]]; then
  cp "$SOURCE_ROOT/uBlock/LICENSE.txt" "$PACKAGE_ROOT/uBlock-LICENSE.txt"
elif [[ -f "$SOURCE_ROOT/uBlock/LICENSE" ]]; then
  cp "$SOURCE_ROOT/uBlock/LICENSE" "$PACKAGE_ROOT/uBlock-LICENSE.txt"
else
  echo "Could not find the upstream uBlock Origin license file." >&2
  exit 1
fi
printf '%s\n' "$VERSION" > "$PACKAGE_ROOT/uBOL-version.txt"
cp "$SOURCE_ROOT/README.md" "$PACKAGE_ROOT/uBOL-README.md"

# Include the corresponding upstream source and submodules in the installer
# to satisfy the GPL-3.0 source-distribution requirements.
tar --exclude='.git' --exclude='*/.git' -czf "$PACKAGE_ROOT/uBOL-source.tar.gz" \
  -C "$CACHE_ROOT" "$(basename "$SOURCE_ROOT")"

printf 'uBlock Origin Lite package ready: %s\n' "$PACKAGE_ROOT"
printf 'Version: %s\n' "$VERSION"
printf 'Extension files: %s\n' "$(find "$PACKAGE_ROOT/ubol-extension" -type f | wc -l | tr -d ' ')"
