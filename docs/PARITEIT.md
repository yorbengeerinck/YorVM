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
| Windows 11: UEFI + Secure Boot met Microsoft-sleutels | ✅ meegeleverd | ✅ meegeleverd | ✅ meegeleverd | ✅ meegeleverd | ✅ ovmf | ✅ ovmf |
| Virtuele TPM 2.0 | ⚠️ [2] | ⚠️ [2] | ✅ | ✅ | ✅ | ✅ |
| YorNet (eigen netwerken) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Bridged netwerk | ✅ [3] | 🔍 [4] | ✅ | ✅ | ✅ kabel + wifi [5] | ✅ kabel + wifi [5] |
| USB-doorgifte | ✅ UsbDk | ❌ [6] | 🔍 [7] | 🔍 [7] | ✅ | ✅ |
| Gedeelde mappen (automatisch gekoppeld) | ✅ WebDAV | ✅ WebDAV | ✅ 9p + WebDAV | ✅ 9p + WebDAV | ✅ 9p + WebDAV | ✅ 9p + WebDAV |
| Geluid | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Versleuteling, snapshots (boom), klonen | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Import/export, schijfcontrole, CLI | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Automatische installatie (Windows, Ubuntu, Debian) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Drivers in Windows-VM's vanzelf | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Systeem automatisch klaarzetten | ✅ installer | ✅ installer | ✅ bij gebruik | ✅ bij gebruik | ✅ pakket + "Nu regelen" | ✅ pakket + "Nu regelen" |
| Ondertekende updates | ✅ | ✅ | ✅ | ✅ | ✅ (.deb, .rpm, AppImage) | ✅ |

### Noten en plannen

1. **Windows ARM64: WHPX en SDL** hangen af van de QEMU-build van MSYS2. Het
   bundelscript drukt de beschikbare accelerators af en waarschuwt als WHPX
   ontbreekt. *Plan:* bij de volgende ARM-build in Actions de uitvoer van
   "Accelerators in deze build" nakijken; ontbreekt WHPX, dan QEMU zelf bouwen
   met `--enable-whpx`.
2. **TPM op Windows-hosts:** QEMU ondersteunt zijn TPM-emulator niet op Windows
   (hij heeft Unix-sockets met doorgegeven bestandsdescriptors nodig). Windows 11
   installeert wel (YorVM slaat de TPM-controle automatisch over), maar
   BitLocker met TPM en Windows Hello met TPM werken in de VM niet. *Plan:* een
   eigen TPM-backend; dat vraagt een uitbreiding van QEMU zelf.
3. **Bridged op Windows** maakt YorVM zelf (TAP-adapter + netwerkbrug); de
   opdracht daarvoor (`netsh bridge`) bestaat sinds Windows 11 22H2.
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
6. **USB op Windows ARM64:** UsbDk bestaat (nog) niet voor ARM64. *Plan:* daar
   automatisch de WinUSB-driver wisselen bij aanvinken (libwdi, ondersteunt ARM64)
   en de originele driver terugzetten bij uitvinken.
7. **USB op macOS:** gewone USB-apparaten gaan via `usb-host`. Opslag
   (USB-sticks, externe schijven) houdt macOS zelf vast; YorVM koppelt zo'n
   stick dan los in macOS (één keer je wachtwoord) en geeft hem als schijf aan
   de VM; bij terugnemen koppelt macOS hem weer. De QEMU-kant is getest met een
   echte schijf; op een Mac zelf nog te bevestigen. Toetsenborden en muizen die
   macOS gebruikt, blijven bij macOS (dat is ook veiliger).

### Verschillen in de guest (niet in YorVM)

- **Windows 11 ARM als VM:** er bestaat geen SPICE-agent voor ARM64, dus geen
  gedeeld klembord en geen automatische resolutie ín zo'n VM (op elke host).
