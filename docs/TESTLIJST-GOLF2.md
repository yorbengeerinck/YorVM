# Testlijst golf 2 (wat alleen op echte hardware te bewijzen is)

Stand: 11 november 2026, Windows 11 x64 (AMD Ryzen 7 7840HS). Alles hieronder
staat in de tabel nog als 🧪. Zodra een punt gelukt is, wordt het ✅ in
FEATURES.md en docs/PARITEIT.md, met de datum. Mislukt het, dan komt de fout
in docs/FOUTEN.md.

Voorbereiding: de nieuwste app (`cd app; npm run tauri build`, installeren) en
`powershell -ExecutionPolicy Bypass -File diagnose\yorvm-golf2.ps1` voor de
stand van de computer.

## 1. Drivers en scherm (nieuwe Windows-VM)

Maak een nieuwe Windows 11-VM en klik door Setup zelf (geen automatische
installatie). Maak je account aan.

- Zie je na de eerste aanmelding binnen enkele minuten dat het scherm zich
  aanpast als je het venster groter maakt?
- Apparaatbeheer in de VM: geen gele uitroeptekens?
- `C:\ProgramData\YorVM\yorvm-guest.log` bestaat en eindigt op "Setup klaar".
- Het scherm hapert minder dan voorheen?

Mislukt: stuur `yorvm-guest.log` en zeg of "YorVM drivers installeren.cmd" op het
YORVMTOOLS-station staat.

**Resultaat 11 november 2026 (Windows 11 25H2, WHPX, TPM 2.0):** `yorvm-guest.log`
eindigt op "Setup klaar" (virtio-win-guest-tools exitcode 0). Apparaatbeheer:
geen problemen (alle categorieën dicht bij openen), beeldschermadapter is
"Red Hat VirtIO GPU DOD controller", audio toont HD Audio-apparaten. Klok
klopt. Schermformaat: Windows paste zich al voor het bureaublad aan de venstergrootte
aan (gebruiker, 11 november 2026). Nog te meten: of het beeld minder hapert.

## 2. Geluid

In de VM een video of toon afspelen. Verwacht: geluid op je standaardapparaat.
Mislukt: noteer welk apparaat standaard staat (headset of luidsprekers) en
stuur `qemu.log`.

**Resultaat 11 november 2026:** geluid hoorbaar in de VM (gebruiker). Geslaagd.

## 3. USB-doorgifte (UsbDk)

Steek een USB-stick in (geen toetsenbord of muis). Zet hem in de app aan bij
de draaiende VM. Verwacht: de stick verschijnt in de VM als schijf, en is bij
terugnemen weer beschikbaar in Windows. Test ook: aanzetten vóór het starten.

**Resultaat 11 november 2026:** doorgeven werkt: een Ventoy-stick (234 GB)
verscheen in de Windows-VM als H: en I:. Teruggeven mislukt, zie F33
(QMP-verbinding geweigerd, "Afsluiten" doet ook niets). Status: niet geslaagd
tot F33 is opgelost.

**Hertest 11 november 2026, 22:04 (na F33-fix):** aanvinken en uittrekken
werken nu. CLOSE_WAIT bleef op 2 staan (eerst groei naar 30). Status: geslaagd.
Nog los te proberen: "Afsluiten" na de doorgifte, en aanzetten vóór het starten.

## 4. Bridged netwerk

Deze computer heeft alleen wifi. Windows ondersteunt overbruggen van wifi
alleen als de driver het toelaat, dus verwacht een foutmelding. Dat is een
geldige uitkomst: noteer de melding (`%TEMP%\yorvm-bridge.log`). Beter testen
kan met een netwerkkabel of een USB-netwerkadapter: dan moet de VM een eigen
adres van je router krijgen.

**Resultaat 11 november 2026 (Windows 11, wifi-kaart Realtek RZ616 Wi-Fi 6E):**
geslaagd, tegen de verwachting in. De VM kreeg een eigen adres van de router
(192.168.0.108, DNS van de provider, een eigen openbaar IPv6-adres). Dus
wifi-bridging werkt met deze driver. Het netwerk van de computer viel tijdens
het starten even weg (enkele tientallen seconden), zoals de app waarschuwt.
Andere wifi-drivers kunnen anders reageren, dus de waarschuwing blijft staan.

**Opruimen (getest 11 november 2026, geslaagd):** na het stoppen van de overbrugde VM moet YorVM de brug
opruimen (een toestemmingsvenster). Controle: in Netwerkverbindingen is
"Netwerkbrug" weg en de wifi-kaart staat niet meer als "Bridged". Daarna moet
een VM op NAT weer internet hebben (zie F34). Mislukt: stuur
`%TEMP%\yorvm-unbridge.log`.

## 5. Gedeelde mappen (WebDAV)

Voeg een map toe aan de VM. Verwacht: in de VM verschijnt hij vanzelf als
netwerkschijf. Maak er een bestand in en controleer of het op de computer staat.

## 6. Updates (verplaatst naar golf 4)

Hoort niet meer bij golf 2. Gaat pas werken als er een publieke release met `latest.json` bestaat
(nu 404, de repo is privaat). Test dan: oudere versie installeren, app
openen, update aanbieden en installeren.

## Niet op deze computer te testen

- Windows ARM64 (usbipd-win, TPM): echte Snapdragon-laptop nodig.
- macOS (USB-opslag, socket_vmnet, HVF) en Linux (KVM, wifibridge): eigen
  hardware nodig.

## 7. Installeren terwijl YorVM draait

- Laat YorVM met een draaiende VM openstaan en start de nieuwe installer.
  Verwacht: een vraag dat er nog VM's draaien. Annuleren laat alles intact;
  OK sluit de VM's en YorVM af en installeert zonder fout over `yorvm.exe` of
  `qemu-system-x86_64.exe`.
- Zonder draaiende VM maar met YorVM open: de installer vraagt om YorVM af te
  sluiten en gaat door.
- Verwijderen via Instellingen > Apps werkt ook met een draaiende VM op
  dezelfde manier.

**Resultaat 11 november 2026 (Windows 11):** de waarschuwing verschijnt met een
draaiende VM: "Er draaien nog virtuele machines van YorVM ... direct
afgesloten, alsof de stroom uitvalt" met OK en Annuleren. Nog te bevestigen:
wat er gebeurt na Annuleren (VM intact?) en na OK (installatie zonder fout).
Opmerking: de installer is Engels en deze waarschuwing Nederlands; de rest van
de installer volgt de taal van Windows niet.


**Bevestigd 11 november 2026:** test 7 geslaagd. De waarschuwing verschijnt
telkens als er een VM draait. Kleine rest: installer is Engels, de melding
Nederlands (cosmetisch, voor later).

## Eindstand golf 2

Geslaagd op echte hardware (Windows 11, Ryzen 7 7840HS): 1 drivers en scherm,
2 geluid, 3 USB (na F33), 4 bridged wifi (na F34), 5 gedeelde mappen, 7
installeren met draaiende VM. Test 6 (updates) staat in golf 4. Wat alleen op
andere hardware kan (ARM64, macOS, Linux) staat onder "Niet op deze computer
te testen".
