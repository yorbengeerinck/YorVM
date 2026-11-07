#!/usr/bin/env bash
# Verzamelt QEMU (+ swtpm) voor de macOS-app van YorVM en maakt het verplaatsbaar.
# Resultaat: app/src-tauri/qemu/{bin,lib,share}  -> YorVM.app/Contents/Resources/qemu
#
# Gebruik:  bash scripts/bundle-qemu-macos.sh
# Optioneel: APPLE_SIGNING_IDENTITY="Developer ID Application: ..." voor echte signing;
#            zonder wordt ad-hoc gesigneerd (werkt lokaal, niet voor distributie).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DEST="$ROOT/app/src-tauri/qemu"
ENT="$ROOT/scripts/qemu-entitlements.plist"
IDENTITY="${APPLE_SIGNING_IDENTITY:--}"

brew list qemu >/dev/null 2>&1 || brew install qemu
brew list dylibbundler >/dev/null 2>&1 || brew install dylibbundler
brew list swtpm >/dev/null 2>&1 || brew install swtpm || echo "swtpm niet beschikbaar; Windows 11 gebruikt dan de setup-bypass"
# Bridged netwerk: socket_vmnet gaat mee in de app; YorVM zet de dienst zelf op.
brew list socket_vmnet >/dev/null 2>&1 || brew install socket_vmnet || echo "socket_vmnet niet beschikbaar; bridged netwerk dan niet"

PREFIX="$(brew --prefix)"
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
  # Draait als root via launchd: alleen systeemframeworks, geen Homebrew-dylibs.
  otool -L "$DEST/bin/socket_vmnet" | grep -q "$PREFIX" && { echo "FOUT: socket_vmnet hangt af van Homebrew"; exit 1; }
  codesign --force --timestamp=none -s "$IDENTITY" "$DEST/bin/socket_vmnet"
fi

# Homebrew-dylibs meenemen en de verwijzingen ombuigen naar ../lib
for b in "${BINS[@]}"; do
  dylibbundler -cd -of -b -x "$DEST/bin/$b" -d "$DEST/lib" -p "@executable_path/../lib/" >/dev/null
done

# Firmware (edk2), keymaps en ROMs
cp -R "$PREFIX/share/qemu/." "$DEST/share/"

# GPL-informatie
cp "$(brew --prefix qemu)/LICENSE" "$DEST/QEMU-LICENSE" 2>/dev/null || true
cat > "$DEST/QEMU-LICENSE-INFO.txt" <<EOF
Deze map bevat $("$DEST/bin/qemu-img" --version | head -1), gelicentieerd onder de GNU GPL v2.
Broncode: https://www.qemu.org/download/#source
EOF

# Signeren: dylibs gewoon, binaries met het hypervisor-entitlement.
# Zonder dit entitlement weigert macOS Hypervisor.framework en valt YorVM terug op emulatie.
for l in "$DEST"/lib/*.dylib; do
  codesign --force --timestamp=none -s "$IDENTITY" "$l"
done
for b in "${BINS[@]}"; do
  codesign --force --timestamp=none --options runtime --entitlements "$ENT" -s "$IDENTITY" "$DEST/bin/$b"
done

# Controle: draait de gebundelde QEMU zonder Homebrew-paden?
"$DEST/bin/qemu-system-x86_64" -L "$DEST/share" --version | head -1
otool -L "$DEST/bin/qemu-system-aarch64" | grep -q "$PREFIX" && { echo "FOUT: nog verwijzingen naar $PREFIX"; exit 1; }
echo "QEMU gebundeld in $DEST ($(du -sh "$DEST" | cut -f1))"
