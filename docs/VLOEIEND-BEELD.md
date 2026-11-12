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

## Eigen verzoekklok vertraagde de VM

Meting met de timerfix actief: Onbeperkt gaf gemiddeld ongeveer 45 fps, maar met doel 30 of 60 bleef het bij ongeveer 22 fps. Een eigen verzoekklok (los van de antwoorden) bleek QEMU's VNC-kant te vertragen. Nu laat de app het verzoekritme aan noVNC (na elk beeld meteen het volgende) en zet alleen het TEKENEN op een vast raster via requestAnimationFrame. Verwachting: doel 30 geeft een stabiele 30, doel 60 geeft het maximum dat de VM levert.
