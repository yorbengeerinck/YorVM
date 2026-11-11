# YorVM: ruimt de netwerkbrug op die voor overbrugde VM's gemaakt werd, zodat
# het netwerk van de computer weer normaal loopt. Wordt alleen gestart als er
# geen overbrugde VM meer draait.
param([string]$Phys, [string]$Taps)
$ErrorActionPreference = 'Continue'
Start-Transcript -Path (Join-Path $env:TEMP 'yorvm-unbridge.log') -Force | Out-Null
$list = (netsh bridge list | Out-String)
Write-Host "bridge list:`n$list"
$guid = ([regex]'\{[0-9A-Fa-f-]{36}\}').Match($list).Value
if ($guid) {
  # Gedocumenteerd commando (Windows 11 22H2 en nieuwer): brug opheffen.
  netsh bridge destroy $guid | Out-Host
  Write-Host "netsh bridge destroy: exitcode $LASTEXITCODE"
} else {
  Write-Host 'geen brug gevonden'
}
Start-Sleep -Seconds 2
# Terugval: als de adapters nog gebonden zijn, de brugbinding uitzetten.
foreach ($n in (@($Phys) + ($Taps -split ';')) | Where-Object { $_ }) {
  $b = Get-NetAdapterBinding -Name $n -ComponentID ms_bridge -ErrorAction SilentlyContinue
  if ($b -and $b.Enabled) {
    Write-Host "binding van $n staat nog aan, uitzetten"
    Disable-NetAdapterBinding -Name $n -ComponentID ms_bridge
  }
}
Stop-Transcript | Out-Null
