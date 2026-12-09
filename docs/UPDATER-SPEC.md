# Spec: automatische updates afmaken

Status: concept, wacht op goedkeuring. Er is nog niets gewijzigd.

## 1. Huidige stand (wat er al is)

Veel van de updater is al gebouwd. Het ontbrekende zit vooral in de uitgave, niet in de code.

| Onderdeel | Plek | Stand |
|---|---|---|
| Tauri-updater-plugin | `app/src-tauri/Cargo.toml`, `main.rs` (regel 1754) | aanwezig |
| Publieke sleutel | `app/src-tauri/tauri.conf.json`, `plugins.updater.pubkey` | ingevuld |
| Endpoint | `tauri.conf.json`, `https://github.com/yorbengeerinck/YorVM-releases/releases/latest/download/latest.json` | ingevuld; de repo `YorVM-releases` bestaat (publiek, nog leeg) |
| Controle bij opstarten | `app/ui/app.js` `checkUpdate()` (regel 2028) | aanwezig, stil bij een fout |
| Melding "Nu bijwerken" | `index.html` (`update-banner`) | aanwezig |
| Installeren | `main.rs` `install_update()` | weigert zolang er VM's draaien, installeert passief |
| Ondertekende builds | `tauri.updater.conf.json` (`createUpdaterArtifacts`) | config klaar, sleutel nodig bij het bouwen |
| Geheime sleutel | `YorVM-geheimen` op het bureaublad (buiten de repo) | aanwezig volgens docs/UPDATES.md; niet door mij gelezen |
| Ondertekening in CI | `.github/workflows/release.yml` | nog niet: geen secrets, geen `--config` |
| Testen met een echte update | nog niet gedaan | vereist een publieke release met een hoger versienummer |

De repo is op GitHub te vinden als `geerinckyorben-ux/YorVM`, maar de zichtbaarheid kon ik niet controleren: `gh repo view` gaf "Could not resolve to a Repository". Dat is de eerste vraag, want zonder een publieke release kan de app `latest.json` niet ophalen.

## 2. Doel

Een gebruiker krijgt een melding wanneer er een nieuwere versie is, kan die met een klik installeren, en de installatie wordt alleen geaccepteerd als de handtekening klopt met de sleutel in `tauri.conf.json`.

Succescriteria (controleerbaar):

1. Een build met versie hoger dan de geïnstalleerde toont de banner "YorVM X is beschikbaar" binnen een paar seconden na het opstarten.
2. Een build zonder update toont géén banner en geeft geen fout in de app.
3. Met een update die een verkeerde handtekening heeft, wordt niets geïnstalleerd en krijg je een foutmelding.
4. Met een draaiende VM weigert "Nu bijwerken" met de melding om eerst de VM's te stoppen.
5. Na de installatie start YorVM zelf opnieuw op met de nieuwe versie.
6. Zonder internet of bij een onbereikbare endpoint blijft de app gewoon werken en verschijnt er geen fout.

## 3. Voorgestelde stappen

Elke stap is klein en wordt apart gecontroleerd voordat de volgende begint.

**Stap A: uitgave voorbereiden (jij beslist, ik kan helpen)**
- Bepaal of de repo publiek wordt, of dat de releases op een andere plek komen (bijvoorbeeld een eigen website). Zonder deze keuze kan de app niets ophalen.
- Wijzig `endpoints` alleen als de keuze anders is dan GitHub-publiek.

**Stap B: CI ondertekent de releases (optioneel, pas na stap A)**
- Twee secrets in GitHub: `TAURI_SIGNING_PRIVATE_KEY` en `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.
- In `release.yml` bij de tauri-action-stap: de twee secrets als `env`, en `--config src-tauri/tauri.updater.conf.json` in `args`. Dan maakt tauri-action `latest.json` en de `.sig`-bestanden zelf.
- Verificatie: een testrelease (tag met een pre-release) maakt `latest.json` aan en de bestanden bevatten een `.sig`.
- Dit raakt `release.yml` en vraagt dus jouw akkoord (zoals de TPM-wijziging).

**Stap C: een echte update testen**
- Bouw versie 0.1.1 (of hoger) lokaal of via CI, publiceer die als release.
- Installeer 0.1.0 (de huidige) en start: de banner moet verschijnen.
- Klik "Nu bijwerken" met en zonder draaiende VM's (criterium 4 en 5).
- Kies een kapotte `.sig` (bijvoorbeeld door het bestand te bewerken) en controleer criterium 3.

**Stap D: kleine verbeteringen (alleen als C slaagt)**
- De foutmelding bij een mislukte controle is nu stil. Dat is bewust (criterium 6). Geen wijziging nodig, tenzij je een logregel wilt.

## 4. Risico's

- **Sleutel kwijt** = nooit meer updates voor bestaande installaties. Bewaar de sleutel en het wachtwoord op twee plekken, buiten de repo.
- **Private repo**: de app kan dan geen `latest.json` ophalen en de updateknop doet niets. Dit is het grootste risico.
- **Versienummer**: vergeet je `version` in de tauri-config te verhogen, dan ziet de app geen update.
- **Passieve installatie** (`installMode: passive`): YorVM herstart zonder vraag na de installatie. Dat is afgesproken met "YorVM bijwerken?" in de app, maar de gebruiker ziet het venster niet meer na die bevestiging.
- **Terugdraaien**: er is geen ingebouwde weg terug naar een vorige versie. Dat moet met de installer van de vorige release.

## 5. Te beslissen door jou

1. Blijft de repo `geerinckyorben-ux/YorVM` en wordt die publiek, of komt de update-server ergens anders?
2. Wil je CI-ondertekening (stap B) of voorlopig met de hand bouwen (zoals nu in docs/UPDATES.md)?
3. Hoe vaak mag een update verschijnen: bij elke opstart (nu) of alleen eens per dag?

## 6. Wat ik niet doe zonder jouw akkoord

- De geheime sleutel lezen, kopiëren of in een bestand zetten.
- De repo publiek maken of GitHub-instellingen wijzigen.
- `release.yml` aanpassen of secrets aanmaken.
- Een release publiceren.
