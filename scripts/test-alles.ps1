# YorVM: alles testen op deze computer (hoort bij docs/TESTLIJST-ALLES.md).
#
#   powershell -ExecutionPolicy Bypass -File scripts\test-alles.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\test-alles.ps1 -ZonderCargo
#
# Controleert: de automatische tests van de kern, de meegeleverde QEMU (met de
# patches van YorVM), de REST-API, toegang op afstand en de schermen van
# draaiende VM's. De controle IN een VM doe je daar met "Controleer YorVM.cmd"
# (Windows) of yorvm-check.sh (Linux) op het YorVM-station.
# Bij elke nieuwe functie komt hier een controle bij.
param([switch]$ZonderCargo)
$ErrorActionPreference = 'Continue'
$root = Split-Path -Parent $PSScriptRoot
$res = New-Object System.Collections.Generic.List[object]
function Add-Res($naam, $ok, $info) {
  $u = if ($null -eq $ok) { 'OVERGESLAGEN' } elseif ($ok) { 'OK' } else { 'FOUT' }
  $res.Add([pscustomobject]@{ Test = $naam; Uitslag = $u; Info = "$info" })
  $kleur = @{ OK = 'Green'; FOUT = 'Red'; OVERGESLAGEN = 'DarkGray' }[$u]
  Write-Host ("{0,-13} {1,-42} {2}" -f $u, $naam, $info) -ForegroundColor $kleur
}

# 1. Automatische tests van de kern
if ($ZonderCargo) { Add-Res 'Automatische tests (cargo)' $null 'overgeslagen (-ZonderCargo)' }
elseif (Get-Command cargo -ErrorAction SilentlyContinue) {
  Push-Location $root
  # Volledige uitvoer bewaren: bij een fout staat daar de echte reden.
  $log = Join-Path $root 'diagnose\cargo-test.txt'
  New-Item -ItemType Directory -Force -Path (Split-Path $log) | Out-Null
  $prev = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
  # De tests gebruiken dezelfde (gepatchte) QEMU als de app, niet een andere
  # QEMU op deze pc (b.v. C:\Program Files\qemu zonder patch 0002: crasht met
  # 0xC0000409 bij emulatie).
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
  if ($failedNames) { $why = " (mislukt: $failedNames; zie diagnose\cargo-test.txt)" }
  if ($sum.Sum -eq 0) {
    $first = ($out -split "`r?`n" | Where-Object { $_ -match '^(error|warning: unused)|could not|failed to' } | Select-Object -First 1)
    $why = " (exitcode $code; $first; zie diagnose\cargo-test.txt)"
  }
  Add-Res 'Automatische tests (cargo)' (($failed.Sum -eq 0) -and ($sum.Sum -gt 0)) "$($sum.Sum) geslaagd, $($failed.Sum) mislukt$why"
} else { Add-Res 'Automatische tests (cargo)' $null 'cargo niet gevonden' }

# 2. Meegeleverde QEMU
$qdir = Join-Path $root 'app\src-tauri\qemu'
$q = Join-Path $qdir 'qemu-system-x86_64.exe'
if (Test-Path $q) {
  $v = (& $q --version 2>&1 | Select-Object -First 1)
  Add-Res 'QEMU aanwezig' $true $v
  Add-Res 'yorvm-tpm aanwezig (TPM-patch)' (Test-Path (Join-Path $qdir 'yorvm-tpm.exe')) ''
  $tpm = (& $q -tpmdev help 2>&1 | Out-String)
  Add-Res 'TPM-emulator in QEMU' ($tpm -match 'emulator') ''
  # Patch 0004: de optie refresh=N van de VNC-server.
  $p = Start-Process -FilePath $q -ArgumentList "-L `"$qdir\share`" -machine none -display none -S -vnc 127.0.0.1:99,refresh=4" -PassThru -WindowStyle Hidden -RedirectStandardError "$env:TEMP\yorvm-qemu-test.txt"
  Start-Sleep -Seconds 2
  $alive = -not $p.HasExited
  if ($alive) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
  Add-Res 'VNC refresh=N (patch 0004)' $alive $(if ($alive) { 'optie wordt aanvaard' } else { (Get-Content "$env:TEMP\yorvm-qemu-test.txt" -Raw) })
  $help = (& $q -device help 2>&1 | Out-String)
  Add-Res 'virtio-vga met meerdere uitgangen' ($help -match 'virtio-vga') ''
  Add-Res 'virtio-serial (klembord, seamless)' ($help -match 'virtserialport') ''
} else { Add-Res 'QEMU aanwezig' $false "niet gevonden in $qdir (scripts\bundle-qemu-windows.ps1)" }

# 3. REST-API
$data = Join-Path $env:APPDATA 'YorVM\vms'
$apiFile = Join-Path $data 'api.json'
$api = if (Test-Path $apiFile) { Get-Content -Raw $apiFile | ConvertFrom-Json } else { $null }
$vms = @()
if ($api -and $api.enabled) {
  $u = "http://127.0.0.1:$($api.port)/v1"
  $h = @{ Authorization = "Bearer $($api.token)" }
  # PowerShell 5.1 geeft een JSON-lijst als één object terug: eerst uitpakken.
  try { $raw = Invoke-RestMethod -Headers $h "$u/vms" -TimeoutSec 10; $vms = @($raw | ForEach-Object { $_ }); Add-Res 'REST-API: lijst' $true "$($vms.Count) VM's ($(($vms | ForEach-Object { $_.name }) -join ', '))" }
  catch { Add-Res 'REST-API: lijst' $false "$_ (draait YorVM?)" }
  try { Invoke-RestMethod "$u/vms" -TimeoutSec 10 | Out-Null; Add-Res 'REST-API: zonder token geweigerd' $false 'antwoordde zonder token' }
  catch { Add-Res 'REST-API: zonder token geweigerd' ($_.Exception.Response.StatusCode.value__ -eq 401) "$($_.Exception.Response.StatusCode.value__)" }
  foreach ($vm in @($vms | Where-Object { $_.running })) {
    try {
      $s = Invoke-RestMethod -Headers $h "$u/vms/$($vm.id)/screen" -TimeoutSec 10
      $ports = @($s.ws_port) + @($s.extra_ws_ports)
      $open = @($ports | Where-Object { (Test-NetConnection 127.0.0.1 -Port $_ -WarningAction SilentlyContinue).TcpTestSucceeded })
      Add-Res "Schermen van $($vm.name)" ($open.Count -eq $ports.Count) "$($ports.Count) scherm(en), $($open.Count) bereikbaar"
    } catch { Add-Res "Schermen van $($vm.name)" $null 'niet in de app gestart' }
  }
  if (-not @($vms | Where-Object { $_.running }).Count) { Add-Res "Schermen van draaiende VM's" $null 'geen VM draait: start er een voor deze test' }
} else { Add-Res 'REST-API' $null 'staat uit (Voorkeuren): API- en afstandstests overgeslagen' }

# 4. Toegang op afstand (gateway)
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
  Add-Res 'Afstand: TLS en certificaat' ($good[0] -eq $want) $(if ($good[0] -eq $want) { 'vingerafdruk klopt' } else { 'andere vingerafdruk of geen TLS' })
  Add-Res 'Afstand: juist token aanvaard' ($good[1] -like 'OK*') $good[1]
  $bad = Try-Gateway 'verkeerd-token-1234567890'
  Add-Res 'Afstand: verkeerd token geweigerd' ($bad[1] -like 'ERR*') $bad[1]
} else { Add-Res 'Toegang op afstand' $null 'staat uit (Voorkeuren)' }

# 5. Seamless en schermen in de VM: daar controleren
# Geen losse QEMU: elk qemu-proces hoort een kindproces van YorVM te zijn.
$qp = @(Get-CimInstance Win32_Process -Filter "Name LIKE 'qemu-system-%'" -ErrorAction SilentlyContinue)
if ($qp.Count -eq 0) { Add-Res 'QEMU onder YorVM' $null 'geen VM aan' }
else {
  $los = @($qp | Where-Object { $p = Get-Process -Id $_.ParentProcessId -ErrorAction SilentlyContinue; -not $p -or $p.ProcessName -notlike 'yorvm*' })
  Add-Res 'QEMU onder YorVM' ($los.Count -eq 0) $(if ($los.Count -eq 0) { "$($qp.Count) proces(sen), allemaal onder YorVM" } else { "$($los.Count) los proces(sen): PID $($los.ProcessId -join ', ')" })
}

Add-Res 'Controle in de VM' $null 'Windows: "Controleer YorVM.cmd", Linux: sh yorvm-check.sh (YorVM-station)'

$fout = @($res | Where-Object { $_.Uitslag -eq 'FOUT' }).Count
Write-Host ''
Write-Host "Resultaat: $(@($res | Where-Object { $_.Uitslag -eq 'OK' }).Count) in orde, $fout fout, $(@($res | Where-Object { $_.Uitslag -eq 'OVERGESLAGEN' }).Count) overgeslagen."
$rapport = Join-Path $root 'diagnose\test-alles.txt'
("YorVM test-alles $(Get-Date -Format s)", ($res | Format-Table -AutoSize -Wrap | Out-String)) | Set-Content -Path $rapport -Encoding UTF8
Write-Host "Rapport: $rapport"
