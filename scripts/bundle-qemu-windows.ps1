# Collects QEMU for the Windows installer of YorVM.
# Result: app/src-tauri/qemu/  (bundled by tauri.windows.conf.json and
# placed next to YorVM.exe after installation).
#
# Usage:  pwsh scripts/bundle-qemu-windows.ps1
# Requires: QEMU installed (the script does that itself via Chocolatey if it is missing)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$dest = Join-Path $root "app\src-tauri\qemu"
$src  = "C:\Program Files\qemu"
$msys = "C:\msys64"

# With YORVM_QEMU_TPM=1: build QEMU with TPM (patch patches/qemu) + yorvm-tpm
# ourselves in MSYS2 (UCRT64), 30 to 60 minutes. Without it: the normal build from
# qemu.weilnetz.de, without TPM (Windows 11 then installs through a workaround).
$tpm = $env:YORVM_QEMU_TPM -eq "1"
if ($tpm) {
    if (-not (Test-Path "$msys\usr\bin\bash.exe")) {
        if ($env:CI) { throw "MSYS2 is missing on the build machine" }
        winget install --id MSYS2.MSYS2 -e --silent --accept-package-agreements --accept-source-agreements
    }
    # Fetch the crates for yorvm-tpm in advance with the normal Cargo of Windows (that
    # uses the certificates of Windows, also behind an antivirus that intercepts HTTPS).
    # The Cargo of MSYS2 then uses the same cache.
    if (-not $env:CARGO_HOME) { $env:CARGO_HOME = Join-Path $env:USERPROFILE ".cargo" }
    if (Get-Command cargo -ErrorAction SilentlyContinue) {
        Push-Location $root
        cargo fetch --locked | Out-Host
        Pop-Location
    }
    $rootPosix = (& "$msys\usr\bin\cygpath.exe" -u $root).Trim()
    $env:MSYSTEM = "UCRT64"
    & "$msys\usr\bin\bash.exe" -lc "cd '$rootPosix' && bash scripts/build-qemu-windows-tpm.sh" | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "Building QEMU with TPM failed" }
    Remove-Item Env:\MSYSTEM
    $src = "$msys\ucrt64\bin"
}

if (-not $tpm -and -not (Test-Path "$src\qemu-img.exe")) {
    if ($env:CI) {
        Write-Host "QEMU not found, installing via Chocolatey..."
        choco install qemu -y --no-progress
    } else {
        # Locally: winget (built into Windows 11), at most one UAC window.
        Write-Host "QEMU not found, installing via winget..."
        winget install --id SoftwareFreedomConservancy.QEMU -e --silent --accept-package-agreements --accept-source-agreements
    }
}
if (-not (Test-Path "$src\qemu-img.exe")) {
    throw "QEMU is not in $src. Install QEMU (winget install --id SoftwareFreedomConservancy.QEMU -e) and try again."
}

if (Test-Path $dest) { Remove-Item -Recurse -Force $dest }
New-Item -ItemType Directory -Path $dest | Out-Null

# Only the emulators that YorVM uses (saves hundreds of MB).
$keep = @("qemu-system-x86_64.exe", "qemu-system-aarch64.exe", "qemu-system-riscv64.exe", "qemu-img.exe")
# SDL3.dll: MSYS2's SDL2.dll (sdl2-compat) loads it at runtime, so ldd does not list it.
if ($tpm) { $keep += "yorvm-tpm.exe", "SDL3.dll" }
foreach ($f in $keep) {
    if (Test-Path (Join-Path $src $f)) { Copy-Item (Join-Path $src $f) $dest }
}
if ($tpm) {
    # MSYS2: only the DLLs that the programs really use (via ldd).
    $list = ($keep | ForEach-Object { "/ucrt64/bin/$_" }) -join " "
    $deps = & "$msys\usr\bin\bash.exe" -lc "for b in $list; do [ -f `$b ] && ldd `$b; done | awk '{print `$3}' | grep -i '^/ucrt64/' | sort -u"
    foreach ($d in $deps) {
        Copy-Item (& "$msys\usr\bin\cygpath.exe" -w $d) $dest -ErrorAction SilentlyContinue
    }
    if (-not (Test-Path (Join-Path $dest "SDL3.dll"))) { throw "SDL3.dll is missing; QEMU cannot start without it" }
    Copy-Item -Recurse "$msys\ucrt64\share\qemu" (Join-Path $dest "share")
} else {
    # All DLLs (QEMU is dynamically linked) and the data folder (firmware, keymaps).
    Copy-Item "$src\*.dll" $dest
    Copy-Item -Recurse "$src\share" (Join-Path $dest "share")
}

# GPL obligation: state the version and where the source code is.
$version = (& "$dest\qemu-img.exe" --version | Select-Object -First 1)
@"
This folder contains QEMU ($version), licensed under the GNU GPL v2.
Source code: https://www.qemu.org/download/#source
Windows builds: https://qemu.weilnetz.de/
"@ | Out-File -Encoding utf8 (Join-Path $dest "QEMU-LICENSE-INFO.txt")
if (Test-Path "$src\COPYING") { Copy-Item "$src\COPYING" $dest }
if ($tpm) {
    # Modified QEMU (GPL): the changes are included, plus libtpms (BSD-3-Clause).
    $pd = Join-Path $dest "patches"
    New-Item -ItemType Directory -Force -Path $pd | Out-Null
    Copy-Item (Join-Path $root "patches\qemu\*.patch") $pd
    @"
This QEMU is built with the MSYS2 recipe (UCRT64) and the YorVM patches in the folder patches\
(TPM on Windows). yorvm-tpm.exe contains libtpms (BSD-3-Clause, https://github.com/stefanberger/libtpms).
"@ | Out-File -Encoding utf8 -Append (Join-Path $dest "QEMU-LICENSE-INFO.txt")
}

$size = (Get-ChildItem -Recurse $dest | Measure-Object -Property Length -Sum).Sum / 1MB
Write-Host ("QEMU bundled in {0} ({1:N0} MB)" -f $dest, $size)

# --- TAP driver (OpenVPN tap-windows6) for bridged networking ---------------------
# The YorVM installer installs it silently, so the user does not
# have to download anything separately. We check the digital signature of OpenVPN.
$drivers = Join-Path $root "app\src-tauri\drivers"
New-Item -ItemType Directory -Force -Path $drivers | Out-Null
$tapExe = Join-Path $drivers "tap-windows.exe"
$tapUrl = "https://build.openvpn.net/downloads/releases/tap-windows-9.24.2-I601-Win10.exe"
if (-not (Test-Path $tapExe)) {
    Write-Host "Downloading TAP driver..."
    Invoke-WebRequest -Uri $tapUrl -OutFile $tapExe -UseBasicParsing
}
$sig = Get-AuthenticodeSignature $tapExe
if ($sig.Status -ne "Valid" -or $sig.SignerCertificate.Subject -notmatch "OpenVPN") {
    Remove-Item $tapExe -Force
    throw "Signature of the TAP driver is wrong ($($sig.Status)); not bundled."
}
@"
tap-windows.exe: TAP-Windows driver of OpenVPN Inc. (tap-windows6), GPL-2.0.
Source code: https://github.com/OpenVPN/tap-windows6
"@ | Out-File -Encoding utf8 (Join-Path $drivers "LICENSE-INFO.txt")
Write-Host "TAP driver ready: $tapExe ($($sig.SignerCertificate.Subject))"

# --- UsbDk (Red Hat) + usbredirect: USB passthrough without a driver swap ---------
# UsbDk installer from the official releases on GitHub, signature checked.
$usbdk = Join-Path $drivers "UsbDk_x64.msi"
$usbdkUrl = "https://github.com/daynix/UsbDk/releases/download/v1.00-22/UsbDk_1.0.22_x64.msi"
try {
    if (-not (Test-Path $usbdk)) {
        Write-Host "Downloading UsbDk..."
        Invoke-WebRequest -Uri $usbdkUrl -OutFile $usbdk -UseBasicParsing
    }
    $sig = Get-AuthenticodeSignature $usbdk
    if ($sig.Status -ne "Valid" -or $sig.SignerCertificate.Subject -notmatch "Red Hat|Daynix") {
        Remove-Item $usbdk -Force
        Write-Warning "Signature of UsbDk is wrong ($($sig.Status)); USB falls back to usb-host."
    } else {
        Write-Host "UsbDk ready ($($sig.SignerCertificate.Subject))"
        "UsbDk_x64.msi: UsbDk by Red Hat/Daynix, Apache-2.0. Source code: https://github.com/daynix/UsbDk" |
            Out-File -Encoding utf8 -Append (Join-Path $drivers "LICENSE-INFO.txt")
    }
} catch {
    Write-Warning "UsbDk not downloaded: $_"
}

# usbipd-win (x64) as a fallback if UsbDk does not install; same method as on ARM64.
$usbipd = Join-Path $drivers "usbipd-win.msi"
$usbipdUrl = "https://github.com/dorssel/usbipd-win/releases/download/v5.3.0/usbipd-win_5.3.0_x64.msi"
$usbipdSha = "1C984914AEC944DE19B64EFF232421439629699F8138E3DDC29301175BC6D938"
try {
    if (-not (Test-Path $usbipd)) { Invoke-WebRequest -Uri $usbipdUrl -OutFile $usbipd -UseBasicParsing }
    $hash = (Get-FileHash $usbipd -Algorithm SHA256).Hash
    $sig = Get-AuthenticodeSignature $usbipd
    if ($hash -ne $usbipdSha -or $sig.Status -ne "Valid") {
        Remove-Item $usbipd -Force
        Write-Warning "usbipd-win is wrong (checksum or signature); not bundled."
    } else {
        "usbipd-win.msi: usbipd-win by Frans van Dorsselaer, GPL-3.0. Source code: https://github.com/dorssel/usbipd-win" |
            Out-File -Encoding utf8 -Append (Join-Path $drivers "LICENSE-INFO.txt")
    }
} catch {
    Write-Warning "usbipd-win not downloaded: $_"
}

# usbredirect (usbredir-project, MSYS2) in its own folder with its own DLLs,
# so that they do not clash with the DLLs of QEMU.
if (-not (Test-Path "$msys\usr\bin\bash.exe")) {
    if ($env:CI) { throw "MSYS2 is missing on the build machine" }
    Write-Host "Installing MSYS2 via winget (needed for usbredirect)..."
    winget install --id MSYS2.MSYS2 -e --silent --accept-package-agreements --accept-source-agreements
}
# UCRT64: MSYS2 no longer builds usbredir for the old MINGW64 environment.
# -Sy: the MSYS2 on the build machine often has an outdated package list.
& "$msys\usr\bin\bash.exe" -lc "pacman -Sy --noconfirm --needed mingw-w64-ucrt-x86_64-usbredir" | Out-Host
if ($LASTEXITCODE -ne 0) { throw "Installing usbredir from MSYS2 (UCRT64) failed" }
$redirDest = Join-Path $dest "usbredir"
New-Item -ItemType Directory -Force -Path $redirDest | Out-Null
Copy-Item "$msys\ucrt64\bin\usbredirect.exe" $redirDest
$deps = & "$msys\usr\bin\bash.exe" -lc "ldd /ucrt64/bin/usbredirect.exe | awk '{print `$3}' | grep -i '^/ucrt64/' | sort -u"
foreach ($d in $deps) {
    $win = & "$msys\usr\bin\cygpath.exe" -w $d
    Copy-Item $win $redirDest
}
"usbredirect + DLLs: usbredir (GPL-2.0+/LGPL-2.1+), libusb (LGPL-2.1+), GLib (LGPL-2.1+) from MSYS2. Source code: https://gitlab.freedesktop.org/spice/usbredir" |
    Out-File -Encoding utf8 (Join-Path $redirDest "LICENSE-INFO.txt")
& (Join-Path $redirDest "usbredirect.exe") --help | Select-Object -First 1
Write-Host "usbredirect ready in $redirDest"
