#!/usr/bin/env bash
# Build db-tabula.app — the macOS application bundle for the desktop GUI.
#
#   scripts/macos-bundle.sh [--channel direct|appstore] [--target-dir DIR]
#                           [--arch universal|arm64|x86_64] [--sign IDENTITY]
#
# Produces target/macos/db-tabula.app. Signing, notarization, and upload are
# separate steps documented in apps/desktop/PACKAGING.md — this script stops
# at a runnable, correctly-structured bundle, and will optionally codesign it
# if you pass --sign.
#
# The --channel flag is the important one: it bakes DB_TABULA_CHANNEL into the
# binary, which is what decides whether the app is allowed to check for its
# own updates. An App Store build MUST be `appstore`, because App Review
# guideline 2.4.5(iv) forbids an app from updating itself outside the store.
# Getting this wrong is a rejection, so the script refuses to guess: pass it
# explicitly or get `direct`.
#
# Must run on macOS: it uses codesign, iconutil, sips, and lipo.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

CHANNEL="direct"
ARCH="universal"
OUT_DIR="target/macos"
SIGN_IDENTITY=""
BUNDLE_ID="${DB_TABULA_BUNDLE_ID:-io.github.ynaoak.db-tabula}"
# Must match LSMinimumSystemVersion in apps/desktop/macos/Info.plist.in.
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-11.0}"

while [ $# -gt 0 ]; do
  case "$1" in
    --channel)    CHANNEL="${2:?--channel needs a value}"; shift 2 ;;
    --arch)       ARCH="${2:?--arch needs a value}"; shift 2 ;;
    --target-dir) OUT_DIR="${2:?--target-dir needs a value}"; shift 2 ;;
    --sign)       SIGN_IDENTITY="${2:?--sign needs an identity}"; shift 2 ;;
    -h|--help)    sed -n '2,20p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

case "$CHANNEL" in
  direct|appstore) ;;
  *) echo "--channel must be 'direct' or 'appstore' (got '$CHANNEL')" >&2; exit 2 ;;
esac

if [ "$(uname -s)" != "Darwin" ]; then
  echo "this script builds a macOS bundle and must run on macOS" >&2
  exit 1
fi

APP="$OUT_DIR/db-tabula.app"
MACOS_DIR="$APP/Contents/MacOS"
RES_DIR="$APP/Contents/Resources"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' apps/desktop/Cargo.toml | head -1)"

echo "==> Building db-tabula-gui $VERSION (channel: $CHANNEL, arch: $ARCH)"

# `option_env!("DB_TABULA_CHANNEL")` is read at compile time. build.rs declares
# `rerun-if-env-changed` for it, so switching channels rebuilds rather than
# reusing a cached object with the previous channel baked in.
export DB_TABULA_CHANNEL="$CHANNEL"

build_for() { # build_for <rust-target>
  rustup target add "$1" >/dev/null 2>&1 || true
  cargo build --release -p db-tabula-gui --target "$1"
  echo "target/$1/release/db-tabula-gui"
}

rm -rf "$APP"
mkdir -p "$MACOS_DIR" "$RES_DIR"

case "$ARCH" in
  universal)
    # Both slices in one bundle, so a single artifact runs natively on Intel
    # and Apple silicon — which is also what LSRequiresNativeExecution in the
    # plist promises.
    A="$(build_for aarch64-apple-darwin)"
    B="$(build_for x86_64-apple-darwin)"
    lipo -create "$A" "$B" -output "$MACOS_DIR/db-tabula-gui"
    ;;
  arm64)  cp "$(build_for aarch64-apple-darwin)" "$MACOS_DIR/db-tabula-gui" ;;
  x86_64) cp "$(build_for x86_64-apple-darwin)"  "$MACOS_DIR/db-tabula-gui" ;;
  *) echo "--arch must be universal, arm64, or x86_64" >&2; exit 2 ;;
esac
chmod +x "$MACOS_DIR/db-tabula-gui"

echo "==> Writing Info.plist"
sed -e "s|@VERSION@|$VERSION|g" -e "s|@BUNDLE_ID@|$BUNDLE_ID|g" \
  apps/desktop/macos/Info.plist.in > "$APP/Contents/Info.plist"

echo "==> Building the icon"
# iconutil wants a full .iconset. Every size is downscaled from the 1024px
# master, so the bundle carries a complete ladder up to 1024 — which is both
# what Retina needs and what Mac App Store submission requires. The master
# already carries its own squircle, since macOS applies no mask of its own;
# see apps/desktop/assets/README.md for why it fills the canvas rather than
# leaving Apple's shadow margin.
ICON_MASTER="apps/desktop/assets/icon-1024.png"
ICONSET="$(mktemp -d)/db-tabula.iconset"
mkdir -p "$ICONSET"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" "$ICON_MASTER" \
    --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
  double=$((size * 2))
  sips -z "$double" "$double" "$ICON_MASTER" \
    --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$RES_DIR/db-tabula.icns"

if [ -n "$SIGN_IDENTITY" ]; then
  echo "==> Signing as: $SIGN_IDENTITY"
  # An App Store build is sandboxed and needs the entitlements; a Developer ID
  # build is not, and applying the sandbox to it would break file dialogs for
  # no benefit. See PACKAGING.md.
  if [ "$CHANNEL" = "appstore" ]; then
    codesign --force --options runtime --timestamp \
      --entitlements apps/desktop/entitlements/db-tabula.entitlements \
      --sign "$SIGN_IDENTITY" "$APP"
  else
    codesign --force --options runtime --timestamp \
      --sign "$SIGN_IDENTITY" "$APP"
  fi
  codesign --verify --deep --strict --verbose=2 "$APP"
fi

echo "==> Built $APP"
echo "    channel:   $CHANNEL"
echo "    bundle id: $BUNDLE_ID"
[ -n "$SIGN_IDENTITY" ] || echo "    (unsigned — see apps/desktop/PACKAGING.md for signing and notarization)"
