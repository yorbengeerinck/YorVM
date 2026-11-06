# YorVM – functies en roadmap

Doel: alles wat VMware Workstation en VirtualBox kunnen, gratis, op elk platform, en de dingen waar hun gebruikers al jaren over klagen écht oplossen.

## Waar gebruikers van VirtualBox en VMware over klagen (onderzoek, november 2026)

| Klacht | Bij wie | Hoe YorVM het aanpakt |
|---|---|---|
| Crashes, VM's die corrupt raken, dataverlies | VirtualBox (meest genoemde klacht in reviews op Capterra/G2) | QEMU als bewezen basis; schijfcontrole + herstel in de app; automatische vangnet-snapshot bij elk terugzetten; schijfvergrendeling zodat een VM nooit twee keer tegelijk start |
| USB-ondersteuning onbetrouwbaar en lastig in te stellen | VirtualBox (USB 2/3 vereist het Extension Pack) | Roadmap: USB-doorgifte met één klik, zonder extra pakket |
| Verouderde interface | VirtualBox | Moderne app, licht/donker thema, alles in één venster |
| Updates werken niet meer, Broadcom-account nodig om te downloaden | VMware (sinds de overname door Broadcom) | Geen account, geen login; updates via de app (roadmap) |
| Functies achter een betaalmuur (gekoppelde klonen, aangepaste netwerken, geavanceerde snapshots) | VMware (historisch alleen in Pro) | Alles gratis, ook gekoppelde klonen |
| Guest Additions / VMware Tools moeten handmatig geïnstalleerd worden en werken soms niet | Beide | Standaard open drivers (virtio, spice-vdagent) die in de meeste Linux-distributies al zitten |
| Vendor lock-in | Beide | Import uit en export naar alle grote formaten |

## Functievergelijking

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
| Import VirtualBox-machine (.vbox) | – | ❌ | ✅ |
| Import VMware-machine (.vmx) | ❌ | – | ✅ |
| Export naar VMDK/VDI/VHDX/VHD/QCOW2/RAW | gedeeltelijk | gedeeltelijk | ✅ alles |
| Schijf vergroten | ✅ (CLI) | ✅ | ✅ in de app |
| Schijf controleren en herstellen | ❌ | ❌ | ✅ |
| NAT + port forwarding | ✅ | ✅ | ✅ |
| Netwerk volledig uit | ✅ | ✅ | ✅ |
| Gedeeld klembord | ✅ (Guest Additions) | ✅ (Tools) | 🧪 (spice-vdagent; getest t/m het kanaal, nog niet met een echte guest) |
| Scherm in de app | ✅ | ✅ | ✅ |
| UEFI + Secure Boot + TPM 2.0 (Windows 11) | ✅ | ✅ | ✅ (getest t/m firmware) |
| Eigen QEMU-argumenten (volledige controle) | ❌ | ❌ (alleen .vmx bewerken) | ✅ |
| Geen account / geen telemetrie | ✅ | ❌ (Broadcom-account) | ✅ |
| Open source | ✅ (behalve Extension Pack) | ❌ | ✅ |
| Bridged netwerk | ✅ | ✅ | 🗺️ golf 2 |
| Host-only / interne netwerken tussen VM's | ✅ | ✅ | 🗺️ golf 2 |
| Gedeelde mappen | ✅ | ✅ | 🗺️ golf 2 (virtiofs op Linux/macOS, SMB op Windows) |
| USB-doorgifte | ✅ (Extension Pack) | ✅ | 🗺️ golf 2 |
| Slepen en neerzetten van bestanden | ✅ | ✅ | 🗺️ golf 3 |
| Automatische schermresolutie | ✅ | ✅ | 🗺️ golf 2 (spice-vdagent) |
| Geluid | ✅ | ✅ | 🗺️ golf 2 |
| 3D-versnelling | ✅ (beperkt) | ✅ | 🗺️ golf 3 (virgl / venus) |
| Meerdere schermen | ✅ | ✅ | 🗺️ golf 3 |
| Seamless / Unity-modus | ✅ | ✅ (Windows) | 🗺️ golf 4 |
| Versleutelde VM's | ✅ | ✅ | 🗺️ golf 2 (qcow2 LUKS) |
| Snapshot-boom (vertakkingen) visueel | ✅ | ✅ | 🗺️ golf 2 |
| Opdrachtregel (CLI) | ✅ VBoxManage | ✅ vmrun | ✅ yorvm-cli |
| REST-API / scripting | beperkt | ✅ (Pro) | 🗺️ golf 3 |
| Automatische Windows/Linux-installatie (unattended) | ✅ | ✅ (Easy Install) | 🗺️ golf 2 |
| Automatische updates | ✅ | ❌ (kapot sinds Broadcom) | 🗺️ golf 2 (Tauri-updater) |
| PCI/GPU-doorgifte | ❌ | ❌ | 🗺️ golf 4 (Linux-host, VFIO) |

## Golven

**Golf 1 (klaar):** hernoemen naar YorVM, instellingen wijzigen, klonen (volledig/gekoppeld), import uit VirtualBox/VMware/OVA/Hyper-V, export naar alle formaten, port forwarding, netwerk uit, schijfcontrole en -herstel, vangnet-snapshots, gedeeld klembord, eigen QEMU-argumenten.

**Golf 2:** USB-doorgifte, gedeelde mappen, bridged en host-only netwerken, geluid, automatische schermresolutie, versleutelde VM's, snapshot-boom, unattended installatie, automatische updates.

**Golf 3:** 3D-versnelling, meerdere schermen, drag-and-drop, REST-API, thema's en aanpasbare layout.

**Golf 4:** seamless-modus, GPU-doorgifte, VM's op afstand beheren.

## Feedback

Volg de reviews van VirtualBox en VMware en de issues van YorVM zelf. Elke golf begint met de vraag: wat vragen gebruikers nu het meest?
