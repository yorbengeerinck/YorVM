# Pariteit: elk OS en elke architectuur kan alles

## De regel

**Elke functie van YorVM werkt op elke host: Windows, macOS en Linux, zowel op
x86_64 (Intel/AMD) als op ARM64 (Snapdragon, Apple Silicon, ARM-servers).**

Voor elke nieuwe functie of wijziging geldt:

1. Bouw en test ze voor alle zes combinaties in de tabel hieronder.
2. Werkt iets op één combinatie anders (andere techniek onder de motorkap), dan
   is dat prima, zolang de gebruiker hetzelfde resultaat krijgt en niets apart
   hoeft te installeren of in te stellen.
3. Kan iets op een combinatie echt niet (een beperking van het OS, de hardware of
   QEMU zelf), dan staat het in de tabel met de reden en een plan, en toont de
   app het eerlijk aan de gebruiker.
4. Werk deze tabel bij in dezelfde commit als de functie.

Eén ding is natuurkunde en geen ontbrekende functie: een VM van een **andere**
architectuur dan de computer (b.v. x86-Windows op een ARM-Mac) wordt
geëmuleerd en is daardoor trager. Dat geldt op elk platform op dezelfde manier.

## Stand van zaken

✅ werkt · ⚠️ werkt, met een beperking (zie noot) · ❌ ontbreekt (zie plan) · 🔍 gebouwd, op echte hardware nog te bevestigen

| Functie | Windows x64 | Windows ARM64 | macOS Apple Silicon | macOS Intel | Linux x64 | Linux ARM64 |
|---|---|---|---|---|---|---|
| Native versnelling | ✅ WHPX | 🔍 WHPX (QEMU 11) [1] | ✅ HVF | ✅ HVF | ✅ KVM | ✅ KVM |
| Andere architecturen emuleren | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| QEMU meegeleverd / automatisch | ✅ | ✅ | ✅ | ✅ | ✅ pakket + "Nu regelen" | ✅ pakket + "Nu regelen" |
| Scherm in de app, klembord, automatische resolutie | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Apart venster | ✅ SDL | 🔍 SDL [1] | ✅ Cocoa | ✅ Cocoa | ✅ GTK | ✅ GTK |
| Windows 11: UEFI + Secure Boot met Microsoft-sleutels | ⚠️ meegeleverd [8] | ✅ meegeleverd | ✅ meegeleverd | ✅ meegeleverd | ✅ ovmf | ✅ ovmf |
| Virtuele TPM 2.0 | ✅ yorvm-tpm [2] | 🔍 yorvm-tpm [2] | ✅ swtpm | ✅ swtpm | ✅ swtpm | ✅ swtpm |
| YorNet (eigen netwerken) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Bridged netwerk | ✅ [3] | 🔍 [4] | ✅ | ✅ | ✅ kabel + wifi [5] | ✅ kabel + wifi [5] |
| USB-doorgifte | ✅ UsbDk | 🔍 usbipd-win [6] | 🔍 [7] | 🔍 [7] | ✅ | ✅ |
| Gedeelde mappen (automatisch gekoppeld) | ✅ WebDAV | ✅ WebDAV | ✅ 9p + WebDAV | ✅ 9p + WebDAV | ✅ 9p + WebDAV | ✅ 9p + WebDAV |
| Geluid | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Versleuteling, snapshots (boom), klonen | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Import/export, schijfcontrole, CLI | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Automatische installatie (Windows, Ubuntu, Debian) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Drivers in Windows-VM's vanzelf | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Systeem automatisch klaarzetten | ✅ installer | ✅ installer | ✅ bij gebruik | ✅ bij gebruik | ✅ pakket + "Nu regelen" | ✅ pakket + "Nu regelen" |
| Ondertekende updates | ✅ | ✅ | ✅ | ✅ | ✅ (.deb, .rpm, AppImage) | ✅ |
| Zelftest (knop in de app, rapport op het bureaublad) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |

### Noten en plannen

1. **Windows ARM64: WHPX en SDL** hangen af van de QEMU-build van MSYS2. Het
   bundelscript drukt de beschikbare accelerators af en waarschuwt als WHPX
   ontbreekt. *Plan:* bij de volgende ARM-build in Actions de uitvoer van
   "Accelerators in deze build" nakijken; ontbreekt WHPX, dan QEMU zelf bouwen
   met `--enable-whpx`.
2. **TPM op Windows-hosts:** gewone Windows-builds van QEMU hebben geen TPM
   (de emulator-backend geeft zijn commandokanaal door als bestandsdescriptor
   over een Unix-socket). YorVM lost dat op met drie stukken, zie
   [TPM-WINDOWS.md](TPM-WINDOWS.md):
   - een kleine QEMU-patch (`patches/qemu/`): optie `data-addr`, het
     commandokanaal gaat dan over een gewone socket;
   - **yorvm-tpm** (`tpm/`): eigen software-TPM 2.0 op libtpms (dezelfde kern
     als swtpm), met het controleprotocol van swtpm, ook voor snapshots;
   - libtpms voor MinGW (`patches/libtpms/`).
   Getest op Linux met exact de Windows-weg (gepatchte QEMU, TCP) en UEFI
   (x86 en ARM): TPM2_Startup, PCR-metingen, snapshot opslaan en terugzetten.
   libtpms voor Windows is gekruiscompileerd en onder Wine getest. Op echte
   Windows-hardware nog te bevestigen. Zolang de release-build zonder
   `YORVM_QEMU_TPM=1` gebouwd wordt, installeert Windows 11 via de omweg
   (TPM-controle overgeslagen) en meldt de zelftest dat.
   **Getest op 8 november 2026** op Windows 11 x64 (AMD Ryzen 7 7840HS,
   build 26300): Windows 11 25H2 geïnstalleerd in een VM met WHPX, `tpm.msc`
   toont TPM 2.0 klaar voor gebruik. Windows ARM64 nog te testen op echte
   hardware.
3. **Bridged op Windows** maakt YorVM zelf (TAP-adapter + netwerkbrug); de
   opdracht daarvoor (`netsh bridge`) bestaat sinds Windows 11 22H2. Een
   wifi-kaart overbruggen ondersteunt Windows alleen als de driver dat toelaat;
   de app waarschuwt daarvoor in de lijst met netwerkkaarten. Op Windows is
   geen MAC-vertaling zoals `yorvm-wifibridge` op Linux. *Gemeten op 11 november
   2026:* met de Realtek RZ616 (Wi-Fi 6E) werkt overbruggen: de VM kreeg een eigen
   adres van de router (docs/TESTLIST-PHASE2.md punt 4). Met andere wifi-drivers
   nog te testen; een eigen oplossing is pas nodig als dat vaak mislukt.
4. **Bridged op Windows ARM64:** te bevestigen of de meegeleverde TAP-driver
   ARM64 bevat. *Plan:* anders de ARM64-driver uit het OpenVPN-pakket voor ARM64.
5. **Bridged via wifi onder Linux:** een wifi-kaart laat alleen haar eigen
   MAC-adres door, dus een gewone Linux-brug werkt niet. YorVM gebruikt daarom
   MAC-vertaling (`yorvm-wifibridge`, zoals VMware op Linux): elke VM krijgt een
   eigen adres van je router. Getest met een nagebootst wifi-toegangspunt dat
   alleen het MAC van de wifi-kaart doorlaat (`scripts/test-wifibridge-app.sh`).
   Beperkingen, zoals bij VMware: alleen IPv4, en de computer zelf bereikt de VM
   niet rechtstreeks via dat netwerk (andere toestellen wel; voor de computer
   zelf: NAT of YorNet).
6. **USB op Windows ARM64:** UsbDk bestaat niet voor ARM64. Daar leent
   **usbipd-win** (ondertekend, ook ARM64, stil meegeïnstalleerd) het apparaat
   uit via USB/IP, en vertaalt YorVM dat zelf naar usbredir voor QEMU
   (`core/src/usbip.rs`). Geen driverwissel; Windows krijgt het apparaat terug
   zodra je het uitvinkt of de VM stopt. Per soort apparaat vraagt Windows één
   keer toestemming (een AutoBind-regel van usbipd-win). Getest met QEMU en
   nagebootste apparaten: een toetsenbord (interrupt) en een opstartbare
   USB-stick (bulk, high speed). Op x64 is dit de terugval als UsbDk ontbreekt.
7. **USB op macOS:** gewone USB-apparaten gaan via `usb-host`. Opslag
   (USB-sticks, externe schijven) houdt macOS zelf vast; YorVM koppelt zo'n
   stick dan los in macOS (één keer je wachtwoord) en geeft hem als schijf aan
   de VM; bij terugnemen koppelt macOS hem weer. De QEMU-kant is getest met een
   echte schijf; op een Mac zelf nog te bevestigen. Toetsenborden en muizen die
   macOS gebruikt, blijven bij macOS (dat is ook veiliger).
8. **Secure Boot op Windows x64 met WHPX:** Secure Boot in OVMF vereist SMM,
   en WHPX ondersteunt geen SMM (QEMU weigert dan te starten). Om toch op volle
   snelheid te draaien, start YorVM een x64-VM op WHPX met gewone UEFI zonder
   Secure Boot; de Windows 11-installatie slaagt via het antwoordbestand dat de
   controle overslaat. TPM 2.0 blijft gewoon actief. Echte Secure Boot vraagt
   een eigen OVMF-build met Secure Boot zonder SMM (mogelijk later).

### Verschillen in de guest (niet in YorVM)

- **Windows 11 ARM als VM:** er bestaat geen SPICE-agent voor ARM64, dus geen
  gedeeld klembord en geen automatische resolutie ín zo'n VM (op elke host).
