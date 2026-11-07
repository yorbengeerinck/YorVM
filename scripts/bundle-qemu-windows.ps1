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

if (-not (Test-Path "$src\qemu-img.exe")) {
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
foreach ($f in $keep) {
    Copy-Item (Join-Path $src $f) $dest
}
# Alle DLL's (QEMU is dynamisch gelinkt) en de data-map (firmware, keymaps).
Copy-Item "$src\*.dll" $dest
Copy-Item -Recurse "$src\share" (Join-Path $dest "share")

# GPL-verplichting: vermeld versie en waar de broncode staat.
$version = (& "$dest\qemu-img.exe" --version | Select-Object -First 1)
@"
Deze map bevat QEMU ($version), gelicentieerd onder de GNU GPL v2.
Broncode: https://www.qemu.org/download/#source
Windows-builds: https://qemu.weilnetz.de/
"@ | Out-File -Encoding utf8 (Join-Path $dest "QEMU-LICENSE-INFO.txt")
if (Test-Path "$src\COPYING") { Copy-Item "$src\COPYING" $dest }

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

# usbredirect (usbredir-project, MSYS2) in een eigen map met eigen DLL's,
# zodat die niet botsen met de DLL's van QEMU.
$msys = "C:\msys64"
if (-not (Test-Path "$msys\usr\bin\bash.exe")) {
    if ($env:CI) { throw "MSYS2 ontbreekt op de build-machine" }
    Write-Host "MSYS2 installeren via winget (nodig voor usbredirect)..."
    winget install --id MSYS2.MSYS2 -e --silent --accept-package-agreements --accept-source-agreements
}
& "$msys\usr\bin\bash.exe" -lc "pacman -S --noconfirm --needed mingw-w64-x86_64-usbredir" | Out-Host
$redirDest = Join-Path $dest "usbredir"
New-Item -ItemType Directory -Force -Path $redirDest | Out-Null
Copy-Item "$msys\mingw64\bin\usbredirect.exe" $redirDest
$deps = & "$msys\usr\bin\bash.exe" -lc "ldd /mingw64/bin/usbredirect.exe | awk '{print `$3}' | grep -i '^/mingw64/' | sort -u"
foreach ($d in $deps) {
    $win = & "$msys\usr\bin\cygpath.exe" -w $d
    Copy-Item $win $redirDest
}
"usbredirect + DLL's: usbredir (GPL-2.0+/LGPL-2.1+), libusb (LGPL-2.1+), GLib (LGPL-2.1+) uit MSYS2. Broncode: https://gitlab.freedesktop.org/spice/usbredir" |
    Out-File -Encoding utf8 (Join-Path $redirDest "LICENSE-INFO.txt")
& (Join-Path $redirDest "usbredirect.exe") --help | Select-Object -First 1
Write-Host "usbredirect klaar in $redirDest"

