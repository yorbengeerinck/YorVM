#!/usr/bin/env bash
# Builds for Windows: QEMU with TPM support (patch patches/qemu/) and
# yorvm-tpm (software TPM on libtpms). Runs in an MSYS2 shell:
#   UCRT64      -> Windows x64
#   CLANGARM64  -> Windows on ARM
#
# Method: the official MSYS2 recipe of QEMU (same options as the normal
# MSYS2 package, so also WHPX), with only our patch added. The result
# is installed in the MSYS2 environment; the bundle scripts then copy it
# as usual.
#
# Takes 30 to 60 minutes (building QEMU).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
: "${MINGW_PACKAGE_PREFIX:?run this in an MSYS2 shell (UCRT64 or CLANGARM64)}"
P="$MINGW_PACKAGE_PREFIX"
WORK="${YORVM_BUILD_DIR:-$ROOT/target/qemu-windows-tpm}"
mkdir -p "$WORK"

# Fixed versions (reproducible).
LIBTPMS_TAG=v0.10.2
LIBTPMS_COMMIT=03ff2481e133540be3b3ffe3daa1483d2a73d967   # commit behind the (annotated) tag
MINGW_PACKAGES_COMMIT=7589dd6d60944958094d277f5db1913a61339366   # mingw-w64-qemu 11.1.3-1
QEMU_VERSION=11.1.3
QEMU_SHA256=5a8289c7940dc77d3873c81a6c29ba3afe1446fc9d36e77fa1658cdbecb84b22

echo "== Build tools"
# -Sy: fresh package list (the MSYS2 on build machines is often outdated).
pacman -Sy --needed --noconfirm \
  base-devel git autoconf automake libtool patch flex bison \
  "$P-toolchain" "$P-pkgconf" "$P-openssl" "$P-libsystre" "$P-rust" "$P-python"

echo "== libtpms $LIBTPMS_TAG (static)"
LT="$WORK/libtpms"
if [ ! -f "$WORK/libtpms-prefix/lib/libtpms.a" ]; then
  rm -rf "$LT"
  git clone --quiet --depth 1 --branch "$LIBTPMS_TAG" https://github.com/stefanberger/libtpms.git "$LT"
  [ "$(git -C "$LT" rev-parse HEAD)" = "$LIBTPMS_COMMIT" ] || { echo "ERROR: libtpms tag does not point to the expected commit" >&2; exit 1; }
  # MinGW adjustments (tested with cross compilation + Wine), see the patch.
  git -C "$LT" apply "$ROOT"/patches/libtpms/*.patch
  # regex.h comes from libsystre (TRE); %zu etc. via the ANSI stdio of MinGW.
  (cd "$LT" && ./autogen.sh --prefix="$WORK/libtpms-prefix" --with-openssl --with-tpm2 --without-tpm1 \
      --disable-shared --enable-static --disable-dependency-tracking \
      CPPFLAGS="-D__USE_MINGW_ANSI_STDIO=1" \
      CFLAGS="-O2 -Wno-error=format -Wno-error=format-extra-args -Wno-format" \
      LIBS="-lsystre" \
    && make -C src -j"$(nproc)" && make -C src install && make -C include install)
  # Only library and headers: the manuals need pod2man (perl) and the
  # tests are not needed here.
fi

echo "== QEMU from the MSYS2 recipe, with the TPM patch"
REC="$WORK/MINGW-packages"
if [ ! -d "$REC/.git" ]; then
  git clone --quiet --filter=blob:none --no-checkout https://github.com/msys2/MINGW-packages.git "$REC"
fi
git -C "$REC" sparse-checkout set mingw-w64-qemu
# reset --hard: a recipe that a previous attempt changed is restored to its original state.
git -C "$REC" checkout --quiet "$MINGW_PACKAGES_COMMIT"
git -C "$REC" reset --hard --quiet "$MINGW_PACKAGES_COMMIT"
Q="$REC/mingw-w64-qemu"
cp "$ROOT"/patches/qemu/*.patch "$Q/"
python3 - "$Q/PKGBUILD" "$ROOT"/patches/qemu/*.patch <<'PY'
import sys, os, re
pkgbuild, patches = sys.argv[1], [os.path.basename(p) for p in sys.argv[2:]]
# newline="\n": Python in MSYS2 is a Windows program and would otherwise
# write CRLF, which makepkg refuses.
s = open(pkgbuild, newline="\n").read()
if "YorVM" not in s:
    s = s.replace("pkgrel=1", "pkgrel=1  # YorVM: TPM-patch", 1)
    s = re.sub(r"source=\(", "source=(\n  " + " ".join(patches), s, count=1)
    s = re.sub(r"sha256sums=\(", "sha256sums=(" + " ".join(["'SKIP'"] * len(patches)) + "\n            ", s, count=1)
    s = s.replace("  #apply_patch_with_msg whpx.$I.patch",
                  "  #apply_patch_with_msg whpx.$I.patch\n  apply_patch_with_msg " + " ".join(patches), 1)
    open(pkgbuild, "w", newline="\n").write(s)
PY
# Fetch the QEMU source in advance. If curl from MSYS2 fails (e.g. an antivirus or
# network that intercepts HTTPS: Windows knows that certificate, MSYS2 does not),
# then through PowerShell with the certificates of Windows. makepkg
# uses existing files and checks the SHA-256 again.
for f in "qemu-$QEMU_VERSION.tar.xz" "qemu-$QEMU_VERSION.tar.xz.sig"; do
  [ -s "$Q/$f" ] && continue
  echo "Downloading: $f"
  if ! curl -fsSL --retry 3 -o "$Q/$f" "https://download.qemu.org/$f"; then
    rm -f "$Q/$f"
    powershell.exe -NoProfile -Command "\$ProgressPreference='SilentlyContinue'; Invoke-WebRequest -UseBasicParsing -Uri 'https://download.qemu.org/$f' -OutFile '$(cygpath -w "$Q/$f")'"
  fi
done
if [ "$(sha256sum "$Q/qemu-$QEMU_VERSION.tar.xz" | cut -d' ' -f1)" != "$QEMU_SHA256" ]; then
  echo "ERROR: checksum of qemu-$QEMU_VERSION.tar.xz does not match" >&2
  rm -f "$Q/qemu-$QEMU_VERSION.tar.xz"
  exit 1
fi
(cd "$Q" && MINGW_ARCH="${MSYSTEM,,}" makepkg-mingw --syncdeps --noconfirm --skippgpcheck --force --cleanbuild)
pacman -U --noconfirm "$Q"/"$P"-qemu-[0-9]*.pkg.tar.zst "$Q"/"$P"-qemu-common-*.pkg.tar.zst "$Q"/"$P"-qemu-image-util-*.pkg.tar.zst

# Check: this QEMU now knows the TPM emulator with data-addr.
if ! "$MINGW_PREFIX/bin/qemu-system-x86_64.exe" -tpmdev help 2>&1 | grep -qw emulator; then
  echo "ERROR: the built QEMU has no TPM emulator" >&2
  exit 1
fi

echo "== yorvm-tpm"
# If downloading fails (certificates), then offline from the cache that the
# PowerShell script filled in advance.
export LIBTPMS_LIB_DIR="$WORK/libtpms-prefix/lib" LIBTPMS_STATIC=1 LIBTPMS_EXTRA_LIBS="systre,pthread"
(cd "$ROOT" && { cargo build --release -p yorvm-tpm --locked || cargo build --release -p yorvm-tpm --locked --offline; })
cp "$ROOT/target/release/yorvm-tpm.exe" "$MINGW_PREFIX/bin/"
"$MINGW_PREFIX/bin/yorvm-tpm.exe" --version

echo "Done: QEMU with TPM and yorvm-tpm are in $MINGW_PREFIX/bin"
