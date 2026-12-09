# YorVM helper for a Windows VM (lives on the YORVMTOOLS station).
#   -Setup    first time, as administrator: register tasks, install drivers
#   -Drivers  at startup (SYSTEM): install drivers as soon as the CD is there
#   -Shares   at every sign-in: mount shared folders as network drives
#   -Timer    keeps running and sets the Windows timer to 1 ms (smooth image)
param([switch]$Setup, [switch]$Drivers, [switch]$Shares, [switch]$Timer, [switch]$Seamless, [switch]$SeamlessRelay, [switch]$Check)
$ErrorActionPreference = 'Continue'
$dir = Join-Path $env:ProgramData 'YorVM'
New-Item -ItemType Directory -Force -Path $dir -ErrorAction SilentlyContinue | Out-Null
$log = Join-Path $dir 'yorvm-guest.log'
# Tasks of the user (without administrator rights) may not write to ProgramData:
# then their line goes to the user own folder, without an error message.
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
# Start invisibly. On Windows 11 powershell.exe opens in Windows Terminal, which
# ignores -WindowStyle Hidden; conhost --headless never shows a window.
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

# Service that makes the Windows resolution follow what YorVM asks (the box
# in the app, your screen for seamless and full screen). It belongs to the display driver
# (vgpusrv.exe + viogpuap.exe), but the virtio-win installer does not always
# switch it on. Without this service Windows picks a default size.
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
    if (-not $src) { Log "resolution service: vgpusrv.exe not found"; return }
    $dst = Join-Path $dir 'vgpu'
    New-Item -ItemType Directory -Force -Path $dst | Out-Null
    Copy-Item -Force (Join-Path $src.DirectoryName 'vgpusrv.exe'), (Join-Path $src.DirectoryName 'viogpuap.exe') $dst -ErrorAction SilentlyContinue
    $p = Start-Process -FilePath (Join-Path $dst 'vgpusrv.exe') -ArgumentList '-i' -Wait -PassThru -WindowStyle Hidden
    Log "resolution service installed from $($src.DirectoryName): exit code $($p.ExitCode)"
    $svc = Get-ResolutionService
  }
  if ($svc -and $svc.Status -ne 'Running') { Start-Service -Name $svc.Name -ErrorAction SilentlyContinue; Log "resolution service started: $($svc.Name)" }
}

# virtio drivers + SPICE agent (clipboard, automatic resolution) + QEMU agent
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
      Log "ARM64 drivers installed"
    } else {
      $p = Start-Process -FilePath $exe -ArgumentList '/install', '/quiet', '/norestart' -Wait -PassThru
      Log "virtio-win-guest-tools: exit code $($p.ExitCode)"
    }
    return $true
  }
  Log "virtio-win CD not found yet"
  return $false
}

# Mount the shared folders of YorVM (WebDAV); the list is on YORVMTOOLS
# and YorVM refreshes it at every start of the VM.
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
      Log "folder $($s.name) mounted as $($letter):"
    } else {
      Log "mounting folder $($s.name) failed: $out"
    }
  }
}

# Windows ticks by default every 15.6 ms. Image updates of the virtual graphics card
# run on that tick, so the image jumps in steps of 64, 32, 21, 16 fps.
# While this process runs the tick is at 1 ms (measured: 22 fps became 30 fps).
function Hold-Timer {
  try {
    Add-Type -Name T -Namespace YorVM -MemberDefinition '[DllImport("winmm.dll")] public static extern int timeBeginPeriod(int p);'
    $r = [YorVM.T]::timeBeginPeriod(1)
    Log "timer set to 1 ms (result $r)"
    while ($true) { Start-Sleep -Seconds 3600 }
  } catch {
    Log "timer failed: $_"
  }
}
# Seamless mode: send window positions to YorVM via the virtio port
# org.yorvm.seamless.0 (one line of JSON per 100 ms, top to bottom).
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
  // All visible windows, also dialogs (Open, Save) and menus:
  // "o" = the main window they belong to (0 = a main window itself). That way
  // YorVM can show them with a torn-off window and in seamless.
  public static string Snapshot() {
    var items = new List<string>();
    EnumWindows((h, l) => {
      if (items.Count >= 256 || !IsWindowVisible(h) || IsIconic(h)) return true;
      var cls = new StringBuilder(256); GetClassName(h, cls, 256);
      string c = cls.ToString();
      if (c == "Progman" || c == "WorkerW") return true;              // desktop of the VM
      bool tray = c == "Shell_TrayWnd";
      int cloaked; if (DwmGetWindowAttribute(h, 14, out cloaked, 4) == 0 && cloaked != 0) return true;
      RECT r; if (DwmGetWindowAttribute(h, 9, out r, 16) != 0) return true;
      int w = r.R - r.L, hh = r.B - r.T;
      if (w < 2 || hh < 2) return true;
      var t = new StringBuilder(201); GetWindowText(h, t, 201);
      IntPtr root = GetAncestor(h, 3);                                  // GA_ROOTOWNER
      long owner = (root != IntPtr.Zero && root != h) ? root.ToInt64() : 0;
      int ex = GetWindowLong(h, -20);
      int pop = ((ex & 0x80) != 0 || owner != 0 || t.Length == 0) ? 1 : 0; // not a normal program window
      items.Add(string.Format("{{\"id\":{0},\"x\":{1},\"y\":{2},\"w\":{3},\"h\":{4},\"t\":\"{5}\",\"o\":{6},\"p\":{7}}}",
        h.ToInt64(), r.L, r.T, w, hh, Esc(tray ? "Taskbar" : t.ToString()), owner, tray ? 1 : pop));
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
  } catch { Log "seamless: loading failed: $_"; return $false }
  return $true
}

# Name of the pipe between the agent (user) and the relay (SYSTEM).
$SeamlessPipe = 'yorvm-seamless'

# Agent: runs in the session of the user (only that one sees the windows).
# Windows only lets SYSTEM and administrators write to the virtio port, so
# normally it goes through the relay; as administrator it can also go directly.
function Run-Seamless {
  if (-not (Load-Seamless)) { return }
  Log "seamless agent started"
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
        # Log each new error once: 2 = port does not exist (VM started with an
        # old YorVM), 5 = no access and no relay, 32 = already in use.
        if ($code -ne $lastErr) { Log "seamless: opening the port failed (error code $code) and the relay is not reachable"; $lastErr = $code }
        Start-Sleep -Seconds 5; continue
      }
    }
    if ($lastErr -ne 0) { Log "seamless: connected to YorVM (via $via)"; $lastErr = 0 }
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

# Relay: runs as SYSTEM, keeps the virtio port open and passes on the lines of the
# agent. The pipe only accepts writes from signed-in users.
function Run-SeamlessRelay {
  if (-not (Load-Seamless)) { return }
  Log "seamless relay started"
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
      if ($code -ne $lastErr) { Log "seamless relay: opening the port failed (error code $code)"; $lastErr = $code }
      Start-Sleep -Seconds 5; continue
    }
    if ($lastErr -ne 0) { Log "seamless relay: port open"; $lastErr = 0 }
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

# Check: is everything of YorVM in this VM and does it work? Also writes a
# report to the desktop (YorVM-check.txt). Every new feature adds a check here.
function Run-Check {
  $res = New-Object System.Collections.Generic.List[object]
  function Add-Res($name, $ok, $info) {
    $u = if ($null -eq $ok) { "SKIPPED" } elseif ($ok) { "OK" } else { "FAIL" }
    $res.Add([pscustomobject]@{ Test = $name; Result = $u; Info = "$info" })
  }
  $devs = @(Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue)
  foreach ($d in @(
      @('*VirtIO GPU*', 'Display driver (VirtIO GPU)', $true),
      @('*VirtIO Serial*', 'Serial ports (clipboard, seamless)', $true),
      @('*VirtIO Ethernet*', 'Network driver (NetKVM)', 'this VM uses another network card (e.g. e1000)'),
      @('*Balloon*', 'Memory driver (balloon)', 'no balloon device in this VM'))) {
    $m = $devs | Where-Object { $_.FriendlyName -like $d[0] } | Select-Object -First 1
    if ($m) { Add-Res $d[1] ($m.Status -eq 'OK') "$($m.FriendlyName): $($m.Status)" }
    elseif ($d[2] -eq $true) { Add-Res $d[1] $false 'not found: install the drivers with "Install YorVM drivers.cmd"' }
    else { Add-Res $d[1] $null $d[2] }
  }
  $sa = Get-Service -Name 'spice-agent', 'vdservice' -ErrorAction SilentlyContinue | Select-Object -First 1
  Add-Res 'Clipboard (SPICE agent)' ($sa -and $sa.Status -eq 'Running') $(if ($sa) { "$($sa.Name): $($sa.Status)" } else { 'service missing' })
  $rs = Get-ResolutionService
  Add-Res 'Resolution follows YorVM (service)' ($rs -and $rs.Status -eq 'Running') $(if ($rs) { "$($rs.Name): $($rs.Status)" } else { 'service missing: run "Install YorVM drivers.cmd" again as administrator' })
  $admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
  foreach ($t in 'YorVM timer', 'YorVM timer (user)', 'YorVM shared folders', 'YorVM seamless', 'YorVM seamless relay') {
    $task = Get-ScheduledTask -TaskName $t -ErrorAction SilentlyContinue
    if ($task) { Add-Res "Task: $t" $true $task.State }
    elseif ($t -in 'YorVM timer', 'YorVM seamless relay' -and -not $admin) { Add-Res "Task: $t" $null 'SYSTEM task: only visible as administrator' }
    else { Add-Res "Task: $t" $false 'missing: run "Install YorVM drivers.cmd" again' }
  }
  $procs = @(Get-CimInstance Win32_Process -Filter "Name='powershell.exe'" -ErrorAction SilentlyContinue)
  $timer = $procs | Where-Object { $_.CommandLine -like '*yorvm-guest.ps1*-Timer*' }
  Add-Res 'Timer 1 ms (smooth image)' ([bool]$timer) $(if ($timer) { "process $(@($timer)[0].ProcessId)" } else { 'not running' })
  $seam = $procs | Where-Object { $_.CommandLine -like '*yorvm-guest.ps1*-Seamless*' }
  Add-Res 'Seamless-agent' ([bool]$seam) $(if ($seam) { "process $(@($seam)[0].ProcessId)" } else { 'not running (log out and back in)' })
  # The agent must also report menus and dialogs (F52) and enough windows (F56).
  $inst = Join-Path $dir 'yorvm-guest.ps1'
  $txt = if (Test-Path $inst) { Get-Content $inst -Raw -ErrorAction SilentlyContinue } else { '' }
  $newAgent = $txt -match 'GetAncestor' -and $txt -match 'items\.Count >= 256'
  Add-Res 'Seamless agent updated (menus, dialogs)' $newAgent $(if ($newAgent) { 'yes' } else { 'old agent: run "Install YorVM drivers.cmd" again as administrator' })
  $logLines = @()
  foreach ($lp in @($log, (Join-Path $env:LOCALAPPDATA 'YorVM\yorvm-guest.log'))) {
    if (Test-Path $lp) { $logLines += @(Get-Content $lp -Tail 300 -ErrorAction SilentlyContinue) }
  }
  $seamLog = @($logLines | Where-Object { $_ -match 'seamless: (connected|opening the port failed)' }) | Select-Object -Last 1
  if ($seamLog) { Add-Res 'Seamless connected to YorVM' ($seamLog -match 'connected') $seamLog }
  else { Add-Res 'Seamless connected to YorVM' $null 'no message in the log yet' }
  $bad = @($logLines | Where-Object { $_ -match 'failed' } | Select-Object -Last 20)
  # An old error no longer counts once seamless is connected afterwards.
  if ($seamLog -match 'connected') { $bad = @($bad | Where-Object { $_ -notmatch 'seamless: opening the port failed' }) }
  Add-Res 'Log without errors' ($bad.Count -eq 0) $(if ($bad.Count) { $bad[-1] } else { "$($logLines.Count) lines checked" })
  $tools = Get-ToolsDrive
  if ($tools -and (Test-Path (Join-Path $tools 'shares.json'))) {
    $cfg = Get-Content -Raw -Path (Join-Path $tools 'shares.json') | ConvertFrom-Json
    $mapped = (net use | Out-String)
    if (@($cfg.shares).Count -eq 0) { Add-Res 'Shared folders' $null 'no folders set up' }
    elseif ($admin) { Add-Res 'Shared folders' $null 'as administrator Windows does not show your network drives: run "Check YorVM.cmd" normally (double-click) for this test' }
    else { foreach ($sh in $cfg.shares) {
      $path = ([uri]$sh.url).AbsolutePath.Replace('/', '\')
      Add-Res "Shared folder: $($sh.name)" ($mapped -like "*$path*") $(if ($mapped -like "*$path*") { 'mounted' } else { 'not mounted (log out and back in)' })
    } }
  } else { Add-Res 'YorVM station' $false 'YORVMTOOLS station not found' }
  $vc = Get-CimInstance Win32_VideoController -ErrorAction SilentlyContinue | Select-Object -First 1
  Add-Res 'Screen resolution' $null "$($vc.CurrentHorizontalResolution)x$($vc.CurrentVerticalResolution)"
  $res | Format-Table -AutoSize -Wrap | Out-Host
  $failed = @($res | Where-Object { $_.Result -eq "FAIL" }).Count
  "Result: $($res.Count - $failed) of $($res.Count) OK, $failed failed." | Out-Host
  try {
    $report = Join-Path ([Environment]::GetFolderPath('Desktop')) 'YorVM-check.txt'
    ("YorVM-check $(Get-Date -Format s)", ($res | Format-Table -AutoSize -Wrap | Out-String)) | Set-Content -Path $report -Encoding UTF8
    "Report: $rapport" | Out-Host
  } catch { }
}

function Start-TimerProcess {
  $self = Join-Path $dir 'yorvm-guest.ps1'
  if (-not (Test-Path $self)) { $self = $PSCommandPath }
  # Do not start again if a timer process of this user is already running.
  $al = Get-CimInstance Win32_Process -Filter "Name='powershell.exe'" -ErrorAction SilentlyContinue |
    Where-Object { $_.CommandLine -like '*yorvm-guest.ps1*-Timer*' }
  if ($al) { return }
  Start-Process -FilePath 'conhost.exe' -WindowStyle Hidden -ArgumentList "--headless powershell.exe -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$self`" -Timer"
}

if ($Setup) {
  $self = Join-Path $dir 'yorvm-guest.ps1'
  if ($PSCommandPath -ne $self) { Copy-Item -Path $PSCommandPath -Destination $self -Force }
  # Allow large files via WebDAV (default max. 50 MB)
  reg add HKLM\SYSTEM\CurrentControlSet\Services\WebClient\Parameters /v FileSizeLimitInBytes /t REG_DWORD /d 4294967295 /f | Out-Null
  Set-Service WebClient -StartupType Automatic -ErrorAction SilentlyContinue
  # Remove the tasks of earlier versions (Dutch names) so they do not run twice.
  Unregister-ScheduledTask -TaskName 'YorVM gedeelde mappen' -Confirm:$false -ErrorAction SilentlyContinue
  Unregister-ScheduledTask -TaskName 'YorVM timer (gebruiker)' -Confirm:$false -ErrorAction SilentlyContinue
  $ps = "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$self`""
  $a = Hidden-Action "$ps -Drivers"
  Register-ScheduledTask -TaskName 'YorVM drivers' -Action $a -Trigger (New-ScheduledTaskTrigger -AtStartup) -User 'SYSTEM' -RunLevel Highest -Force | Out-Null
  # As the user itself (not as administrator): otherwise Explorer does not show the drives.
  $a2 = Hidden-Action "$ps -Shares"
  $pr = New-ScheduledTaskPrincipal -GroupId 'S-1-5-32-545' -RunLevel Limited
  Register-ScheduledTask -TaskName 'YorVM shared folders' -Action $a2 -Trigger (New-ScheduledTaskTrigger -AtLogOn) -Principal $pr -Force | Out-Null
  if (Install-Drivers) { Unregister-ScheduledTask -TaskName 'YorVM drivers' -Confirm:$false -ErrorAction SilentlyContinue }
  Start-ScheduledTask -TaskName 'YorVM shared folders' -ErrorAction SilentlyContinue
  # Timer: at startup (SYSTEM) and at sign-in (user), without a time limit.
  $set = New-ScheduledTaskSettingsSet -ExecutionTimeLimit ([TimeSpan]::Zero) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
  $a3 = Hidden-Action "$ps -Timer"
  Register-ScheduledTask -TaskName 'YorVM timer' -Action $a3 -Trigger (New-ScheduledTaskTrigger -AtStartup) -User 'SYSTEM' -RunLevel Highest -Settings $set -Force | Out-Null
  Register-ScheduledTask -TaskName 'YorVM timer (user)' -Action $a3 -Trigger (New-ScheduledTaskTrigger -AtLogOn) -Principal $pr -Settings $set -Force | Out-Null
  Start-ScheduledTask -TaskName 'YorVM timer' -ErrorAction SilentlyContinue
  Start-ScheduledTask -TaskName 'YorVM timer (user)' -ErrorAction SilentlyContinue
  # Seamless: stop an earlier version of the agent or relay, otherwise the
  # old code keeps running until the next sign-in.
  foreach ($old in 'YorVM seamless', 'YorVM seamless relay') { Stop-ScheduledTask -TaskName $old -ErrorAction SilentlyContinue }
  Get-CimInstance Win32_Process -Filter "Name='powershell.exe'" -ErrorAction SilentlyContinue |
    Where-Object { $_.CommandLine -like '*yorvm-guest.ps1*-Seamless*' } |
    ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
  # Seamless agent: in the session of the user (that one sees the windows).
  $a4 = Hidden-Action "$ps -Seamless"
  Register-ScheduledTask -TaskName 'YorVM seamless' -Action $a4 -Trigger (New-ScheduledTaskTrigger -AtLogOn) -Principal $pr -Settings $set -Force | Out-Null
  Start-ScheduledTask -TaskName 'YorVM seamless' -ErrorAction SilentlyContinue
  $a5 = Hidden-Action "$ps -SeamlessRelay"
  Register-ScheduledTask -TaskName 'YorVM seamless relay' -Action $a5 -Trigger (New-ScheduledTaskTrigger -AtStartup) -User 'SYSTEM' -RunLevel Highest -Settings $set -Force | Out-Null
  Start-ScheduledTask -TaskName 'YorVM seamless relay' -ErrorAction SilentlyContinue
  Ensure-ResolutionService
  # A VM does not go to sleep or turn its screen off by itself: otherwise it stands
  # still in YorVM ("paused") or shows "Display output is not active".
  foreach ($t in 'monitor-timeout-ac','standby-timeout-ac','hibernate-timeout-ac','monitor-timeout-dc','standby-timeout-dc') { powercfg /change $t 0 2>$null | Out-Null }
  Log 'power management: sleep and screen off are disabled'
  Log 'Setup done'
}
if ($Drivers) {
  if (Install-Drivers) { Unregister-ScheduledTask -TaskName 'YorVM drivers' -Confirm:$false -ErrorAction SilentlyContinue }
}
if ($Shares) { Mount-Shares; Start-TimerProcess }
if ($Timer) { Hold-Timer }
if ($Seamless) { Run-Seamless }
if ($SeamlessRelay) { Run-SeamlessRelay }
if ($Check) { Run-Check }
