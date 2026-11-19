# Linux-VM: YorVM-hulpprogramma's

Wat dit is, hoe je het installeert en wat er werkt. Voor Windows-VM's staat het
vergelijkbare verhaal in docs/TESTLIJST-ALLES.md (4a) en docs/FOUTEN.md.

## Het YorVM-station

Elke VM krijgt bij het starten een kleine, alleen-lezen USB-stick met het label
`YORVMTOOLS` (sinds F57 ook Linux-VM's zonder gedeelde mappen). Voor een
bestaande VM komt de stick bij de eerstvolgende start. Inhoud voor Linux:

| Bestand | Wat het doet |
|---|---|
| `installeer-linux.sh` | installeert de hulpprogramma's (hieronder) |
| `yorvm-check.sh` | controleert of alles goed staat en maakt een rapport |
| `yorvm-seamless.sh` | de agent voor seamless en de schermindeling (wordt door het installatiescript geplaatst) |
| `shares.txt` | lijst gedeelde mappen (alleen bij WebDAV) |
| `LEESMIJ.txt` | korte uitleg |

In de VM staat de stick als een extra schijf (`lsblk` toont `sda` van ongeveer 504 MB,
met de partitie `sda1`). Veel bureaubladen koppelen ze vanzelf aan onder
`/media/<gebruiker>/YORVMTOOLS/`. Anders:

```
sudo mkdir -p /mnt/yorvm && sudo mount -o ro /dev/sda1 /mnt/yorvm
```

De installatie-cd (`sr0`, meestal enkele GB) is iets anders en kan blijven zitten.

## Eerst: heeft de VM een bureaublad?

Seamless, Venster lostrekken en de schermindeling (uitbreiden, dupliceren, uit)
werken alleen met een grafisch bureaublad. Ubuntu Server heeft er geen en blijft
in een tekstconsole: `yorvm-check.sh` meldt dan "geen grafisch bureaublad" bij
Schermen en "onbekend (leeg)" bij Sessie X11. Installeer dan eerst een bureaublad:

```
sudo apt install ubuntu-desktop-minimal
sudo reboot
```

Dat is een grote download (enkele GB). Let op: **Ubuntu 25.10 en nieuwer (dus
ook 26.04) hebben geen "Ubuntu on Xorg" meer**. GNOME draait daar alleen op
Wayland, en dan werken Seamless en Venster lostrekken niet (Wayland geeft de
vensterlijst niet vrij). Kies daarom voor Seamless een bureaublad dat wel X11
doet, zoals Xfce:

```
sudo apt install xfce4
sudo reboot
```

Kies op het inlogscherm via het tandwiel "Xfce Session". Op Ubuntu 24.04 en
ouder kan het wel met "Ubuntu on Xorg". Op een tekstconsole zonder bureaublad
werkt de automatische resolutie niet betrouwbaar (zie F58).

## Overige pakketten

`yorvm-check.sh` meldt FOUT als deze ontbreken:

```
sudo apt install spice-vdagent openssh-server
```

`spice-vdagent` is voor het gedeelde klembord, `openssh-server` voor de knop
"Terminal (SSH)". Automatisch geïnstalleerde VM's (Ubuntu of Debian via YorVM)
krijgen ze zelf; een VM die je met de hand installeerde niet.

## Installeren

```
sudo apt install x11-utils x11-xserver-utils
sudo sh /media/$USER/YORVMTOOLS/installeer-linux.sh
```

Daarna afmelden en aanmelden. Voor seamless kies je op het inlogscherm een
X11-sessie (Xfce Session, zie hierboven). Het script:

- zet `yorvm-seamless` in `/usr/local/bin` en start het bij het aanmelden;
- geeft de gebruiker toegang tot de seamless-poort (udev-regel);
- meldt welke pakketten nog ontbreken (`x11-utils` voor `xprop` en `xwininfo`,
  `x11-xserver-utils` voor `xrandr`).

Controleren: `sh /media/$USER/YORVMTOOLS/yorvm-check.sh`. Een regel met FOUT
is een open taak.

## Wat werkt waar

| Functie | X11 | Wayland (GNOME) |
|---|---|---|
| Schermindeling (uitbreiden, dupliceren, uit per scherm) | ja (xrandr) | ja (gdctl) |
| Venster lostrekken en Seamless | ja | nee, nog niet (Wayland geeft de vensterlijst niet vrij) |
| Klembord (spice-vdagent) | ja | ja |

Op Wayland zegt de app dit eerlijk (pariteitsregel, docs/PARITEIT.md).

## Veelvoorkomende problemen

- **Geen `sda` in `lsblk`:** de VM draait nog met een oude YorVM of is niet
  opnieuw gestart sinds F57. Sluit de VM af en start ze opnieuw.
- **`installeer-linux.sh` niet gevonden:** het station is niet aangekoppeld, zie
  hierboven (`mount`).
- **Wachtwoord vergeten:** YorVM bewaart het niet (het wordt na de automatische
  installatie bewust gewist). Maak een nieuwe VM met een wachtwoord dat je
  noteert, of reset het via de herstelmodus van GRUB.
- **Seamless doet niets:** controleer met `yorvm-check.sh` of de poort,
  de agent en `x11-utils` in orde zijn, en of je in een X11-sessie zit.
- **Meer informatie bij een fout:** het einde van `%APPDATA%\YorVM\vms\<id>\qemu.log` op de host en de uitvoer van `yorvm-check.sh`.
