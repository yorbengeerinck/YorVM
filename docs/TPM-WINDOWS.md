# TPM 2.0 on Windows hosts

Windows 11 requires a TPM 2.0. On Linux and macOS **swtpm** provides one; for
Windows swtpm does not exist, and the ordinary Windows builds of QEMU have
no TPM at all. YorVM fills that gap itself.

## How it works

```
 VM (Windows 11)
   │  TPM registers (tpm-tis / tpm-crb / tpm-tis-device on ARM)
 QEMU  ── control channel (TCP, 127.0.0.1) ──▶  yorvm-tpm
       ── command channel (TCP, data-addr) ──▶    └─ libtpms (TPM 2.0)
                                                   └─ state: <vm>/tpm/tpm2-*.bin
```

1. **QEMU patch** (`patches/qemu/0001-tpm-emulator-data-addr.patch`).
   `-tpmdev emulator` gets the option `data-addr=host:port`: QEMU then connects
   itself to the command channel, instead of passing a file descriptor over a
   Unix socket (which Windows does not know). Without `data-addr` nothing
   changes. The patch also turns TPM on in the Windows build.
   Applies to QEMU 11.1.3 (the version in MSYS2) and to the development version.

2. **yorvm-tpm** (`tpm/`). A small software TPM in Rust on **libtpms**
   (the same TPM core as swtpm). It speaks the control protocol of swtpm
   (`tpm_ioctl.h`): start, stop, locality, TPM-established, buffer size,
   cancel, and the state blobs (needed for snapshots with memory).
   It only listens on 127.0.0.1, accepts exactly one connection per channel
   and stops together with QEMU. The TPM state is kept in the folder of the VM.

3. **libtpms for Windows** (`patches/libtpms/0001-mingw.patch`). Small
   changes so that libtpms 0.10.2 builds with MinGW (x64 and ARM64).

4. **TCG on Windows x64** (`patches/qemu/0002-win64-tcg-longjmp.patch`). No
   TPM patch, but needed in the same build: on Windows 11 build 26300 every QEMU
   (also the official MSYS2 package) crashes with 0xC0000409 in
   `ucrtbase!longjmp` as soon as TCG runs. The patch gives x64 its own
   setjmp/longjmp without stack unwinding, as QEMU already does on ARM.

5. **TPM with WHPX** (`patches/qemu/0003-whpx-unaligned-unmap.patch`). With WHPX
   QEMU stopped with "WHPX: failed to unmap GPA range" as soon as a TPM was in
   the VM: the PPI memory of the TPM is smaller than a page, and WHPX
   tried to unmap it while it was never mapped. Without this
   patch every VM with a TPM (so every Windows 11 VM) falls back to the slow TCG.

YorVM chooses automatically: on Windows yorvm-tpm (if the bundled QEMU knows TPM),
elsewhere swtpm with yorvm-tpm as fallback. `YORVM_TPM=yorvm` forces
yorvm-tpm, for tests.

## Tested

| What | How | Result |
|---|---|---|
| yorvm-tpm + ordinary QEMU + UEFI (x86 and ARM) | Linux, Unix socket + SET_DATAFD | TPM2_Startup, about 25 PCR measurements, state kept |
| Patched QEMU + yorvm-tpm over TCP (the Windows path) + UEFI | Linux, QEMU 11.1.50 with patch | same |
| Save and restore a snapshot with memory | QMP `snapshot-save` / `snapshot-load` | state blobs back and forth, no errors |
| VM start via the start code of YorVM | `cargo test -p yorvm-tpm` | TPM active, state in the VM folder, stops with QEMU |
| libtpms 0.10.2 for Windows | cross-compilation (MinGW, OpenSSL 3.5.4) + Wine | MainInit, Startup, GetRandom, PCR_Read |
| Patches apply | `git apply` on QEMU v11.1.3 (SHA256 checked) and libtpms v0.10.2 | yes, all four QEMU patches and the libtpms patch, 10 Dec. 2026 |
| yorvm-tpm tests on Windows | libtpms built in MSYS2 UCRT64, `cargo test -p yorvm-tpm --target x86_64-pc-windows-gnu` | launch 1/1, qemu 3/3 passed, 10 Dec. 2026 |

Still to be confirmed on a real Windows PC (x64 and ARM): the MSYS2 build itself and
a Windows 11 installation with TPM. Use the **Self-test** in the app for that
(see [TESTPLAN.md](TESTPLAN.md)).

## Building

In an MSYS2 shell (UCRT64 for x64, CLANGARM64 for ARM64):

```bash
bash scripts/build-qemu-windows-tpm.sh
```

That builds libtpms, QEMU (with the official MSYS2 recipe plus the patch) and
yorvm-tpm, and installs them in the MSYS2 environment. Takes 30 to 60 minutes.

The bundle scripts do this themselves if `YORVM_QEMU_TPM=1` is set:

- `scripts/bundle-qemu-windows.ps1` (x64): builds via MSYS2 UCRT64 and takes
  QEMU + yorvm-tpm + the necessary DLLs from that, instead of the build from
  qemu.weilnetz.de.
- `scripts/bundle-qemu-windows-arm.sh` (ARM64): builds first and then copies
  as always, now with `yorvm-tpm.exe` included.

Without `YORVM_QEMU_TPM=1` everything stays as it was (no TPM on Windows,
Windows 11 installs via the workaround).

### In the workflows

`.github/workflows/release.yml` sets `YORVM_QEMU_TPM: "1"` on the Windows x64 bundle step, so
the x64 release includes TPM. `build.yml` (every push) does not set it, because that would
make every build about an hour longer. The TPM build for x64 has not yet run in CI; that
happens with the next `v*` tag.

**Windows ARM64 without TPM (for now).** The ARM bundle step does not set `YORVM_QEMU_TPM`.
Reason: the meson check `mingw setjmp and longjmp` fails for `windows-arm64` in the CLANGARM64
environment of CI. The mingw CRT there (`libmingwex.a`) contains `__mingw_longjmp` but not
`__mingw_setjmp`, while patch 0002 assumes mingw provides both for ARM. Fixing this needs its
own setjmp/longjmp for ARM64 in patch 0002 and a change to the meson check. Not yet done, and
it cannot be tested on the development PC (the CLANGARM64 binaries do not run on x64).

**To test specifically:**
- Windows ARM64 TPM: after the ARM64 setjmp/longjmp is written, build with `YORVM_QEMU_TPM=1` on
  a Snapdragon PC and check that `tpm.msc` shows TPM 2.0 ready.
- The x64 TPM build in the release workflow (first run on the next `v*` tag).

## Licenses

- QEMU: GPL-2.0. Because it is a modified QEMU, the patches travel with the
  installer (`qemu\patches\`) and that is stated in `QEMU-LICENSE-INFO.txt`.
- libtpms: BSD-3-Clause (statically in yorvm-tpm.exe).
- OpenSSL (libcrypto, as DLL): Apache-2.0.

## Security

- Local ports only (127.0.0.1); yorvm-tpm refuses other addresses.
- One connection per channel; after that the listening port closes.
- The TPM state is (as with swtpm) not encrypted with the VM password.
  With an encrypted VM the disk is encrypted, but the BitLocker keys of the VM
  are in that TPM state. *Plan:* encrypt the TPM state with the same key as the disk.
