# Security

## Reporting a vulnerability

Do **not** report security problems in a public issue. Instead use
**Security → Report a vulnerability** on GitHub (a private report). You will
get a response within 7 days.

## How YorVM stays up to date and safe

| What | How |
|---|---|
| Rust libraries | `cargo-deny` checks every day for known vulnerabilities (RustSec), unsafe sources and licenses. Dependabot opens update PRs automatically. |
| JavaScript (noVNC, Tauri CLI) | `npm audit` every day and at every build; Dependabot keeps `package.json` up to date. noVNC is copied from npm at every build, not by hand. |
| GitHub Actions | Pinned to exact commits (no shifting tags); Dependabot updates them; `zizmor` checks the workflows themselves. |
| QEMU (bundled in the installers) | Fetched again at every build from Homebrew (macOS) and Chocolatey (Windows), so every release contains the latest QEMU. Linux uses the QEMU of the distribution (updated by the package manager). |
| Build environment | GitHub runners with the latest images; the `GITHUB_TOKEN` only gets read rights by default. |

## Known, accepted warnings

See `deny.toml`. Every exception is listed there with a reason. At the moment:

- `RUSTSEC-2024-0370` (proc-macro-error, no longer maintained) and `RUSTSEC-2024-0429` (glib 0.18):
  come in via the GTK3 bindings that Tauri uses on Linux. No vulnerability in how YorVM uses them;
  they disappear once Tauri moves to GTK4.

## Design choices for safety in the app

- The VM screen (VNC) only listens on `127.0.0.1`, with a random password per start.
- QMP (management of QEMU) only listens on `127.0.0.1`.
- Port forwarding is local only by default; exposing it to the network is a deliberate choice per rule.
- Snapshot names and paths are validated before they go to QEMU.
- No telemetry, no account, no network traffic to YorVM servers.

## Phase 2: deliberate choices

- **Shared folders (WebDAV)** only listen on `127.0.0.1`. Every URL starts with a secret token of 128 bit per VM (`share-token` in the VM folder). Without the token the server returns nothing. Read-only folders refuse every write request. Breaking out of the folder (`../`) is refused.
- **YorNet switches** only listen on `127.0.0.1`. Another program on the same PC could connect (as with any local service). A virtual network is not a boundary against software that already runs on your PC.
- **Encrypted VMs**: qcow2 with LUKS (AES-256-XTS, PBKDF2 with ~2 s of computation per attempt). The password is never in a configuration file or on a command line. It goes via a temporary file (readable only by you), which is deleted as soon as QEMU has read it. While the VM runs, it is in YorVM's memory, so that a restart in the VM works. The TPM state and the UEFI variables are (still) not encrypted.
- **Automatic installation**: Linux gets a SHA-512-crypt hash, never the password itself. Windows needs its own encoding (base64, not real security). All installation files are deleted at the first start after the installation.
- **Updates** are signed (minisign/ed25519). The app only installs an update with a valid signature from the YorVM key. The secret key is never in the repository.

## Automatic system setup

- The Windows installer runs as administrator (installMode perMachine) and runs `core/scripts/windows-setup.ps1`: turns on WHPX with `dism`, and installs the TAP driver of OpenVPN. That driver is only included if the digital signature of OpenVPN is valid (checked in the bundle script).
- Linux (.deb/.rpm postinst or "Set up now" via pkexec): `core/scripts/linux-setup.sh`. Gives the **logged-in** user access to `/dev/kvm` and USB devices (systemd-logind `uaccess`), and allows qemu-bridge-helper for all bridges (`allow all`). That is broader than needed for one bridge, but needed to work without questions; on a shared server you can restrict `/etc/qemu/bridge.conf`.
- macOS: socket_vmnet is copied to `/Library/Application Support/YorVM` (only root can change it) and runs as a launchd service per network card; the socket is only usable for the group `staff`.
- Scripts that need administrator rights are placed in their own temporary folder with a random name and deleted afterwards.

## USB on Windows and helper tools in the VM

- **UsbDk** (Red Hat/Daynix, Apache-2.0) is only bundled if its digital signature is valid. It only lends devices that you tick yourself; when you untick them or stop the VM, YorVM closes `usbredirect` and Windows gets the device back. `usbredirect` only connects to QEMU on `127.0.0.1`.
- **virtio-win CD**: directly from fedorapeople.org (HTTPS), only kept if it is a valid CD. It is attached read-only to Windows VMs.
- **YorVM station** (YORVMTOOLS) in Windows VMs is read-only. It contains the script and the WebDAV addresses (with token) of the shared folders of *that* VM. In the guest the script registers two scheduled tasks: drivers (as SYSTEM, disappears once the drivers are on it) and shared folders (as a normal user, at sign-in). Log: `C:\ProgramData\YorVM\yorvm-guest.log`.

## Bridged over wifi (Linux) and USB sticks (macOS)

- `yorvm-wifibridge` only gets `CAP_NET_RAW` (no root), via `setcap` in the system setting. The installed copy is in `/usr/local/libexec/yorvm/` (only root can change it). It only connects to a switch on `127.0.0.1` and only passes on IPv4.
- macOS: for a USB stick in a VM, YorVM detaches the stick and temporarily gives the user access to that one disk device (`/dev/diskN`), after a macOS password window. After removal macOS creates the device again with the normal rights.
