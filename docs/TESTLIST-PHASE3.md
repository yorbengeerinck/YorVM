# Test list phase 3 (step by step, with all commands)

All commands are for PowerShell on the laptop, unless it says "in the
VM". Type them one by one. Note per test: passed or not, and what you saw.

First, once, before all tests: make sure the latest installer is installed
(`cd app`, `npm run tauri build`, then `& ..\target\release\bundle\nsis\YorVM_0.1.0_x64-setup.exe`).

## Test 1. Preferences (theme and layout)  [already passed on 12 Nov.]

Sidebar, Preferences: try theme Light, Dark and Automatic, a different
accent colour, sidebar narrow and wide, compact. Close YorVM and open it again: the
choices stay.

## Test 2. REST API

### 2a. Switch on and get the token
1. YorVM, Preferences, tick "REST API on". An address and a token appear.
2. Put the token in a PowerShell variable (paste your token between the quotes):
```
$t = "PASTE-THE-TOKEN-HERE"
$h = @{ Authorization = "Bearer $t" }
$u = "http://127.0.0.1:47890/v1"
```

### 2b. List (the VM may be off)
```
Invoke-RestMethod -Headers $h "$u/vms"
```
Expected: a list of your VMs, with `running` = False. Without a token it must fail:
```
Invoke-RestMethod "$u/vms"
```
Expected: an error 401. [Passed on 12 Nov.: the address also gives 401 in the browser.]

### 2c. Start, pause, resume, stop the VM
Replace `golf2-test` with the id from the list if it is different.
```
Invoke-RestMethod -Method Post -Headers $h "$u/vms/golf2-test/start"
Start-Sleep 5
Invoke-RestMethod -Headers $h "$u/vms/golf2-test" | Select-Object name, running
```
Expected: the VM starts and appears as "running" in YorVM; `running` = True.
```
Invoke-RestMethod -Method Post -Headers $h "$u/vms/golf2-test/pause"
Invoke-RestMethod -Method Post -Headers $h "$u/vms/golf2-test/resume"
```
Expected: the image in YorVM freezes and then continues again.

### 2d. Snapshot via the API (VM running)
```
Invoke-RestMethod -Method Post -Headers $h -ContentType "application/json" -Body '{"name":"apitest"}' "$u/vms/golf2-test/snapshots"
Invoke-RestMethod -Headers $h "$u/vms/golf2-test/snapshots"
```
Expected: the list contains `apitest`, and the snapshot is also in YorVM.
```
Invoke-RestMethod -Method Delete -Headers $h "$u/vms/golf2-test/snapshots/apitest"
```
Expected: the snapshot is gone.

### 2e. Stop
```
Invoke-RestMethod -Method Post -Headers $h "$u/vms/golf2-test/stop"
```
Expected: Windows in the VM shuts down cleanly. For a hard stop: `force-stop`.

### 2f. New token and switch off
1. YorVM, Preferences, "Create new token". The old token now gives an error:
```
Invoke-RestMethod -Headers $h "$u/vms"
```
Expected: 401. Afterwards put the new token into `$t` in 2a if you want to continue.
2. Untick "REST API on". Expected: the command fails with "cannot connect".

## Test 3. Dragging to the exchange folder  [passed on 12 Nov., both ways; see docs/EXCHANGE-FOLDER.md]

1. Turn the VM off. Settings, tab "Display & sound", tick "Drag and drop files:
   exchange folder", Save. The VM must have a NAT network card.
2. Make a test file with content (not empty):
```
Set-Content C:\Users\yorbe\Desktop\sleep-test.txt "hello from Windows"
```
3. Start the VM. Sign out and back in in the VM (or restart Windows), so that the
   network drive "Exchange" appears, under "This PC" (not under "Network"). If that
   fails, this command works in the VM, in a command prompt (the right line is also on the
   card "Shared folders in the VM" of YorVM, copy it from there):
```
net use * "http://10.0.2.2:PORT/TOKEN/Exchange" /persistent:yes
```
4. Drag `sleep-test.txt` from Explorer onto the YorVM window and release.
   Expected: a dotted frame while dragging, then a short message at the bottom.
5. Check on the laptop that the file is there:
```
Get-Content C:\Users\yorbe\AppData\Roaming\YorVM\vms\golf2-test\uitwisselen\sleep-test.txt
```
   Expected: `hello from Windows`.
6. In the VM: open the "Exchange" drive (This PC or Network). Expected:
   `sleep-test.txt` is there. Create a file `back.txt` there yourself.
7. On the laptop:
```
Get-ChildItem C:\Users\yorbe\AppData\Roaming\YorVM\vms\golf2-test\uitwisselen
```
   Expected: `back.txt` is in the list (the other way round).

## Test 4. Import

First make a test folder and find `qemu-img` (it comes with YorVM):
```
New-Item -ItemType Directory C:\Users\yorbe\Desktop\importtest -Force
$img = (Get-ChildItem "C:\Program Files","$env:LOCALAPPDATA" -Recurse -Filter qemu-img.exe -ErrorAction SilentlyContinue | Select-Object -First 1).FullName
$img
```
Expected: a path to `qemu-img.exe`. If nothing appears, paste the path of
`qemu-img.exe` from your QEMU folder (where `qemu-system-x86_64.exe` is) into `$img`.

### 4a. A valid small disk (report, import, test start)
```
& $img create -f vmdk C:\Users\yorbe\Desktop\importtest\small.vmdk 1G
```
1. YorVM, "Import...", choose `small.vmdk`.
   Expected: a report with "Disk" at Native, "System" at Conditional
   (not recognised) and "Disk controller" at Conditional. The Import button works.
2. Import. Say "yes" to the test start. Expected after about half a minute:
   "The VM is running and shows an image" (the disk is empty, so you see the firmware).
3. Check in Settings that the VM is on SATA and e1000.

### 4b. A VMware file with old hardware (report only)
```
@'
displayName = "Testimport"
guestOS = "windows10-64"
memsize = "2048"
numvcpus = "2"
scsi0.virtualDev = "lsilogic"
scsi0:0.fileName = "small.vmdk"
scsi0:0.present = "TRUE"
ethernet0.virtualDev = "vmxnet3"
vtpm.present = "TRUE"
firmware = "efi"
'@ | Set-Content C:\Users\yorbe\Desktop\importtest\Test.vmx
```
Import, choose `Test.vmx`. Expected in the report:
- Disk controller: Adapted (SCSI becomes SATA)
- Network card: Adapted (becomes e1000)
- TPM and BitLocker: Conditional (recovery key)
- Firmware: Conditional (no Secure Boot)
- Disk: Native
Cancel or import (name "Testimport"); delete that VM afterwards.

### 4c. A disk that lies about its format (must be refused)
```
[IO.File]::WriteAllBytes("C:\Users\yorbe\Desktop\importtest\fake.vmdk", (New-Object byte[] 1048576))
```
Import, choose `fake.vmdk`. Expected: at "Disk" it says Not supported with
the reason that the file looks like a different format from its extension, and the
Import button is disabled.

### 4d. A disk that points to a file outside the folder (must be refused)
```
& $img create -f qcow2 -b C:\Windows\win.ini -F raw C:\Users\yorbe\Desktop\importtest\bad.qcow2
```
Import, choose `bad.qcow2`. Expected: Not supported, "points to ... outside the
folder of the VM", and the Import button is disabled.

### 4e. A real VM (the most important)
If you have a real VM from VirtualBox or VMware (or an OVA), import that and fill
in this table. If you do not have one, export your own `golf2-test` (Export,
format vmdk, to `C:\Users\yorbe\Desktop\importtest\real.vmdk`; make sure you have enough
free disk space) and import that. Note:
- Does the report match what you know about that VM?
- What does the test start say, and does the VM itself reach the sign-in screen?
- Does the network work? Only after that set disk and network card to virtio.

| Source | Guest | Report matches | Test start | Really starts | Date |
|---|---|---|---|---|---|
| VirtualBox (.vbox, SATA) | Windows 10 | | | | |
| VirtualBox (.vbox, IDE, old) | Windows 7 or XP | | | | |
| VirtualBox with snapshot | Windows 10 | | | | |
| VMware (.vmx, LSI Logic) | Windows 10 | | | | |
| VMware (.vmx, NVMe, UEFI) | Windows 11 with vTPM | | | | |
| OVA from VirtualBox | Ubuntu | | | | |
| Loose .vmdk or .vhdx | Linux | | | | |
| Hyper-V (.vhdx) | Windows 11 | | | | |

Windows with BitLocker and TPM asks for the recovery key: that is stated in the report in advance.

### Clean up after the tests
```
Remove-Item C:\Users\yorbe\Desktop\importtest -Recurse -Force
Remove-Item C:\Users\yorbe\Desktop\sleep-test.txt
```
And delete the imported test VMs in YorVM ("Delete VM").

## What to report

Per test: passed or not, and for an error the message or a screenshot. For
test 4 also what the report and the test start said.

## Test 5. Screen: 16:9 and scaling with the window

1. Start a VM (with "Automatically adjust screen resolution" on). The screen area
   in YorVM is now 16:9 (no wide strip any more) and fits the height of the window.
2. Under the area it says "Connected · VM WxH · area WxH". Make the YorVM window
   larger and smaller (also maximise and restore). Expected within about half a
   second: the area stays 16:9, the VM resolution follows the area (the two numbers stay
   nearly equal) and there are no black bars.
3. Turn "Automatically adjust screen resolution" off (VM off) and try again:
   the image scales along, with black bars if the VM is not 16:9.
4. "Full screen" and back: the image fills the screen, then the area again.
5. Report what the line "VM WxH · area WxH" says before and after enlarging, if the
   VM does not follow. Then I know whether Windows refuses the new resolution.
