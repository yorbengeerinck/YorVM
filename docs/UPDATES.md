# Automatic updates of YorVM

When it starts, YorVM checks whether there is a new version and then shows a bar "Update now". An update is only installed if its signature matches the public key in `app/src-tauri/tauri.conf.json`.

## How releases are signed

`release.yml` signs the update files with two repository secrets, `TAURI_SIGNING_PRIVATE_KEY` (contents of the .key file) and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, and publishes `latest.json` with the release. Without these secrets the release build fails.

The app looks at `https://github.com/yorbengeerinck/YorVM/releases/latest/download/latest.json`. The repository is public, so it can reach that file. If the releases ever move elsewhere, adjust `endpoints` in `tauri.conf.json`.

Installations of 0.1.1 cannot find the signed update files and must install a newer version by hand once. Updating from one version to the next is not yet tested by hand.

## The key, and signing a build locally

1. **Secret key** (`yorvm-updater.key`) + password. These are **not** in the repo, but in `YorVM-geheimen` on your desktop. Keep them safe somewhere else too (password manager). Lost = you can never release updates for existing installations again.
2. **Signed builds**: build with the key in the environment and the extra config:

   ```powershell
   $env:TAURI_SIGNING_PRIVATE_KEY = Get-Content -Raw "$HOME\Desktop\YorVM-geheimen\yorvm-updater.key"
   $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = Get-Content -Raw "$HOME\Desktop\YorVM-geheimen\wachtwoord.txt"
   cd app
   npx tauri build --config src-tauri/tauri.updater.conf.json
   ```

   Next to the installer this also makes a `.sig` file.
