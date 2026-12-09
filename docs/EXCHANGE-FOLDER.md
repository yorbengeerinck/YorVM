# Uitwisselmap (bestanden slepen tussen laptop en VM)

Hoe het in YorVM heet, waar het staat en hoe je het vindt. Bewezen op 12 november
2026 met Windows 11 in de VM op Windows 11 (NAT), in beide richtingen.

## Namen op een rij

| Waar | Naam |
|---|---|
| Instelling van de VM | "Bestanden slepen: uitwisselmap", tabblad "Scherm & geluid" |
| Map op de laptop | `uitwisselen`, in de map van de VM |
| In de VM | gedeelde map "Uitwisselen", als netwerkstation onder "Deze pc" |
| In de kaart bij een draaiende VM | "Gedeelde mappen in de VM", regel "Uitwisselen" |
| In de code | `VmConfig.exchange`, module `exchange` (`core/src/exchange.rs`) |

Op Windows staat de map op laptopzijde hier:
`C:\Users\<jij>\AppData\Roaming\YorVM\vms\<vm-id>\uitwisselen`

## Gebruiken

1. VM uit. Instellingen, tabblad "Scherm & geluid", vink "Bestanden slepen:
   uitwisselmap" aan, Opslaan. De VM moet een NAT-netwerkkaart hebben.
2. Start de VM. Sleep bestanden of mappen vanuit Verkenner op het YorVM-venster.
   Tijdens het slepen staat er een stippelkader; na het loslaten volgt een
   melding. De bestanden worden gekopieerd (het origineel blijft staan).
3. In de VM: open "Deze pc". Het station "Uitwisselen (\\10.0.2.2@poort...)"
   staat daar, met de bestanden erin. Bestanden die je daar zelf aanmaakt of
   wijzigt staan meteen ook in de map `uitwisselen` op de laptop.

## Als het station er niet staat

Windows koppelt de gedeelde mappen alleen bij het inloggen. Staat het station
er niet (bijvoorbeeld omdat je de uitwisselmap net hebt aangezet):

1. Meld je in de VM af en weer aan, of herstart Windows in de VM.
2. Lukt dat niet: open een opdrachtprompt in de VM en voer de regel uit de kaart
   "Gedeelde mappen in de VM" van YorVM uit, voor "Uitwisselen". Die ziet er zo uit:
   `net use * "http://10.0.2.2:<poort>/<token>/Uitwisselen" /persistent:yes`

## Valkuilen (gemeten)

- Zoek de map niet onder "Netwerk" in Verkenner. Daar verschijnt alleen
  `10.0.2.2@poort` en een foutmelding "Geen toegang". De map is een
  netwerkstation onder "Deze pc", of via de `net use`-regel hierboven.
- Netwerkdetectie ("bestanden delen aan") hoef je in de VM niet aan te zetten.
- De instelling aanpassen kan alleen met de VM uit. Een nieuwe map is pas
  zichtbaar na opnieuw inloggen in de VM (zie hierboven).
- Een leeg bestand slepen lukt, maar kopieert natuurlijk 0 bytes. Test met een
  bestand met inhoud.
- Mappen en bestanden die al bestaan worden niet overschreven; het nieuwe
  bestand krijgt de naam `naam (2).txt`.
- Snelkoppelingen (symlinks) worden niet gevolgd bij het slepen van een map.
- Geen NAT-kaart (bijvoorbeeld alleen een YorNet): dan is de map niet bereikbaar;
  de kaart zegt dat ook.

## Bewijs (12 nov. 2026)

- Slepen van laptop naar VM: bestand stond in `uitwisselen` op de laptop.
- In de VM geopend in Kladblok (`test1.txt`), daar tekst getypt en opgeslagen:
  op de laptop stond dezelfde `test1.txt` met 2 bytes (andere richting).
- In de VM `terug.txt` aangemaakt: stond direct in `uitwisselen` op de laptop.
