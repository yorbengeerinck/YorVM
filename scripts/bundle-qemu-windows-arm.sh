#!/usr/bin/env bash
# Collects QEMU for the Windows-on-ARM installer of YorVM (Snapdragon etc.).
# Runs in an MSYS2 shell (CLANGARM64). QEMU 11+ is needed: only from that
# version can QEMU use the Windows hypervisor (WHPX) on ARM.
#
# Result: app/src-tauri/qemu/  -> after installation next to YorVM.exe
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
# setup-msys2 uses a strict PATH by default, so Windows tools need their full path.
POWERSHELL="$(command -v powershell.exe || echo /c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe)"
DEST="$ROOT/app/src-tauri/qemu"
PREFIX=/clangarm64

rm -rf "$DEST"
mkdir -p "$DEST/share"

# With YORVM_QEMU_TPM=1: first build QEMU with TPM and yorvm-tpm ourselves
# (30 to 60 minutes). Without it: the normal MSYS2 package, without TPM.
if [ "${YORVM_QEMU_TPM:-0}" = "1" ]; then
  bash "$ROOT/scripts/build-qemu-windows-tpm.sh"
fi

BINS=(qemu-system-aarch64 qemu-system-x86_64 qemu-img)
# yorvm-tpm (software TPM) if it is there.
[ -f "$PREFIX/bin/yorvm-tpm.exe" ] && BINS+=(yorvm-tpm)
for b in "${BINS[@]}"; do
  cp "$PREFIX/bin/$b.exe" "$DEST/"
done

# All DLLs of the MSYS2 environment, like the x64 bundle does. Only the DLLs that
# ldd reports are not enough: QEMU also loads some libraries at runtime (not in ldd).
cp -n "$PREFIX"/bin/*.dll "$DEST/"

# Fail loudly if a program cannot find a library (a silent failure gave exit code 127 before).
# api-ms-win-* and ext-ms-* are Windows API sets: ldd never finds them, Windows resolves them.
for b in "${BINS[@]}"; do
  MISSING="$(ldd "$PREFIX/bin/$b.exe" | grep "not found" | grep -viE 'api-ms-win-|ext-ms-' || true)"
  if [ -n "$MISSING" ]; then
    echo "::error::$b.exe cannot find libraries:"
    echo "$MISSING"
    exit 1
  fi
done

# Firmware (edk2 for ARM and x86), keymaps, ROMs
cp -R "$PREFIX/share/qemu/." "$DEST/share/"

# Check: at least QEMU 11 (WHPX on ARM) and it runs without MSYS2 paths
VERSION_LINE="$("$DEST/qemu-system-aarch64.exe" -L "$DEST/share" --version 2>&1 | head -1)" || true
if [ -z "$VERSION_LINE" ]; then
  echo "::error::qemu-system-aarch64.exe does not run (missing library or wrong build)" >&2
  exit 1
fi
echo "$VERSION_LINE"
MAJOR="$(echo "$VERSION_LINE" | sed -E 's/.*version ([0-9]+)\..*/\1/')"
if [ "$MAJOR" -lt 11 ]; then
  echo "ERROR: QEMU $MAJOR is too old; WHPX on ARM requires QEMU 11 or newer" >&2
  exit 1
fi
# (No `tee /dev/stderr`: that path does not exist in the MSYS2 shell of Actions.)
ACCELS="$("$DEST/qemu-system-aarch64.exe" -L "$DEST/share" -accel help 2>&1 || true)"
echo "Accelerators in this build:"
echo "$ACCELS"
if ! echo "$ACCELS" | grep -qi whpx; then
  # Not a hard error: the app still works (through emulation), but slower.
  echo "::warning::This QEMU build ($VERSION_LINE) has no WHPX; ARM VMs then run through emulation (TCG)."
fi

cat > "$DEST/QEMU-LICENSE-INFO.txt" <<EOF
This folder contains $VERSION_LINE (MSYS2 CLANGARM64 build), licensed under the GNU GPL v2.
Source code: https://www.qemu.org/download/#source
Build recipe: https://github.com/msys2/MINGW-packages/tree/master/mingw-w64-qemu
EOF
if [ -f "$DEST/yorvm-tpm.exe" ]; then
  # Modified QEMU (GPL): the changes are included, plus libtpms (BSD-3-Clause).
  mkdir -p "$DEST/patches" && cp "$ROOT"/patches/qemu/*.patch "$DEST/patches/"
  echo "Built with the YorVM patches in patches/ (TPM on Windows). yorvm-tpm.exe contains libtpms (BSD-3-Clause, https://github.com/stefanberger/libtpms)." >> "$DEST/QEMU-LICENSE-INFO.txt"
fi

echo "QEMU bundled in $DEST ($(du -sh "$DEST" | cut -f1))"

# TAP driver (bridged network) for the installer, with a signature check.
DRV="$ROOT/app/src-tauri/drivers"
mkdir -p "$DRV"
curl -fsSL -o "$DRV/tap-windows.exe" https://build.openvpn.net/downloads/releases/tap-windows-9.24.2-I601-Win10.exe
SIG="$("$POWERSHELL" -NoProfile -Command "(Get-AuthenticodeSignature '$(cygpath -w "$DRV/tap-windows.exe")').Status")"
case "$SIG" in
  Valid*) echo "TAP driver ready" ;;
  *) echo "::warning::TAP driver is not validly signed ($SIG); bridged networking must then be set up later through the app"; rm -f "$DRV/tap-windows.exe" ;;
esac
echo "tap-windows.exe: TAP-Windows driver of OpenVPN Inc. (tap-windows6), GPL-2.0. Source code: https://github.com/OpenVPN/tap-windows6" > "$DRV/LICENSE-INFO.txt"

# usbipd-win (ARM64): USB passthrough on Windows ARM, where UsbDk does not exist.
# Fixed version with a checksum; then also the signature.
USBIPD_VER=5.3.0
USBIPD_SHA=efd7c4eb99b144c1623e616064a7b262f83d0994b0d7fde16c95d4b07528b24d
curl -fsSL -o "$DRV/usbipd-win.msi" "https://github.com/dorssel/usbipd-win/releases/download/v$USBIPD_VER/usbipd-win_${USBIPD_VER}_arm64.msi"
if [ "$(sha256sum "$DRV/usbipd-win.msi" | cut -d' ' -f1)" != "$USBIPD_SHA" ]; then
  echo "::warning::checksum of usbipd-win does not match; USB on ARM64 must then be set up later"; rm -f "$DRV/usbipd-win.msi"
else
  SIG="$("$POWERSHELL" -NoProfile -Command "(Get-AuthenticodeSignature '$(cygpath -w "$DRV/usbipd-win.msi")').Status")"
  case "$SIG" in
    Valid*) echo "usbipd-win ready" ;;
    *) echo "::warning::usbipd-win is not validly signed ($SIG)"; rm -f "$DRV/usbipd-win.msi" ;;
  esac
fi
echo "usbipd-win.msi: usbipd-win by Frans van Dorsselaer, GPL-3.0. Source code: https://github.com/dorssel/usbipd-win" >> "$DRV/LICENSE-INFO.txt"
