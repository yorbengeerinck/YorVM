# Testlijst voor alle golven

Een lijst om alles in één ronde te testen. Commando's zijn voor PowerShell op
de laptop, tenzij er "in de VM" staat. Noteer per punt: gelukt of niet, en bij
een fout de melding of een schermafdruk. Gelukt wordt ✅ in FEATURES.md (met
datum), mislukt komt in docs/FOUTEN.md.

## Testscripts (worden bij elke nieuwe functie bijgewerkt)

| Waar | Script | Wat het controleert |
|---|---|---|
| Op je pc | `powershell -ExecutionPolicy Bypass -File scripts\test-alles.ps1` | automatische tests, meegeleverde QEMU met de patches (TPM, refresh=N), REST-API (ook weigeren zonder token), toegang op afstand (TLS, vingerafdruk, token), schermen van draaiende VM's. Rapport: `diagnose\test-alles.txt` |
| In een Windows-VM | `Controleer YorVM.cmd` op het YorVM-station | drivers (GPU, serieel, netwerk, balloon), klembord, taken, timer, seamless-agent (en of die bijgewerkt is), logboek, gedeelde mappen, resolutie. Rapport: `YorVM-controle.txt` op het bureaublad |
| In een Linux-VM | `sh /media/$USER/YORVMTOOLS/yorvm-check.sh` (station: zie docs/LINUX-GUEST.md) | virtio-gpu, klembord, seamless (poort, agent, X11, x11-utils), schermen, gedeelde mappen, guest-agent |

Afspraak: elke nieuwe functie krijgt een controle in het passende script en een
regel in deze lijst. Een FOUT in een script is een open taak.

## Voortgang (bijgehouden tijdens het testen)

✅ gelukt · 🔶 deels · ⬜ open · ⏸ uitgesteld (kan nu niet) · ➖ kan niet op deze pc

| Test | Stand | Datum en opmerking |
|---|---|---|
| Golf 2 (drivers, geluid, USB, bridged, gedeelde mappen, installeren met draaiende VM) | ✅ | 11 nov. |
| A. test-alles.ps1 | ✅ | 19 nov.: 121 tests, 14 in orde, 0 fout, 1 overgeslagen (controle in de VM, met de hand) |
| A. Controle in de Windows-VM na nieuwe agent | ⬜ | "Seamless-agent bijgewerkt" nog te bevestigen |
| 1h klembord heen en terug | ✅ | 16 nov. |
| 1a, 1b, 1c, 1e, 1f, 1g, 1i | ⬜ | |
| 1d poort 2222 naar 22 | 🔶 | knop Terminal (SSH) zet de doorgifte zelf op en werkt (19 nov.); handmatige regel in Instellingen nog open |
| C. REST-API 2c tot 2f | ✅ | 19 nov.: starten, lijst, pauzeren, hervatten, snapshot maken, tonen en verwijderen (na fix F61), afsluiten (ok), nieuw token (oud token geeft fout, nieuw werkt) en uitzetten (verbinding geweigerd) |
| D. Importeren 4a, 4b, 4c, 4d | ✅ | 19 nov.: klein.vmdk, VMware .vmx (ETHHACKPROJ-KALIATTACK, met snapshotketen), nep.vmdk en slecht.qcow2 geweigerd. Melding en teststart-voorkeur werken (F63) |
| D. Importeren 4e (pfSense en Kali) | ✅ | 19 nov.: pfSense 2.8.1 start met Compatibele processor (F66), WAN 10.0.2.15 via DHCP en LAN 192.168.250.1. Kali start tot het bureaublad. Kali had nog het vaste IP 192.168.50.20 uit VMware, dus geen route (geen fout van YorVM; zet eth0 op DHCP of gebruik 10.0.2.15 met gateway 10.0.2.2) |
| Multitasken tijdens bezig-meldingen en snellere schijfomzetting (F64) | ⬜ | nieuwe build nodig |
| 3b vloeiend beeld | 🔶 | gemeten en bijgewerkt (zie docs/VLOEIEND-BEELD.md) |
| 3c meerdere schermen, stap 1 tot 6 | ✅ | 19 nov.: 2 schermen, 2x2, eigen venster. Bij 3 schermen blijft het vierde vak leeg (verbeterpunt, nog niet gebouwd) |
| 3c stap 7 uitbreiden, dupliceren, uit | ⬜ | wacht op Linux-VM met bureaublad |
| 3d vormgeving | ✅ | 19 nov.: thema, accent, zijbalk, compact, bewaren en venster werken. Klein venster: knoppen onder elkaar en smallere zijbalk (aangepast, nog te controleren op kleine schermen) |
| 4a Venster lostrekken en Seamless (Windows-VM) | ✅ | 16 nov. |
| 4b Linux-VM: station, installeren, controle | 🔶 | 19 nov.: station (sda1) zichtbaar, installeer-linux.sh gelukt, yorvm-check.sh 8 in orde 0 fout (via SSH, GNOME Wayland). Seamless in X11 (Xfce) nog open |
| 4c Toegang op afstand | ⏸ | 19 nov.: de scripttest (TLS, token) is OK; koppelen met de hand en "Nieuw certificaat" uitgesteld (kan nu niet getest worden) |
| 4d PCI-doorgifte | ➖ | vraagt Linux-host met IOMMU |
| 4e Automatische updates | ➖ | pas na een publieke release |
| 4f Terminal (SSH), stap 1 en 2 | ✅ | 19 nov. |
| 4f stap 3 en 4 (plakken, tweede keer zonder naam) | ⬜ | |
| 4g Sluiten met draaiende VM's, stap 1, 2, 4, 5, 7 en 8 | ✅ | 19 nov. (stap 1 en 5 eerder). Stap 3 en 6 horen bij de automatische Linux-installatie en wachten daarop |
| Debian automatisch installeren | ⬜ | |
| Slepen naar de uitwisselmap (Test 3 in TESTLIJST-GOLF3-nu.md) | ⬜ | |
| F58 en F59 (Linux-console, vergroten) | ⬜ | wachten op een nieuwe build |

### Uitgesteld of niet te testen (overzicht)

| Wat | Waarom | Wanneer |
|---|---|---|
| 4c Toegang op afstand, koppelen met de hand | kan nu niet getest worden | later, ook op dezelfde pc met host 127.0.0.1 |
| 4d PCI-doorgifte | vraagt een Linux-host met IOMMU | op een Linux-pc |
| 4e Automatische updates | vraagt een publieke release met latest.json (de release-workflow draait alleen met jouw akkoord) | na een release |
| ARM- en macOS-hosts, Windows op ARM | andere hardware nodig | op die hardware |
| 4g stap 3 en 6 | horen bij de automatische Linux-installatie | samen met testlijst I |

## 0. Voorbereiding

1. Geautomatiseerde tests van de kern (ongeveer 97 tests, ook TLS-tunnel,
   PCI-scan en seamless-lezer):
   ```
   cd C:\Users\yorbe\Desktop\YorVM
   cargo test -p yorvm-core
   ```
   Verwacht: `test result: ok`, 0 failed.
2. App bouwen en installeren:
   ```
   cd app
   npm run tauri build
   & ..\target\release\bundle\nsis\YorVM_0.1.0_x64-setup.exe
   ```
3. Nodig: een Windows 11-VM, een Linux-VM met X11 (b.v. Ubuntu, "Ubuntu op
   Xorg" kiezen bij het aanmelden) en voor deel 4c een tweede computer.

## 1. Golf 1 (basis)

| # | Test | Verwacht |
|---|---|---|
| 1a | VM hernoemen, instellingen wijzigen (cpu, geheugen) | blijft bewaard na herstart van YorVM |
| 1b | Klonen: volledig en gekoppeld | beide klonen starten |
| 1c | Exporteren naar OVA, opnieuw importeren | geïmporteerde VM start |
| 1d | Port forwarding 2222 naar 22 (Linux-VM met SSH) | `ssh -p 2222 gebruiker@127.0.0.1` werkt |
| 1e | Netwerk uit | VM heeft geen internet |
| 1f | Schijf controleren | "geen fouten" |
| 1g | Snapshot terugzetten | er komt eerst een vangnet-snapshot (auto-...) |
| 1h | Klembord heen en terug | tekst A pc naar VM, B VM naar pc, A opnieuw naar VM |
| 1i | Eigen QEMU-argument (Geavanceerd, b.v. `-device` `intel-hda`) | VM start |

## 2. Golf 2

Volg docs/TESTLIJST-GOLF2.md (drivers, scherm, YorNet, bridged, USB,
gedeelde mappen, geluid, versleuteling, snapshot-boom, automatische
installatie). Alleen de punten die daar nog niet afgevinkt zijn.

## 3. Golf 3

### 3a. Openstaande tests uit TESTLIJST-GOLF3-nu.md
REST-API 2c tot 2f en importeren 4a tot 4e.

### 3b. Vloeiend beeld
1. Meting aan (knop Meting), TestUFO in de VM, doel 30.
   Verwacht: bijna elke seconde 29 tot 31 fps.
2. Onbeperkt. Verwacht: rond 37 fps (plafond van Windows in de VM, zie
   docs/VLOEIEND-BEELD.md).

### 3c. Meerdere schermen (Linux-VM)
1. VM uit, Instellingen, "Scherm & geluid", Aantal schermen 2, Opslaan.
2. Starten. Verwacht: een tweede scherm onder het eerste; in Linux bij
   Instellingen, Beeldschermen, twee monitoren.
3. Bij scherm 2 "Eigen venster". Verwacht: apart venster, sleepbaar naar een
   andere monitor. Sluiten of "Terughalen": scherm komt terug in de app.
4. Windows-VM: de keuze staat vast op 1.
5. Met 2 schermen in de app staan ze naast elkaar en passen ze allebei in het venster, zonder scrollen.
6. Met 4 schermen: een vierkant van 2 x 2. Met 3 schermen: scherm 1 groot over de hele breedte bovenaan, de twee andere klein naast elkaar eronder (nog te bevestigen in de app). Een scherm in een eigen venster staat als een smalle regel onderaan. Een indeling met 1 groot en 2 kleine staat op de lijst (nog niet gebouwd).
7. Linux-VM met grafisch bureaublad en de YorVM-hulpprogramma's (installeer-linux.sh): kies per scherm Uitbreiden, Dupliceren of Uit in de balk boven het scherm. Verwacht: uitbreiden geeft een eigen bureaublad rechts van het vorige (sleep een venster ernaar), dupliceren toont hetzelfde als scherm 1, uit maakt het scherm zwart. De keuze blijft na herstarten.

### 3d. Vormgeving
Licht, donker en automatisch (Voorkeuren); ook de titelbalk volgt. YorVM gemaximaliseerd sluiten en opnieuw openen: blijft gemaximaliseerd. Geen lege strook bovenaan, de zijbalk staat volledig in beeld, en scrollen met het muiswiel boven de zijbalk of de titel verschuift het venster nooit. Verwacht: geen blauwe vlakken
behalve de gekozen accentkleur bij focus, hoekige knoppen, geen emoji.

## 4. Golf 4

### 4a. Venster lostrekken en Seamless (Windows-VM)
Status: ✅ getest op 16 nov. 2026 (laptop en Q24G2), na de fouten F52 tot F56.
Voorwaarde: "Controleer YorVM.cmd" in de VM is helemaal OK, ook "Resolutie volgt YorVM (dienst)" en "Seamless-agent bijgewerkt (menu's, dialogen)".

Venster lostrekken (een programma):
1. Open Kladblok in de VM. Klik "Venster lostrekken", kies Kladblok, klik Lostrekken. Verwacht: Kladblok als eigen venster met een eigen knop in je taakbalk, op je andere scherm of naast YorVM, nooit boven het VM-scherm in YorVM. Is er geen plek, dan gaat YorVM zelf naar de taakbalk.
2. Sleep aan de titelbalk naar een ander scherm. Typ erin, klik op een tabblad. Verwacht: werkt, het beeld verschuift niet.
3. Bestand > Openen, kies een bestand, klik Openen. Verwacht: menu en dialoogvenster verschijnen naast Kladblok, zijn klikbaar en verdwijnen na Openen.
4. Werk een minuut lang veel in het losse venster (menu's, tooltips, typen, ander programma in de VM openen). Verwacht: het venster blijft los (F56).
5. Klik intussen in het VM-scherm in YorVM (b.v. op Start). Verwacht: het startmenu opent en het beeld loopt door, de klok in de VM loopt mee (F54).
6. Laat het venster stilstaan boven het VM-scherm in YorVM. Verwacht: het blijft los.
7. Sleep het venster naar het VM-scherm in YorVM en laat los. Verwacht: na ongeveer een derde seconde terug in de VM.
8. Opnieuw lostrekken, dan "Venster lostrekken" > "Alles terugsturen". Verwacht: muis en beeld in YorVM werken meteen.
9. Maximaliseren: vult het VM-scherm. Kruisje: Kladblok sluit in de VM en het losse venster verdwijnt.

Seamless (hele VM):
10. Klik "Seamless", eerst met YorVM op het laptopscherm en daarna op het externe scherm. Verwacht: YorVM gaat opzij, het bureaublad van de VM is weg, de VM-vensters en de taakbalk van de VM staan tussen je eigen vensters; de taakbalk van de VM staat net boven die van jou, op het scherm waar YorVM stond (F53).
11. Klik tussen de VM-vensters op je eigen bureaublad of programma's. Verwacht: dat werkt gewoon.
12. Werk een minuut lang: programma's starten, vensters slepen, menu's en Bestand > Openen. Verwacht: alles zichtbaar en klikbaar, de muis valt er niet uit (F55).
13. Open YorVM via de taakbalk en klik "Seamless uit". Verwacht: alles terug in het scherm van YorVM, muis en toetsenbord werken daar meteen.

### 4b. Linux-VM: YorVM-station, schermindeling en Seamless (X11)
Uitleg en probleemoplossing: docs/LINUX-GUEST.md.
Voorwaarde: YorVM gebouwd na F57 (station bij elke VM) en de VM opnieuw gestart.
1. In de VM: `lsblk`. Verwacht: een extra schijf `sda` van ongeveer 504 MB met partitie `sda1` (het YorVM-station), naast de schijf `vda`.
2. `ls /media/$USER/YORVMTOOLS/`. Verwacht: installeer-linux.sh, yorvm-check.sh, yorvm-seamless.sh, LEESMIJ.txt. Staat het station niet onder /media: `sudo mount -o ro /dev/sda1 /mnt` en kijk in /mnt.
3. `sudo apt install x11-utils x11-xserver-utils`, dan `sudo sh <station>/installeer-linux.sh`. Seamless vraagt een X11-sessie; Ubuntu 25.10 en nieuwer (ook 26.04) hebben geen "Ubuntu on Xorg" meer. Installeer dan `sudo apt install xfce4`, herstart en kies op het inlogscherm via het tandwiel "Xfce Session".
4. `sh <station>/yorvm-check.sh`. Verwacht: geen FOUT-regels (virtio-gpu, klembord, seamless-poort en agent, x11-utils).
5. Schermindeling (3c stap 7): Uitbreiden, Dupliceren en Uit per scherm.
6. Zelfde stappen als 4a vanaf stap 1 (Venster lostrekken en Seamless).
7. Wayland-sessie: Seamless en Venster lostrekken melden eerlijk dat ze hier niet werken; de schermindeling werkt wel.

### 4c. Toegang op afstand
1. Computer A (met de VM's): Voorkeuren, REST-API aan, daarna "Toegang op
   afstand aan". Kopieer de koppelcode. Windows vraagt misschien of YorVM
   netwerkverkeer mag ontvangen: alleen "Privé netwerken" toestaan.
2. Computer B: zijbalk "Op afstand", koppelcode plakken, naam "Thuis",
   Koppelen. Verwacht: de VM's van A verschijnen.
3. Starten, Scherm, Afsluiten vanaf B. Verwacht: werkt zoals lokaal.
4. Op A "Nieuw certificaat". Verwacht: B kan niet meer verbinden ("certificaat
   klopt niet met de koppelcode") tot je opnieuw koppelt.
5. Geen tweede computer? Zet op dezelfde pc in de koppelcode `127.0.0.1` als
   host en test zo.

### 4d. PCI-doorgifte (alleen Linux-host met IOMMU)
Op een Linux-pc: tabblad PCI toont per apparaat "Klaar" of de reden.
"Toon commando" geeft de regels om aan vfio-pci te koppelen. Een gekozen
apparaat dat niet klaar is, geeft bij het starten een duidelijke melding. Op
Windows toont het tabblad alleen de uitleg.

### 4f. Terminal (SSH) (Linux-VM)
1. Start de Linux-VM (NAT als eerste netwerkkaart). Klik "Terminal (SSH)" en geef je gebruikersnaam in de VM.
2. Verwacht: een terminalvenster op je pc met ssh; de eerste keer "yes" en je wachtwoord.
3. Plak tekst met de rechtermuisknop of Ctrl+Shift+V. Verwacht: werkt, met je eigen toetsenbord.
4. Tweede keer op de knop: opent meteen, zonder de naam te vragen.

### 4g. Sluiten met draaiende VM's
1. Start een VM en open Taakbeheer. Verwacht: qemu-system-x86_64 staat onder YorVM (klik op het pijltje bij YorVM).
2. Sluit het YorVM-venster. Verwacht: een vraag "YorVM sluit die nu netjes af", daarna "Nog 1 VM draait" en de VM sluit zelf af. Daarna gaat YorVM dicht en staat er geen qemu meer in Taakbeheer.
3. Herhaal tijdens een automatische Linux-installatie. Na 30 s verschijnt de uitleg; klik "Hard stoppen". Verwacht: VM stopt meteen, YorVM sluit.
4. Klik "Annuleren" in het venster. Verwacht: YorVM blijft open.
5. Beeindig YorVM in Taakbeheer ("Taak beeindigen") terwijl een VM draait. Verwacht: qemu verdwijnt mee, en YorVM start daarna gewoon weer.
6. Tijdens een automatische installatie is de knop "Terminal (SSH)" verborgen.
7. Klik Starten en meteen daarna op het kruisje (de VM is nog aan het opstarten). Verwacht: ook dan de vraag om af te sluiten, niet meteen dicht.
8. De knoppen in de vraag heten "Ja" en "Nee".

### 4e. Automatische updates
Pas te testen na een publieke release met `latest.json` (zie docs/UPDATES.md).
Dat vraagt de release-workflow; die draaien we alleen met jouw akkoord.

## Wat doorgeven
Per test gelukt of niet. Bij een fout: de melding, het einde van
`%APPDATA%\YorVM\vms\<id>\qemu.log` en bij seamless of klembord het einde van
`C:\ProgramData\YorVM\yorvm-guest.log` in de VM.
