# Testlijst golf 3 (importeren, wat alleen met echte VM's te bewijzen is)

Per bron één echte VM importeren. Noteer de datum en wat het rapport zei,
wat de teststart zei, en of de VM daarna echt opstart. Een groen vinkje in de
matrix betekent: op die combinatie echt getest.

## Hoe

1. Kies "VM importeren" en open het bronbestand. Lees het rapport.
2. Importeer. Zeg ja op de teststart. Noteer het oordeel en eventuele recepten.
3. Start de VM zelf. Komt hij tot het inlogscherm? Werkt het netwerk?
4. Zet pas daarna de schijf en netwerkkaart op virtio (Instellingen) als de
   drivers erin staan, en start opnieuw.

## Matrix

| Bron | Gast | Rapport klopt | Teststart | Start echt | Datum |
|---|---|---|---|---|---|
| VirtualBox (.vbox, SATA) | Windows 10 | | | | |
| VirtualBox (.vbox, IDE, oud) | Windows 7 of XP | | | | |
| VirtualBox met snapshot | Windows 10 | | | | |
| VMware (.vmx, LSI Logic) | Windows 10 | | | | |
| VMware (.vmx, NVMe, UEFI) | Windows 11 met vTPM | | | | |
| OVA van VirtualBox | Ubuntu | | | | |
| Los .vmdk of .vhdx | Linux | | | | |
| Hyper-V (.vhdx) | Windows 11 | | | | |

## Te letten op

- Windows met BitLocker en TPM vraagt om de herstelsleutel: dat staat vooraf in
  het rapport.
- Een schijf met een verkeerde extensie of een verwijzing buiten de map moet
  geweigerd worden met een duidelijke reden.
- De teststart mag de geïmporteerde VM niet veranderen: start hem daarna en
  controleer dat er niets raars in zit.

## Overige golf 3 (op de laptop te bewijzen)

### Voorkeuren (thema en layout)
- Zijbalk, Voorkeuren: thema Licht, Donker en Automatisch; accentkleur; zijbalk
  smal en breed; compacte weergave. Sluit YorVM en open het weer: de keuzes
  blijven staan.

### REST-API
1. Voorkeuren, vink "REST-API aan" aan. Er verschijnen een adres en een token.
2. In PowerShell (met de VM uit): vraag `http://127.0.0.1:47890/v1/vms` op met
   de kop `Authorization: Bearer <token>` (het venster toont een kant-en-klaar
   voorbeeld). Verwacht: een lijst met je VM's. Zonder die kop: 401.
3. POST naar `/v1/vms/<id>/start`. Verwacht: de VM start en verschijnt in de
   app. Daarna `/pause`, `/resume`, `/stop`.
4. Snapshot: POST `/v1/vms/<id>/snapshots` met body `{"name":"test"}`, dan GET
   `.../snapshots` en DELETE `.../snapshots/test`.
5. "Nieuw token maken": het oude token geeft daarna 401.
6. Uitzetten: de poort sluit.
- Controleer ook dat een webpagina de API niet bereikt: open in de browser
  `http://127.0.0.1:47890/v1/vms`; dat geeft 401 en geen lijst.

### Slepen naar de uitwisselmap
1. Instellingen van een VM, tabblad Beeld: "Bestanden slepen" aan (VM uit).
   De VM heeft een NAT-netwerkkaart nodig.
2. Start de VM. Sleep een bestand vanuit Verkenner op het YorVM-venster:
   er verschijnt een stippelkader en daarna een melding.
3. In de VM (Windows): de gedeelde map "Uitwisselen" staat als netwerkstation;
   het bestand staat er. Maak daar een bestand aan: het staat ook in de map
   `uitwisselen` in de VM-map op de laptop (andere kant op).
- Nog niet gebouwd: slepen vanuit de VM naar Windows zonder tussenmap.
