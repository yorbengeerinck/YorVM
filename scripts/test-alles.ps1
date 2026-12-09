# YorVM: test everything on this computer (belongs to docs/TESTLIJST-ALLES.md).
#
#   powershell -ExecutionPolicy Bypass -File scripts\test-alles.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\test-alles.ps1 -NoCargo
#
# Checks: the automatic tests of the core, the bundled QEMU (with the
# YorVM patches), the REST API, remote access and the screens of running
# VMs. The check INSIDE a VM is done there with "Controleer YorVM.cmd"
# (Windows) or yorvm-check.sh (Linux) on the YorVM station.
# Every new feature adds a check here.
param([switch]$NoCargo)
$ErrorActionPreference = 'Continue'
$root = Split-Path -Parent $PSScriptRoot
$res = New-Object System.Collections.Generic.List[object]
function Add-Res($name, $ok, $info) {
  $u = if ($null -eq $ok) { 'SKIPPED' } elseif ($ok) { 'OK' } else { 'FAIL' }
  $res.Add([pscustomobject]@{ Test = $name; Result = $u; Info = "$info" })
  $color = @{ OK = 'Green'; FAIL = 'Red'; SKIPPED = 'DarkGray' }[$u]
  Write-Host ("{0,-13} {1,-42} {2}" -f $u, $name, $info) -ForegroundColor $color
}

# 1. Automatic tests of the core
if ($NoCargo) { Add-Res 'Automatic tests (cargo)' $null 'skipped (-NoCargo)' }
elseif (Get-Command cargo -ErrorAction SilentlyContinue) {
  Push-Location $root
  # Keep the full output: on a failure the real reason is in there.
  $log = Join-Path $root 'diagnose\cargo-test.txt'
  New-Item -ItemType Directory -Force -Path (Split-Path $log) | Out-Null
  $prev = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
  # The tests use the same (patched) QEMU as the app, not another
  # QEMU on this PC (e.g. C:\Program Files\qemu without patch 0002: crashes with
  # 0xC0000409 during emulation).
  $bundledQemu = Join-Path $root 'app\src-tauri\qemu'
  if (Test-Path (Join-Path $bundledQemu 'qemu-system-x86_64.exe')) { $env:YORVM_QEMU_DIR = $bundledQemu }
  $out = (& cargo test -p yorvm-core --no-fail-fast 2>&1 | ForEach-Object { "$_" } | Out-String)
  Remove-Item Env:YORVM_QEMU_DIR -ErrorAction SilentlyContinue
  $code = $LASTEXITCODE
  $ErrorActionPreference = $prev
  Set-Content -Path $log -Value $out -Encoding UTF8
  Pop-Location
  $sum = ([regex]::Matches($out, 'test result: \w+\. (\d+) passed; (\d+) failed') | ForEach-Object { [int]$_.Groups[1].Value }) | Measure-Object -Sum
  $failed = ([regex]::Matches($out, 'test result: \w+\. \d+ passed; (\d+) failed') | ForEach-Object { [int]$_.Groups[1].Value }) | Measure-Object -Sum
  $why = ''
  $failedNames = ([regex]::Matches($out, '(?m)^test (\S+) \.\.\. FAILED') | ForEach-Object { $_.Groups[1].Value }) -join ', '
  if ($failedNames) { $why = " (failed: $failedNames; see diagnose\cargo-test.txt)" }
  if ($sum.Sum -eq 0) {
    $first = ($out -split "`r?`n" | Where-Object { $_ -match '^(error|warning: unused)|could not|failed to' } | Select-Object -First 1)
    $why = " (exit code $code; $first; see diagnose\cargo-test.txt)"
  }
  Add-Res 'Automatic tests (cargo)' (($failed.Sum -eq 0) -and ($sum.Sum -gt 0)) "$($sum.Sum) passed, $($failed.Sum) failed$why"
} else { Add-Res 'Automatic tests (cargo)' $null 'cargo not found' }

# 2. Bundled QEMU
$qdir = Join-Path $root 'app\src-tauri\qemu'
$q = Join-Path $qdir 'qemu-system-x86_64.exe'
if (Test-Path $q) {
  $v = (& $q --version 2>&1 | Select-Object -First 1)
  Add-Res 'QEMU present' $true $v
  Add-Res 'yorvm-tpm present (TPM patch)' (Test-Path (Join-Path $qdir 'yorvm-tpm.exe')) ''
  $tpm = (& $q -tpmdev help 2>&1 | Out-String)
  Add-Res 'TPM emulator in QEMU' ($tpm -match 'emulator') ''
  # Patch 0004: the refresh=N option of the VNC server.
  $p = Start-Process -FilePath $q -ArgumentList "-L `"$qdir\share`" -machine none -display none -S -vnc 127.0.0.1:99,refresh=4" -PassThru -WindowStyle Hidden -RedirectStandardError "$env:TEMP\yorvm-qemu-test.txt"
  Start-Sleep -Seconds 2
  $alive = -not $p.HasExited
  if ($alive) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
  Add-Res 'VNC refresh=N (patch 0004)' $alive $(if ($alive) { 'option is accepted' } else { (Get-Content "$env:TEMP\yorvm-qemu-test.txt" -Raw) })
  $help = (& $q -device help 2>&1 | Out-String)
  Add-Res 'virtio-vga with multiple outputs' ($help -match 'virtio-vga') ''
  Add-Res 'virtio-serial (clipboard, seamless)' ($help -match 'virtserialport') ''
} else { Add-Res 'QEMU present' $false "not found in $qdir (scripts\bundle-qemu-windows.ps1)" }

# 3. REST API
$data = Join-Path $env:APPDATA 'YorVM\vms'
$apiFile = Join-Path $data 'api.json'
$api = if (Test-Path $apiFile) { Get-Content -Raw $apiFile | ConvertFrom-Json } else { $null }
$vms = @()
if ($api -and $api.enabled) {
  $u = "http://127.0.0.1:$($api.port)/v1"
  $h = @{ Authorization = "Bearer $($api.token)" }
  # PowerShell 5.1 returns a JSON list as one object: unpack it first.
  try { $raw = Invoke-RestMethod -Headers $h "$u/vms" -TimeoutSec 10; $vms = @($raw | ForEach-Object { $_ }); Add-Res 'REST API: list' $true "$($vms.Count) VMs ($(($vms | ForEach-Object { $_.name }) -join ', '))" }
  catch { Add-Res 'REST API: list' $false "$_ (is YorVM running?)" }
  try { Invoke-RestMethod "$u/vms" -TimeoutSec 10 | Out-Null; Add-Res 'REST API: refused without token' $false 'answered without a token' }
  catch { Add-Res 'REST API: refused without token' ($_.Exception.Response.StatusCode.value__ -eq 401) "$($_.Exception.Response.StatusCode.value__)" }
  foreach ($vm in @($vms | Where-Object { $_.running })) {
    try {
      $s = Invoke-RestMethod -Headers $h "$u/vms/$($vm.id)/screen" -TimeoutSec 10
      $ports = @($s.ws_port) + @($s.extra_ws_ports)
      $open = @($ports | Where-Object { (Test-NetConnection 127.0.0.1 -Port $_ -WarningAction SilentlyContinue).TcpTestSucceeded })
      Add-Res "Screens of $($vm.name)" ($open.Count -eq $ports.Count) "$($ports.Count) screen(s), $($open.Count) reachable"
    } catch { Add-Res "Screens of $($vm.name)" $null 'not started in the app' }
  }
  if (-not @($vms | Where-Object { $_.running }).Count) { Add-Res "Screens of running VMs" $null 'no VM running: start one for this test' }
} else { Add-Res 'REST API' $null 'off (Preferences): API and remote tests skipped' }

# 4. Remote access (gateway)
$gwFile = Join-Path $data 'remote.json'
$gw = if (Test-Path $gwFile) { Get-Content -Raw $gwFile | ConvertFrom-Json } else { $null }
if ($gw -and $gw.enabled -and $api -and $api.enabled) {
  $pem = ($gw.cert_pem -replace '-----[^-]+-----', '' -replace '\s', '')
  $want = ([Security.Cryptography.SHA256]::Create().ComputeHash([Convert]::FromBase64String($pem)) | ForEach-Object { $_.ToString('x2') }) -join ''
  function Try-Gateway($token) {
    $tcp = New-Object Net.Sockets.TcpClient
    try {
      $tcp.Connect('127.0.0.1', [int]$gw.port)
      $seen = ''
      $ssl = New-Object Net.Security.SslStream($tcp.GetStream(), $false, { param($s, $c) $script:seen = ([Security.Cryptography.SHA256]::Create().ComputeHash($c.GetRawCertData()) | ForEach-Object { $_.ToString('x2') }) -join ''; $true })
      $ssl.AuthenticateAsClient('yorvm')
      $b = [Text.Encoding]::ASCII.GetBytes("YORVM1 $token api`n"); $ssl.Write($b, 0, $b.Length); $ssl.Flush()
      $r = New-Object IO.StreamReader($ssl)
      $ssl.ReadTimeout = 5000
      return @($script:seen, $r.ReadLine())
    } catch { return @('', "$_") } finally { $tcp.Close() }
  }
  $good = Try-Gateway $api.token
  Add-Res 'Remote: TLS and certificate' ($good[0] -eq $want) $(if ($good[0] -eq $want) { 'fingerprint matches' } else { 'different fingerprint or no TLS' })
  Add-Res 'Remote: correct token accepted' ($good[1] -like 'OK*') $good[1]
  $bad = Try-Gateway 'wrong-token-1234567890'
  Add-Res 'Remote: wrong token refused' ($bad[1] -like 'ERR*') $bad[1]
} else { Add-Res 'Remote access' $null 'off (Preferences)' }

# 5. Seamless and screens in the VM: checked there
# No loose QEMU: every qemu process must be a child process of YorVM.
$qp = @(Get-CimInstance Win32_Process -Filter "Name LIKE 'qemu-system-%'" -ErrorAction SilentlyContinue)
if ($qp.Count -eq 0) { Add-Res 'QEMU under YorVM' $null 'no VM on' }
else {
  $los = @($qp | Where-Object { $p = Get-Process -Id $_.ParentProcessId -ErrorAction SilentlyContinue; -not $p -or $p.ProcessName -notlike 'yorvm*' })
  Add-Res 'QEMU under YorVM' ($los.Count -eq 0) $(if ($los.Count -eq 0) { "$($qp.Count) process(es), all under YorVM" } else { "$($los.Count) loose process(es): PID $($los.ProcessId -join ', ')" })
}

Add-Res 'Check in the VM' $null 'Windows: "Controleer YorVM.cmd", Linux: sh yorvm-check.sh (YorVM station)'

$fout = @($res | Where-Object { $_.Result -eq 'FAIL' }).Count
Write-Host ''
Write-Host "Result: $(@($res | Where-Object { $_.Result -eq 'OK' }).Count) OK, $fout failed, $(@($res | Where-Object { $_.Result -eq 'SKIPPED' }).Count) skipped."
$rapport = Join-Path $root 'diagnose\test-alles.txt'
("YorVM test-alles $(Get-Date -Format s)", ($res | Format-Table -AutoSize -Wrap | Out-String)) | Set-Content -Path $rapport -Encoding UTF8
Write-Host "Report: $rapport"
