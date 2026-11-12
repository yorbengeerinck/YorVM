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
