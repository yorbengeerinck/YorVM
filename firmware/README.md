# UEFI firmware with Secure Boot (Microsoft keys)

So that Windows 11 gets the same Secure Boot on **every** host. On Linux this
firmware is in the `ovmf` package; the QEMU builds for Windows and macOS only
ship firmware with an empty key store (Secure Boot without keys checks nothing).

| File | Contents |
|---|---|
| `x86_64/OVMF_CODE_4M.secboot.fd` | EDK2/OVMF with Secure Boot and SMM |
| `x86_64/OVMF_VARS_4M.ms.fd` | NVRAM template with the Microsoft keys (PK/KEK/db) enrolled |

Source: Ubuntu 24.04 (noble), package `ovmf` version 2024.02-2ubuntu0.10, installed via apt
(signed package). Check: `firmware/x86_64/SHA256SUMS`.

License: EDK2 is BSD-2-Clause-Patent. Source code:
https://github.com/tianocore/edk2 and `apt source edk2` (Ubuntu).
