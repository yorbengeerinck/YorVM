param([string]$Phys, [string]$Tap)
$ErrorActionPreference = 'Stop'
Start-Transcript -Path (Join-Path $env:TEMP 'yorvm-bridge.log') -Force | Out-Null
$tapDir = "$env:ProgramFiles\TAP-Windows"
if (-not (Get-NetAdapter -Name $Tap -ErrorAction SilentlyContinue)) {
  $before = @(Get-NetAdapter -IncludeHidden | Where-Object { $_.InterfaceDescription -like 'TAP-Windows Adapter V9*' } | ForEach-Object { $_.ifIndex })
  & "$tapDir\bin\tapinstall.exe" install "$tapDir\driver\OemVista.inf" tap0901 | Out-Host
  $new = $null
  for ($i = 0; $i -lt 20 -and -not $new; $i++) {
    Start-Sleep -Milliseconds 500
    $new = Get-NetAdapter -IncludeHidden | Where-Object { $_.InterfaceDescription -like 'TAP-Windows Adapter V9*' -and $before -notcontains $_.ifIndex } | Select-Object -First 1
  }
  if (-not $new) { throw 'De TAP-adapter kon niet aangemaakt worden' }
  Rename-NetAdapter -Name $new.Name -NewName $Tap
}
$tb = Get-NetAdapterBinding -Name $Tap -ComponentID ms_bridge -ErrorAction SilentlyContinue
if (-not ($tb -and $tb.Enabled)) {
  $pb = Get-NetAdapterBinding -Name $Phys -ComponentID ms_bridge -ErrorAction SilentlyContinue
  if ($pb -and $pb.Enabled) {
    $guid = ([regex]'\{[0-9A-Fa-f-]{36}\}').Match((netsh bridge list | Out-String)).Value
    if (-not $guid) { throw 'Bestaande netwerkbrug niet gevonden' }
    netsh bridge add "$Tap" to $guid | Out-Host
  } else {
    netsh bridge create "$Phys" "$Tap" | Out-Host
  }
  if ($LASTEXITCODE -ne 0) { throw "netsh bridge faalde ($LASTEXITCODE). Vereist Windows 11 22H2 of nieuwer." }
}
Stop-Transcript | Out-Null
