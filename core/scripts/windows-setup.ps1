param([string]$TapInstaller = "")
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
Stop-Transcript | Out-Null
# 3010 = "klaar, herstart nodig" (zoals Windows-installers dat melden)
if ($reboot) { exit 3010 } else { exit 0 }
