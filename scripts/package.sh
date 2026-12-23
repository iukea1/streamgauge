#!/usr/bin/env bash
# Builds dist/streamgauge-worker-<arch>.zip: the worker, your rules, sources and expect files.
# Usage: scripts/package.sh [arm64|x86_64]
set -euo pipefail
cd "$(dirname "$0")/.."

arch=${1:-arm64}
case $arch in
  arm64) target=aarch64-unknown-linux-musl ;;
  x86_64) target=x86_64-unknown-linux-musl ;;
  *) echo "usage: $0 [arm64|x86_64]" >&2; exit 2 ;;
esac

command -v cargo-zigbuild >/dev/null || {
  echo "This needs cargo-zigbuild, and zig: cargo install cargo-zigbuild && pip install ziglang" >&2
  exit 2
}
rustup target add "$target" >/dev/null
cargo zigbuild --release --package streamgauge-worker --target "$target"

if [[ ! -f expect/cloudtrail.yaml ]]; then
  echo "note: no expect/cloudtrail.yaml yet, so every missing field will count as unknown." >&2
  echo "      Once you have a healthy day of logs, run \`gauge learn\` and package again." >&2
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp "target/$target/release/bootstrap" "$work/"
cp -r rules sources expect "$work/"
mkdir -p dist
zip=$PWD/dist/streamgauge-worker-$arch.zip
rm -f "$zip"
(cd "$work" && zip -q -r -X "$zip" bootstrap rules sources expect)
echo "$zip"
