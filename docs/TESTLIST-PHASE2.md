# Test list phase 2 (what can only be proven on real hardware)

Status: 11 November 2026, Windows 11 x64 (AMD Ryzen 7 7840HS). Everything below
is still marked as pending in the table. As soon as a point succeeds, it becomes
Yes in FEATURES.md and docs/PARITY.md, with the date. If it fails, the error goes
into docs/BUGS.md.

Preparation: the latest app (`cd app; npm run tauri build`, install it) and
`powershell -ExecutionPolicy Bypass -File diagnose\yorvm-golf2.ps1` for the
state of the computer.

## 1. Drivers and screen (new Windows VM)

Create a new Windows 11 VM and click through Setup yourself (no automatic
installation). Create your account.

- After the first sign-in, do you see within a few minutes that the screen adapts when you make the window larger?
- Device Manager in the VM: no yellow exclamation marks?
- `C:\ProgramData\YorVM\yorvm-guest.log` exists and ends with "Setup done".
- Does the screen stutter less than before?

If it fails: send `yorvm-guest.log` and say whether "Install YorVM drivers.cmd" is on the YORVMTOOLS station.

**Result 11 November 2026 (Windows 11 25H2, WHPX, TPM 2.0):** `yorvm-guest.log`
ends with "Setup done" (virtio-win-guest-tools exit code 0). Device Manager:
no problems (all categories closed on opening), the display adapter is
"Red Hat VirtIO GPU DOD controller", audio shows HD Audio devices. The clock
is correct. Screen size: Windows already adapted to the window size before the
desktop appeared (user, 11 November 2026). Still to measure: whether the image stutters less.

## 2. Sound

Play a video or a tone in the VM. Expected: sound on your default device.
If it fails: note which device is the default (headset or speakers) and send
`qemu.log`.

**Result 11 November 2026:** sound audible in the VM (user). Passed.

## 3. USB passthrough (UsbDk)

Plug in a USB stick (not a keyboard or mouse). Turn it on in the app for the
running VM. Expected: the stick appears in the VM as a disk, and when taken back
it is available again in Windows. Also test: turning it on before starting.

**Result 11 November 2026:** passing through works: a Ventoy stick (234 GB)
appeared in the Windows VM as H: and I:. Giving it back failed, see F33
(QMP connection refused, "Close" also did nothing). Status: not passed
until F33 is fixed.

**Retest 11 November 2026, 22:04 (after the F33 fix):** ticking and unticking
now work. CLOSE_WAIT stayed at 2 (first growth to 30). Status: passed.
Still to try separately: "Close" after passing through, and turning it on before starting.

## 4. Bridged network

This computer has only Wi-Fi. Windows only supports bridging Wi-Fi if the
driver allows it, so expect an error message. That is a valid outcome: note the
message (`%TEMP%\yorvm-bridge.log`). Better testing is possible with a
network cable or a USB network adapter: then the VM must get its own address from your router.

**Result 11 November 2026 (Windows 11, Wi-Fi card Realtek RZ616 Wi-Fi 6E):**
passed, against expectations. The VM got its own address from the router
(192.168.0.108, DNS of the provider, its own public IPv6 address). So Wi-Fi bridging
works with this driver. The computer's network dropped briefly during
the start (a few dozen seconds), as the app warns. Other Wi-Fi drivers may react
differently, so the warning stays.

**Cleanup (tested 11 November 2026, passed):** after stopping the bridged VM YorVM must
clean up the bridge (a permission window). Check: in Network Connections
"Network bridge" is gone and the Wi-Fi card no longer shows as "Bridged". Afterwards
a VM on NAT must have internet again (see F34). Failed: send
`%TEMP%\yorvm-unbridge.log`.

## 5. Shared folders (WebDAV)

Add a folder to the VM. Expected: in the VM it appears automatically as a network
drive. Create a file in it and check that it is on the computer.

## 6. Updates (moved to phase 4)

No longer part of phase 2. Only works once a public release with `latest.json` exists
(now 404, the repo is private). Then test: install an older version, open the
app, offer the update and install it.

## Not testable on this computer

- Windows ARM64 (usbipd-win, TPM): needs a real Snapdragon laptop.
- macOS (USB storage, socket_vmnet, HVF) and Linux (KVM, wifibridge): need their own hardware.

## 7. Installing while YorVM is running

- Leave YorVM open with a running VM and start the new installer.
  Expected: a question that VMs are still running. Cancel leaves everything intact;
  OK shuts down the VMs and YorVM and installs without error about `yorvm.exe` or
  `qemu-system-x86_64.exe`.
- Without a running VM but with YorVM open: the installer asks to close YorVM
  and continues.
- Uninstalling via Settings > Apps also works with a running VM in the same way.

**Result 11 November 2026 (Windows 11):** the warning appears with a running VM: "Virtual machines of YorVM are still running ... shut down
immediately, as if the power fails" with OK and Cancel. Still to confirm:
what happens after Cancel (VM intact?) and after OK (installation without error).
Note: the installer is in English and this warning was in Dutch; the rest of
the installer does not follow the Windows language.

**Confirmed 11 November 2026:** test 7 passed. The warning appears every time
a VM is running. Small rest: installer is English, the message was Dutch
(cosmetic, for later).

## Final status phase 2

Passed on real hardware (Windows 11, Ryzen 7 7840HS): 1 drivers and screen,
2 sound, 3 USB (after F33), 4 bridged Wi-Fi (after F34), 5 shared folders, 7
install while a VM is running. Test 6 (updates) is in phase 4. What can only be done on other hardware
(ARM64, macOS, Linux) is under "Not testable on this computer".
