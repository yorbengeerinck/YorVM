# Strategie en richting van YorVM

Stand: 10 november 2026. Gebaseerd op een externe analyse (universele
VM-runtime) en op wat YorVM al kan.

## Positie

YorVM is een desktop-hypervisor bovenop QEMU en de native hypervisor van de
host. De waarde zit niet in een eigen hypervisor of een mooiere schil, maar in
drie dingen die samen moeilijk te kopiëren zijn:

1. **Native eerst, overal** (WHPX, KVM, HVF; TCG alleen als laatste redmiddel).
2. **Importeren dat werkt**: een bestaande VM start met zo weinig handwerk als
   kan, en anders een eerlijk rapport.
3. **Gemeten kennis**: de testmatrix (docs/PARITEIT.md) en het foutenlogboek
   (docs/FOUTEN.md) bevatten alleen wat echt is uitgeprobeerd.

## Wat we bewust niet doen

- Geen eigen hypervisor of CPU-emulator schrijven. QEMU en de native API's
  volstaan zolang metingen niet het tegendeel tonen.
- Geen belofte dat elke VM overal met native snelheid draait. Een andere
  CPU-architectuur dan de host vraagt vertaling (zie FEATURES.md, native eerst,
  punt 5). We zeggen dat vooraf.
- Geen gratis zware cloudcapaciteit. Uitvoering op afstand komt pas na golf 4,
  eerst op machines van de gebruiker zelf.
- GPU-doorgifte hoort niet bij de eerste belofte (golf 4).

## Volgorde

1. Golf 2 afronden en bewijzen (TPM Windows x64 is klaar).
2. Golf 3: vloeiend scherm, importeren dat werkt, native-eerst-testmatrix.
3. Golf 4: seamless, GPU-doorgifte, beheer op afstand.
4. Zakelijke variant (migratie voor teams, rapportage, support) pas als er
   een betalende pilot is. De engine is dezelfde; de verkoop is een ander werk.

## Voordat er iets verkocht wordt

- **Licentie.** QEMU is GPL. We leveren een gepatchte QEMU mee (patches 0001 tot
  0003), dus de bijbehorende broncode moet aanbiedbaar zijn. YorVM start QEMU
  als apart proces. Laat dit juridisch nakijken voordat er een prijs op staat.
- **Windows.** Een gast heeft een eigen Windows-licentie nodig. YorVM levert er
  geen mee.
- **Kerncijfers meten bij echte gebruikers**: percentage geïmporteerde VM's dat
  zonder ingreep start, percentage na automatisch herstel, tijd tot eerste
  geslaagde start.
- **Eerst praten met 15 tot 20 mensen** die onlangs een VM moesten verplaatsen
  (wat, waarheen, hoeveel uur, wat ging mis) voordat er een prijsmodel komt.
  De bedragen in de externe analyse (Gartner, CloudBolt) zijn niet door ons
  gecontroleerd en gelden alleen als indicatie.
