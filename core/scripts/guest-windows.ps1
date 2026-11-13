# YorVM-hulpprogramma in een Windows-VM (staat op het station YORVMTOOLS).
#   -Setup    eerste keer, als beheerder: taken registreren, drivers installeren
#   -Drivers  bij opstarten (SYSTEM): drivers installeren zodra de cd er is
#   -Shares   bij elke aanmelding: gedeelde mappen koppelen als netwerkschijf
#   -Timer    blijft draaien en zet de Windows-timer op 1 ms (vloeiend beeld)
param([switch]$Setup, [switch]$Drivers, [switch]$Shares, [switch]$Timer)
$ErrorActionPreference = 'Continue'
$dir = Join-Path $env:ProgramData 'YorVM'
New-Item -ItemType Directory -Force -Path $dir -ErrorAction SilentlyContinue | Out-Null
$log = Join-Path $dir 'yorvm-guest.log'
# Taken van de gebruiker (zonder beheerdersrechten) mogen niet in ProgramData schrijven:
# dan gaat hun regel naar de eigen map van de gebruiker, zonder foutmelding.
function Log($m) {
  $line = "{0} {1}" -f (Get-Date -Format s), $m
  try { Add-Content -Path $log -Value $line -ErrorAction Stop }
  catch {
    try {
      $own = Join-Path $env:LOCALAPPDATA 'YorVM'
      New-Item -ItemType Directory -Force -Path $own -ErrorAction Stop | Out-Null
      Add-Content -Path (Join-Path $own 'yorvm-guest.log') -Value $line -ErrorAction Stop
    } catch { }
  }
}
# Onzichtbaar starten. Op Windows 11 opent powershell.exe in Windows Terminal, en die
# negeert -WindowStyle Hidden; conhost --headless toont nooit een venster.
function Hidden-Action($argsPs) {
  New-ScheduledTaskAction -Execute 'conhost.exe' -Argument "--headless powershell.exe $argsPs"
}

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

# Windows tikt standaard om de 15,6 ms. Beeldupdates van de virtuele grafische kaart
# lopen op die tik, waardoor het beeld in sprongen van 64, 32, 21, 16 fps gaat.
# Zolang dit proces draait staat de tik op 1 ms (gemeten: 22 fps werd 30 fps).
function Hold-Timer {
  try {
    Add-Type -Name T -Namespace YorVM -MemberDefinition '[DllImport("winmm.dll")] public static extern int timeBeginPeriod(int p);'
    $r = [YorVM.T]::timeBeginPeriod(1)
    Log "timer op 1 ms gezet (resultaat $r)"
    while ($true) { Start-Sleep -Seconds 3600 }
  } catch {
    Log "timer mislukt: $_"
  }
}
function Start-TimerProcess {
  $self = Join-Path $dir 'yorvm-guest.ps1'
  if (-not (Test-Path $self)) { $self = $PSCommandPath }
  # Niet nog een keer starten als er al een timerproces van deze gebruiker draait.
  $al = Get-CimInstance Win32_Process -Filter "Name='powershell.exe'" -ErrorAction SilentlyContinue |
    Where-Object { $_.CommandLine -like '*yorvm-guest.ps1*-Timer*' }
  if ($al) { return }
  Start-Process -FilePath 'conhost.exe' -WindowStyle Hidden -ArgumentList "--headless powershell.exe -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$self`" -Timer"
}

if ($Setup) {
  $self = Join-Path $dir 'yorvm-guest.ps1'
  if ($PSCommandPath -ne $self) { Copy-Item -Path $PSCommandPath -Destination $self -Force }
  # Grote bestanden via WebDAV toestaan (standaard max. 50 MB)
  reg add HKLM\SYSTEM\CurrentControlSet\Services\WebClient\Parameters /v FileSizeLimitInBytes /t REG_DWORD /d 4294967295 /f | Out-Null
  Set-Service WebClient -StartupType Automatic -ErrorAction SilentlyContinue
  $ps = "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$self`""
  $a = Hidden-Action "$ps -Drivers"
  Register-ScheduledTask -TaskName 'YorVM drivers' -Action $a -Trigger (New-ScheduledTaskTrigger -AtStartup) -User 'SYSTEM' -RunLevel Highest -Force | Out-Null
  # Als de gebruiker zelf (niet als beheerder): anders ziet Verkenner de schijven niet.
  $a2 = Hidden-Action "$ps -Shares"
  $pr = New-ScheduledTaskPrincipal -GroupId 'S-1-5-32-545' -RunLevel Limited
  Register-ScheduledTask -TaskName 'YorVM gedeelde mappen' -Action $a2 -Trigger (New-ScheduledTaskTrigger -AtLogOn) -Principal $pr -Force | Out-Null
  if (Install-Drivers) { Unregister-ScheduledTask -TaskName 'YorVM drivers' -Confirm:$false -ErrorAction SilentlyContinue }
  Start-ScheduledTask -TaskName 'YorVM gedeelde mappen' -ErrorAction SilentlyContinue
  # Timer: bij opstarten (SYSTEM) en bij aanmelden (gebruiker), zonder tijdslimiet.
  $set = New-ScheduledTaskSettingsSet -ExecutionTimeLimit ([TimeSpan]::Zero) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
  $a3 = Hidden-Action "$ps -Timer"
  Register-ScheduledTask -TaskName 'YorVM timer' -Action $a3 -Trigger (New-ScheduledTaskTrigger -AtStartup) -User 'SYSTEM' -RunLevel Highest -Settings $set -Force | Out-Null
  Register-ScheduledTask -TaskName 'YorVM timer (gebruiker)' -Action $a3 -Trigger (New-ScheduledTaskTrigger -AtLogOn) -Principal $pr -Settings $set -Force | Out-Null
  Start-ScheduledTask -TaskName 'YorVM timer' -ErrorAction SilentlyContinue
  Start-ScheduledTask -TaskName 'YorVM timer (gebruiker)' -ErrorAction SilentlyContinue
  Log 'Setup klaar'
}
if ($Drivers) {
  if (Install-Drivers) { Unregister-ScheduledTask -TaskName 'YorVM drivers' -Confirm:$false -ErrorAction SilentlyContinue }
}
if ($Shares) { Mount-Shares; Start-TimerProcess }
if ($Timer) { Hold-Timer }
