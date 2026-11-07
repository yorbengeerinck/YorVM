#!/usr/bin/env bash
# Verzamelt QEMU voor de Windows-op-ARM-installer van YorVM (Snapdragon e.d.).
# Draait in een MSYS2-shell (CLANGARM64). QEMU 11+ is nodig: pas sinds die
# versie kan QEMU de Windows-hypervisor (WHPX) op ARM gebruiken.
#
# Resultaat: app/src-tauri/qemu/  -> na installatie naast YorVM.exe
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DEST="$ROOT/app/src-tauri/qemu"
PREFIX=/clangarm64

rm -rf "$DEST"
mkdir -p "$DEST/share"

# Met YORVM_QEMU_TPM=1: eerst QEMU met TPM en yorvm-tpm zelf bouwen
# (30 tot 60 minuten). Zonder: het gewone MSYS2-pakket, zonder TPM.
if [ "${YORVM_QEMU_TPM:-0}" = "1" ]; then
  bash "$ROOT/scripts/build-qemu-windows-tpm.sh"
fi

BINS=(qemu-system-aarch64 qemu-system-x86_64 qemu-img)
# yorvm-tpm (software-TPM) als die er is.
[ -f "$PREFIX/bin/yorvm-tpm.exe" ] && BINS+=(yorvm-tpm)
for b in "${BINS[@]}"; do
  cp "$PREFIX/bin/$b.exe" "$DEST/"
done

# Alle DLL's waar QEMU van afhangt (alleen die uit MSYS2, niet die van Windows)
for b in "${BINS[@]}"; do
  ldd "$PREFIX/bin/$b.exe" | awk '{print $3}' | grep -i "^$PREFIX/" || true
done | sort -u | while read -r dll; do
  cp -n "$dll" "$DEST/"
done

# Firmware (edk2 voor ARM en x86), keymaps, ROMs
cp -R "$PREFIX/share/qemu/." "$DEST/share/"

# Controle: minstens QEMU 11 (WHPX op ARM) en draait zonder MSYS2-paden
VERSION_LINE="$("$DEST/qemu-system-aarch64.exe" -L "$DEST/share" --version | head -1)"
echo "$VERSION_LINE"
MAJOR="$(echo "$VERSION_LINE" | sed -E 's/.*version ([0-9]+)\..*/\1/')"
if [ "$MAJOR" -lt 11 ]; then
  echo "FOUT: QEMU $MAJOR is te oud; WHPX op ARM vereist QEMU 11 of nieuwer" >&2
  exit 1
fi
# (Geen `tee /dev/stderr`: dat pad bestaat niet in de MSYS2-shell van Actions.)
ACCELS="$("$DEST/qemu-system-aarch64.exe" -L "$DEST/share" -accel help 2>&1 || true)"
echo "Accelerators in deze build:"
echo "$ACCELS"
if ! echo "$ACCELS" | grep -qi whpx; then
  # Geen harde fout: de app werkt dan nog (via emulatie), maar trager.
  echo "::warning::Deze QEMU-build ($VERSION_LINE) heeft geen WHPX; ARM-VM's draaien dan via emulatie (TCG)."
fi

cat > "$DEST/QEMU-LICENSE-INFO.txt" <<EOF
Deze map bevat $VERSION_LINE (MSYS2 CLANGARM64-build), gelicentieerd onder de GNU GPL v2.
Broncode: https://www.qemu.org/download/#source
Build-recept: https://github.com/msys2/MINGW-packages/tree/master/mingw-w64-qemu
EOF
if [ -f "$DEST/yorvm-tpm.exe" ]; then
  # Aangepaste QEMU (GPL): de wijzigingen gaan mee, plus libtpms (BSD-3-Clause).
  mkdir -p "$DEST/patches" && cp "$ROOT"/patches/qemu/*.patch "$DEST/patches/"
  echo "Gebouwd met de YorVM-patches in patches/ (TPM op Windows). yorvm-tpm.exe bevat libtpms (BSD-3-Clause, https://github.com/stefanberger/libtpms)." >> "$DEST/QEMU-LICENSE-INFO.txt"
fi

echo "QEMU gebundeld in $DEST ($(du -sh "$DEST" | cut -f1))"

# TAP-driver (bridged netwerk) voor de installer, met controle van de handtekening.
DRV="$ROOT/app/src-tauri/drivers"
mkdir -p "$DRV"
curl -fsSL -o "$DRV/tap-windows.exe" https://build.openvpn.net/downloads/releases/tap-windows-9.24.2-I601-Win10.exe
SIG="$(powershell.exe -NoProfile -Command "(Get-AuthenticodeSignature '$(cygpath -w "$DRV/tap-windows.exe")').Status")"
case "$SIG" in
  Valid*) echo "TAP-driver klaar" ;;
  *) echo "::warning::TAP-driver niet geldig ondertekend ($SIG); bridged netwerk moet dan later via de app"; rm -f "$DRV/tap-windows.exe" ;;
esac
echo "tap-windows.exe: TAP-Windows-driver van OpenVPN Inc. (tap-windows6), GPL-2.0. Broncode: https://github.com/OpenVPN/tap-windows6" > "$DRV/LICENSE-INFO.txt"

# usbipd-win (ARM64): USB-doorgifte op Windows ARM, waar UsbDk niet bestaat.
# Vaste versie met controlesom; daarna ook de handtekening.
USBIPD_VER=5.3.0
USBIPD_SHA=efd7c4eb99b144c1623e616064a7b262f83d0994b0d7fde16c95d4b07528b24d
curl -fsSL -o "$DRV/usbipd-win.msi" "https://github.com/dorssel/usbipd-win/releases/download/v$USBIPD_VER/usbipd-win_${USBIPD_VER}_arm64.msi"
if [ "$(sha256sum "$DRV/usbipd-win.msi" | cut -d' ' -f1)" != "$USBIPD_SHA" ]; then
  echo "::warning::controlesom van usbipd-win klopt niet; USB op ARM64 moet dan later"; rm -f "$DRV/usbipd-win.msi"
else
  SIG="$(powershell.exe -NoProfile -Command "(Get-AuthenticodeSignature '$(cygpath -w "$DRV/usbipd-win.msi")').Status")"
  case "$SIG" in
    Valid*) echo "usbipd-win klaar" ;;
    *) echo "::warning::usbipd-win niet geldig ondertekend ($SIG)"; rm -f "$DRV/usbipd-win.msi" ;;
  esac
fi
echo "usbipd-win.msi: usbipd-win van Frans van Dorsselaer, GPL-3.0. Broncode: https://github.com/dorssel/usbipd-win" >> "$DRV/LICENSE-INFO.txt"

