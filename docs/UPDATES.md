# Automatische updates van YorVM

YorVM controleert bij het opstarten of er een nieuwe versie is en toont dan een balk "Nu bijwerken". Een update wordt alleen geïnstalleerd als de handtekening klopt met de publieke sleutel in `app/src-tauri/tauri.conf.json`.

## Wat er nodig is

1. **Geheime sleutel** (`yorvm-updater.key`) + wachtwoord. Die staan **niet** in de repo, maar in `YorVM-geheimen` op je bureaublad. Bewaar ze ook ergens veilig (wachtwoordmanager). Kwijt = nooit meer updates kunnen uitbrengen voor bestaande installaties.
2. **Ondertekende builds**: bouw met de sleutel in de omgeving en de extra config:

   ```powershell
   $env:TAURI_SIGNING_PRIVATE_KEY = Get-Content -Raw "$HOME\Desktop\YorVM-geheimen\yorvm-updater.key"
   $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = Get-Content -Raw "$HOME\Desktop\YorVM-geheimen\wachtwoord.txt"
   cd app
   npx tauri build --config src-tauri/tauri.updater.conf.json
   ```

   Dat maakt naast de installer ook een `.sig`-bestand.
3. **Een publieke plek voor `latest.json`**. De app kijkt nu naar
   `https://github.com/geerinckyorben-ux/YorVM/releases/latest/download/latest.json`.
   Bij een **privé**-repo kan de app daar niet bij. Updates werken dus pas als de releases publiek staan, op GitHub of later op je eigen website. Pas dan `endpoints` aan in `tauri.conf.json`.

## In GitHub Actions (optioneel, later)

Voeg twee secrets toe (Settings → Secrets and variables → Actions):
`TAURI_SIGNING_PRIVATE_KEY` (inhoud van het .key-bestand) en `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.
Geef ze in `release.yml` als `env:` mee aan de tauri-action-stap, en voeg `--config src-tauri/tauri.updater.conf.json` toe aan `args`. tauri-action maakt dan zelf `latest.json` aan bij de release.

Zonder sleutel bouwt alles gewoon zoals voorheen, alleen zonder updatebestanden.
