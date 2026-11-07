# TPM 2.0 op Windows-hosts

Windows 11 wil een TPM 2.0. Op Linux en macOS levert **swtpm** die; voor
Windows bestaat swtpm niet, en de gewone Windows-builds van QEMU hebben
helemaal geen TPM. YorVM vult dat zelf in.

## Hoe het werkt

```
 VM (Windows 11)
   │  TPM-registers (tpm-tis / tpm-crb / tpm-tis-device op ARM)
 QEMU  ── controlekanaal (TCP, 127.0.0.1) ──▶  yorvm-tpm
       ── commandokanaal (TCP, data-addr) ──▶    └─ libtpms (TPM 2.0)
                                                   └─ staat: <vm>/tpm/tpm2-*.bin
```

1. **QEMU-patch** (`patches/qemu/0001-tpm-emulator-data-addr.patch`).
   `-tpmdev emulator` krijgt de optie `data-addr=host:poort`: QEMU verbindt dan
   zelf met het commandokanaal, in plaats van een bestandsdescriptor door te
   geven over een Unix-socket (dat kent Windows niet). Zonder `data-addr`
   verandert er niets. De patch zet ook TPM aan in de Windows-build.
   Past op QEMU 11.1.3 (de versie van MSYS2) en op de ontwikkelversie.

2. **yorvm-tpm** (`tpm/`). Een kleine software-TPM in Rust op **libtpms**
   (dezelfde TPM-kern als swtpm). Spreekt het controleprotocol van swtpm
   (`tpm_ioctl.h`): starten, stoppen, locality, TPM-established, buffergrootte,
   annuleren, en de state blobs (nodig voor snapshots met geheugen).
   Luistert alleen op 127.0.0.1, neemt per kanaal precies één verbinding aan
   en stopt samen met QEMU. De TPM-staat staat in de map van de VM.

3. **libtpms voor Windows** (`patches/libtpms/0001-mingw.patch`). Kleine
   aanpassingen zodat libtpms 0.10.2 met MinGW bouwt (x64 en ARM64).

4. **TCG op Windows x64** (`patches/qemu/0002-win64-tcg-longjmp.patch`). Geen
   TPM-patch, maar nodig in dezelfde build: op Windows 11 build 26300 crasht
   elke QEMU (ook het officiële MSYS2-pakket) met 0xC0000409 in
   `ucrtbase!longjmp` zodra TCG draait. De patch geeft x64 een eigen
   setjmp/longjmp zonder stack-afwikkeling, zoals QEMU op ARM al doet.

5. **TPM met WHPX** (`patches/qemu/0003-whpx-unaligned-unmap.patch`). Met
   WHPX stopte QEMU met "WHPX: failed to unmap GPA range" zodra er een TPM in
   de VM zat: het PPI-geheugen van de TPM is kleiner dan een pagina, en WHPX
   probeerde het te ontkoppelen terwijl het nooit gekoppeld was. Zonder deze
   patch valt elke VM met TPM (dus elke Windows 11-VM) terug op het trage TCG.

YorVM kiest vanzelf: op Windows yorvm-tpm (als de meegeleverde QEMU TPM
kent), elders swtpm met yorvm-tpm als terugval. `YORVM_TPM=yorvm` dwingt
yorvm-tpm af, voor tests.

## Getest

| Wat | Hoe | Resultaat |
|---|---|---|
| yorvm-tpm + gewone QEMU + UEFI (x86 en ARM) | Linux, Unix-socket + SET_DATAFD | TPM2_Startup, ~25 PCR-metingen, staat bewaard |
| Gepatchte QEMU + yorvm-tpm over TCP (de Windows-weg) + UEFI | Linux, QEMU 11.1.50 met patch | idem |
| Snapshot met geheugen opslaan en terugzetten | QMP `snapshot-save` / `snapshot-load` | state blobs heen en terug, geen fouten |
| VM-start via de startcode van YorVM | `cargo test -p yorvm-tpm` | TPM actief, staat in de VM-map, stopt met QEMU |
| libtpms 0.10.2 voor Windows | kruiscompilatie (MinGW, OpenSSL 3.5.4) + Wine | MainInit, Startup, GetRandom, PCR_Read |
| Patches passen | `git apply --check` op QEMU v11.1.3 en libtpms v0.10.2 | ja |

Nog te bevestigen op een echte Windows-pc (x64 en ARM): de MSYS2-build zelf en
een Windows 11-installatie met TPM. Gebruik daarvoor de **Zelftest** in de app
(zie [TESTPLAN.md](TESTPLAN.md)).

## Bouwen

In een MSYS2-shell (UCRT64 voor x64, CLANGARM64 voor ARM64):

```bash
bash scripts/build-qemu-windows-tpm.sh
```

Dat bouwt libtpms, QEMU (met het officiële MSYS2-recept plus de patch) en
yorvm-tpm, en installeert ze in de MSYS2-omgeving. Duurt 30 tot 60 minuten.

De bundelscripts doen dit zelf als `YORVM_QEMU_TPM=1` gezet is:

- `scripts/bundle-qemu-windows.ps1` (x64): bouwt via MSYS2 UCRT64 en neemt
  QEMU + yorvm-tpm + de nodige DLL's daaruit, in plaats van de build van
  qemu.weilnetz.de.
- `scripts/bundle-qemu-windows-arm.sh` (ARM64): bouwt eerst en kopieert
  daarna zoals altijd, nu met `yorvm-tpm.exe` erbij.

Zonder `YORVM_QEMU_TPM=1` blijft alles zoals het was (geen TPM op Windows,
Windows 11 installeert via de omweg).

### Nog te doen in de workflows (niet aangepast zonder jouw akkoord)

In `.github/workflows/release.yml` volstaat op de twee Windows-stappen één
regel `env`:

```yaml
      - name: QEMU meebundelen (Windows x64)
        if: matrix.os == 'windows-latest'
        env:
          YORVM_QEMU_TPM: "1"
        run: ./scripts/bundle-qemu-windows.ps1

      - name: QEMU meebundelen (Windows ARM)
        if: matrix.os == 'windows-11-arm'
        shell: msys2 {0}
        env:
          YORVM_QEMU_TPM: "1"
        run: bash scripts/bundle-qemu-windows-arm.sh
```

In `build.yml` (elke push) liever niet: dat maakt elke build een uur langer.

## Licenties

- QEMU: GPL-2.0. Omdat het een aangepaste QEMU is, gaan de patches mee in de
  installer (`qemu\patches\`) en staat dat in `QEMU-LICENSE-INFO.txt`.
- libtpms: BSD-3-Clause (statisch in yorvm-tpm.exe).
- OpenSSL (libcrypto, als DLL): Apache-2.0.

## Veiligheid

- Alleen lokale poorten (127.0.0.1); andere adressen weigert yorvm-tpm.
- Per kanaal één verbinding; daarna sluit de luisterpoort.
- De TPM-staat is (net als bij swtpm) niet versleuteld met het VM-wachtwoord.
  Bij een versleutelde VM staat de schijf wel versleuteld; de TPM-sleutels van
  BitLocker in de VM zitten in die TPM-staat. *Plan:* de TPM-staat met dezelfde
  sleutel versleutelen als de schijf.
