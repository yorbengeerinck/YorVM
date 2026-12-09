# Test list for all phases

A list to test everything in one round. Commands are for PowerShell on the
laptop, unless it says "in the VM". Note per point: passed or not, and for
an error the message or a screenshot. Passed is marked Yes in FEATURES.md (with
date), failed goes into docs/BUGS.md.

## Test scripts (updated with every new feature)

| Where | Script | What it checks |
|---|---|---|
| On your PC | `powershell -ExecutionPolicy Bypass -File scripts\test-all.ps1` | automatic tests, bundled QEMU with the patches (TPM, refresh=N), REST API (also refusing without token), remote access (TLS, fingerprint, token), screens of running VMs. Report: `diagnose\test-all.txt` |
| In a Windows VM | `Check YorVM.cmd` on the YorVM station | drivers (GPU, serial, network, balloon), clipboard, tasks, timer, seamless agent (and whether it is up to date), log, shared folders, resolution. Report: `YorVM-controle.txt` on the desktop |
| In a Linux VM | `sh /media/$USER/YORVMTOOLS/yorvm-check.sh` (station: see docs/LINUX-GUEST.md) | virtio-gpu, clipboard, seamless (port, agent, X11, x11-utils), screens, shared folders, guest agent |

Agreement: every new feature gets a check in the appropriate script and a
line in this list. A FAIL in a script is an open task.

## Progress (kept up to date while testing)

Key: **Passed** · **Partly** · **Open** · **Postponed** (cannot do now) · **N/A** (not possible on this PC)

| Test | Status | Date and remark |
|---|---|---|
| Phase 2 (drivers, sound, USB, bridged, shared folders, install while a VM runs) | Passed | 11 Nov. |
| A. test-all.ps1 | Passed | 19 Nov.: 121 tests, 14 OK, 0 failed, 1 skipped (check in the VM, by hand) |
| A. Check in the Windows VM after new agent | Open | "Seamless agent updated" still to confirm |
| 1h clipboard there and back | Passed | 16 Nov. |
| 1a, 1b, 1c, 1e, 1f, 1g, 1i | Open | |
| 1d port 2222 to 22 | Partly | the Terminal (SSH) button sets up forwarding itself and works (19 Nov.); manual rule in Settings still open |
| C. REST API 2c to 2f | Passed | 19 Nov.: start, list, pause, resume, create snapshot, show and delete (after fix F61), stop (ok), new token (old token gives error, new works) and switch off (connection refused) |
| D. Import 4a, 4b, 4c, 4d | Passed | 19 Nov.: small.vmdk, VMware .vmx (ETHHACKPROJ-KALIATTACK, with snapshot chain), fake.vmdk and bad.qcow2 refused. Message and test-start preference work (F63) |
| D. Import 4e (pfSense and Kali) | Passed | 19 Nov.: pfSense 2.8.1 starts with Compatible processor (F66), WAN 10.0.2.15 via DHCP and LAN 192.168.250.1. Kali starts to the desktop. Kali still had the fixed IP 192.168.50.20 from VMware, so no route (not a YorVM error; set eth0 to DHCP or use 10.0.2.15 with gateway 10.0.2.2) |
| Multitasking during busy messages and faster disk conversion (F64) | Open | new build needed |
| 3b smooth image | Partly | measured and updated (see docs/SMOOTH-IMAGE.md) |
| 3c several screens, step 1 to 6 | Passed | 19 Nov.: 2 screens, 2x2, own window. With 3 screens the fourth cell stays empty (improvement, not yet built) |
| 3c step 7 extend, duplicate, off | Open | waiting for a Linux VM with a desktop |
| 3d appearance | Passed | 19 Nov.: theme, accent, sidebar, compact, save and window work. Small window: buttons below each other and narrower sidebar (adjusted, still to check on small screens) |
| 4a Tear off window and Seamless (Windows VM) | Passed | 16 Nov. |
| 4b Linux VM: station, install, check | Partly | 19 Nov.: station (sda1) visible, install-linux.sh succeeded, yorvm-check.sh 8 OK 0 failed (via SSH, GNOME Wayland). Seamless in X11 (Xfce) still open |
| 4c Remote access | Postponed | 19 Nov.: the script test (TLS, token) is OK; pairing by hand and "New certificate" postponed (cannot be tested now) |
| 4d PCI passthrough | N/A | needs a Linux host with IOMMU |
| 4e Automatic updates | N/A | only after a public release |
| 4f Terminal (SSH), step 1 and 2 | Passed | 19 Nov. |
| 4f step 3 and 4 (paste, second time without a name) | Open | |
| 4g Closing with running VMs, step 1, 2, 4, 5, 7 and 8 | Passed | 19 Nov. (step 1 and 5 earlier). Step 3 and 6 belong to the automatic Linux installation and wait for it |
| Debian automatic installation | Open | |
| Dragging to the exchange folder (Test 3 in TESTLIST-PHASE3-now.md) | Open | |
| F58 and F59 (Linux console, enlarging) | Open | waiting for a new build |

### Postponed or not testable (overview)

| What | Why | When |
|---|---|---|
| 4c Remote access, pairing by hand | cannot be tested now | later, also on the same PC with host 127.0.0.1 |
| 4d PCI passthrough | needs a Linux host with IOMMU | on a Linux PC |
| 4e Automatic updates | needs a public release with latest.json (the release workflow only runs with your approval) | after a release |
| ARM and macOS hosts, Windows on ARM | other hardware needed | on that hardware |
| 4g step 3 and 6 | belong to the automatic Linux installation | together with test list I |

## 0. Preparation

1. Automated tests of the core (about 97 tests, including TLS tunnel,
   PCI scan and seamless reader):
   ```
   cd C:\Users\yorbe\Desktop\YorVM
   cargo test -p yorvm-core
   ```
   Expected: `test result: ok`, 0 failed.
2. Build and install the app:
   ```
   cd app
   npm run tauri build
   & ..\target\release\bundle\nsis\YorVM_0.1.0_x64-setup.exe
   ```
3. Needed: a Windows 11 VM, a Linux VM with X11 (e.g. Ubuntu, choose "Ubuntu on Xorg" at sign-in) and for part 4c a second computer.

## 1. Phase 1 (basics)

| # | Test | Expected |
|---|---|---|
| 1a | Rename a VM, change settings (cpu, memory) | kept after restarting YorVM |
| 1b | Cloning: full and linked | both clones start |
| 1c | Export to OVA, import again | imported VM starts |
| 1d | Port forwarding 2222 to 22 (Linux VM with SSH) | `ssh -p 2222 user@127.0.0.1` works |
| 1e | Network off | VM has no internet |
| 1f | Check disk | "no errors" |
| 1g | Restore a snapshot | a safety snapshot (auto-...) is created first |
| 1h | Clipboard there and back | text A from PC to VM, B from VM to PC, A again to VM |
| 1i | Own QEMU argument (Advanced, e.g. `-device` `intel-hda`) | VM starts |

## 2. Phase 2

Follow docs/TESTLIST-PHASE2.md (drivers, screen, YorNet, bridged, USB,
shared folders, sound, encryption, snapshot tree, automatic
installation). Only the points not yet ticked there.

## 3. Phase 3

### 3a. Open tests from TESTLIST-PHASE3-now.md
REST API 2c to 2f and import 4a to 4e.

### 3b. Smooth image
1. Measurement on (Measure button), TestUFO in the VM, target 30.
   Expected: almost every second 29 to 31 fps.
2. Unlimited. Expected: around 37 fps (Windows ceiling in the VM, see
   docs/SMOOTH-IMAGE.md).

### 3c. Several screens (Linux VM)
1. VM off, Settings, "Display & sound", Number of screens 2, Save.
2. Start. Expected: a second screen below the first; in Linux under
   Settings, Displays, two monitors.
3. For screen 2 "Own window". Expected: separate window, can be dragged to another
   monitor. Close or "Restore": the screen returns to the app.
4. Windows VM: the choice stays fixed at 1.
5. With 2 screens in the app they sit next to each other and both fit in the window, without scrolling.
6. With 4 screens: a 2 x 2 square. With 3 screens: screen 1 large across the full width at the top, the other two small next to each other below it (still to confirm in the app). A screen in its own window appears as a narrow line at the bottom. A layout with 1 large and 2 small is on the list (not yet built).
7. Linux VM with a graphical desktop and the YorVM helper tools (install-linux.sh): per screen choose Extend, Duplicate or Off in the bar above the screen. Expected: extend gives its own desktop to the right of the previous one (drag a window there), duplicate shows the same as screen 1, off makes the screen black. The choice stays after a restart.

### 3d. Appearance
Light, dark and automatic (Preferences); the title bar follows too. Close and reopen YorVM maximised: stays maximised. No empty strip at the top, the sidebar is fully in view, and scrolling with the mouse wheel over the sidebar or the title never shifts the window. Expected: no blue areas
except the chosen accent colour on focus, square buttons, no emoji.

## 4. Phase 4

### 4a. Tear off window and Seamless (Windows VM)
Status: passed on 16 Nov. 2026 (laptop and Q24G2), after fixing F52 to F56.
Condition: "Check YorVM.cmd" in the VM is completely OK, also "Resolution follows YorVM (service)" and "Seamless agent updated (menus, dialogs)".

Tear off window (one program):
1. Open Notepad in the VM. Click "Tear off window", choose Notepad, click Tear off. Expected: Notepad as its own window with its own button in your taskbar, on your other screen or next to YorVM, never above the VM screen in YorVM. If there is no room, YorVM itself goes to the taskbar.
2. Drag by the title bar to another screen. Type in it, click a tab. Expected: works, the image does not shift.
3. File > Open, choose a file, click Open. Expected: menu and dialog appear next to Notepad, are clickable and disappear after Open.
4. Work for a minute in the loose window (menus, tooltips, typing, opening another program in the VM). Expected: the window stays loose (F56).
5. Meanwhile click in the VM screen in YorVM (e.g. on Start). Expected: the start menu opens and the image keeps running, the clock in the VM keeps going (F54).
6. Leave the window still above the VM screen in YorVM. Expected: it stays loose.
7. Drag the window onto the VM screen in YorVM and release. Expected: after about a third of a second back in the VM.
8. Tear off again, then "Tear off window" > "Send everything back". Expected: mouse and image in YorVM work at once.
9. Maximise: fills the VM screen. Cross: Notepad closes in the VM and the loose window disappears.

Seamless (whole VM):
10. Click "Seamless", first with YorVM on the laptop screen and then on the external screen. Expected: YorVM steps aside, the VM desktop is gone, the VM windows and the VM taskbar sit between your own windows; the VM taskbar sits just above yours, on the screen where YorVM was (F53).
11. Click between the VM windows on your own desktop or programs. Expected: that just works.
12. Work for a minute: start programs, drag windows, menus and File > Open. Expected: everything visible and clickable, the mouse does not fall out (F55).
13. Open YorVM via the taskbar and click "Seamless off". Expected: everything back on the YorVM screen, mouse and keyboard work there at once.

### 4b. Linux VM: YorVM station, screen layout and Seamless (X11)
Explanation and troubleshooting: docs/LINUX-GUEST.md.
Condition: YorVM built after F57 (station on every VM) and the VM restarted.
1. In the VM: `lsblk`. Expected: an extra disk `sda` of about 504 MB with partition `sda1` (the YorVM station), next to the disk `vda`.
2. `ls /media/$USER/YORVMTOOLS/`. Expected: install-linux.sh, yorvm-check.sh, yorvm-seamless.sh, LEESMIJ.txt. If the station is not under /media: `sudo mount -o ro /dev/sda1 /mnt` and look in /mnt.
3. `sudo apt install x11-utils x11-xserver-utils`, then `sudo sh <station>/install-linux.sh`. Seamless needs an X11 session; Ubuntu 25.10 and newer (also 26.04) no longer have "Ubuntu on Xorg". Then install `sudo apt install xfce4`, restart and choose "Xfce Session" via the gear icon on the login screen.
4. `sh <station>/yorvm-check.sh`. Expected: no FAIL lines (virtio-gpu, clipboard, seamless port and agent, x11-utils).
5. Screen layout (3c step 7): Extend, Duplicate and Off per screen.
6. Same steps as 4a from step 1 (Tear off window and Seamless).
7. Wayland session: Seamless and Tear off window honestly report that they do not work here; the screen layout does work.

### 4c. Remote access
1. Computer A (with the VMs): Preferences, REST API on, then "Remote access on". Copy the pairing code. Windows may ask whether YorVM may receive network traffic: allow "Private networks" only.
2. Computer B: sidebar "Remote", paste the pairing code, name "Home", Pair. Expected: the VMs of A appear.
3. Start, Screen, Stop from B. Expected: works as locally.
4. On A "New certificate". Expected: B can no longer connect ("certificate does not match the pairing code") until you pair again.
5. No second computer? On the same PC use `127.0.0.1` as host in the pairing code and test that way.

### 4d. PCI passthrough (Linux host with IOMMU only)
On a Linux PC: the PCI tab shows per device "Ready" or the reason.
"Show command" gives the lines to bind to vfio-pci. A chosen device that is not ready
gives a clear message when starting. On Windows the tab only shows the explanation.

### 4f. Terminal (SSH) (Linux VM)
1. Start the Linux VM (NAT as the first network card). Click "Terminal (SSH)" and give your user name in the VM.
2. Expected: a terminal window on your PC with ssh; the first time "yes" and your password.
3. Paste text with the right mouse button or Ctrl+Shift+V. Expected: works, with your own keyboard.
4. Second time on the button: opens at once, without asking for the name.

### 4g. Closing with running VMs
1. Start a VM and open Task Manager. Expected: qemu-system-x86_64 is under YorVM (click the arrow at YorVM).
2. Close the YorVM window. Expected: a question "YorVM will now shut down cleanly", then "1 VM still running" and the VM shuts down itself. Then YorVM closes and no qemu is in Task Manager.
3. Repeat during an automatic Linux installation. After 30 s the explanation appears; click "Force stop". Expected: VM stops at once, YorVM closes.
4. Click "Cancel" in the window. Expected: YorVM stays open.
5. End YorVM in Task Manager ("End task") while a VM runs. Expected: qemu disappears with it, and YorVM then simply starts again.
6. During an automatic installation the "Terminal (SSH)" button is hidden.
7. Click Start and immediately afterwards on the cross (the VM is still starting). Expected: then too the question to shut down, not closing at once.
8. The buttons in the question are called "Yes" and "No".

### 4e. Automatic updates
Only testable after a public release with `latest.json` (see docs/UPDATES.md).
That needs the release workflow; we only run that with your approval.

## What to report
Per test passed or not. For an error: the message, the end of
`%APPDATA%\YorVM\vms\<id>\qemu.log` and for seamless or clipboard the end of
`C:\ProgramData\YorVM\yorvm-guest.log` in the VM.
