# Golf 5: alles wat VMware Workstation en VirtualBox kunnen, zelf gebouwd

Bron: de vergelijking van Yorben (14 nov. 2026) plus wat in de GUI van beide
staat maar niet in die lijst (gemarkeerd met **NIEUW**). Per functie: wat
YorVM nu heeft, hoe we het zelf bouwen op QEMU, en waar het per host niet kan
(regel uit PARITEIT.md: kan het op een platform echt niet, dan zegt de app dat
eerlijk en waarom).

Status: ✅ heeft YorVM al · 🟡 deels · ❌ ontbreekt.
Platforms: L = Linux-host (KVM), W = Windows-host (WHPX), M = macOS (HVF).

## 1. CPU en virtualisatie

| Functie | Nu | Hoe we het bouwen | Grenzen |
|---|---|---|---|
| Hardwareversnelling met terugval | ✅ | bestaat (KVM/WHPX/HVF, TCG als laatste redmiddel) | |
| Geneste virtualisatie (Hyper-V/ESXi/KVM in de VM) | ❌ | vinkje "Geneste virtualisatie": KVM `-cpu host,+vmx/+svm` (kvm_intel nested=1 controleren en uitleggen) | W: WHPX biedt geen geneste VT-x aan QEMU; M: alleen M3+ met macOS 15. App toont dit per host |
| CPU-topologie (sockets, cores, threads) | ❌ | tabblad Hardware: sockets/cores/threads los, `-smp sockets=,cores=,threads=` | |
| CPU-model en compatibiliteit (CPUID-masking) | ❌ | keuze "Deze computer (host)" of een vast model (b.v. "x86-64-v2", "Skylake-Client") voor draagbare VM's | |
| Instructiesets selectief (AVX, AVX2, AVX-512) | ❌ | lijst met vinkjes; wordt `-cpu …,-avx512f` enz. | |
| Eigen CPUID-vlaggen (zoals VBoxManage --cpuid-set) | ❌ | geavanceerd veld voor `+vlag/-vlag`; volledige leaf-waarden kan QEMU niet zetten, dat zeggen we | |
| Prestatietellers (vPMC) | ❌ | vinkje, `pmu=on` | W: niet via WHPX |
| Paravirtualisatie-interface (minimaal / standaard / KVM / Hyper-V) | ❌ | keuze per VM: Hyper-V-verlichtingen (`hv_relaxed,hv_vapic,hv_spinlocks,hv_time,hv_synic,hv_stimer…`) voor Windows-guests, KVM-pv voor Linux, "minimaal" voor oude systemen | W/M: Hyper-V-verlichtingen alleen met KVM; app laat de keuze zien maar grijs |
| **NIEUW** CPU-limiet (VirtualBox "Execution cap", %) | ❌ | schuifregelaar; Linux: cgroup cpu.max, Windows: job-object CPU-rate (zit al in ons taakobject), macOS: proces-nice + throttle | |
| **NIEUW** Prioriteit van de VM (VMware "Process priorities") | ❌ | normaal/laag/hoog op het QEMU-proces | |

## 2. Geheugen

| Functie | Nu | Hoe | Grenzen |
|---|---|---|---|
| Ballon (geheugen teruggeven aan de host) | ❌ | `virtio-balloon` met `free-page-reporting=on`; schuif "dynamisch geheugen" (min/max) | guest-driver: Linux standaard, Windows via virtio-win (wordt al geïnstalleerd) |
| Pagina's delen tussen VM's (TPS / Page Fusion) | ❌ | Linux: KSM via `mem-merge=on`; standaard uit, met de waarschuwing over side-channels (zoals VMware) | W/M: OS biedt het niet; app zegt dat |
| Geheugencompressie vóór wegschrijven | ❌ | Linux: zswap-status tonen en aanraden; anders laat het OS dit zelf doen | geen QEMU-functie; eerlijk uitleggen |
| Grote pagina's (huge pages) | ❌ | Linux: `-mem-path /dev/hugepages` + `prealloc`, met controle of er genoeg zijn | W: vereist "Lock pages in memory"-recht; app biedt aan het in te stellen |

## 3. Opslag

| Functie | Nu | Hoe | Grenzen |
|---|---|---|---|
| **NIEUW** Meerdere schijven per VM (toevoegen, verwijderen, bestaande koppelen) | ❌ (1 schijf) | `disks: Vec<Disk>` in vm.json; elke schijf eigen controller, grootte, formaat; migratie van oude vm.json | dit is de basis voor de rest van dit hoofdstuk |
| Controllers: IDE, SATA, SCSI (LSI Logic, BusLogic*, VMware PVSCSI, virtio-scsi), SAS (megasas), NVMe, virtio-blk | 🟡 (virtio, SATA, NVMe) | per schijf kiezen; QEMU heeft `ide-hd`, `lsi53c895a`, `megasas-gen2`, `pvscsi`, `virtio-scsi` | *BusLogic bestaat niet in QEMU: geïmporteerde BusLogic-VM's gaan naar LSI (zeggen we) |
| Onafhankelijke schijven (persistent / niet-persistent) | ❌ | persistent: buiten snapshots (eigen raw/qcow2 zonder interne snapshots); niet-persistent: `snapshot=on` (wijzigingen weg bij uitschakelen) | |
| Vooraf toegewezen of groeiend | 🟡 (groeiend) | keuze bij aanmaken: `preallocation=falloc/full` | |
| Opgesplitst in stukken van 2 GB (FAT32) | ❌ | bij export naar VMDK: `subformat=twoGbMaxExtentSparse` | |
| Monolithisch of meerdere bestanden | ❌ | idem, keuze bij export | |
| 4Kn / 512e sectoren | ❌ | per schijf `logical_block_size`/`physical_block_size` | |
| Versleuteling per VM | ✅ (LUKS) | uitbreiden: ook NVRAM, TPM-staat en vm.json versleutelen | |
| Schijf verkleinen / defragmenteren / vergroten | 🟡 (vergroten) | "Compacteren": in de guest vrije ruimte op nul (Linux fstrim via `discard=unmap`, Windows via `defrag /L` met de agent), daarna `qemu-img convert` naar een nieuwe compacte kopie | |
| Echte schijf of partitie doorgeven (RDM / -rawdisk) | ❌ | L: `/dev/sdX` of partitie; W: `\\.\PhysicalDriveN` (beheerder); M: `/dev/rdiskN`. Grote waarschuwing, nooit de systeemschijf | beheerdersrechten; app regelt de prompt |
| Formaten: VDI, VMDK, VHD/VHDX, QCOW/QCOW2, QED, Parallels HDD, RAW | 🟡 (import/export van de meeste) | elke schijf in elk formaat koppelen (QEMU leest ze native) of omzetten | QED en Parallels: alleen lezen of omzetten |
| Verschilschijven (delta-ketens zichtbaar) | 🟡 (snapshots intern) | Media-beheer (zie onder) toont backing-ketens van qcow2 | |
| iSCSI-initiator ingebouwd | ❌ | schijf "iSCSI-doel" (portal, IQN, LUN, CHAP) via `iscsi://`; meegeleverde QEMU controleren op libiscsi, anders bouwen we het mee | |
| **NIEUW** Media-beheer (VirtualBox Virtual Media Manager) | ❌ | venster met alle schijven en ISO's, welke VM ze gebruikt, grootte, keten; kopiëren, verplaatsen, loskoppelen, verwijderen | |
| **NIEUW** Meerdere cd/dvd-stations, ISO wisselen terwijl de VM draait | ❌ (1 ISO, bij start) | lijst cd-stations; QMP `blockdev-change-medium` en `eject` in de schermbalk | |
| **NIEUW** Diskettestation (.img/.flp) | ❌ | `-drive if=floppy` (x86) | |
| **NIEUW** Schijf-I/O-limieten (VirtualBox bandwidth groups) | ❌ | per schijf MB/s en IOPS: `throttling.*` | |
| **NIEUW** Cache-modus per schijf (VirtualBox "Use host I/O cache") | ❌ | keuze none/writeback/writethrough/unsafe | |

## 4. Netwerk

| Functie | Nu | Hoe | Grenzen |
|---|---|---|---|
| NAT met port forwarding | ✅ | uitbreiden: eigen subnet, DNS-server, DHCP-start, TFTP/boot-bestand (`net=`, `dns=`, `dhcpstart=`, `tftp=`, `bootfile=`) | |
| Host-only, NAT-netwerk, interne netwerken met naam | ✅ YorNet | | |
| Bridged | ✅ 🧪 | | |
| Eigen virtuele switches met editor (vmnet0..19) | ✅ YorNet | | |
| NIC-modellen: e1000, e1000e, vmxnet3, rtl8139, PCnet, i82559, virtio | 🟡 (virtio, e1000) | lijst uitbreiden; vmxnet3 helpt VMware-imports zonder driverwissel | PCnet-FAST III: QEMU heeft `pcnet` (PCnet-PCI II) |
| Promiscuous-beleid (weigeren / alleen VM's / alles) | ❌ | in de YorNet-switch: frames filteren op MAC per beleid; bridged: zelfde filter in onze TAP-brug | |
| Bandbreedtelimiet per kaart | 🟡 (YorNet) | ook voor NAT: NAT via een YorNet-poort laten lopen als er een limiet is | |
| Pakketopname naar .pcap | ❌ | knop "Netwerkverkeer opnemen" per kaart: `filter-dump` (QMP `object-add` terwijl de VM draait) | |
| MTU instellen | ❌ | virtio `host_mtu`, YorNet-MTU | |
| UDP-tunnel / generieke backends (VBox Generic driver) | ❌ | netwerktype "UDP-tunnel" (`-netdev dgram`/`socket,udp=`), VDE op Linux/macOS | VDE niet op Windows |
| **NIEUW** MAC-adresbeleid bij klonen (alle nieuw / alleen NAT / behouden) | 🟡 (altijd nieuw?) | keuze in het kloonvenster | |
| **NIEUW** Kabel aangesloten aan/uit terwijl de VM draait | ❌ | QMP `set_link` in de schermbalk | |
| **NIEUW** Statistieken per kaart (ontvangen/verzonden) | ❌ | QMP `query-rx-filter` + YorNet-tellers in het VM-overzicht | |

## 5. Snapshots, klonen, uitwisselen

| Functie | Nu | Hoe | Grenzen |
|---|---|---|---|
| Snapshotboom met vertakkingen | ✅ | | |
| Live snapshots met of zonder geheugen | 🟡 (met) | keuze "zonder geheugen" (schijf-alleen, sneller, kleiner) | |
| Consistente snapshots (quiesce, VSS) | ❌ | qemu-guest-agent `guest-fsfreeze-freeze/thaw` rond de snapshot; Windows: VSS via qemu-ga | agent in de guest nodig (zit in virtio-win; Linux: qemu-guest-agent) |
| AutoProtect (automatische snapshots met bewaarbeleid) | ❌ | per VM: elke X uur/dag, bewaar N; draait in de app en via de CLI | |
| Volledige en gekoppelde klonen | ✅ | | |
| Export/import OVF/OVA met manifest en ondertekening | 🟡 (import ja, export alleen schijven) | export OVA/OVF 1.0/2.0 met `.mf` (SHA-256) en optioneel certificaat; controle bij import | |
| **NIEUW** Pauzeren en "Toestand bewaren" (VMware Suspend, VBox Save state) | ❌ | bij sluiten of knop: geheugen naar bestand (`migrate` naar file), volgende start hervat precies daar | dit is ook het netjes-sluiten-alternatief voor F40 |
| **NIEUW** Geheugen van een snapshot tonen (met/zonder) | ❌ | in de boom | |

## 6. Beeld en 3D

| Functie | Nu | Hoe | Grenzen |
|---|---|---|---|
| Keuze grafische kaart (zoals VBoxVGA/VMSVGA/VBoxSVGA) | ❌ (virtio-vga vast) | keuze: virtio-vga, std VGA, VMware SVGA, QXL, Cirrus, ramfb; geïmporteerde VMware-VM's houden VMware SVGA (hun driver werkt dan meteen) | |
| VRAM instelbaar | ❌ | voor VGA/QXL/VMware SVGA (`vgamem_mb`, `vram_size`) | virtio-gpu heeft geen vaste VRAM |
| Meerdere monitors (VMware 10, VBox 8) | 🟡 (4, Linux) | tot 8 met dezelfde aanpak; uitbreiden/dupliceren per scherm (gebouwd) | Windows-guest: 1 (driver) |
| Resolutie tot 8K | 🟡 | `xres/yres/max_outputs` + EDID tot 7680x4320 | |
| 3D-versnelling | ❌ | Linux-host + Linux-guest: virgl (OpenGL) en Venus (Vulkan) via `-display dbus`/gtk-gl; Windows-guest: geen WDDM-3D-driver bestaat (open) | eerlijk: geen DirectX in Windows-guests zonder eigen ondertekende driver |
| Remote display (VRDP/VRDE) | 🟡 (eigen tunnel) | daarnaast: externe VNC-poort met wachtwoord en TLS voor elke VNC-client; RDP-gateway (FreeRDP-server) als extra | |
| **NIEUW** Schermafdruk van de VM | ❌ | knop, QMP `screendump` naar PNG | |
| **NIEUW** Video-opname van de VM (VirtualBox "Recording") | ❌ | knop "Opnemen": frames uit QEMU (screendump of VNC) naar ffmpeg (WebM/MP4), met geluid uit de audio-backend | |
| **NIEUW** Schaalmodus (VirtualBox "Scaled mode", VMware "Stretch") | 🟡 | keuze: passend, 100%, uitrekken | |

## 7. USB en randapparatuur

| Functie | Nu | Hoe | Grenzen |
|---|---|---|---|
| USB 1.1 / 2.0 / 3.x-controller | 🟡 (xHCI) | keuze per VM: OHCI, EHCI, xHCI | |
| Filters op vendor, product, revisie, serienummer | 🟡 (vendor/product) | uitbreiden met revisie en serienummer | |
| Automatisch koppelen bij insteken (beleid) | ❌ | regels "altijd naar deze VM / vragen / nooit"; de app kijkt naar nieuwe apparaten en geeft ze door | |
| Smartcardlezer | ❌ | `usb-ccid` + `ccid-card-passthru` (libcacard zit in onze Windows-build) of het hele USB-apparaat doorgeven | |
| Webcam | 🟡 (als USB-apparaat) | expliciete knop "Webcam doorgeven"; ingebouwde laptop-webcams zijn meestal USB | |
| Bluetooth | 🟡 (als USB-apparaat) | idem voor de Bluetooth-adapter | |
| **NIEUW** Seriële poorten (naar bestand, pipe, TCP, echte COM-poort) | ❌ | tot 4: `-serial file:/pipe:/tcp:/COMn` en een ingebouwde console in de app | |
| **NIEUW** Parallelle poort | ❌ | `-parallel` (x86) | |
| **NIEUW** Printer (VMware ThinPrint) | ❌ | via gedeelde map + IPP-doorgifte: de host-printer als netwerkprinter in de VM | |

## 8. Integratie met de guest

| Functie | Nu | Hoe | Grenzen |
|---|---|---|---|
| Tijdsynchronisatie zonder drift, instelbaar | 🟡 | `rtc driftfix=slew` + qemu-ga `guest-set-time` na pauze/hervatten; interval instelbaar | |
| Klembord per richting (uit / host→VM / VM→host / beide) | 🟡 (aan/uit) | keuze, afgedwongen in de app (die de synchronisatie doet) | |
| Slepen en neerzetten per richting | 🟡 (host→VM) | VM→host via de uitwisselmap die de app opvolgt | |
| Gedeelde mappen alleen-lezen per map, automatisch koppelen | ✅ | | |
| Unity / Seamless | 🟡 (Windows, Linux X11) | Wayland: via een GNOME-extensie in de agent (vensterlijst over D-Bus) | |
| Eigen drivers (SVGA, net, muis, audio) | ✅ (virtio-win) | | |
| Automatische schermresolutie | ✅ | | |
| **NIEUW** Opdrachten en bestanden in de guest (VIX, vmrun runProgramInGuest, VBox guestcontrol) | ❌ | qemu-guest-agent: `guest-exec`, `guest-file-*`; in REST-API, CLI (`yorvm-cli guest run/copy`) en een knop "Bestand naar VM" | agent in de guest |
| **NIEUW** Guest-informatie (IP-adressen, OS, aangemeld) in het overzicht | ❌ | qemu-ga `guest-network-get-interfaces`, `guest-get-osinfo`, `guest-get-users` | |
| **NIEUW** Toetscombinaties en vangtoets (VBox Host key, VMware Ctrl+Alt) | 🟡 | instelbare vangtoets, menu met combinaties (Ctrl+Alt+F1..F12, PrtSc, Win-toets) | |

## 9. Scripting en automatisering

| Functie | Nu | Hoe | Grenzen |
|---|---|---|---|
| CLI (VBoxManage / vmrun) | ✅ yorvm-cli | gelijktrekken: elke knop in de app ook in de CLI (lijst bijhouden en testen) | |
| Leesbare config | ✅ vm.json | | |
| SDK (Python, …) | 🟡 REST-API | OpenAPI-beschrijving + meegeleverde Python-client | |
| Teleportatie / live migratie tussen hosts | ❌ | QEMU-migratie door onze TLS-tunnel naar een andere YorVM; schijf mee via NBD-mirror; CPU-model moet op beide kloppen (zie hoofdstuk 1) | |
| Headless draaien | ✅ | | |
| Record/replay (deterministisch) | ❌ | modus "Opnemen voor debuggen": `-icount rr=record` | alleen met emulatie (TCG), dus traag; duidelijk zo aanduiden |
| **NIEUW** VM-groepen en mappen in de lijst (VBox groups, VMware library) | ❌ | groepen met slepen, inklappen, starten per groep | |
| **NIEUW** Logboek bekijken in de app (VBox "Show Log") | 🟡 (pad) | venster met qemu.log en app-log, zoeken, kopiëren | |
| **NIEUW** Automatisch starten bij aanmelden / met de host | ❌ | per VM "start mee met YorVM" en een dienst/taak voor headless start bij opstarten | |

## 10. Veiligheid en isolatie

| Functie | Nu | Hoe | Grenzen |
|---|---|---|---|
| vTPM 2.0, Secure Boot, versleuteling | ✅ | | |
| Verharding (backdoor-API's uit enz.) | ❌ | profiel "Verhard": `vmport=off`, geen gedeeld klembord/mappen/USB, geen guest-agent, Linux: `-sandbox on` (seccomp), QEMU als aparte gebruiker | |
| Paravirt-keuze als compat/veiligheid | ❌ | zie hoofdstuk 1 | |
| **NIEUW** Beperkte VM (VMware "restricted VM": wachtwoord om instellingen te wijzigen) | ❌ | instellingen-slot met wachtwoord, vervaldatum | |

## Volgorde (voorstel)

1. Fundament: meerdere schijven en cd-stations, controllers, NIC-modellen, grafische kaart (alles wat vm.json uitbreidt; met migratie en tests).
2. Toestand bewaren (suspend), consistente snapshots, AutoProtect, OVA-export.
3. CPU: topologie, model, geneste virtualisatie, paravirt, limieten.
4. Geheugen: ballon, KSM, huge pages.
5. Netwerk: pakketopname, kabel, NAT-opties, promiscuous-beleid, MTU, UDP-tunnel.
6. USB-regels, seriële/parallelle poorten, smartcard.
7. Guest-agent: opdrachten/bestanden, guest-info, tijd, klembord per richting.
8. Media-beheer, groepen, logboek, schermafdruk, video-opname.
9. Migratie, record/replay, verharding, beperkte VM, VNC/RDP voor derden.
10. Bij elke stap: test-alles.ps1, zelftest en TESTLIJST bijwerken.
