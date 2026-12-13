# Parity: every OS and every architecture can do everything

## The rule

**Every feature of YorVM works on every host: Windows, macOS and Linux, on both
x86_64 (Intel/AMD) and ARM64 (Snapdragon, Apple Silicon, ARM servers).**

For every new feature or change the following applies:

1. Build and test it for all six combinations in the table below.
2. If something works differently on one combination (a different technique under the hood),
   that is fine, as long as the user gets the same result and does not have to
   install or set up anything separately.
3. If something really cannot work on a combination (a limit of the OS, the hardware or
   QEMU itself), it is listed in the table with the reason and a plan, and the
   app shows that honestly to the user.
4. Update this table in the same commit as the feature.

One thing is physics and not a missing feature: a VM with a **different** architecture
than the computer (e.g. x86 Windows on an ARM Mac) is emulated and therefore slower.
That applies the same way on every platform.

## Status

Key: **Yes** = confirmed on real hardware (so far only Windows x64) · **Yes, with a limit** = confirmed, with a restriction (see note) · **No** = missing (see plan) · **Built** = built, not yet confirmed on real hardware

| Feature | Windows x64 | Windows ARM64 | macOS Apple Silicon | macOS Intel | Linux x64 | Linux ARM64 |
|---|---|---|---|---|---|---|
| Native acceleration | Yes, WHPX | Built, WHPX (QEMU 11) [1] | Built, HVF | Built, HVF | Built, KVM | Built, KVM |
| Emulating other architectures | Built | Built | Built | Built | Built | Built |
| QEMU bundled / automatic | Yes | Built | Built | Built | Built, package + "Set up now" | Built, package + "Set up now" |
| Screen in the app, clipboard, automatic resolution | Yes | Built | Built | Built | Built | Built |
| Separate window | Yes, SDL | Built, SDL [1] | Built, Cocoa | Built, Cocoa | Built, GTK | Built, GTK |
| Windows 11: UEFI + Secure Boot with Microsoft keys | Yes, with limit [8] | Built, bundled | Built, bundled | Built, bundled | Built, ovmf | Built, ovmf |
| Virtual TPM 2.0 | Yes, yorvm-tpm [2] | Not yet (ARM64 setjmp missing, see TPM-WINDOWS.md) | Built, swtpm | Built, swtpm | Built, swtpm | Built, swtpm |
| YorNet (own networks) | Built | Built | Built | Built | Built | Built |
| Bridged network | Yes [3] | Built [4] | Built | Built | Built, cable + wifi [5] | Built, cable + wifi [5] |
| USB passthrough | Yes, UsbDk | Built, usbipd-win [6] | Built [7] | Built [7] | Built | Built |
| Shared folders (automatically mounted) | Yes, WebDAV | Built, WebDAV | Built, 9p + WebDAV | Built, 9p + WebDAV | Built, 9p + WebDAV | Built, 9p + WebDAV |
| Sound | Yes | Built | Built | Built | Built | Built |
| Encryption, snapshots (tree), cloning | Built | Built | Built | Built | Built | Built |
| Import/export, disk check, CLI | Built (import: Yes) | Built | Built | Built | Built | Built |
| Automatic installation (Windows, Ubuntu, Debian) | Built | Built | Built | Built | Built | Built |
| Drivers in Windows VMs automatically | Yes | Built | Built | Built | Built | Built |
| Setting up the system automatically | Yes, installer | Built, installer | Built, on use | Built, on use | Built, package + "Set up now" | Built, package + "Set up now" |
| Signed updates | Built | Built | Built | Built | Built (.deb, .rpm, AppImage) | Built |
| Self-test (button in the app, report on the desktop) | Built | Built | Built | Built | Built | Built |

### Notes and plans

1. **Windows ARM64: WHPX and SDL** depend on the QEMU build from MSYS2. The bundle script
   prints the available accelerators and warns if WHPX is missing. *Plan:* at the next ARM build
   in Actions, check the output of "Accelerators in this build"; if WHPX is missing,
   build QEMU ourselves with `--enable-whpx`.
2. **TPM on Windows hosts:** ordinary Windows builds of QEMU have no TPM
   (the emulator backend passes its command channel as a file descriptor over a
   Unix socket). YorVM solves that with three parts, see
   [TPM-WINDOWS.md](TPM-WINDOWS.md):
   - a small QEMU patch (`patches/qemu/`): option `data-addr`, so the command
     channel goes over a normal socket;
   - **yorvm-tpm** (`tpm/`): our own software TPM 2.0 on libtpms (the same core
     as swtpm), with the control protocol of swtpm, also for snapshots;
   - libtpms for MinGW (`patches/libtpms/`).
   Tested on Linux with exactly the Windows path (patched QEMU, TCP) and UEFI
   (x86 and ARM): TPM2_Startup, PCR measurements, saving and restoring a snapshot.
   libtpms for Windows is cross-compiled and tested under Wine. On 10 December 2026 libtpms
   v0.10.2 was built with MSYS2 UCRT64 and the `yorvm-tpm` tests (launch, qemu) pass on the
   x86_64-pc-windows-gnu target. The release workflow sets `YORVM_QEMU_TPM=1` on the Windows x64
   bundle step, so releases since v0.3.0 include it. Windows ARM64 has no TPM yet: its
   setjmp/longjmp for ARM64 is missing (see [TPM-WINDOWS.md](TPM-WINDOWS.md)).
   Windows 11 installs without TPM only
   in builds made without that setting, via the workaround (TPM check skipped), and the
   self-test reports that.
   **Tested on 8 November 2026** on Windows 11 x64 (AMD Ryzen 7 7840HS,
   build 26300): Windows 11 25H2 installed in a VM with WHPX, `tpm.msc`
   shows TPM 2.0 ready for use. Windows ARM64 still to be tested on real
   hardware.
3. **Bridged on Windows** is created by YorVM itself (TAP adapter + network bridge);
   the command for that (`netsh bridge`) exists since Windows 11 22H2. Windows only
   supports bridging a Wi-Fi card if the driver allows it; the app warns about this
   in the list of network cards. On Windows there is no MAC translation like
   `yorvm-wifibridge` on Linux. *Measured on 11 November
   2026:* with the Realtek RZ616 (Wi-Fi 6E) bridging works: the VM got its own
   address from the router (docs/TESTLIST-PHASE2.md point 4). With other Wi-Fi drivers
   still to be tested; our own solution is only needed if it fails often.
4. **Bridged on Windows ARM64:** to be confirmed whether the bundled TAP driver
   contains ARM64. *Plan:* otherwise use the ARM64 driver from the OpenVPN package for ARM64.
5. **Bridged over Wi-Fi on Linux:** a Wi-Fi card only lets its own MAC address through,
   so an ordinary Linux bridge does not work. YorVM therefore uses MAC translation
   (`yorvm-wifibridge`, like VMware on Linux): every VM gets its own address from your
   router. Tested with a simulated Wi-Fi access point that only lets through the MAC of the
   Wi-Fi card (`scripts/test-wifibridge-app.sh`).
   Limits, as with VMware: IPv4 only, and the computer itself cannot reach the VM directly
   over that network (other devices can; for the computer itself use NAT or YorNet).
6. **USB on Windows ARM64:** UsbDk does not exist for ARM64. There **usbipd-win**
   (signed, also ARM64, quietly installed alongside) lends the device via USB/IP, and YorVM
   translates that itself to usbredir for QEMU (`core/src/usbip.rs`). No driver swap;
   Windows gets the device back as soon as you untick it or the VM stops. Per type of device
   Windows asks for permission once (an AutoBind rule of usbipd-win). Tested with QEMU and
   simulated devices: a keyboard (interrupt) and a bootable USB stick (bulk, high speed).
   On x64 this is the fallback if UsbDk is missing.
7. **USB on macOS:** ordinary USB devices go via `usb-host`. Storage (USB sticks,
   external disks) is held by macOS itself; YorVM then detaches such a stick in macOS
   (once with your password) and gives it to the VM as a disk; when it is taken back, macOS
   attaches it again. The QEMU side is tested with a real disk; to be confirmed on a Mac
   itself. Keyboards and mice that macOS uses stay with macOS (which is also safer).
8. **Secure Boot on Windows x64 with WHPX:** Secure Boot in OVMF requires SMM,
   and WHPX does not support SMM (QEMU then refuses to start). To still run at full
   speed, YorVM starts an x64 VM on WHPX with plain UEFI without Secure Boot;
   the Windows 11 installation succeeds via the answer file that skips the check.
   TPM 2.0 stays active. Real Secure Boot requires
   our own OVMF build with Secure Boot without SMM (possibly later).

### Differences in the guest (not in YorVM)

- **Windows 11 ARM as a VM:** there is no SPICE agent for ARM64, so no shared
  clipboard and no automatic resolution inside such a VM (on every host).
