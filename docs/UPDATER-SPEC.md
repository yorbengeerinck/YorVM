# Spec: finishing automatic updates

Status: draft, awaiting approval. Nothing has been changed yet.

## 1. Current state (what already exists)

Much of the updater is already built. What is missing is mainly the release side, not the code.

| Part | Place | State |
|---|---|---|
| Tauri updater plugin | `app/src-tauri/Cargo.toml`, `main.rs` (line 1754) | present |
| Public key | `app/src-tauri/tauri.conf.json`, `plugins.updater.pubkey` | filled in |
| Endpoint | `tauri.conf.json`, `https://github.com/yorbengeerinck/YorVM-releases/releases/latest/download/latest.json` | filled in; the repo `YorVM-releases` exists (public, empty at the time) |
| Check at startup | `app/ui/app.js` `checkUpdate()` (line 2028) | present, silent on an error |
| "Update now" notice | `index.html` (`update-banner`) | present |
| Installing | `main.rs` `install_update()` | refuses while VMs are running, installs passively |
| Signed builds | `tauri.updater.conf.json` (`createUpdaterArtifacts`) | config ready, key needed when building |
| Secret key | `YorVM-geheimen` on the desktop (outside the repo) | present according to docs/UPDATES.md; not read by me |
| Signing in CI | `.github/workflows/release.yml` | not yet: no secrets, no `--config` |
| Testing with a real update | not done yet | needs a public release with a higher version number |

The repo is on GitHub as `geerinckyorben-ux/YorVM`, but I could not check its visibility: `gh repo view` returned "Could not resolve to a Repository". That is the first question, because without a public release the app cannot fetch `latest.json`.

## 2. Goal

A user gets a notice when there is a newer version, can install it with one click, and the installation is only accepted if the signature matches the key in `tauri.conf.json`.

Success criteria (checkable):

1. A build with a version higher than the installed one shows the banner "YorVM X is available" within a few seconds of starting.
2. A build without an update shows no banner and gives no error in the app.
3. With an update that has a wrong signature, nothing is installed and you get an error message.
4. With a running VM, "Update now" refuses with the message to stop the VMs first.
5. After the installation YorVM starts itself again with the new version.
6. Without internet or with an unreachable endpoint the app keeps working normally and no error appears.

## 3. Proposed steps

Each step is small and checked before the next one starts.

**Step A: prepare the release (you decide, I can help)**
- Decide whether the repo becomes public, or whether the releases go somewhere else (for example your own website). Without this choice the app cannot fetch anything.
- Change `endpoints` only if the choice differs from GitHub public.

**Step B: CI signs the releases (optional, only after step A)**
- Two secrets in GitHub: `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.
- In `release.yml` at the tauri-action step: the two secrets as `env`, and `--config src-tauri/tauri.updater.conf.json` in `args`. Then tauri-action creates `latest.json` and the `.sig` files itself.
- Verification: a test release (tag with a pre-release) creates `latest.json` and the files contain a `.sig`.
- This touches `release.yml` and therefore needs your approval (like the TPM change).

**Step C: test a real update**
- Build version 0.1.1 (or higher) locally or via CI, publish it as a release.
- Install 0.1.0 (the current one) and start it: the banner must appear.
- Click "Update now" with and without running VMs (criteria 4 and 5).
- Use a broken `.sig` (for example by editing the file) and check criterion 3.

**Step D: small improvements (only if C succeeds)**
- The error message for a failed check is currently silent. That is deliberate (criterion 6). No change needed unless you want a log line.

## 4. Risks

- **Key lost** = no more updates for existing installations ever. Keep the key and the password in two places, outside the repo.
- **Private repo**: the app then cannot fetch `latest.json` and the update button does nothing. This is the biggest risk.
- **Version number**: if you forget to raise `version` in the Tauri config, the app sees no update.
- **Passive installation** (`installMode: passive`): YorVM restarts without asking after the installation. That was agreed with "Update YorVM?" in the app, but the user no longer sees the window after that confirmation.
- **Rolling back**: there is no built-in way back to a previous version. That has to be done with the installer of the previous release.

## 5. To be decided by you

1. Does the repo stay `geerinckyorben-ux/YorVM` and become public, or does the update server go somewhere else?
2. Do you want CI signing (step B), or keep building by hand for now (as in docs/UPDATES.md)?
3. How often may an update appear: at every start (now) or only once a day?

## 6. What I will not do without your approval

- Read, copy or put the secret key into a file.
- Make the repo public or change GitHub settings.
- Change `release.yml` or create secrets.
- Publish a release.
