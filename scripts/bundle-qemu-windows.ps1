# Verzamelt QEMU voor de Windows-installer van YorVM.
# Resultaat: app/src-tauri/qemu/  (wordt door tauri.windows.conf.json meegebundeld
# en komt na installatie naast YorVM.exe terecht).
#
# Gebruik:  pwsh scripts/bundle-qemu-windows.ps1
# Vereist:  QEMU geïnstalleerd (doet het script zelf via Chocolatey als het ontbreekt)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$dest = Join-Path $root "app\src-tauri\qemu"
$src  = "C:\Program Files\qemu"
$msys = "C:\msys64"

# Met YORVM_QEMU_TPM=1: QEMU met TPM (patch patches/qemu) + yorvm-tpm zelf
# bouwen in MSYS2 (UCRT64), 30 tot 60 minuten. Zonder: de gewone build van
# qemu.weilnetz.de, zonder TPM (Windows 11 installeert dan via een omweg).
$tpm = $env:YORVM_QEMU_TPM -eq "1"
if ($tpm) {
    if (-not (Test-Path "$msys\usr\bin\bash.exe")) {
        if ($env:CI) { throw "MSYS2 ontbreekt op de build-machine" }
        winget install --id MSYS2.MSYS2 -e --silent --accept-package-agreements --accept-source-agreements
    }
    # Crates voor yorvm-tpm vooraf ophalen met de gewone Cargo van Windows (die
    # gebruikt de certificaten van Windows, ook achter een antivirus die HTTPS
    # onderschept). De Cargo van MSYS2 gebruikt daarna dezelfde cache.
    if (-not $env:CARGO_HOME) { $env:CARGO_HOME = Join-Path $env:USERPROFILE ".cargo" }
    if (Get-Command cargo -ErrorAction SilentlyContinue) {
        Push-Location $root
        cargo fetch --locked | Out-Host
        Pop-Location
    }
    $rootPosix = (& "$msys\usr\bin\cygpath.exe" -u $root).Trim()
    $env:MSYSTEM = "UCRT64"
    & "$msys\usr\bin\bash.exe" -lc "cd '$rootPosix' && bash scripts/build-qemu-windows-tpm.sh" | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "QEMU met TPM bouwen mislukte" }
    Remove-Item Env:\MSYSTEM
    $src = "$msys\ucrt64\bin"
}

if (-not $tpm -and -not (Test-Path "$src\qemu-img.exe")) {
    if ($env:CI) {
        Write-Host "QEMU niet gevonden, installeren via Chocolatey..."
        choco install qemu -y --no-progress
    } else {
        # Lokaal: winget (ingebouwd in Windows 11), vraagt hooguit één UAC-venster.
        Write-Host "QEMU niet gevonden, installeren via winget..."
        winget install --id SoftwareFreedomConservancy.QEMU -e --silent --accept-package-agreements --accept-source-agreements
    }
}
if (-not (Test-Path "$src\qemu-img.exe")) {
    throw "QEMU staat niet in $src. Installeer QEMU (winget install --id SoftwareFreedomConservancy.QEMU -e) en probeer opnieuw."
}

if (Test-Path $dest) { Remove-Item -Recurse -Force $dest }
New-Item -ItemType Directory -Path $dest | Out-Null

# Alleen de emulators die YorVM gebruikt (scheelt honderden MB).
$keep = @("qemu-system-x86_64.exe", "qemu-system-aarch64.exe", "qemu-system-riscv64.exe", "qemu-img.exe")
if ($tpm) { $keep += "yorvm-tpm.exe" }
foreach ($f in $keep) {
    if (Test-Path (Join-Path $src $f)) { Copy-Item (Join-Path $src $f) $dest }
}
if ($tpm) {
    # MSYS2: alleen de DLL's die de programma's echt gebruiken (via ldd).
    $list = ($keep | ForEach-Object { "/ucrt64/bin/$_" }) -join " "
    $deps = & "$msys\usr\bin\bash.exe" -lc "for b in $list; do [ -f `$b ] && ldd `$b; done | awk '{print `$3}' | grep -i '^/ucrt64/' | sort -u"
    foreach ($d in $deps) {
        Copy-Item (& "$msys\usr\bin\cygpath.exe" -w $d) $dest -ErrorAction SilentlyContinue
    }
    Copy-Item -Recurse "$msys\ucrt64\share\qemu" (Join-Path $dest "share")
} else {
    # Alle DLL's (QEMU is dynamisch gelinkt) en de data-map (firmware, keymaps).
    Copy-Item "$src\*.dll" $dest
    Copy-Item -Recurse "$src\share" (Join-Path $dest "share")
}

# GPL-verplichting: vermeld versie en waar de broncode staat.
$version = (& "$dest\qemu-img.exe" --version | Select-Object -First 1)
@"
Deze map bevat QEMU ($version), gelicentieerd onder de GNU GPL v2.
Broncode: https://www.qemu.org/download/#source
Windows-builds: https://qemu.weilnetz.de/
"@ | Out-File -Encoding utf8 (Join-Path $dest "QEMU-LICENSE-INFO.txt")
if (Test-Path "$src\COPYING") { Copy-Item "$src\COPYING" $dest }
if ($tpm) {
    # Aangepaste QEMU (GPL): de wijzigingen gaan mee, plus libtpms (BSD-3-Clause).
    $pd = Join-Path $dest "patches"
    New-Item -ItemType Directory -Force -Path $pd | Out-Null
    Copy-Item (Join-Path $root "patches\qemu\*.patch") $pd
    @"
Deze QEMU is gebouwd met het MSYS2-recept (UCRT64) en de YorVM-patches in de map patches\
(TPM op Windows). yorvm-tpm.exe bevat libtpms (BSD-3-Clause, https://github.com/stefanberger/libtpms).
"@ | Out-File -Encoding utf8 -Append (Join-Path $dest "QEMU-LICENSE-INFO.txt")
}

$size = (Get-ChildItem -Recurse $dest | Measure-Object -Property Length -Sum).Sum / 1MB
Write-Host ("QEMU gebundeld in {0} ({1:N0} MB)" -f $dest, $size)

# --- TAP-driver (OpenVPN tap-windows6) voor bridged netwerk ---------------------
# De YorVM-installer installeert die stil mee, zodat de gebruiker niets apart
# hoeft te downloaden. We controleren de digitale handtekening van OpenVPN.
$drivers = Join-Path $root "app\src-tauri\drivers"
New-Item -ItemType Directory -Force -Path $drivers | Out-Null
$tapExe = Join-Path $drivers "tap-windows.exe"
$tapUrl = "https://build.openvpn.net/downloads/releases/tap-windows-9.24.2-I601-Win10.exe"
if (-not (Test-Path $tapExe)) {
    Write-Host "TAP-driver downloaden..."
    Invoke-WebRequest -Uri $tapUrl -OutFile $tapExe -UseBasicParsing
}
$sig = Get-AuthenticodeSignature $tapExe
if ($sig.Status -ne "Valid" -or $sig.SignerCertificate.Subject -notmatch "OpenVPN") {
    Remove-Item $tapExe -Force
    throw "Handtekening van de TAP-driver klopt niet ($($sig.Status)); niet meegebundeld."
}
@"
tap-windows.exe: TAP-Windows-driver van OpenVPN Inc. (tap-windows6), GPL-2.0.
Broncode: https://github.com/OpenVPN/tap-windows6
"@ | Out-File -Encoding utf8 (Join-Path $drivers "LICENSE-INFO.txt")
Write-Host "TAP-driver klaar: $tapExe ($($sig.SignerCertificate.Subject))"

# --- UsbDk (Red Hat) + usbredirect: USB-doorgifte zonder driverwissel ---------
# UsbDk-installer van de officiële releases op GitHub, handtekening gecontroleerd.
$usbdk = Join-Path $drivers "UsbDk_x64.msi"
$usbdkUrl = "https://github.com/daynix/UsbDk/releases/download/v1.00-22/UsbDk_1.0.22_x64.msi"
try {
    if (-not (Test-Path $usbdk)) {
        Write-Host "UsbDk downloaden..."
        Invoke-WebRequest -Uri $usbdkUrl -OutFile $usbdk -UseBasicParsing
    }
    $sig = Get-AuthenticodeSignature $usbdk
    if ($sig.Status -ne "Valid" -or $sig.SignerCertificate.Subject -notmatch "Red Hat|Daynix") {
        Remove-Item $usbdk -Force
        Write-Warning "Handtekening van UsbDk klopt niet ($($sig.Status)); USB valt terug op usb-host."
    } else {
        Write-Host "UsbDk klaar ($($sig.SignerCertificate.Subject))"
        "UsbDk_x64.msi: UsbDk van Red Hat/Daynix, Apache-2.0. Broncode: https://github.com/daynix/UsbDk" |
            Out-File -Encoding utf8 -Append (Join-Path $drivers "LICENSE-INFO.txt")
    }
} catch {
    Write-Warning "UsbDk niet gedownload: $_"
}

# usbipd-win (x64) als terugval als UsbDk niet installeert; zelfde weg als op ARM64.
$usbipd = Join-Path $drivers "usbipd-win.msi"
$usbipdUrl = "https://github.com/dorssel/usbipd-win/releases/download/v5.3.0/usbipd-win_5.3.0_x64.msi"
$usbipdSha = "1C984914AEC944DE19B64EFF232421439629699F8138E3DDC29301175BC6D938"
try {
    if (-not (Test-Path $usbipd)) { Invoke-WebRequest -Uri $usbipdUrl -OutFile $usbipd -UseBasicParsing }
    $hash = (Get-FileHash $usbipd -Algorithm SHA256).Hash
    $sig = Get-AuthenticodeSignature $usbipd
    if ($hash -ne $usbipdSha -or $sig.Status -ne "Valid") {
        Remove-Item $usbipd -Force
        Write-Warning "usbipd-win klopt niet (controlesom of handtekening); niet meegebundeld."
    } else {
        "usbipd-win.msi: usbipd-win van Frans van Dorsselaer, GPL-3.0. Broncode: https://github.com/dorssel/usbipd-win" |
            Out-File -Encoding utf8 -Append (Join-Path $drivers "LICENSE-INFO.txt")
    }
} catch {
    Write-Warning "usbipd-win niet gedownload: $_"
}

# usbredirect (usbredir-project, MSYS2) in een eigen map met eigen DLL's,
# zodat die niet botsen met de DLL's van QEMU.
if (-not (Test-Path "$msys\usr\bin\bash.exe")) {
    if ($env:CI) { throw "MSYS2 ontbreekt op de build-machine" }
    Write-Host "MSYS2 installeren via winget (nodig voor usbredirect)..."
    winget install --id MSYS2.MSYS2 -e --silent --accept-package-agreements --accept-source-agreements
}
# UCRT64: MSYS2 bouwt usbredir niet meer voor de oude MINGW64-omgeving.
# -Sy: de MSYS2 op de build-machine heeft vaak een verouderde pakketlijst.
& "$msys\usr\bin\bash.exe" -lc "pacman -Sy --noconfirm --needed mingw-w64-ucrt-x86_64-usbredir" | Out-Host
if ($LASTEXITCODE -ne 0) { throw "usbredir uit MSYS2 (UCRT64) installeren mislukte" }
$redirDest = Join-Path $dest "usbredir"
New-Item -ItemType Directory -Force -Path $redirDest | Out-Null
Copy-Item "$msys\ucrt64\bin\usbredirect.exe" $redirDest
$deps = & "$msys\usr\bin\bash.exe" -lc "ldd /ucrt64/bin/usbredirect.exe | awk '{print `$3}' | grep -i '^/ucrt64/' | sort -u"
foreach ($d in $deps) {
    $win = & "$msys\usr\bin\cygpath.exe" -w $d
    Copy-Item $win $redirDest
}
"usbredirect + DLL's: usbredir (GPL-2.0+/LGPL-2.1+), libusb (LGPL-2.1+), GLib (LGPL-2.1+) uit MSYS2. Broncode: https://gitlab.freedesktop.org/spice/usbredir" |
    Out-File -Encoding utf8 (Join-Path $redirDest "LICENSE-INFO.txt")
& (Join-Path $redirDest "usbredirect.exe") --help | Select-Object -First 1
Write-Host "usbredirect klaar in $redirDest"

