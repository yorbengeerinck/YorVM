param([string]$TapInstaller = "", [string]$UsbDkMsi = "", [string]$UsbipdMsi = "")
$ErrorActionPreference = 'Continue'
Start-Transcript -Path (Join-Path $env:TEMP 'yorvm-setup.log') -Force | Out-Null
$reboot = $false
# Windows Hypervisor Platform: snelle VM's (WHPX). Vraagt een herstart.
if (-not (Test-Path "$env:SystemRoot\System32\WinHvPlatform.dll")) {
  dism.exe /online /enable-feature /featurename:HypervisorPlatform /all /norestart | Out-Host
  if ($LASTEXITCODE -eq 0 -or $LASTEXITCODE -eq 3010) { $reboot = $true }
}
# TAP-driver van OpenVPN (gesigneerd): nodig voor bridged netwerk.
if (-not (Test-Path "$env:ProgramFiles\TAP-Windows\bin\tapinstall.exe") -and $TapInstaller -and (Test-Path $TapInstaller)) {
  Start-Process -FilePath $TapInstaller -ArgumentList '/S' -Wait
}
# UsbDk (Red Hat, gesigneerd): USB-apparaten tijdelijk aan een VM uitlenen,
# zonder hun driver te vervangen. Windows krijgt ze daarna vanzelf terug.
if (-not (Test-Path "$env:ProgramFiles\UsbDk Runtime Library\UsbDkController.exe") -and $UsbDkMsi -and (Test-Path $UsbDkMsi)) {
  $p = Start-Process -FilePath msiexec.exe -ArgumentList '/i', "`"$UsbDkMsi`"", '/qn', '/norestart' -Wait -PassThru
  if ($p.ExitCode -eq 3010) { $reboot = $true }
}
# usbipd-win (Frans van Dorsselaer, gesigneerd, ook voor ARM64): USB-uitlening
# waar UsbDk niet bestaat (Windows op ARM) of niet geïnstalleerd raakte.
$dk = Test-Path "$env:ProgramFiles\UsbDk Runtime Library\UsbDkController.exe"
if (-not $dk -and -not (Test-Path "$env:ProgramFiles\usbipd-win\usbipd.exe") -and $UsbipdMsi -and (Test-Path $UsbipdMsi)) {
  $p = Start-Process -FilePath msiexec.exe -ArgumentList '/i', "`"$UsbipdMsi`"", '/qn', '/norestart' -Wait -PassThru
  if ($p.ExitCode -eq 3010) { $reboot = $true }
}
Stop-Transcript | Out-Null
# 3010 = "klaar, herstart nodig" (zoals Windows-installers dat melden)
if ($reboot) { exit 3010 } else { exit 0 }
