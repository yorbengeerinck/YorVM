# YorVM: functies en roadmap

Doel: alles wat VMware Workstation en VirtualBox kunnen, gratis, op elk platform, en de dingen waar hun gebruikers al jaren over klagen écht oplossen.

## Waar gebruikers van VirtualBox en VMware over klagen (onderzoek, november 2026)

| Klacht | Bij wie | Hoe YorVM het aanpakt |
|---|---|---|
| Crashes, VM's die corrupt raken, dataverlies | VirtualBox (meest genoemde klacht in reviews op Capterra/G2) | QEMU als bewezen basis; schijfcontrole + herstel in de app; automatische vangnet-snapshot bij elk terugzetten; schijfvergrendeling zodat een VM nooit twee keer tegelijk start |
| USB-ondersteuning onbetrouwbaar en lastig in te stellen | VirtualBox (USB 2/3 vereist het Extension Pack) | USB 3 standaard, doorgeven met één vinkje (ook live), zonder extra pakket |
| Verouderde interface | VirtualBox | Moderne app, licht/donker thema, alles in één venster |
| Updates werken niet meer, Broadcom-account nodig om te downloaden | VMware (sinds de overname door Broadcom) | Geen account, geen login; updates via de app (roadmap) |
| Functies achter een betaalmuur (gekoppelde klonen, aangepaste netwerken, geavanceerde snapshots) | VMware (historisch alleen in Pro) | Gekoppelde klonen, eigen netwerken (YorNet) en snapshot-bomen zitten er gewoon in |
| Guest Additions / VMware Tools moeten handmatig geïnstalleerd worden en werken soms niet | Beide | Standaard open drivers (virtio, spice-vdagent) die in de meeste Linux-distributies al zitten |
| Vendor lock-in | Beide | Import uit en export naar alle grote formaten |

## Functievergelijking

Per OS en architectuur: zie [docs/PARITEIT.md](docs/PARITEIT.md) (regel: elk platform kan alles).

✅ = werkt en getest · 🧪 = gebouwd, nog niet op echte hardware getest · 🗺️ = roadmap

| Functie | VirtualBox | VMware Workstation | YorVM |
|---|---|---|---|
| Windows-, macOS- en Linux-host | ✅ | Windows/Linux (Fusion apart voor Mac) | ✅ Linux · 🧪 Windows/macOS |
| Apple Silicon (ARM) host | beperkt | via Fusion | 🧪 (HVF) |
| Windows op ARM (Snapdragon) host, native | ❌ | ❌ | 🧪 (WHPX, QEMU 11+) |
| Linux op ARM host (Raspberry Pi, servers), native | ❌ | ❌ | 🧪 (KVM) |
| Windows 11 ARM als guest | beperkt | via Fusion | 🧪 (NVMe, ramfb, TPM) |
| Hardwareversnelling | ✅ | ✅ | ✅ KVM · 🧪 WHPX/HVF, met automatische terugval |
| Andere CPU-architecturen emuleren (ARM op x86, RISC-V) | ❌ | ❌ | ✅ |
| Snapshots (live en offline) | ✅ | ✅ | ✅ |
| Vangnet-snapshot bij terugzetten | ❌ | ❌ | ✅ |
| Volledige klonen | ✅ | ✅ | ✅ |
| Gekoppelde klonen | ✅ | ✅ | ✅ |
| Import OVA/OVF | ✅ | ✅ | ✅ |
| Import VirtualBox-machine (.vbox) | n.v.t. | ❌ | ✅ |
| Import VMware-machine (.vmx) | ❌ | n.v.t. | ✅ |
| Export naar VMDK/VDI/VHDX/VHD/QCOW2/RAW | gedeeltelijk | gedeeltelijk | ✅ alles |
| Schijf vergroten | ✅ (CLI) | ✅ | ✅ in de app |
| Schijf controleren en herstellen | ❌ | ❌ | ✅ |
| NAT + port forwarding | ✅ | ✅ | ✅ |
| Netwerk volledig uit | ✅ | ✅ | ✅ |
| Gedeeld klembord | ✅ (Guest Additions) | ✅ (Tools) | 🧪 (spice-vdagent; getest t/m het kanaal, nog niet met een echte guest) |
| Scherm in de app | ✅ | ✅ | ✅ |
| UEFI + Secure Boot + TPM 2.0 (Windows 11) | ✅ | ✅ | ✅ (getest t/m firmware); op Windows-hosts met de eigen yorvm-tpm (🧪) |
| Eigen QEMU-argumenten (volledige controle) | ❌ | ❌ (alleen .vmx bewerken) | ✅ |
| Geen account / geen telemetrie | ✅ | ❌ (Broadcom-account) | ✅ |
| Open source | ✅ (behalve Extension Pack) | ❌ | ❌ (bron-beschikbaar, PolyForm Strict) |
| Bridged netwerk | ✅ | ✅ | 🧪 (Linux-brug, Windows-TAP, macOS socket_vmnet; eenmalig admin) |
| Eigen virtuele netwerken (VMware: vmnet + Virtual Network Editor) | ✅ (NAT-netwerk, host-only) | ✅ (Pro) | ✅ YorNet: NAT, host-only, segment; DHCP, port forwarding, bandbreedte en pakketverlies, zonder admin-rechten |
| Meerdere netwerkkaarten per VM | ✅ | ✅ | ✅ tot 8, vast MAC-adres per kaart |
| Gedeelde mappen | ✅ | ✅ | ✅ virtio-9p (Linux-guests) + WebDAV (elke guest, elke host); bij automatische installatie meteen gekoppeld |
| Guest-drivers (zoals Guest Additions / VMware Tools) | handmatig | handmatig of automatisch | 🧪 Windows: virtio-win wordt opgehaald en vanzelf geïnstalleerd, ook bij een zelf doorlopen installatie (sinds 11 nov.; nog te bevestigen op een echte installatie); Linux: standaard aanwezig |
| USB-doorgifte | ✅ (Extension Pack) | ✅ | 🧪 bij start en live, zonder extra pakket. Windows: apparaat wordt uitgeleend (UsbDk op x64, usbipd-win op ARM64; geen driverwissel), installer regelt alles |
| Slepen en neerzetten van bestanden | ✅ | ✅ | 🧪 sleep op het venster; bestanden komen in een uitwisselmap die de VM als gedeelde map ziet (aan te zetten per VM; bewezen op Windows 11 in beide richtingen, zie docs/UITWISSELMAP.md) |
| Automatische schermresolutie | ✅ | ✅ | 🧪 (VNC SetDesktopSize + virtio-GPU) |
| Geluid | ✅ | ✅ | 🧪 (HDA op x86, USB-audio op ARM; backend per OS automatisch) |
| 3D-versnelling | ✅ (beperkt) | ✅ | 🗺️ golf 4; niet gebouwd. Windows-guests: alleen experimentele, test-ondertekende drivers; op een Windows-host ontbreken ook EGL/ANGLE in QEMU (zie docs/BEELD-ZONDER-VNC.md) |
| Meerdere schermen | ✅ | ✅ | 🧪 tot 4 per VM (Linux-guests): naast elkaar (2) of in een vierkant (3-4) in de app, of elk in een eigen venster; eigen VNC-server per uitgang van de virtio-GPU. Per scherm uitbreiden, dupliceren of uit (agent in de VM: xrandr op X11, gdctl op GNOME/Wayland). Windows-guests: één scherm, de driver viogpudo kent er maar één (MAX_VIEWS = 1) |
| Seamless / Unity-modus | ✅ | ✅ (Windows) | ✅ (16 nov. 2026, Windows-guest) twee modi: "Venster lostrekken" (een programma als eigen venster op je bureaublad, met zijn menu's en dialogen) en "Seamless" (alle VM-vensters tussen je eigen vensters, zoals VirtualBox), ook met meerdere schermen. Agent in de guest: Windows (via "YorVM drivers installeren.cmd") en Linux met X11 (installeer-linux.sh); Linux nog te testen (4b, uitleg in docs/LINUX-GUEST.md), Wayland en macOS-guests nog niet |
| Terminal naar de VM | ❌ | ❌ | 🧪 knop "Terminal (SSH)" bij Linux-VM's: zet de port forwarding naar poort 22 zelf op en opent een terminal op de host (Windows Terminal, Terminal op macOS, terminal op Linux). Plakken en eigen toetsenbord werken, ook zonder grafische omgeving |
| Versleutelde VM's | ✅ | ✅ | ✅ qcow2 + LUKS (AES-256), wachtwoord nooit opgeslagen |
| Snapshot-boom (vertakkingen) visueel | ✅ | ✅ | ✅ |
| Opdrachtregel (CLI) | ✅ VBoxManage | ✅ vmrun | ✅ yorvm-cli |
| REST-API / scripting | beperkt | ✅ (Pro) | 🧪 lokale API op 127.0.0.1 met token (VM's starten, stoppen, pauzeren, snapshots); standaard uit, aan te zetten bij Voorkeuren |
| VM's op afstand beheren | ❌ | beperkt (vSphere) | 🧪 eigen versleutelde tunnel (TLS met vastgepind certificaat + token, één poort): koppelcode, VM's starten/stoppen en hun schermen vanaf een andere YorVM. Standaard uit; via internet met een open poort of je eigen VPN |
| Automatische Windows/Linux-installatie (unattended) | ✅ | ✅ (Easy Install) | 🧪 Windows 10/11 (x64/ARM), Ubuntu, Debian |
| Automatische updates | ✅ | ❌ (kapot sinds Broadcom) | 🧪 gepland voor golf 4 (ondertekend, Tauri-updater; testbaar na een publieke release) |
| PCI/GPU-doorgifte | ❌ | ❌ | 🧪 Linux-host met KVM en IOMMU (VFIO): tabblad PCI toont per apparaat of het klaar is, de IOMMU-groep, en de commando's om het aan vfio-pci te koppelen; controle vóór de start. Nog niet op echte hardware getest |
| Zelftest van de computer (echte proef-VM, rapport om door te sturen) | ❌ | ❌ | ✅ |

## Golven

**Golf 1 (klaar):** hernoemen naar YorVM, instellingen wijzigen, klonen (volledig/gekoppeld), import uit VirtualBox/VMware/OVA/Hyper-V, export naar alle formaten, port forwarding, netwerk uit, schijfcontrole en -herstel, vangnet-snapshots, gedeeld klembord, eigen QEMU-argumenten.

**Golf 2 (gebouwd; het bewijs op echte hardware loopt, zie [docs/TESTLIJST-GOLF2.md](docs/TESTLIJST-GOLF2.md)):** YorNet (eigen virtuele netwerken + editor), meerdere netwerkkaarten, bridged netwerk, USB-doorgifte, gedeelde mappen, geluid, automatische schermresolutie, versleutelde VM's, snapshot-boom, automatische installatie.

**Golf 4 (voorlopig, laatste versie van de app):** automatische updates via de Tauri-updater. De ondertekening staat klaar; testen kan pas met een publieke release met `latest.json`.

**Golf 3:** REST-API, drag-and-drop en thema's met aanpasbare layout zijn gebouwd (zie de tabel); 3D-versnelling en meerdere schermen volgen met het vloeiende scherm, omdat ze dezelfde weergave nodig hebben.

**Golf 3, vloeiend scherm in de app.** Het scherm in de app loopt nu via VNC
(QEMU naar noVNC). Dat hapert soms, ook met de virtio-beelddriver in de
guest. Gebouwd: meting in de app (knop Meting), beeldprofielen Snel/Gebalanceerd/Scherp, `lossy=on` in QEMU-VNC, een vast tempo naar keuze en een QEMU-patch waardoor de VNC-server de VM volgt (`refresh=N`, patches/qemu/0004). **Stand (13 nov.):** gemeten op Windows 11 (WHPX): doel 30 is stabiel; het plafond ligt rond 37 beelden per seconde en zit in Windows in de VM (display-only driver), niet in QEMU, VNC of de app. Zie docs/VLOEIEND-BEELD.md. Taken:

1. Meten: beelden per seconde en vertraging in de app tegenover "apart
   venster", per host en hypervisor.
2. Snelle winst: noVNC afstellen voor localhost (geen of lichte compressie),
   en de adaptieve verversing van QEMU-VNC onderzoeken (vertraagt na stilte).
3. Structureel: een weergave zonder VNC, met gedeeld geheugen tussen QEMU en
   de app (QEMU D-Bus-weergave op Linux, SPICE of een eigen kanaal op Windows
   en macOS), met 3D via virtio-gpu/virgl of Venus waar de guest het kent.
   Onderzocht op 13 nov. 2026: de meegeleverde QEMU ondersteunt op Windows al
   `-display dbus` met gedeeld geheugen (ScanoutMap). Plan en stap 0 (proefmeting):
   zie docs/BEELD-ZONDER-VNC.md. VNC blijkt het plafond (ongeveer 25 fps op video).

**Golf 3, importeren dat gewoon werkt (de tweede troefkaart).** Importeren uit
VirtualBox, VMware, OVA en Hyper-V bestaat al (golf 1). Het verschil met de
rest wordt: een geïmporteerde VM start zonder handwerk, en als dat niet kan
zegt YorVM eerlijk waarom. Taken:

1. **Compatibiliteitsrapport vóór de import.** Nu zijn er alleen losse
   waarschuwingen. Het rapport toont per VM: firmware (BIOS of UEFI),
   schijfcontroller, netwerkkaart, snapshots, TPM en BitLocker, en geeft elk
   punt een status: Native, Aangepast, Voorwaardelijk of Niet ondersteund,
   met de reden.
2. **Teststart na de import** op een kopie, met log. Het origineel blijft
   onaangeroerd. Mislukt de start, dan zegt de app wat er mis ging.
3. **Veilige startprofielen voor oude Windows- en Linux-VM's.** Een VM die een
   andere controller verwachtte (INACCESSIBLE_BOOT_DEVICE), start eerst met
   SATA/AHCI en e1000 en schakelt pas over naar virtio als de drivers erin
   zitten. Dit voorkomt het bekendste migratieprobleem.
4. **Herstelrecepten.** Elke oplossing uit docs/FOUTEN.md die een gebruiker
   treft, wordt een herkenbaar recept dat de app zelf voorstelt of toepast,
   alleen als het veilig en omkeerbaar is.
5. **Snapshotketens en gekoppelde schijven** volledig meenemen (nu: basisschijf
   of huidige status).
6. **Onbetrouwbare input.** Een geïmporteerde schijf is onbetrouwbaar. Inspectie
   en conversie draaien met beperkte rechten in een eigen tijdelijke map en
   met strikte controle van grootte en formaat.
**Stand (12 nov.):** punt 1 (rapport met vier statussen in het importvenster),
2 (teststart op een wegwerpkopie, met schermcontrole en log), 3 (start op
SATA/AHCI en e1000, tenzij de bron al virtio of NVMe had), 4 (herstelrecepten:
schijf op SATA, kaart op e1000, firmware wisselen; alleen instellingen,
omkeerbaar), 5 (schijfketens worden samengevoegd; een VirtualBox-differentieel
valt terug op de basisschijf en zegt dat) en 6 (formaat moet kloppen met de
extensie, geen schijfketen buiten de bronmap, grenzen op configuratie en OVA)
zijn gebouwd en met tests bewezen op Linux. Nog niet op een echte
geïmporteerde Windows-VM geprobeerd: dat is punt 7.

7. **Bewijs in plaats van beloftes.** De testmatrix (zie "native eerst") groeit
   met echte geïmporteerde VM's. Een groen vinkje in de matrix betekent: op
   die combinatie echt getest, met datum.

**Golf 3 en 4, moet: native eerst, overal.** De troefkaart van YorVM: elke VM
draait op de native hypervisor van de host (KVM op Linux, HVF/Virtualization
op macOS, WHPX op Windows), op elk OS en op x64 en ARM64. Emulatie (TCG) is
alleen het laatste redmiddel als de native start echt faalt, en elke val naar
TCG telt als een fout die we oplossen. Taken:

1. **Elke val naar TCG zichtbaar en onderzocht.** De reden staat al in de app
   en de Zelftest (`qemu-<accel>.log`); verzamel ze en los ze op.
2. **Fouten in QEMU zelf patchen** zoals al gebeurd voor WHPX (TPM-PPI,
   `0003-whpx-unaligned-unmap.patch`) en ze upstream aanbieden.
3. **Secure Boot op WHPX:** eigen OVMF-build met Secure Boot zonder SMM, zodat
   Windows 11 met Secure Boot native draait (nu: zonder Secure Boot).
4. **Testmatrix:** per host (Windows, macOS, Linux; x64 en ARM64) start een VM
   met UEFI, TPM, Secure Boot, USB, geluid en meerdere schermen native, in CI
   en in de Zelftest. Elke combinatie die niet native start, is een open taak.
5. **Andere architectuur dan de host** (b.v. een x86-gast op een ARM-pc): een
   CPU kan de instructies van een andere architectuur niet zonder vertaling
   uitvoeren. Native eerst betekent hier: de gast in de architectuur van de
   host aanbieden (Windows 11 ARM, Linux ARM64) en alleen de losse apps binnen
   de gast laten vertalen (Prism in Windows ARM, Rosetta voor Linux op macOS,
   FEX of box64 op Linux ARM). Een volledige vreemde machine via TCG blijft
   alleen voor wie dat echt wil (b.v. een oud systeem zonder ARM-versie).

**Golf 4:** seamless-modus, GPU-doorgifte, VM's op afstand beheren.

## Feedback

Volg de reviews van VirtualBox en VMware en de issues van YorVM zelf. Elke golf begint met de vraag: wat vragen gebruikers nu het meest?
