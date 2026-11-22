# YorVM-hulpprogramma in een Windows-VM (staat op het station YORVMTOOLS).
#   -Setup    eerste keer, als beheerder: taken registreren, drivers installeren
#   -Drivers  bij opstarten (SYSTEM): drivers installeren zodra de cd er is
#   -Shares   bij elke aanmelding: gedeelde mappen koppelen als netwerkschijf
#   -Timer    blijft draaien en zet de Windows-timer op 1 ms (vloeiend beeld)
param([switch]$Setup, [switch]$Drivers, [switch]$Shares, [switch]$Timer, [switch]$Seamless, [switch]$SeamlessRelay, [switch]$Check)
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

# Dienst die de resolutie van Windows laat volgen met wat YorVM vraagt (het vak
# in de app, je scherm bij seamless en volledig scherm). Zit bij de beelddriver
# (vgpusrv.exe + viogpuap.exe), maar de installer van virtio-win zet hem niet
# altijd aan. Zonder deze dienst kiest Windows zelf een standaardmaat.
function Get-ResolutionService { Get-Service -ErrorAction SilentlyContinue | Where-Object { $_.Name -match 'vgpusrv|VioGpuResolution' } | Select-Object -First 1 }
function Ensure-ResolutionService {
  if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { return }
  $svc = Get-ResolutionService
  if (-not $svc) {
    $src = $null
    $roots = @("$env:ProgramFiles\Virtio-Win", "$env:SystemRoot\System32\DriverStore\FileRepository") + @(Get-PSDrive -PSProvider FileSystem | ForEach-Object { Join-Path $_.Root 'viogpudo' })
    foreach ($r in $roots) {
      if (-not (Test-Path $r)) { continue }
      $src = Get-ChildItem -Path $r -Recurse -Filter vgpusrv.exe -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -notmatch 'ARM64|x86\\' } | Sort-Object { $_.FullName -match 'w11' } -Descending | Select-Object -First 1
      if ($src) { break }
    }
    if (-not $src) { Log 'resolutiedienst: vgpusrv.exe niet gevonden'; return }
    $dst = Join-Path $dir 'vgpu'
    New-Item -ItemType Directory -Force -Path $dst | Out-Null
    Copy-Item -Force (Join-Path $src.DirectoryName 'vgpusrv.exe'), (Join-Path $src.DirectoryName 'viogpuap.exe') $dst -ErrorAction SilentlyContinue
    $p = Start-Process -FilePath (Join-Path $dst 'vgpusrv.exe') -ArgumentList '-i' -Wait -PassThru -WindowStyle Hidden
    Log "resolutiedienst geinstalleerd uit $($src.DirectoryName): exitcode $($p.ExitCode)"
    $svc = Get-ResolutionService
  }
  if ($svc -and $svc.Status -ne 'Running') { Start-Service -Name $svc.Name -ErrorAction SilentlyContinue; Log "resolutiedienst gestart: $($svc.Name)" }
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
# Seamless-modus: vensterposities naar YorVM sturen via de virtio-poort
# org.yorvm.seamless.0 (een regel JSON per 100 ms, van boven naar onder).
function Load-Seamless {
  if ('YorVM.Seamless' -as [type]) { return $true }
  try {
    Add-Type -TypeDefinition @'
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;
namespace YorVM {
public static class Seamless {
  delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr l);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] static extern int GetWindowLong(IntPtr h, int i);
  [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr h, uint c);
  [StructLayout(LayoutKind.Sequential)] struct RECT { public int L, T, R, B; }
  [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int a, out RECT r, int s);
  [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int a, out int v, int s);
  [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
  static extern SafeFileHandle CreateFile(string n, uint a, uint s, IntPtr sa, uint c, uint f, IntPtr t);
  static string Esc(string s) {
    var b = new StringBuilder();
    foreach (char c in s) {
      if (c == '"' || c == '\\') { b.Append('\\'); b.Append(c); }
      else if (c < 32) { b.Append(' '); }
      else b.Append(c);
    }
    return b.ToString();
  }
  [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr h, uint f);
  // Alle zichtbare vensters, ook dialoogvensters (Openen, Opslaan) en menu's:
  // "o" = het hoofdvenster waar ze bij horen (0 = zelf een hoofdvenster). Zo
  // kan YorVM ze mee tonen bij een losgetrokken venster en in seamless.
  public static string Snapshot() {
    var items = new List<string>();
    EnumWindows((h, l) => {
      if (items.Count >= 256 || !IsWindowVisible(h) || IsIconic(h)) return true;
      var cls = new StringBuilder(256); GetClassName(h, cls, 256);
      string c = cls.ToString();
      if (c == "Progman" || c == "WorkerW") return true;              // bureaublad van de VM
      bool tray = c == "Shell_TrayWnd";
      int cloaked; if (DwmGetWindowAttribute(h, 14, out cloaked, 4) == 0 && cloaked != 0) return true;
      RECT r; if (DwmGetWindowAttribute(h, 9, out r, 16) != 0) return true;
      int w = r.R - r.L, hh = r.B - r.T;
      if (w < 2 || hh < 2) return true;
      var t = new StringBuilder(201); GetWindowText(h, t, 201);
      IntPtr root = GetAncestor(h, 3);                                  // GA_ROOTOWNER
      long owner = (root != IntPtr.Zero && root != h) ? root.ToInt64() : 0;
      int ex = GetWindowLong(h, -20);
      int pop = ((ex & 0x80) != 0 || owner != 0 || t.Length == 0) ? 1 : 0; // geen gewoon programmavenster
      items.Add(string.Format("{{\"id\":{0},\"x\":{1},\"y\":{2},\"w\":{3},\"h\":{4},\"t\":\"{5}\",\"o\":{6},\"p\":{7}}}",
        h.ToInt64(), r.L, r.T, w, hh, Esc(tray ? "Taakbalk" : t.ToString()), owner, tray ? 1 : pop));
      return true;
    }, IntPtr.Zero);
    return "{\"w\":[" + string.Join(",", items) + "]}";
  }
  public static SafeFileHandle Open() {
    return CreateFile(@"\\.\Global\org.yorvm.seamless.0", 0x40000000, 0, IntPtr.Zero, 3, 0, IntPtr.Zero);
  }
}
}
'@
  } catch { Log "seamless: laden mislukt: $_"; return $false }
  return $true
}

# Naam van de pijp tussen de agent (gebruiker) en de relay (SYSTEM).
$SeamlessPipe = 'yorvm-seamless'

# Agent: draait in de sessie van de gebruiker (alleen die ziet de vensters).
# Windows laat alleen SYSTEM en beheerders naar de virtio-poort schrijven, dus
# gaat het normaal via de relay; als beheerder kan het ook rechtstreeks.
function Run-Seamless {
  if (-not (Load-Seamless)) { return }
  Log 'seamless-agent gestart'
  $lastErr = -1
  while ($true) {
    $fs = $null; $via = ''
    $h = [YorVM.Seamless]::Open()
    if (-not $h.IsInvalid) { $fs = New-Object System.IO.FileStream($h, [System.IO.FileAccess]::Write); $via = 'poort' }
    else {
      $code = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
      try {
        $pc = New-Object System.IO.Pipes.NamedPipeClientStream('.', $SeamlessPipe, [System.IO.Pipes.PipeDirection]::Out)
        $pc.Connect(2000); $fs = $pc; $via = 'relay'
      } catch { $fs = $null }
      if (-not $fs) {
        # Elke nieuwe fout een keer loggen: 2 = poort bestaat niet (VM gestart met
        # een oude YorVM), 5 = geen toegang en geen relay, 32 = al in gebruik.
        if ($code -ne $lastErr) { Log "seamless: poort openen mislukt (foutcode $code) en relay niet bereikbaar"; $lastErr = $code }
        Start-Sleep -Seconds 5; continue
      }
    }
    if ($lastErr -ne 0) { Log "seamless: verbonden met YorVM (via $via)"; $lastErr = 0 }
    $enc = New-Object System.Text.UTF8Encoding($false)
    $last = ''; $sent = [DateTime]::MinValue
    try {
      while ($true) {
        $j = [YorVM.Seamless]::Snapshot()
        if ($j -ne $last -or ((Get-Date) - $sent).TotalSeconds -ge 1) {
          $b = $enc.GetBytes($j + "`n"); $fs.Write($b, 0, $b.Length); $fs.Flush()
          $last = $j; $sent = Get-Date
        }
        Start-Sleep -Milliseconds 33
      }
    } catch { } finally { try { $fs.Dispose() } catch { } }
    Start-Sleep -Seconds 2
  }
}

# Relay: draait als SYSTEM, houdt de virtio-poort open en geeft regels van de
# agent door. De pijp aanvaardt alleen schrijven van aangemelde gebruikers.
function Run-SeamlessRelay {
  if (-not (Load-Seamless)) { return }
  Log 'seamless-relay gestart'
  $enc = New-Object System.Text.UTF8Encoding($false)
  $sec = New-Object System.IO.Pipes.PipeSecurity
  $users = New-Object System.Security.Principal.SecurityIdentifier([System.Security.Principal.WellKnownSidType]::AuthenticatedUserSid, $null)
  $system = New-Object System.Security.Principal.SecurityIdentifier([System.Security.Principal.WellKnownSidType]::LocalSystemSid, $null)
  $sec.AddAccessRule((New-Object System.IO.Pipes.PipeAccessRule($users, [System.IO.Pipes.PipeAccessRights]::ReadWrite, 'Allow')))
  $sec.AddAccessRule((New-Object System.IO.Pipes.PipeAccessRule($system, [System.IO.Pipes.PipeAccessRights]::FullControl, 'Allow')))
  $lastErr = -1
  while ($true) {
    $h = [YorVM.Seamless]::Open()
    if ($h.IsInvalid) {
      $code = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
      if ($code -ne $lastErr) { Log "seamless-relay: poort openen mislukt (foutcode $code)"; $lastErr = $code }
      Start-Sleep -Seconds 5; continue
    }
    if ($lastErr -ne 0) { Log 'seamless-relay: poort open'; $lastErr = 0 }
    $port = New-Object System.IO.FileStream($h, [System.IO.FileAccess]::Write)
    try {
      while ($true) {
        $srv = New-Object System.IO.Pipes.NamedPipeServerStream($SeamlessPipe, [System.IO.Pipes.PipeDirection]::In, 1,
          [System.IO.Pipes.PipeTransmissionMode]::Byte, [System.IO.Pipes.PipeOptions]::None, 65536, 65536, $sec)
        try {
          $srv.WaitForConnection()
          $rd = New-Object System.IO.StreamReader($srv, $enc)
          while ($null -ne ($line = $rd.ReadLine())) {
            if ($line.Length -gt 65536) { continue }
            $b = $enc.GetBytes($line + "`n"); $port.Write($b, 0, $b.Length); $port.Flush()
          }
        } finally { $srv.Dispose() }
      }
    } catch { Log "seamless-relay: $_" } finally { try { $port.Dispose() } catch { } }
    Start-Sleep -Seconds 2
  }
}

# Controle: zit alles van YorVM in deze VM en werkt het? Schrijft ook een
# rapport naar het bureaublad (YorVM-controle.txt). Bij elke nieuwe functie
# komt hier een controle bij.
function Run-Check {
  $res = New-Object System.Collections.Generic.List[object]
  function Add-Res($naam, $ok, $info) {
    $u = if ($null -eq $ok) { 'OVERGESLAGEN' } elseif ($ok) { 'OK' } else { 'FOUT' }
    $res.Add([pscustomobject]@{ Test = $naam; Uitslag = $u; Info = "$info" })
  }
  $devs = @(Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue)
  foreach ($d in @(
      @('*VirtIO GPU*', 'Beelddriver (VirtIO GPU)', $true),
      @('*VirtIO Serial*', 'Seriele poorten (klembord, seamless)', $true),
      @('*VirtIO Ethernet*', 'Netwerkdriver (NetKVM)', 'deze VM gebruikt een andere netwerkkaart (b.v. e1000)'),
      @('*Balloon*', 'Geheugendriver (balloon)', 'geen balloon-apparaat in deze VM'))) {
    $m = $devs | Where-Object { $_.FriendlyName -like $d[0] } | Select-Object -First 1
    if ($m) { Add-Res $d[1] ($m.Status -eq 'OK') "$($m.FriendlyName): $($m.Status)" }
    elseif ($d[2] -eq $true) { Add-Res $d[1] $false 'niet gevonden: drivers installeren met "YorVM drivers installeren.cmd"' }
    else { Add-Res $d[1] $null $d[2] }
  }
  $sa = Get-Service -Name 'spice-agent', 'vdservice' -ErrorAction SilentlyContinue | Select-Object -First 1
  Add-Res 'Klembord (SPICE-agent)' ($sa -and $sa.Status -eq 'Running') $(if ($sa) { "$($sa.Name): $($sa.Status)" } else { 'dienst ontbreekt' })
  $rs = Get-ResolutionService
  Add-Res 'Resolutie volgt YorVM (dienst)' ($rs -and $rs.Status -eq 'Running') $(if ($rs) { "$($rs.Name): $($rs.Status)" } else { 'dienst ontbreekt: voer "YorVM drivers installeren.cmd" opnieuw uit als administrator' })
  $admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
  foreach ($t in 'YorVM timer', 'YorVM timer (gebruiker)', 'YorVM gedeelde mappen', 'YorVM seamless', 'YorVM seamless relay') {
    $task = Get-ScheduledTask -TaskName $t -ErrorAction SilentlyContinue
    if ($task) { Add-Res "Taak: $t" $true $task.State }
    elseif ($t -in 'YorVM timer', 'YorVM seamless relay' -and -not $admin) { Add-Res "Taak: $t" $null 'taak van SYSTEM: alleen zichtbaar als beheerder' }
    else { Add-Res "Taak: $t" $false 'ontbreekt: "YorVM drivers installeren.cmd" opnieuw uitvoeren' }
  }
  $procs = @(Get-CimInstance Win32_Process -Filter "Name='powershell.exe'" -ErrorAction SilentlyContinue)
  $timer = $procs | Where-Object { $_.CommandLine -like '*yorvm-guest.ps1*-Timer*' }
  Add-Res 'Timer 1 ms (vloeiend beeld)' ([bool]$timer) $(if ($timer) { "proces $(@($timer)[0].ProcessId)" } else { 'draait niet' })
  $seam = $procs | Where-Object { $_.CommandLine -like '*yorvm-guest.ps1*-Seamless*' }
  Add-Res 'Seamless-agent' ([bool]$seam) $(if ($seam) { "proces $(@($seam)[0].ProcessId)" } else { 'draait niet (meld je af en weer aan)' })
  # De agent moet ook menu's en dialogen melden (F52) en genoeg vensters (F56).
  $inst = Join-Path $dir 'yorvm-guest.ps1'
  $txt = if (Test-Path $inst) { Get-Content $inst -Raw -ErrorAction SilentlyContinue } else { '' }
  $nieuw = $txt -match 'GetAncestor' -and $txt -match 'items\.Count >= 256'
  Add-Res 'Seamless-agent bijgewerkt (menu''s, dialogen)' $nieuw $(if ($nieuw) { 'ja' } else { 'oude agent: "YorVM drivers installeren.cmd" opnieuw uitvoeren als beheerder' })
  $logLines = @()
  foreach ($lp in @($log, (Join-Path $env:LOCALAPPDATA 'YorVM\yorvm-guest.log'))) {
    if (Test-Path $lp) { $logLines += @(Get-Content $lp -Tail 300 -ErrorAction SilentlyContinue) }
  }
  $seamLog = @($logLines | Where-Object { $_ -match 'seamless: (verbonden|poort openen mislukt)' }) | Select-Object -Last 1
  if ($seamLog) { Add-Res 'Seamless verbonden met YorVM' ($seamLog -match 'verbonden') $seamLog }
  else { Add-Res 'Seamless verbonden met YorVM' $null 'nog geen melding in het logboek' }
  $bad = @($logLines | Where-Object { $_ -match 'mislukt' } | Select-Object -Last 20)
  # Een oude fout telt niet meer als seamless daarna wel verbonden is.
  if ($seamLog -match 'verbonden') { $bad = @($bad | Where-Object { $_ -notmatch 'seamless: poort openen mislukt' }) }
  Add-Res 'Logboek zonder fouten' ($bad.Count -eq 0) $(if ($bad.Count) { $bad[-1] } else { "$($logLines.Count) regels bekeken" })
  $tools = Get-ToolsDrive
  if ($tools -and (Test-Path (Join-Path $tools 'shares.json'))) {
    $cfg = Get-Content -Raw -Path (Join-Path $tools 'shares.json') | ConvertFrom-Json
    $mapped = (net use | Out-String)
    if (@($cfg.shares).Count -eq 0) { Add-Res 'Gedeelde mappen' $null 'geen mappen ingesteld' }
    elseif ($admin) { Add-Res 'Gedeelde mappen' $null 'als beheerder ziet Windows je netwerkstations niet: start "Controleer YorVM.cmd" gewoon (dubbelklik) voor deze test' }
    else { foreach ($sh in $cfg.shares) {
      $path = ([uri]$sh.url).AbsolutePath.Replace('/', '\')
      Add-Res "Gedeelde map: $($sh.name)" ($mapped -like "*$path*") $(if ($mapped -like "*$path*") { 'gekoppeld' } else { 'niet gekoppeld (meld je af en weer aan)' })
    } }
  } else { Add-Res 'YorVM-station' $false 'station YORVMTOOLS niet gevonden' }
  $vc = Get-CimInstance Win32_VideoController -ErrorAction SilentlyContinue | Select-Object -First 1
  Add-Res 'Schermresolutie' $null "$($vc.CurrentHorizontalResolution)x$($vc.CurrentVerticalResolution)"
  $res | Format-Table -AutoSize -Wrap | Out-Host
  $fout = @($res | Where-Object { $_.Uitslag -eq 'FOUT' }).Count
  "Resultaat: $($res.Count - $fout) van $($res.Count) in orde, $fout fout." | Out-Host
  try {
    $rapport = Join-Path ([Environment]::GetFolderPath('Desktop')) 'YorVM-controle.txt'
    ("YorVM-controle $(Get-Date -Format s)", ($res | Format-Table -AutoSize -Wrap | Out-String)) | Set-Content -Path $rapport -Encoding UTF8
    "Rapport: $rapport" | Out-Host
  } catch { }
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
  # Seamless: een vorige versie van agent of relay stoppen, anders blijft de
  # oude code draaien tot de volgende aanmelding.
  foreach ($old in 'YorVM seamless', 'YorVM seamless relay') { Stop-ScheduledTask -TaskName $old -ErrorAction SilentlyContinue }
  Get-CimInstance Win32_Process -Filter "Name='powershell.exe'" -ErrorAction SilentlyContinue |
    Where-Object { $_.CommandLine -like '*yorvm-guest.ps1*-Seamless*' } |
    ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
  # Seamless-agent: in de sessie van de gebruiker (die ziet de vensters).
  $a4 = Hidden-Action "$ps -Seamless"
  Register-ScheduledTask -TaskName 'YorVM seamless' -Action $a4 -Trigger (New-ScheduledTaskTrigger -AtLogOn) -Principal $pr -Settings $set -Force | Out-Null
  Start-ScheduledTask -TaskName 'YorVM seamless' -ErrorAction SilentlyContinue
  $a5 = Hidden-Action "$ps -SeamlessRelay"
  Register-ScheduledTask -TaskName 'YorVM seamless relay' -Action $a5 -Trigger (New-ScheduledTaskTrigger -AtStartup) -User 'SYSTEM' -RunLevel Highest -Settings $set -Force | Out-Null
  Start-ScheduledTask -TaskName 'YorVM seamless relay' -ErrorAction SilentlyContinue
  Ensure-ResolutionService
  # Een VM valt niet zelf in slaap en zet zijn scherm niet uit: anders staat ze
  # in YorVM stil ("gepauzeerd") of toont ze "Display output is not active".
  foreach ($t in 'monitor-timeout-ac','standby-timeout-ac','hibernate-timeout-ac','monitor-timeout-dc','standby-timeout-dc') { powercfg /change $t 0 2>$null | Out-Null }
  Log 'energiebeheer: slaapstand en scherm uit staan af'
  Log 'Setup klaar'
}
if ($Drivers) {
  if (Install-Drivers) { Unregister-ScheduledTask -TaskName 'YorVM drivers' -Confirm:$false -ErrorAction SilentlyContinue }
}
if ($Shares) { Mount-Shares; Start-TimerProcess }
if ($Timer) { Hold-Timer }
if ($Seamless) { Run-Seamless }
if ($SeamlessRelay) { Run-SeamlessRelay }
if ($Check) { Run-Check }
