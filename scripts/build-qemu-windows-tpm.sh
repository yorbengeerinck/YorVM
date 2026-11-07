#!/usr/bin/env bash
# Bouwt voor Windows: QEMU met TPM-ondersteuning (patch patches/qemu/) en
# yorvm-tpm (software-TPM op libtpms). Draait in een MSYS2-shell:
#   UCRT64      -> Windows x64
#   CLANGARM64  -> Windows op ARM
#
# Werkwijze: het officiële MSYS2-recept van QEMU (zelfde opties als het
# gewone MSYS2-pakket, dus ook WHPX), met alleen onze patch erbij. Het
# resultaat wordt in de MSYS2-omgeving geïnstalleerd; de bundelscripts
# kopiëren het daarna zoals altijd.
#
# Duurt 30 tot 60 minuten (QEMU bouwen).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
: "${MINGW_PACKAGE_PREFIX:?draai dit in een MSYS2-shell (UCRT64 of CLANGARM64)}"
P="$MINGW_PACKAGE_PREFIX"
WORK="${YORVM_BUILD_DIR:-$ROOT/target/qemu-windows-tpm}"
mkdir -p "$WORK"

# Vaste versies (reproduceerbaar).
LIBTPMS_TAG=v0.10.2
LIBTPMS_COMMIT=03ff2481e133540be3b3ffe3daa1483d2a73d967   # commit achter de (annotated) tag
MINGW_PACKAGES_COMMIT=7589dd6d60944958094d277f5db1913a61339366   # mingw-w64-qemu 11.1.3-1
QEMU_VERSION=11.1.3
QEMU_SHA256=5a8289c7940dc77d3873c81a6c29ba3afe1446fc9d36e77fa1658cdbecb84b22

echo "== Bouwgereedschap"
# -Sy: verse pakketlijst (de MSYS2 op build-machines is vaak verouderd).
pacman -Sy --needed --noconfirm \
  base-devel git autoconf automake libtool patch \
  "$P-toolchain" "$P-pkgconf" "$P-openssl" "$P-libsystre" "$P-rust" "$P-python"

echo "== libtpms $LIBTPMS_TAG (statisch)"
LT="$WORK/libtpms"
if [ ! -f "$WORK/libtpms-prefix/lib/libtpms.a" ]; then
  rm -rf "$LT"
  git clone --quiet --depth 1 --branch "$LIBTPMS_TAG" https://github.com/stefanberger/libtpms.git "$LT"
  [ "$(git -C "$LT" rev-parse HEAD)" = "$LIBTPMS_COMMIT" ] || { echo "FOUT: libtpms-tag wijst niet naar de verwachte commit" >&2; exit 1; }
  # MinGW-aanpassingen (getest met kruiscompilatie + Wine), zie de patch.
  git -C "$LT" apply "$ROOT"/patches/libtpms/*.patch
  # regex.h komt uit libsystre (TRE); %zu e.d. via de ANSI-stdio van MinGW.
  (cd "$LT" && ./autogen.sh --prefix="$WORK/libtpms-prefix" --with-openssl --with-tpm2 --without-tpm1 \
      --disable-shared --enable-static --disable-dependency-tracking \
      CPPFLAGS="-D__USE_MINGW_ANSI_STDIO=1" \
      CFLAGS="-O2 -Wno-error=format -Wno-error=format-extra-args -Wno-format" \
      LIBS="-lsystre" \
    && make -C src -j"$(nproc)" && make -C src install && make -C include install)
  # Alleen bibliotheek en headers: de handleidingen vragen pod2man (perl) en
  # de tests zijn hier niet nodig.
fi

echo "== QEMU uit het MSYS2-recept, met de TPM-patch"
REC="$WORK/MINGW-packages"
if [ ! -d "$REC/.git" ]; then
  git clone --quiet --filter=blob:none --no-checkout https://github.com/msys2/MINGW-packages.git "$REC"
fi
git -C "$REC" sparse-checkout set mingw-w64-qemu
# reset --hard: ook een recept dat een vorige poging aanpaste, komt terug in de originele staat.
git -C "$REC" checkout --quiet "$MINGW_PACKAGES_COMMIT"
git -C "$REC" reset --hard --quiet "$MINGW_PACKAGES_COMMIT"
Q="$REC/mingw-w64-qemu"
cp "$ROOT"/patches/qemu/*.patch "$Q/"
python3 - "$Q/PKGBUILD" "$ROOT"/patches/qemu/*.patch <<'PY'
import sys, os, re
pkgbuild, patches = sys.argv[1], [os.path.basename(p) for p in sys.argv[2:]]
# newline="\n": Python in MSYS2 is een Windows-programma en zou anders CRLF
# schrijven, wat makepkg weigert.
s = open(pkgbuild, newline="\n").read()
if "YorVM" not in s:
    s = s.replace("pkgrel=1", "pkgrel=1  # YorVM: TPM-patch", 1)
    s = re.sub(r"source=\(", "source=(\n  " + " ".join(patches), s, count=1)
    s = re.sub(r"sha256sums=\(", "sha256sums=(" + " ".join(["'SKIP'"] * len(patches)) + "\n            ", s, count=1)
    s = s.replace("  #apply_patch_with_msg whpx.$I.patch",
                  "  #apply_patch_with_msg whpx.$I.patch\n  apply_patch_with_msg " + " ".join(patches), 1)
    open(pkgbuild, "w", newline="\n").write(s)
PY
# Broncode van QEMU vooraf ophalen. Lukt curl van MSYS2 niet (b.v. een
# antivirus of netwerk dat HTTPS onderschept: Windows kent dat certificaat,
# MSYS2 niet), dan via PowerShell met de certificaten van Windows. makepkg
# gebruikt bestaande bestanden en controleert de SHA-256 nog eens.
for f in "qemu-$QEMU_VERSION.tar.xz" "qemu-$QEMU_VERSION.tar.xz.sig"; do
  [ -s "$Q/$f" ] && continue
  echo "Downloaden: $f"
  if ! curl -fsSL --retry 3 -o "$Q/$f" "https://download.qemu.org/$f"; then
    rm -f "$Q/$f"
    powershell.exe -NoProfile -Command "\$ProgressPreference='SilentlyContinue'; Invoke-WebRequest -UseBasicParsing -Uri 'https://download.qemu.org/$f' -OutFile '$(cygpath -w "$Q/$f")'"
  fi
done
if [ "$(sha256sum "$Q/qemu-$QEMU_VERSION.tar.xz" | cut -d' ' -f1)" != "$QEMU_SHA256" ]; then
  echo "FOUT: controlesom van qemu-$QEMU_VERSION.tar.xz klopt niet" >&2
  rm -f "$Q/qemu-$QEMU_VERSION.tar.xz"
  exit 1
fi
(cd "$Q" && MINGW_ARCH="${MSYSTEM,,}" makepkg-mingw --syncdeps --noconfirm --skippgpcheck --force --cleanbuild)
pacman -U --noconfirm "$Q"/"$P"-qemu-[0-9]*.pkg.tar.zst "$Q"/"$P"-qemu-common-*.pkg.tar.zst "$Q"/"$P"-qemu-image-util-*.pkg.tar.zst

# Controle: deze QEMU kent nu de TPM-emulator met data-addr.
if ! "$MINGW_PREFIX/bin/qemu-system-x86_64.exe" -tpmdev help 2>&1 | grep -qw emulator; then
  echo "FOUT: de gebouwde QEMU heeft geen TPM-emulator" >&2
  exit 1
fi

echo "== yorvm-tpm"
# Lukt downloaden niet (certificaten), dan offline uit de cache die het
# PowerShell-script vooraf vulde.
export LIBTPMS_LIB_DIR="$WORK/libtpms-prefix/lib" LIBTPMS_STATIC=1 LIBTPMS_EXTRA_LIBS="systre,pthread"
(cd "$ROOT" && { cargo build --release -p yorvm-tpm --locked || cargo build --release -p yorvm-tpm --locked --offline; })
cp "$ROOT/target/release/yorvm-tpm.exe" "$MINGW_PREFIX/bin/"
"$MINGW_PREFIX/bin/yorvm-tpm.exe" --version

echo "Klaar: QEMU met TPM en yorvm-tpm staan in $MINGW_PREFIX/bin"
