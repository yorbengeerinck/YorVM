# YorVM: removes the network bridge that was made for bridged VMs, so that
# the computer network works normally again. Only started when no bridged VM
# is running anymore.
param([string]$Phys, [string]$Taps)
$ErrorActionPreference = 'Continue'
Start-Transcript -Path (Join-Path $env:TEMP 'yorvm-unbridge.log') -Force | Out-Null
$list = (netsh bridge list | Out-String)
Write-Host "bridge list:`n$list"
$guid = ([regex]'\{[0-9A-Fa-f-]{36}\}').Match($list).Value
if ($guid) {
  # Documented command (Windows 11 22H2 and newer): remove the bridge.
  netsh bridge destroy $guid | Out-Host
  Write-Host "netsh bridge destroy: exitcode $LASTEXITCODE"
} else {
  Write-Host "no bridge found"
}
Start-Sleep -Seconds 2
# Fallback: if the adapters are still bound, turn off the bridge binding.
foreach ($n in (@($Phys) + ($Taps -split ';')) | Where-Object { $_ }) {
  $b = Get-NetAdapterBinding -Name $n -ComponentID ms_bridge -ErrorAction SilentlyContinue
  if ($b -and $b.Enabled) {
    Write-Host "binding of $n is still on, turning it off"
    Disable-NetAdapterBinding -Name $n -ComponentID ms_bridge
  }
}
Stop-Transcript | Out-Null
