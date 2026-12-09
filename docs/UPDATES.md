# Automatic updates of YorVM

When it starts, YorVM checks whether there is a new version and then shows a bar "Update now". An update is only installed if its signature matches the public key in `app/src-tauri/tauri.conf.json`.

## What is needed

1. **Secret key** (`yorvm-updater.key`) + password. These are **not** in the repo, but in `YorVM-geheimen` on your desktop. Keep them safe somewhere else too (password manager). Lost = you can never release updates for existing installations again.
2. **Signed builds**: build with the key in the environment and the extra config:

   ```powershell
   $env:TAURI_SIGNING_PRIVATE_KEY = Get-Content -Raw "$HOME\Desktop\YorVM-geheimen\yorvm-updater.key"
   $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = Get-Content -Raw "$HOME\Desktop\YorVM-geheimen\wachtwoord.txt"
   cd app
   npx tauri build --config src-tauri/tauri.updater.conf.json
   ```

   Next to the installer this also makes a `.sig` file.
3. **A public place for `latest.json`**. The app now looks at
   `https://github.com/yorbengeerinck/YorVM/releases/latest/download/latest.json`.
   With a **private** repo the app cannot reach it. Updates therefore only work once the releases are public, on GitHub or later on your own website. Then adjust `endpoints` in `tauri.conf.json`.

## In GitHub Actions (optional, later)

Add two secrets (Settings → Secrets and variables → Actions):
`TAURI_SIGNING_PRIVATE_KEY` (contents of the .key file) and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.
Pass them in `release.yml` as `env:` to the tauri-action step, and add `--config src-tauri/tauri.updater.conf.json` to `args`. tauri-action then creates `latest.json` itself with the release.

Without a key everything builds as before, just without update files.
