# YorVM-hulpprogramma in een Windows-VM (staat op het station YORVMTOOLS).
#   -Setup    eerste keer, als beheerder: taken registreren, drivers installeren
#   -Drivers  bij opstarten (SYSTEM): drivers installeren zodra de cd er is
#   -Shares   bij elke aanmelding: gedeelde mappen koppelen als netwerkschijf
param([switch]$Setup, [switch]$Drivers, [switch]$Shares)
$ErrorActionPreference = 'Continue'
$dir = Join-Path $env:ProgramData 'YorVM'
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$log = Join-Path $dir 'yorvm-guest.log'
function Log($m) { Add-Content -Path $log -Value ("{0} {1}" -f (Get-Date -Format s), $m) }

function Get-ToolsDrive {
  $v = Get-Volume -FileSystemLabel 'YORVMTOOLS' -ErrorAction SilentlyContinue | Select-Object -First 1
  if ($v -and $v.DriveLetter) { return "$($v.DriveLetter):\" }
  return $null
}

function Test-Drivers {
  if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { return (Test-Path (Join-Path $dir 'drivers.ok')) }
  return [bool](Get-Service -Name 'vdservice' -ErrorAction SilentlyContinue)
}

# virtio-drivers + SPICE-agent (klembord, automatische resolutie) + QEMU-agent
function Install-Drivers {
  if (Test-Drivers) { return $true }
  foreach ($d in Get-PSDrive -PSProvider FileSystem) {
    $exe = Join-Path $d.Root 'virtio-win-guest-tools.exe'
    if (-not (Test-Path $exe)) { continue }
    if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') {
      Get-ChildItem -Path $d.Root -Recurse -Filter *.inf -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match '\\w11\\ARM64\\' } |
        ForEach-Object { pnputil.exe /add-driver $_.FullName /install | Out-Null }
      New-Item -ItemType File -Force -Path (Join-Path $dir 'drivers.ok') | Out-Null
      Log 'ARM64-drivers geinstalleerd'
    } else {
      $p = Start-Process -FilePath $exe -ArgumentList '/install', '/quiet', '/norestart' -Wait -PassThru
      Log "virtio-win-guest-tools: exitcode $($p.ExitCode)"
    }
    return $true
  }
  Log 'virtio-win-cd nog niet gevonden'
  return $false
}

# Gedeelde mappen van YorVM (WebDAV) koppelen; de lijst staat op YORVMTOOLS
# en wordt bij elke start van de VM door YorVM ververst.
function Mount-Shares {
  $t = Get-ToolsDrive
  if (-not $t) { return }
  $cfg = Get-Content -Raw -Path (Join-Path $t 'shares.json') | ConvertFrom-Json
  Start-Service WebClient -ErrorAction SilentlyContinue
  $mapped = (net use | Out-String)
  foreach ($s in $cfg.shares) {
    $path = ([uri]$s.url).AbsolutePath.Replace('/', '\')
    if ($mapped -like "*$path*") { continue }
    $out = (net use * $s.url /persistent:no 2>&1 | Out-String)
    if ($out -match '([A-Z]):') {
      $letter = $Matches[1]
      try { (New-Object -ComObject Shell.Application).NameSpace("$($letter):\").Self.Name = $s.name } catch {}
      Log "map $($s.name) gekoppeld als $($letter):"
    } else {
      Log "map $($s.name) koppelen mislukt: $out"
    }
  }
}

if ($Setup) {
  $self = Join-Path $dir 'yorvm-guest.ps1'
  if ($PSCommandPath -ne $self) { Copy-Item -Path $PSCommandPath -Destination $self -Force }
  # Grote bestanden via WebDAV toestaan (standaard max. 50 MB)
  reg add HKLM\SYSTEM\CurrentControlSet\Services\WebClient\Parameters /v FileSizeLimitInBytes /t REG_DWORD /d 4294967295 /f | Out-Null
  Set-Service WebClient -StartupType Automatic -ErrorAction SilentlyContinue
  $ps = "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$self`""
  $a = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument "$ps -Drivers"
  Register-ScheduledTask -TaskName 'YorVM drivers' -Action $a -Trigger (New-ScheduledTaskTrigger -AtStartup) -User 'SYSTEM' -RunLevel Highest -Force | Out-Null
  # Als de gebruiker zelf (niet als beheerder): anders ziet Verkenner de schijven niet.
  $a2 = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument "$ps -Shares"
  $pr = New-ScheduledTaskPrincipal -GroupId 'S-1-5-32-545' -RunLevel Limited
  Register-ScheduledTask -TaskName 'YorVM gedeelde mappen' -Action $a2 -Trigger (New-ScheduledTaskTrigger -AtLogOn) -Principal $pr -Force | Out-Null
  if (Install-Drivers) { Unregister-ScheduledTask -TaskName 'YorVM drivers' -Confirm:$false -ErrorAction SilentlyContinue }
  Start-ScheduledTask -TaskName 'YorVM gedeelde mappen' -ErrorAction SilentlyContinue
  Log 'Setup klaar'
}
if ($Drivers) {
  if (Install-Drivers) { Unregister-ScheduledTask -TaskName 'YorVM drivers' -Confirm:$false -ErrorAction SilentlyContinue }
}
if ($Shares) { Mount-Shares }
