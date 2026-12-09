# Vloeiend beeld: meten en afstellen

## De keten
VM-scherm (virtio-vga) -> QEMU VNC (`-vnc 127.0.0.1:N,websocket=...,lossy=on`) -> noVNC in de app (canvas) -> schaal naar het schermvak.
Alles gebeurt lokaal, dus bandbreedte is zelden het probleem; CPU en wachttijd tussen stappen wel.

## Meting in de app
Open een draaiende VM, klik **Meting** boven het scherm. Er verschijnt een regel die elke seconde ververst:

`42 fps · 1.80 MB/s · reactie 38 ms (p95 70) · 1920x1080 · profiel balanced`

- **fps**: hoeveel beeldupdates per seconde binnenkomen (in een stilstaand bureaublad is dit laag, dat is normaal).
- **MB/s**: gegevens van QEMU naar de app.
- **reactie**: tijd tussen jouw toets of klik en het eerstvolgende nieuwe beeld (mediaan en 95e percentiel). Dit is de gevoelde vertraging.
- Klik op de regel om de laatste 60 metingen te kopiëren.

## Beeldprofiel
Voorkeuren, "Beeldprofiel VM-scherm": Snel (kwaliteit 3, compressie 0), Gebalanceerd (6, 1), Scherp (9, 2). Wijzigt direct, zonder herstart.

## Testprocedure (ongeveer 5 minuten)
1. Start de VM, klik Meting.
2. Per profiel (Snel, Gebalanceerd, Scherp): sleep 10 seconden een venster over het bureaublad en speel 10 seconden een video af (bijv. YouTube in Edge). Noteer fps en reactie.
3. Type 10 seconden in Kladblok en noteer de reactie.
4. Stuur de gekopieerde metingen op. Op basis daarvan kiezen we de standaard.

## Bekende beperking
Meerdere schermen en 3D-versnelling zijn niet gebouwd; ze vragen een andere weergaveketen (SPICE of virtio-gpu met opengl) en staan als open in FEATURES.md.

## Eerste meting (12 november 2026, Windows 11, WHPX, 1272x715)
Per profiel ongeveer 60 seconden slepen, video en typen (niet exact dezelfde handelingen):

| Profiel | fps (bereik) | MB/s | reactie |
|---|---|---|---|
| Gebalanceerd | 26 tot 62 | 0,02 tot 5 | 11 tot 30 ms, pieken 90 tot 200 ms |
| Snel | 20 tot 65 | 0,03 tot 10 | 2 tot 30 ms, piek 87 ms |
| Scherp | 28 tot 66 | 0,03 tot 5 | 6 tot 29 ms, piek 93 ms |

Conclusie: lokaal is bandbreedte geen beperking en de profielen verschillen weinig. Scherp haalde de hoogste fps zonder extra gegevensverkeer, dus Scherp is de standaard geworden. Snel blijft beschikbaar voor trage machines.

## Vast tempo (beeldsnelheid)
Voorkeuren, "Beeldsnelheid VM-scherm": Onbeperkt, 24, 30, 45, 60, 90, 120 of een eigen waarde (1 tot 240). De app vraagt de VM dan precies zo vaak om een nieuw beeld, zodat het tempo gelijkmatig is in plaats van pieken en dalen. De meetregel toont "doel 30 fps". Het kan nooit sneller dan de VM zelf tekent: haalt de VM 40 fps en stel je 60 in, dan blijft het bij 40. Wil je rustig 60, dan moet de VM dat ook halen (zie de meting).

### Hoe het vaste tempo werkt
Bij een ingesteld tempo stuurt de app elke 1000/fps ms zelf een verzoek om een nieuw beeld, op een vast raster dat zichzelf corrigeert. Beelden die na een haper in een stoot binnenkomen worden op het tempo getekend. Zo zit je niet onder en niet boven het doel. Beperking: als de VM zelf geen nieuw beeld heeft (stilstaand bureaublad) of een tijd vastloopt, is er niets om te tekenen; dan zie je 0 fps tot er weer beweging is.

### Meting met YouTube op 30 fps (20:30, Scherp)
Gemiddeld 28,6 fps (bereik 24 tot 34), reactie 11 tot 33 ms. Iets onder het doel omdat een nieuw videobeeld soms net na het verzoekmoment klaar is. Aanpassing: verzoeken gaan op het dubbele tempo en getekend wordt op het raster van het doel, zodat er bij elk tekenmoment vers beeld klaarstaat.

### Meting 20:38 (tempo-raster met setTimeout): slechter
Gemiddeld ongeveer 22 fps in plaats van 30. Oorzaak: setTimeout tikt op Windows in stappen van ongeveer 15 ms, dus een klok van 16,7 ms liep uit de pas. De klok is nu requestAnimationFrame (gelijk met het scherm).

## Profiel Ruw: is comprimeren de rem? (13 november 2026)

Vermoeden: in de VM haalt TestUFO 64 fps, in de app komt ongeveer 26 aan, en bij
zware beelden (4 MB/s) zakt het naar 7. Het verlies zit dus tussen QEMU en het canvas.
Profiel **Ruw** laat de app alleen de Raw-encoding aanbieden: QEMU comprimeert niet
en noVNC pakt niets uit. De rest (cursor, tempo, schaal) blijft gelijk, zodat
compressie de enige variabele is.

Test: zelfde handelingen als hierboven (slepen, YouTube, Kladblok, TestUFO), eerst
met Scherp, dan met Ruw, beide met beeldsnelheid Onbeperkt. Noteer fps, MB/s, reactie.
- Ruw duidelijk sneller: compressie is de rem; Ruw (of Snel zonder zlib) wordt de standaard.
- Ruw gelijk of trager: de rem zit in het protocol (vraag-en-antwoord per beeld) of in
  JavaScript. Let op MB/s: een vol 1920x1080-beeld is ruw ruim 8 MB, dus 30 fps vraagt
  tot 250 MB/s door de websocket. Dan is taak 3 (weergave buiten VNC om) de echte oplossing.

### Meting Ruw (13 november 2026, 11:12 Belgische tijd, doel 30, 1272x715)
- Licht beeld: 19 tot 30 fps bij 0,1 MB/s, zoals bij de gecomprimeerde profielen.
- Zwaar beeld (video, ongeveer 25 s aan een stuk): 10 tot 13 fps bij 10 tot 14 MB/s,
  dus ongeveer 1 MB per beeld. Met Scherp was dat eerder 7 fps bij 4 MB/s (niet
  exact hetzelfde beeld, dus een aanwijzing, geen bewijs).

Conclusie: zonder compressie iets beter (11 tegenover 7), maar ver van 30. Het
plafond ligt rond 10 tot 14 MB/s. Op één pc kan een websocket honderden MB/s aan,
dus compressie is niet de hoofdrem: die zit in de VNC-route zelf (QEMU's VNC-kant of
JavaScript). Ruw wordt nog geen standaard tot een vergelijking op hetzelfde beeld.

Om die twee te scheiden toont de meetregel nu **JS %**: het deel van elke seconde dat
noVNC bezig is met ontleden, decoderen en tekenen. De tijden in het meetlog staan
nu in Belgische tijd (eerder UTC).
- JS dicht bij 100%: JavaScript is de rem (oplossing: decoderen in een worker of
  taak 3).
- JS laag (bv. onder 40%) terwijl de fps laag blijft: de app wacht op QEMU, dus de
  rem zit in QEMU's VNC-server; dan is taak 3 (beeld buiten VNC om) de enige weg.

### Meting met JS % (13 november 2026, 11:21 tot 11:23, zelfde video, doel 30)
Midden in dezelfde video omgeschakeld van Ruw naar Scherp (11:22:28):

| Profiel | fps | MB/s | per beeld | JS |
|---|---|---|---|---|
| Ruw | 8 tot 14 (gem. ongeveer 11) | 8 tot 16 | ongeveer 1 MB | 3 tot 7% |
| Scherp | 17 tot 34 (gem. ongeveer 25) | 1,5 tot 3 | ongeveer 85 kB | 3 tot 9% |

Conclusies:
1. **JavaScript is niet de rem**: JS blijft onder 10%, ook bij 16 MB/s. De app staat
   meestal te wachten.
2. **Compressie is ook niet de rem, maar helpt juist**: Scherp haalt op hetzelfde beeld
   ruim dubbel zo veel fps als Ruw. Wat telt is het aantal bytes per beeld, niet het
   rekenwerk om ze te comprimeren.
3. **De rem zit aan QEMU's kant**, met een plafond van ongeveer 10 tot 16 MB/s. Waar
   precies (de VNC-thread, de websocket-laag van QEMU, het kopiëren van de
   framebuffer bij WHPX) is nog niet bewezen.

Besluit: profiel Ruw is weer verwijderd, Scherp blijft de standaard. De meetregel JS %
blijft. Echte winst boven dit niveau vraagt taak 3: het beeld buiten VNC om.

## Eigen verzoekklok vertraagde de VM

Meting met de timerfix actief: Onbeperkt gaf gemiddeld ongeveer 45 fps, maar met doel 30 of 60 bleef het bij ongeveer 22 fps. Een eigen verzoekklok (los van de antwoorden) bleek QEMU's VNC-kant te vertragen. Nu laat de app het verzoekritme aan noVNC (na elk beeld meteen het volgende) en zet alleen het TEKENEN op een vast raster via requestAnimationFrame. Verwachting: doel 30 geeft een stabiele 30, doel 60 geeft het maximum dat de VM levert.

## Meting binnen QEMU: de klok van de VNC-server (2026-11-13)

Gemeten met extra QEMU-argumenten (`-msg timestamp=on`, `-D <logbestand>`, `-trace virtio_gpu_cmd_res_flush`, `-trace vnc_job_nrects`, `-trace console_refresh`), ongeveer 90 seconden video en TestUFO, profiel Scherp, Onbeperkt.

| | per seconde | ritme |
|---|---|---|
| Gast biedt beelden aan (res_flush) | gemiddeld 38, pieken tot 55 | elke 15 of 30 ms |
| VNC-server verstuurt (vnc_job) | gemiddeld 27, nooit meer dan 33 | elke 30 ms, met gaten |

Oorzaken in `ui/vnc.c` van QEMU:

1. De VNC-server kijkt elke 30 ms (VNC_REFRESH_INTERVAL_BASE): hard plafond van 33 fps.
2. Na een tik zonder beeld of zonder open verzoek van de client wacht hij 80 ms, dan 40, dan weer 30. Zo een gat van ruim 100 ms kwam 88 keer voor, ongeveer een keer per seconde.

Daarnaast biedt de gast zelf gemiddeld maar 38 beelden aan (TestUFO telt in de gast 64). De oorzaak daarvan is nog niet onderzocht.

Oplossing in test: `patches/qemu/0004-vnc-refresh-option.patch`: nieuwe optie `refresh=N` (ms) voor `-vnc`, geen vast getal, zodat elk tempo kan. Met de optie gaat de server na een beeld meteen terug naar N en remt hij bij stilstand geleidelijk af. YorVM geeft `refresh=4` mee op Windows als het de eigen QEMU-build herkent (`yorvm-tpm` naast QEMU); een QEMU zonder de patch weigert de optie. `YORVM_VNC_REFRESH=N` dwingt een waarde af, `0` zet de optie uit. Linux en macOS gebruiken de QEMU van het systeem en houden voorlopig de klok van 30 ms.

Resultaat (zelfde dag, zelfde VM, TestUFO):

| | voor de patch | na de patch |
|---|---|---|
| Onbeperkt, in de app | gemiddeld 26 fps | gemiddeld ruim 60 fps |
| VNC tegenover aanbod van de gast | 27 tegenover 38 per seconde | gelijk, seconde per seconde |
| Doel 30, in de app | gemiddeld 27 | gemiddeld 29,4 (26 tot 32) |

Het tekenraster in de app neemt nu het schermmoment dat het dichtst bij het doel ligt (speling van een half schermbeeld in plaats van 1 ms). Wat overblijft: tijdens de meting op doel 30 bood de gast aan QEMU maar 27 tot 43 beelden per seconde aan, met vaak meer dan 40 ms tussen twee beelden, terwijl TestUFO in de gast 64 telt. De oorzaak daarvan is niet onderzocht. Nog te verklaren: een eerdere meting in de app gaf op Onbeperkt gemiddeld 45 fps, meer dan deze 33.

## Meting telde sommige beelden dubbel (2026-11-13)

De meter telde elke aanroep van `flip`. Staat er nog werk in de wachtrij van noVNC (een JPEG die nog uitgepakt wordt), dan komt dezelfde flip later een tweede keer langs. Daardoor toonde de meter op doel 30 tot 35 fps en op Onbeperkt tot 89 fps, meer dan de 64 die de gast kan aanbieden. De meter telt nu alleen de flip die echt tekent. Alle eerdere fps-getallen uit de app kunnen dus te hoog zijn; de getallen uit het QEMU-logboek (aanbod van de gast, uitvoer van VNC) zijn hier niet door geraakt.

## Waar de laatste rem zit: Windows in de VM (2026-11-13)

Na de patch op de VNC-server en de verbeterde meter is het plafond rond 37 beelden per seconde, voor elk programma. Wat gemeten is:

| Test | Uitkomst | Besluit |
|---|---|---|
| QEMU-logboek (res_flush tegenover VNC) | VNC volgt de gast een op een | QEMU, VNC en app verliezen niets |
| Broncode viogpudo (VirtIO GPU DOD) | elk beeld: kopie van de gewijzigde rechthoeken, twee opdrachten, niet wachten | de driver zelf is niet traag |
| Taakbeheer in de VM tijdens TestUFO | hele VM 3%, DWM 1,5%, Edge 0,4% | de processor is niet de rem |
| 4 rekenlussen op de laagste prioriteit (vCPU's wakker houden) | nog steeds rond 35 | wekken van vCPU's is niet de rem |
| PresentMon | schrijft niets (vermoedelijk geen gebeurtenissen zonder echte grafische kaart) | niet bruikbaar in deze VM |
| Eigen testvenster (WinForms, 7000 tekeningen/s) | rond 35, net als Edge | Windows laat voor elk programma beelden vallen, niet alleen Edge |
| Registerwaarde `UsePresentProgress=1` van viogpudo, na herstart | testvenster rond 51, TestUFO onveranderd rond 37 | geen winst op echte inhoud; niet in het gastscript opgenomen |

Conclusie: Windows stelt het bureaublad in deze VM samen met een gesimuleerde verversing van 64 Hz, maar levert daarvan maar ongeveer 37 beelden per seconde af aan de display-only driver. De precieze reden binnen Windows is niet gevonden. Een echte oplossing vraagt een andere weergavedriver in de gast (een WDDM-driver met eigen verversing, b.v. de experimentele 3D-drivers), zie docs/IMAGE-WITHOUT-VNC.md. Doel 30 is wel stabiel.
