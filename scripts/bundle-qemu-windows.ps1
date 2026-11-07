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

