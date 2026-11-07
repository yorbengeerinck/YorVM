# UEFI-firmware met Secure Boot (Microsoft-sleutels)

Zodat Windows 11 op **elke** host dezelfde Secure Boot krijgt. Op Linux zit
deze firmware in het pakket `ovmf`; de QEMU-builds voor Windows en macOS
leveren alleen firmware met een lege sleutelopslag (Secure Boot zonder
sleutels controleert niets).

| Bestand | Inhoud |
|---|---|
| `x86_64/OVMF_CODE_4M.secboot.fd` | EDK2/OVMF met Secure Boot en SMM |
| `x86_64/OVMF_VARS_4M.ms.fd` | NVRAM-sjabloon met de Microsoft-sleutels (PK/KEK/db) ingeschreven |

Bron: Ubuntu 24.04 (noble), pakket `ovmf` versie 2024.02-2ubuntu0.10, geïnstalleerd via apt
(ondertekend pakket). Controle: `firmware/x86_64/SHA256SUMS`.

Licentie: EDK2 is BSD-2-Clause-Patent. Broncode:
https://github.com/tianocore/edk2 en `apt source edk2` (Ubuntu).
