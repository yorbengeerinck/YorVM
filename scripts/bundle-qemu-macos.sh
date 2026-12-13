#!/usr/bin/env bash
# Collects QEMU (+ swtpm) for the macOS app of YorVM and makes it relocatable.
# Result: app/src-tauri/qemu/{bin,lib,share}  -> YorVM.app/Contents/Resources/qemu
#
# Usage:  bash scripts/bundle-qemu-macos.sh
# Optional: APPLE_SIGNING_IDENTITY="Developer ID Application: ..." for real signing;
#           without it the build is ad-hoc signed (works locally, not for distribution).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DEST="$ROOT/app/src-tauri/qemu"
ENT="$ROOT/scripts/qemu-entitlements.plist"
IDENTITY="${APPLE_SIGNING_IDENTITY:--}"

# Homebrew downloads sources from ftp.gnu.org when it builds a formula; that fails now and then.
brew_install() { for i in 1 2 3; do brew install "$@" && return 0; echo "brew install $* failed (attempt $i), retrying"; sleep 20; done; return 1; }
# A restored Homebrew cache has the kegs but no links, not for the dependencies either: link every
# keg without one before anything is installed or bundled. Keg-only kegs only get the opt link.
PREFIX="$(brew --prefix)"
for keg in "$PREFIX"/Cellar/*; do
  f="${keg##*/}"
  [ -e "$PREFIX/opt/$f" ] && continue
  brew link --overwrite "$f" >/dev/null 2>&1 || true
  [ -e "$PREFIX/opt/$f" ] || ln -s "$(ls -d "$keg"/* | tail -1)" "$PREFIX/opt/$f"
done
# Intel Macs get no QEMU bottle: it is built from source, and its configure crashes because
# distlib.scripts cannot be imported from python@3.15's pip. Give that Python a real distlib.
if [ "$(uname -m)" = x86_64 ] && ! brew list qemu >/dev/null 2>&1; then
  # The runner's own Python 3.15 owns some of the links, so the link step of the install fails.
  brew_install python@3.15 || true
  brew link --overwrite python@3.15
  PY="$(brew --prefix python@3.15)/bin/python3.15"
  "$PY" -m pip install --break-system-packages distlib==0.4.5
  "$PY" -c 'import distlib.scripts' # fail here, not after another hour of building
fi
brew list qemu >/dev/null 2>&1 || brew_install qemu
brew list dylibbundler >/dev/null 2>&1 || brew_install dylibbundler
brew list swtpm >/dev/null 2>&1 || brew_install swtpm || echo "swtpm not available; Windows 11 then uses the setup bypass"
# Bridged network: socket_vmnet is shipped in the app; YorVM starts the service itself.
brew list socket_vmnet >/dev/null 2>&1 || brew_install socket_vmnet || echo "socket_vmnet not available; no bridged network then"

rm -rf "$DEST"
mkdir -p "$DEST/bin" "$DEST/lib" "$DEST/share"

BINS=(qemu-system-x86_64 qemu-system-aarch64 qemu-system-riscv64 qemu-img)
[ -x "$PREFIX/bin/swtpm" ] && BINS+=(swtpm)
for b in "${BINS[@]}"; do
  cp "$PREFIX/bin/$b" "$DEST/bin/"
  chmod u+w "$DEST/bin/$b"
done
VMNET="$(brew --prefix socket_vmnet 2>/dev/null)/bin/socket_vmnet"
if [ -x "$VMNET" ]; then
  cp "$VMNET" "$DEST/bin/socket_vmnet"
  chmod u+w "$DEST/bin/socket_vmnet"
  # Runs as root via launchd: only system frameworks, no Homebrew dylibs.
  otool -L "$DEST/bin/socket_vmnet" | grep -q "$PREFIX" && { echo "ERROR: socket_vmnet depends on Homebrew"; exit 1; }
  codesign --force --timestamp=none -s "$IDENTITY" "$DEST/bin/socket_vmnet"
fi

# Bundle the Homebrew dylibs and rewrite the references to ../lib
for b in "${BINS[@]}"; do
  # -s resolves @rpath libraries (capstone). "quit" answers the prompt for a missing library,
  # which otherwise loops forever without a terminal.
  echo quit | dylibbundler -cd -of -b -x "$DEST/bin/$b" -d "$DEST/lib" -p "@executable_path/../lib/" -s "$PREFIX/lib" >/dev/null
done

# Firmware (edk2), keymaps and ROMs
cp -R "$PREFIX/share/qemu/." "$DEST/share/"

# GPL information
cp "$(brew --prefix qemu)/LICENSE" "$DEST/QEMU-LICENSE" 2>/dev/null || true
cat > "$DEST/QEMU-LICENSE-INFO.txt" <<EOF
This folder contains $("$DEST/bin/qemu-img" --version | head -1), licensed under the GNU GPL v2.
Source code: https://www.qemu.org/download/#source
EOF

# Signing: dylibs as they are, binaries with the hypervisor entitlement.
# Without this entitlement macOS refuses Hypervisor.framework and YorVM falls back to emulation.
for l in "$DEST"/lib/*.dylib; do
  codesign --force --timestamp=none -s "$IDENTITY" "$l"
done
for b in "${BINS[@]}"; do
  codesign --force --timestamp=none --options runtime --entitlements "$ENT" -s "$IDENTITY" "$DEST/bin/$b"
done

# Check: does the bundled QEMU run without Homebrew paths?
"$DEST/bin/qemu-system-x86_64" -L "$DEST/share" --version | head -1
otool -L "$DEST/bin/qemu-system-aarch64" | grep -q "$PREFIX" && { echo "ERROR: still references to $PREFIX"; exit 1; }
echo "QEMU bundled in $DEST ($(du -sh "$DEST" | cut -f1))"
