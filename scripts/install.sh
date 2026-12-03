#!/usr/bin/env bash
# Zero-dependency BlindBrowser static binary & Linux desktop installer (x86_64 / aarch64).
# Downloads the official GitHub Release tarball, verifies SHA-256, installs
# `blindbrowser`, `zerorun`, `cosmic_bridge`, and `bb_media_kernels_zcc`,
# and registers the Freedesktop .desktop launcher and SVG app icon.
set -euo pipefail

REPO="${BLINDBROWSER_REPO:-blindlabs-ai/blindbrowser}"
VERSION="${BLINDBROWSER_VERSION:-v0.0.2.10}"
TAR_VER="${BLINDBROWSER_TAR_VER:-}"
PREFIX="${BLINDBROWSER_PREFIX:-$HOME/.local/bin}"
INSTALL_DESKTOP=1
UNINSTALL=0

usage() {
  cat <<'EOF'
Usage: install.sh [OPTIONS]

Install or uninstall BlindBrowser static Linux binaries and desktop launcher.

Options:
  --prefix <dir>     Install binaries into <dir> (default: $HOME/.local/bin)
  --version <ver>    Release tag to download (default: v0.0.2.10)
  --no-desktop       Skip installing the .desktop entry and SVG icon (CI/headless)
  --uninstall        Remove installed binaries, .desktop entry, and SVG icon
  -h, --help         Show this help message and exit

Environment overrides:
  BLINDBROWSER_PREFIX   Install directory (overridden by --prefix)
  BLINDBROWSER_VERSION  Release tag (overridden by --version)
  BLINDBROWSER_TAR_VER  Tarball version label (defaults to version)
  BLINDBROWSER_REPO     GitHub repo owner/name (default: blindlabs-ai/blindbrowser)
  XDG_DATA_HOME         Desktop data base dir (default: $HOME/.local/share)
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --no-desktop)
      INSTALL_DESKTOP=0
      shift
      ;;
    --uninstall)
      UNINSTALL=1
      shift
      ;;
    --prefix)
      if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        echo "error: --prefix requires a non-empty directory argument" >&2
        exit 2
      fi
      PREFIX="$2"
      shift 2
      ;;
    --prefix=*)
      PREFIX="${1#*=}"
      if [ -z "$PREFIX" ]; then
        echo "error: --prefix requires a non-empty directory argument" >&2
        exit 2
      fi
      shift
      ;;
    --version)
      if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        echo "error: --version requires a non-empty version argument" >&2
        exit 2
      fi
      VERSION="$2"
      shift 2
      ;;
    --version=*)
      VERSION="${1#*=}"
      if [ -z "$VERSION" ]; then
        echo "error: --version requires a non-empty version argument" >&2
        exit 2
      fi
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "error: unknown option: $1 (run with --help for usage)" >&2
      exit 2
      ;;
  esac
done

if [ -z "$TAR_VER" ]; then
  TAR_VER="$VERSION"
fi

if [ "$PREFIX" != "/" ]; then
  PREFIX="${PREFIX%/}"
fi
case "$PREFIX" in
  /*) ;;
  *) PREFIX="$(pwd)/${PREFIX#./}" ;;
esac

DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
if [ "$DATA_HOME" != "/" ]; then
  DATA_HOME="${DATA_HOME%/}"
fi
APPS_DIR="${DATA_HOME}/applications"
ICONS_DIR="${DATA_HOME}/icons/hicolor/scalable/apps"
DESKTOP_FILE="${APPS_DIR}/blindbrowser.desktop"
ICON_FILE="${ICONS_DIR}/blindbrowser.svg"

refresh_desktop_db() {
  if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$APPS_DIR" >/dev/null 2>&1 || true
  fi
  if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "${DATA_HOME}/icons/hicolor" >/dev/null 2>&1 || true
  fi
}

if [ "$UNINSTALL" -eq 1 ]; then
  echo "Uninstalling BlindBrowser from ${PREFIX} and ${DATA_HOME}..."
  rm -f \
    "${PREFIX}/blindbrowser" \
    "${PREFIX}/zerorun" \
    "${PREFIX}/cosmic_bridge" \
    "${PREFIX}/bb_media_kernels_zcc" \
    "$DESKTOP_FILE" \
    "$ICON_FILE"
  refresh_desktop_db
  echo "BlindBrowser uninstalled."
  exit 0
fi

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

if [ "$INSTALL_DESKTOP" -eq 1 ]; then
  mkdir -p "$ICONS_DIR" "$APPS_DIR"
  cat > "$ICON_FILE" <<'SVG'
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128" width="128" height="128">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0%" stop-color="#0b1218"/>
      <stop offset="100%" stop-color="#13222b"/>
    </linearGradient>
    <linearGradient id="emerald" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0%" stop-color="#34d399"/>
      <stop offset="100%" stop-color="#059669"/>
    </linearGradient>
  </defs>
  <rect x="6" y="6" width="116" height="116" rx="26" fill="url(#bg)" stroke="#1f3a34" stroke-width="4"/>
  <path d="M18 64 C32 38, 52 28, 64 28 C76 28, 96 38, 110 64 C96 90, 76 100, 64 100 C52 100, 32 90, 18 64 Z" fill="#071310" stroke="url(#emerald)" stroke-width="5" stroke-linejoin="round"/>
  <circle cx="64" cy="64" r="22" fill="url(#emerald)"/>
  <circle cx="64" cy="64" r="11" fill="#05110d"/>
  <circle cx="57" cy="57" r="4" fill="#a7f3d0"/>
</svg>
SVG
  chmod 0644 "$ICON_FILE"

  cat > "$DESKTOP_FILE" <<EOF
[Desktop Entry]
Type=Application
Version=1.0
Name=BlindBrowser
GenericName=Web Browser
Comment=Zero-dependency W^X native web browser
Exec=${PREFIX}/blindbrowser %u
TryExec=${PREFIX}/blindbrowser
Icon=blindbrowser
Terminal=false
Categories=Network;WebBrowser;
MimeType=x-scheme-handler/http;x-scheme-handler/https;text/html;application/xhtml+xml;
StartupNotify=true
StartupWMClass=BlindBrowser
Keywords=browser;web;internet;privacy;wx;
EOF
  chmod 0644 "$DESKTOP_FILE"
  refresh_desktop_db
  echo "Installed desktop launcher: ${DESKTOP_FILE}"
  echo "Installed SVG app icon:     ${ICON_FILE}"
fi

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
