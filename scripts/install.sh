#!/usr/bin/env bash
# Zero-dependency BlindBrowser static binary installer (Linux x86_64 / aarch64).
# Downloads the official GitHub Release tarball, verifies SHA-256, and installs
# `blindbrowser`, `zerorun`, `cosmic_bridge`, and `bb_media_kernels_zcc`.
set -euo pipefail

REPO="${BLINDBROWSER_REPO:-blindlabs-ai/blindbrowser}"
VERSION="${BLINDBROWSER_VERSION:-v0.0.5}"
TAR_VER="${BLINDBROWSER_TAR_VER:-v0.0.5}"
PREFIX="${BLINDBROWSER_PREFIX:-$HOME/.local/bin}"

OS="$(uname -s)"
if [ "$OS" != "Linux" ]; then
  echo "error: prebuilt static binaries currently support Linux (got $OS); build from source with cargo build --release" >&2
  exit 1
fi

ARCH="$(uname -m)"
case "$ARCH" in
  x86_64|amd64) ARCH="x86_64" ;;
  aarch64|arm64) ARCH="aarch64" ;;
  *) echo "error: unsupported architecture: $ARCH (expected x86_64 or aarch64)" >&2; exit 2 ;;
esac

if ! command -v zstd >/dev/null 2>&1; then
  echo "error: zstd is required to unpack .tar.zst (install via apt/dnf/pacman install zstd)" >&2
  exit 1
fi

TARBALL="blindbrowser-${TAR_VER}-${ARCH}.tar.zst"
BASE_URL="https://github.com/${REPO}/releases/download/${VERSION}"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

echo "Downloading ${TARBALL} (${VERSION}) from ${REPO}..."
curl -fsSL "${BASE_URL}/${TARBALL}" -o "${TMP}/${TARBALL}"
curl -fsSL "${BASE_URL}/SHA256SUMS.txt" -o "${TMP}/SHA256SUMS.txt"

echo "Verifying SHA-256 checksum..."
(cd "$TMP" && grep " ${TARBALL}\$" SHA256SUMS.txt | sha256sum -c -)

mkdir -p "$PREFIX"
zstd -d -c "${TMP}/${TARBALL}" | tar -xf - -C "$PREFIX"
chmod 0755 \
  "${PREFIX}/blindbrowser" \
  "${PREFIX}/zerorun" \
  "${PREFIX}/cosmic_bridge" \
  "${PREFIX}/bb_media_kernels_zcc"

echo "Installed BlindBrowser binaries into ${PREFIX}:"
ls -lh \
  "${PREFIX}/blindbrowser" \
  "${PREFIX}/zerorun" \
  "${PREFIX}/cosmic_bridge" \
  "${PREFIX}/bb_media_kernels_zcc"

echo ""
echo "Running offline self-check..."
"${PREFIX}/blindbrowser" --self-check --offline

case ":${PATH}:" in
  *":${PREFIX}:"*) ;;
  *) echo "Note: add ${PREFIX} to your PATH: export PATH=\"${PREFIX}:\$PATH\"" ;;
esac

echo ""
echo "Launch the desktop browser:  blindbrowser https://blindlabs.ai"
echo "Run the JS/TS CLI engine:    zerorun eval \"1 + 2\""
