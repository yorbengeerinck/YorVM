# Testlijst golf 3 (stap voor stap, met alle commando's)

Alle commando's zijn voor PowerShell op de laptop, tenzij erbij staat "in de
VM". Typ ze één voor één. Noteer per test: gelukt of niet, en wat je zag.

Eerst eenmalig, vóór alle tests: zorg dat de nieuwste installer geïnstalleerd is
(`cd app`, `npm run tauri build`, dan `& ..\target\release\bundle\nsis\YorVM_0.1.0_x64-setup.exe`).

## Test 1. Voorkeuren (thema en layout)  [al gelukt op 12 nov.]

Zijbalk, Voorkeuren: probeer thema Licht, Donker en Automatisch, een andere
accentkleur, zijbalk smal en breed, compact. Sluit YorVM en open het weer: de
keuzes blijven staan.

## Test 2. REST-API

### 2a. Aanzetten en token ophalen
1. YorVM, Voorkeuren, vink "REST-API aan" aan. Er verschijnen een adres en een token.
2. Zet het token in een PowerShell-variabele (plak jouw token tussen de aanhalingstekens):
```
$t = "PLAK-HIER-HET-TOKEN"
$h = @{ Authorization = "Bearer $t" }
$u = "http://127.0.0.1:47890/v1"
```

### 2b. Lijst opvragen (de VM mag uit staan)
```
Invoke-RestMethod -Headers $h "$u/vms"
```
Verwacht: een lijst met je VM's, met `running` = False. Zonder token moet het
mislukken:
```
Invoke-RestMethod "$u/vms"
```
Verwacht: een fout 401. [Gelukt op 12 nov.: ook in de browser geeft het adres 401.]

### 2c. VM starten, pauzeren, hervatten, afsluiten
Vervang `golf2-test` door de id uit de lijst als die anders is.
```
Invoke-RestMethod -Method Post -Headers $h "$u/vms/golf2-test/start"
Start-Sleep 5
Invoke-RestMethod -Headers $h "$u/vms/golf2-test" | Select-Object name, running
```
Verwacht: de VM start en verschijnt als "draait" in YorVM; `running` = True.
```
Invoke-RestMethod -Method Post -Headers $h "$u/vms/golf2-test/pause"
Invoke-RestMethod -Method Post -Headers $h "$u/vms/golf2-test/resume"
```
Verwacht: het beeld in YorVM bevriest en gaat daarna weer verder.

### 2d. Snapshot via de API (VM draait)
```
Invoke-RestMethod -Method Post -Headers $h -ContentType "application/json" -Body '{"name":"apitest"}' "$u/vms/golf2-test/snapshots"
Invoke-RestMethod -Headers $h "$u/vms/golf2-test/snapshots"
```
Verwacht: de lijst bevat `apitest`, en de snapshot staat ook in YorVM.
```
Invoke-RestMethod -Method Delete -Headers $h "$u/vms/golf2-test/snapshots/apitest"
```
Verwacht: de snapshot is weg.

### 2e. Afsluiten
```
Invoke-RestMethod -Method Post -Headers $h "$u/vms/golf2-test/stop"
```
Verwacht: Windows in de VM sluit netjes af. Wil je hard stoppen: `force-stop`.

### 2f. Nieuw token en uitzetten
1. YorVM, Voorkeuren, "Nieuw token maken". Het oude token geeft nu een fout:
```
Invoke-RestMethod -Headers $h "$u/vms"
```
Verwacht: 401. Zet daarna in 2a het nieuwe token in `$t` als je verder wilt.
2. Vink "REST-API aan" uit. Verwacht: het commando faalt met "kan geen verbinding maken".

## Test 3. Slepen naar de uitwisselmap  [gelukt op 12 nov., beide kanten; zie docs/EXCHANGE-FOLDER.md]

1. Zet de VM uit. Instellingen, tabblad "Scherm & geluid", vink "Bestanden
   slepen: uitwisselmap" aan, Opslaan. De VM moet een NAT-netwerkkaart hebben.
2. Maak een testbestand met inhoud (niet leeg):
```
Set-Content C:\Users\yorbe\Desktop\sleep-test.txt "hallo vanuit Windows"
```
3. Start de VM. Meld je in de VM af en weer aan (of herstart Windows), zodat het
   netwerkstation "Uitwisselen" verschijnt, onder "Deze pc" (niet onder "Netwerk"). Lukt dat niet, dan werkt dit commando
   in de VM, in een opdrachtprompt (de juiste regel staat ook in de kaart
   "Gedeelde mappen in de VM" van YorVM, kopieer die):
```
net use * "http://10.0.2.2:POORT/TOKEN/Uitwisselen" /persistent:yes
```
4. Sleep `sleep-test.txt` vanuit Verkenner op het YorVM-venster en laat los.
   Verwacht: stippelkader tijdens het slepen, daarna een korte melding onderin.
5. Controleer op de laptop dat het bestand er staat:
```
Get-Content C:\Users\yorbe\AppData\Roaming\YorVM\vms\golf2-test\uitwisselen\sleep-test.txt
```
   Verwacht: `hallo vanuit Windows`.
6. In de VM: open het station "Uitwisselen" (Deze pc of Netwerk). Verwacht:
   `sleep-test.txt` staat er. Maak daar zelf een bestand `terug.txt` aan.
7. Op de laptop:
```
Get-ChildItem C:\Users\yorbe\AppData\Roaming\YorVM\vms\golf2-test\uitwisselen
```
   Verwacht: `terug.txt` staat in de lijst (andere kant op).

## Test 4. Importeren

Maak eerst een testmap en zoek `qemu-img` (zit bij YorVM):
```
New-Item -ItemType Directory C:\Users\yorbe\Desktop\importtest -Force
$img = (Get-ChildItem "C:\Program Files","$env:LOCALAPPDATA" -Recurse -Filter qemu-img.exe -ErrorAction SilentlyContinue | Select-Object -First 1).FullName
$img
```
Verwacht: een pad naar `qemu-img.exe`. Staat er niets, plak dan het pad van
`qemu-img.exe` uit je QEMU-map (waar `qemu-system-x86_64.exe` staat) in `$img`.

### 4a. Een geldige kleine schijf (rapport, import, teststart)
```
& $img create -f vmdk C:\Users\yorbe\Desktop\importtest\klein.vmdk 1G
```
1. YorVM, "Importeren...", kies `klein.vmdk`.
   Verwacht: een rapport met "Schijf" op Native, "Systeem" op Voorwaardelijk
   (niet herkend) en "Schijfcontroller" op Voorwaardelijk. De knop Importeren werkt.
2. Importeer. Zeg "ja" op de teststart. Verwacht na circa een halve minuut:
   "De VM draait en toont beeld" (de schijf is leeg, dus je ziet de firmware).
3. Controleer in Instellingen dat de VM op SATA en e1000 staat.

### 4b. Een VMware-bestand met oude hardware (alleen het rapport)
```
@'
displayName = "Testimport"
guestOS = "windows10-64"
memsize = "2048"
numvcpus = "2"
scsi0.virtualDev = "lsilogic"
scsi0:0.fileName = "klein.vmdk"
scsi0:0.present = "TRUE"
ethernet0.virtualDev = "vmxnet3"
vtpm.present = "TRUE"
firmware = "efi"
'@ | Set-Content C:\Users\yorbe\Desktop\importtest\Test.vmx
```
Importeren, kies `Test.vmx`. Verwacht in het rapport:
- Schijfcontroller: Aangepast (SCSI wordt SATA)
- Netwerkkaart: Aangepast (wordt e1000)
- TPM en BitLocker: Voorwaardelijk (herstelsleutel)
- Firmware: Voorwaardelijk (geen Secure Boot)
- Schijf: Native
Annuleer of importeer (naam "Testimport"); verwijder die VM daarna weer.

### 4c. Een schijf die liegt over zijn formaat (moet geweigerd worden)
```
[IO.File]::WriteAllBytes("C:\Users\yorbe\Desktop\importtest\nep.vmdk", (New-Object byte[] 1048576))
```
Importeren, kies `nep.vmdk`. Verwacht: bij "Schijf" staat Niet ondersteund met
de reden dat het bestand een ander formaat lijkt dan de extensie, en de knop
Importeren is uitgeschakeld.

### 4d. Een schijf die naar een bestand buiten de map wijst (moet geweigerd worden)
```
& $img create -f qcow2 -b C:\Windows\win.ini -F raw C:\Users\yorbe\Desktop\importtest\slecht.qcow2
```
Importeren, kies `slecht.qcow2`. Verwacht: Niet ondersteund, "verwijst naar ...
buiten de map van de VM", en de knop Importeren is uitgeschakeld.

### 4e. Een echte VM (het belangrijkste)
Heb je een echte VM van VirtualBox of VMware (of een OVA), importeer die en vul
dit in. Heb je die niet, exporteer dan je eigen `golf2-test` (Exporteren, formaat
vmdk, naar `C:\Users\yorbe\Desktop\importtest\echt.vmdk`; zorg voor genoeg
vrije schijfruimte) en importeer die. Let op:
- Klopt het rapport met wat je weet van die VM?
- Wat zegt de teststart, en komt de VM zelf ook op tot het inlogscherm?
- Werkt het netwerk? Zet pas daarna schijf en netwerkkaart op virtio.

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

Windows met BitLocker en TPM vraagt om de herstelsleutel: dat staat vooraf in het rapport.

### Opruimen na de tests
```
Remove-Item C:\Users\yorbe\Desktop\importtest -Recurse -Force
Remove-Item C:\Users\yorbe\Desktop\sleep-test.txt
```
En verwijder de geïmporteerde testVM's in YorVM ("VM verwijderen").

## Wat doorgeven

Per test: gelukt of niet, en bij een fout de melding of een schermafdruk. Bij
test 4 ook wat het rapport en de teststart zeiden.

## Test 5. Scherm: 16:9 en meeschalen met het venster

1. Start een VM (met "Schermresolutie automatisch aanpassen" aan). Het schermvak
   in YorVM is nu 16:9 (geen brede strook meer) en past in de hoogte van het venster.
2. Onder het vak staat "Verbonden · VM BxH · vak BxH". Maak het YorVM-venster
   groter en kleiner (ook maximaliseren en terug). Verwacht binnen ongeveer een
   halve seconde: het vak blijft 16:9, de VM-resolutie volgt het vak (de twee
   getallen blijven bijna gelijk) en er staan geen zwarte balken.
3. Zet "Schermresolutie automatisch aanpassen" uit (VM uit) en probeer opnieuw:
   het beeld schaalt mee, met zwarte balken als de VM geen 16:9 heeft.
4. "Volledig scherm" en terug: het beeld vult het scherm, daarna weer het vak.
5. Geef door wat de regel "VM BxH · vak BxH" zegt voor en na het vergroten, als de
   VM niet meegaat. Dan weet ik of Windows de nieuwe resolutie weigert.
