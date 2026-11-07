# Testplan voor een echte computer

Voor wie YorVM test op een Windows-laptop (x64 of ARM, zoals Snapdragon) of
een Mac. Je hoeft niets te kunnen programmeren. Reken op ongeveer een uur,
waarvan het meeste wachten is.

## Wat je nodig hebt

- De installer van YorVM (van Yorben).
- Een USB-stick die je even mag gebruiken.
- Een ISO van Ubuntu (gratis: ubuntu.com/download). Voor Windows 11: een
  Windows 11-ISO (microsoft.com/software-download/windows11). Op een ARM-laptop
  de ARM64-versie van Windows 11.
- Internet (de app haalt zelf de drivers voor Windows-VM's op).

## Stap 1: installeren

1. Installeer YorVM. Op Windows: bevestig het venster van Windows.
2. Vraagt de installer om de computer te herstarten: doe dat.
3. Open YorVM.

Noteer: verscheen er bovenaan een gele balk "Nog in te stellen"? Zo ja, klik
**Nu regelen** en noteer wat er gebeurde.

## Stap 2: Zelftest (het belangrijkste)

1. Klik links op **🩺 Zelftest**.
2. Wacht tot de lijst klaar is (ongeveer een halve minuut).
3. Er staat nu een bestand `YorVM-zelftest-<datum>.txt` op je bureaublad.
   **Stuur dat bestand door.** Dat is het belangrijkste van de hele test.

Wat je ziet: ✓ werkt, ! werkt met een beperking, ✗ werkt niet.

## Stap 3: Ubuntu met automatische installatie

1. **+ Nieuwe VM** > kies Linux, geef de Ubuntu-ISO.
2. Klap "Automatisch installeren" open en vul een gebruikersnaam en wachtwoord in.
3. Maak de VM en start hem. Je hoeft niets te doen tot je het
   aanmeldscherm ziet (10 tot 30 minuten).

| Controle | Verwacht | Gelukt? |
|---|---|---|
| Installatie loopt zonder vragen | ja | |
| Scherm past zich aan als je het venster groter maakt | ja | |
| Geluid (speel een filmpje af in Firefox) | je hoort het | |
| Internet in de VM | werkt | |
| Muis en toetsenbord | werken | |

## Stap 4: Windows 11

1. **+ Nieuwe VM** > Windows 11, geef de Windows-ISO, vul bij
   "Automatisch installeren" een naam en wachtwoord in.
2. Start de VM en wacht tot je op het bureaublad van Windows bent.

| Controle | Verwacht | Gelukt? |
|---|---|---|
| Installatie zonder vragen | ja | |
| In de VM: Start > typ `tpm.msc` > Enter | "De TPM is gereed voor gebruik", versie 2.0 | |
| In de VM: Instellingen > Systeem > Info | Windows 11, geen waarschuwing over de hardware | |
| Drivers: Apparaatbeheer in de VM | geen gele uitroeptekens | |
| Netwerk en geluid in de VM | werken | |

Lukt `tpm.msc` niet (geen TPM)? Noteer wat de Zelftest bij "Virtuele TPM"
zei. Dat is precies wat we willen weten.

## Stap 5: USB-stick

1. Steek de USB-stick in.
2. Selecteer de draaiende Windows- of Ubuntu-VM > **USB** > vink de stick aan.
3. Windows (op de laptop zelf) kan één keer om toestemming vragen: bevestig.

| Controle | Verwacht | Gelukt? |
|---|---|---|
| De stick verschijnt in de VM | ja, binnen enkele seconden | |
| Een bestand erop zetten in de VM | lukt | |
| Vinkje weer uit | de stick verdwijnt uit de VM en komt terug op de laptop | |
| Stop de VM met de stick er nog aan | de stick komt terug op de laptop | |

## Stap 6: gedeelde map

1. VM uit > **Instellingen** > **Gedeelde mappen** > voeg een map toe
   (bijvoorbeeld Documenten).
2. Start de VM.

| Controle | Verwacht | Gelukt? |
|---|---|---|
| Windows-VM: de map staat als netwerkstation in Verkenner | ja | |
| Ubuntu-VM: de map staat in `/mnt` | ja | |
| Een bestand maken in de VM, zichtbaar op de laptop | ja | |

## Stap 7: netwerk

1. VM uit > **Instellingen** > **Netwerk** > zet de kaart op **Bridged** en kies
   je wifi of kabel.
2. Start de VM. Windows of macOS kan één keer om toestemming vragen.

| Controle | Verwacht | Gelukt? |
|---|---|---|
| De VM krijgt een adres van je eigen router (zelfde reeks als de laptop) | ja | |
| Internet in de VM | werkt | |

En met **YorNet**: zet twee VM's op YorNet8. Kunnen ze elkaar pingen?

## Stap 8: snapshots en versleuteling

| Controle | Verwacht | Gelukt? |
|---|---|---|
| Snapshot maken, iets veranderen, snapshot terugzetten | de verandering is weg | |
| Nieuwe VM met "Versleutelen" en een wachtwoord; starten vraagt het wachtwoord | ja | |
| Fout wachtwoord | geweigerd, met een duidelijke melding | |

## Terugsturen

Stuur door:

1. het bestand `YorVM-zelftest-...txt` van het bureaublad;
2. dit testplan met de kolom "Gelukt?" ingevuld (ja / nee / opmerking);
3. bij een fout: een schermafbeelding van de foutmelding (die staat meestal
   rechtsonder in YorVM).

Vermeld ook het merk en type van de laptop (bijvoorbeeld "Surface Laptop 7,
Snapdragon X Elite") en de versie van Windows of macOS.
