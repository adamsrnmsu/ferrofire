#!/bin/sh
# Put the glibc guest binary into the overlay tree. The binary is a build product, not committed.
# Default: aarch64 (make linux -> dist/ferrofire) into overlays/ferrofire. PLATFORM=linux/amd64 (tools/build-linux.sh) takes
# dist/linux-amd64/ferrofire into overlays/ferrofire-amd64, so the arm64 overlay is never overwritten.
set -e
here="$(cd "$(dirname "$0")" && pwd)"
case "${PLATFORM:-linux/arm64}" in
  linux/arm64) bin="$here/../../dist/ferrofire"; ov=ferrofire; hint="make linux" ;;
  linux/amd64) bin="$here/../../dist/linux-amd64/ferrofire"; ov=ferrofire-amd64; hint="PLATFORM=linux/amd64 tools/build-linux.sh" ;;
  *) echo "unsupported PLATFORM=$PLATFORM (linux/arm64 or linux/amd64)" >&2; exit 1 ;;
esac
test -x "$bin" || { echo "run '$hint' first" >&2; exit 1; }
mkdir -p "$here/overlays/$ov/usr/local/bin"
install -m 0755 "$bin" "$here/overlays/$ov/usr/local/bin/ferrofire"
