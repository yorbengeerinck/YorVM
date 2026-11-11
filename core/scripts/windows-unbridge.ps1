# YorVM: haalt de TAP-adapters van een VM en de echte netwerkkaart uit de
# netwerkbrug, zodat het netwerk van de computer weer normaal loopt.
# Wordt alleen gestart als er geen overbrugde VM meer draait.
param([string]$Phys, [string]$Taps)
$ErrorActionPreference = 'Continue'
Start-Transcript -Path (Join-Path $env:TEMP 'yorvm-unbridge.log') -Force | Out-Null
foreach ($t in ($Taps -split ';' | Where-Object { $_ })) {
  $b = Get-NetAdapterBinding -Name $t -ComponentID ms_bridge -ErrorAction SilentlyContinue
  if ($b -and $b.Enabled) { Disable-NetAdapterBinding -Name $t -ComponentID ms_bridge }
}
$pb = Get-NetAdapterBinding -Name $Phys -ComponentID ms_bridge -ErrorAction SilentlyContinue
if ($pb -and $pb.Enabled) {
  # Alleen weghalen als er geen andere adapters meer in de brug zitten dan deze.
  $others = Get-NetAdapterBinding -ComponentID ms_bridge -ErrorAction SilentlyContinue |
    Where-Object { $_.Enabled -and $_.Name -ne $Phys }
  if (-not $others) { Disable-NetAdapterBinding -Name $Phys -ComponentID ms_bridge }
}
Stop-Transcript | Out-Null
