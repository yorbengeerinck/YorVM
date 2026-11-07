# Beveiliging

## Een kwetsbaarheid melden

Meld beveiligingsproblemen **niet** in een openbaar issue. Gebruik in plaats daarvan
**Security → Report a vulnerability** op GitHub (privé melden). Je krijgt binnen
7 dagen een reactie.

## Hoe YorVM up-to-date en veilig blijft

| Wat | Hoe |
|---|---|
| Rust-bibliotheken | `cargo-deny` controleert elke dag op bekende kwetsbaarheden (RustSec), onveilige bronnen en licenties. Dependabot opent automatisch update-PR's. |
| JavaScript (noVNC, Tauri CLI) | `npm audit` elke dag en bij elke build; Dependabot houdt `package.json` bij. noVNC wordt bij elke build uit npm gekopieerd, niet met de hand. |
| GitHub Actions | Vastgepind op exacte commits (geen verschuivende tags); Dependabot werkt ze bij; `zizmor` controleert de workflows zelf. |
| QEMU (meegeleverd in de installers) | Wordt bij elke build opnieuw opgehaald uit Homebrew (macOS) en Chocolatey (Windows), dus elke release bevat de nieuwste QEMU. Linux gebruikt de QEMU van de distributie (bijgewerkt door de pakketbeheerder). |
| Bouwomgeving | GitHub-runners met de nieuwste images; het `GITHUB_TOKEN` krijgt standaard alleen leesrechten. |

## Bekende, geaccepteerde meldingen

Zie `deny.toml`. Elke uitzondering staat erin met een reden. Op dit moment:

- `RUSTSEC-2024-0370` (proc-macro-error, niet meer onderhouden) en `RUSTSEC-2024-0429` (glib 0.18):
  komen binnen via de GTK3-bindings die Tauri op Linux gebruikt. Geen kwetsbaarheid in YorVM's
  gebruik; verdwijnen zodra Tauri overstapt op GTK4.

## Ontwerpkeuzes voor veiligheid in de app

- Het VM-scherm (VNC) luistert alleen op `127.0.0.1`, met een willekeurig wachtwoord per start.
- QMP (beheer van QEMU) luistert alleen op `127.0.0.1`.
- Port forwarding is standaard alleen lokaal; blootstellen aan het netwerk is een bewuste keuze per regel.
- Snapshotnamen en paden worden gevalideerd voordat ze naar QEMU gaan.
- Geen telemetrie, geen account, geen netwerkverkeer naar YorVM-servers.

## Golf 2: bewuste keuzes

- **Gedeelde mappen (WebDAV)** luisteren alleen op `127.0.0.1`. Elke URL begint met een geheim token van 128 bit per VM (`share-token` in de VM-map). Zonder token geeft de server niets terug. Alleen-lezen mappen weigeren elke schrijfopdracht. Uit de map breken (`../`) wordt geweigerd.
- **YorNet-switches** luisteren alleen op `127.0.0.1`. Een ander programma op dezelfde pc zou zich kunnen aansluiten (zoals bij elke lokale dienst). Een virtueel netwerk is geen grens tegen software die al op je pc draait.
- **Versleutelde VM's**: qcow2 met LUKS (AES-256-XTS, PBKDF2 met ~2 s rekentijd per poging). Het wachtwoord staat nooit in een configuratiebestand of op een opdrachtregel. Het gaat via een tijdelijk bestand (alleen leesbaar voor jou), dat gewist wordt zodra QEMU het gelezen heeft. Zolang de VM draait, staat het in het geheugen van YorVM, zodat een herstart in de VM werkt. De TPM-staat en de UEFI-variabelen zijn (nog) niet versleuteld.
- **Automatische installatie**: Linux krijgt een SHA-512-crypt-hash, nooit het wachtwoord zelf. Windows vereist zijn eigen codering (base64, geen echte beveiliging). Alle installatiebestanden worden gewist bij de eerste start na de installatie.
- **Updates** zijn ondertekend (minisign/ed25519). De app installeert alleen een update met een geldige handtekening van de YorVM-sleutel. De geheime sleutel staat nooit in de repository.

## Automatische systeeminstelling

- De Windows-installer draait als beheerder (installMode perMachine) en voert `core/scripts/windows-setup.ps1` uit: WHPX aanzetten met `dism`, en de TAP-driver van OpenVPN installeren. Die driver gaat alleen mee als de digitale handtekening van OpenVPN klopt (gecontroleerd in het bundelscript).
- Linux (.deb/.rpm postinst of "Nu regelen" via pkexec): `core/scripts/linux-setup.sh`. Geeft de **ingelogde** gebruiker toegang tot `/dev/kvm` en USB-apparaten (systemd-logind `uaccess`), en staat qemu-bridge-helper toe voor alle bruggen (`allow all`). Dat is ruimer dan nodig voor één brug, maar nodig om zonder vragen te werken; op een gedeelde server kun je `/etc/qemu/bridge.conf` beperken.
- macOS: socket_vmnet wordt naar `/Library/Application Support/YorVM` gekopieerd (alleen root kan het wijzigen) en draait als launchd-dienst per netwerkkaart; de socket is alleen bruikbaar voor de groep `staff`.
- Scripts voor beheerdersrechten worden in een eigen tijdelijke map met willekeurige naam gezet en daarna gewist.

## USB op Windows en hulpprogramma's in de VM

- **UsbDk** (Red Hat/Daynix, Apache-2.0) wordt alleen meegebundeld als de digitale handtekening klopt. Het leent alleen apparaten uit die je zelf aanvinkt; bij uitvinken of stoppen van de VM sluit YorVM `usbredirect` en krijgt Windows het apparaat terug. `usbredirect` verbindt alleen met QEMU op `127.0.0.1`.
- **virtio-win-cd**: rechtstreeks van fedorapeople.org (HTTPS), alleen bewaard als het een geldige cd is. Wordt alleen-lezen aan Windows-VM's gehangen.
- **YorVM-station** (YORVMTOOLS) in Windows-VM's is alleen-lezen. Het bevat het script en de WebDAV-adressen (met token) van de gedeelde mappen van díe VM. In de guest registreert het script twee geplande taken: drivers (als SYSTEM, verdwijnt zodra de drivers erop staan) en gedeelde mappen (als gewone gebruiker, bij aanmelden). Log: `C:\ProgramData\YorVM\yorvm-guest.log`.

## Bridged via wifi (Linux) en USB-sticks (macOS)

- `yorvm-wifibridge` krijgt alleen `CAP_NET_RAW` (geen root), via `setcap` in de systeeminstelling. Het geïnstalleerde exemplaar staat in `/usr/local/libexec/yorvm/` (alleen root kan het wijzigen). Het verbindt alleen met een switch op `127.0.0.1` en geeft alleen IPv4 door.
- macOS: voor een USB-stick in een VM koppelt YorVM de stick los en geeft het de gebruiker tijdelijk toegang tot dat ene schijfapparaat (`/dev/diskN`), na een wachtwoordvenster van macOS. Na uittrekken maakt macOS het apparaat opnieuw aan met de gewone rechten.
