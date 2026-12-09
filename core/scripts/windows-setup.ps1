param([string]$TapInstaller = "", [string]$UsbDkMsi = "", [string]$UsbipdMsi = "")
$ErrorActionPreference = 'Continue'
Start-Transcript -Path (Join-Path $env:TEMP 'yorvm-setup.log') -Force | Out-Null
$reboot = $false
# Windows Hypervisor Platform: fast VMs (WHPX). Requires a restart.
if (-not (Test-Path "$env:SystemRoot\System32\WinHvPlatform.dll")) {
  dism.exe /online /enable-feature /featurename:HypervisorPlatform /all /norestart | Out-Host
  if ($LASTEXITCODE -eq 0 -or $LASTEXITCODE -eq 3010) { $reboot = $true }
}
# TAP driver from OpenVPN (signed): needed for bridged networking.
if (-not (Test-Path "$env:ProgramFiles\TAP-Windows\bin\tapinstall.exe") -and $TapInstaller -and (Test-Path $TapInstaller)) {
  Start-Process -FilePath $TapInstaller -ArgumentList '/S' -Wait
}
# UsbDk (Red Hat, signed): lend USB devices to a VM temporarily,
# without replacing their driver. Windows gets them back afterwards.
if (-not (Test-Path "$env:ProgramFiles\UsbDk Runtime Library\UsbDkController.exe") -and $UsbDkMsi -and (Test-Path $UsbDkMsi)) {
  $p = Start-Process -FilePath msiexec.exe -ArgumentList '/i', "`"$UsbDkMsi`"", '/qn', '/norestart' -Wait -PassThru
  if ($p.ExitCode -eq 3010) { $reboot = $true }
}
# usbipd-win (Frans van Dorsselaer, signed, also for ARM64): USB lending
# where UsbDk does not exist (Windows on ARM) or did not install.
$dk = Test-Path "$env:ProgramFiles\UsbDk Runtime Library\UsbDkController.exe"
if (-not $dk -and -not (Test-Path "$env:ProgramFiles\usbipd-win\usbipd.exe") -and $UsbipdMsi -and (Test-Path $UsbipdMsi)) {
  $p = Start-Process -FilePath msiexec.exe -ArgumentList '/i', "`"$UsbipdMsi`"", '/qn', '/norestart' -Wait -PassThru
  if ($p.ExitCode -eq 3010) { $reboot = $true }
}
Stop-Transcript | Out-Null
# 3010 = "done, restart needed" (as Windows installers report it)
if ($reboot) { exit 3010 } else { exit 0 }
