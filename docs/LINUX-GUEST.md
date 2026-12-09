# Linux VM: YorVM helper tools

What this is, how you install it and what works. For Windows VMs the similar
story is in docs/TESTLIST-ALL.md (4a) and docs/BUGS.md.

## The YorVM station

Every VM gets a small, read-only USB stick with the label `YORVMTOOLS` when it
starts (since F57 also Linux VMs without shared folders). For an existing VM the
stick comes at the next start. Contents for Linux:

| File | What it does |
|---|---|
| `install-linux.sh` | installs the helper tools (below) |
| `yorvm-check.sh` | checks whether everything is in order and makes a report |
| `yorvm-seamless.sh` | the agent for seamless and the screen layout (placed by the install script) |
| `shares.txt` | list of shared folders (only with WebDAV) |
| `LEESMIJ.txt` | short explanation (Dutch) |

In the VM the stick shows up as an extra disk (`lsblk` shows `sda` of about 504 MB,
with the partition `sda1`). Many desktops mount it automatically under
`/media/<user>/YORVMTOOLS/`. Otherwise:

```
sudo mkdir -p /mnt/yorvm && sudo mount -o ro /dev/sda1 /mnt/yorvm
```

The installation CD (`sr0`, usually a few GB) is something else and can stay in.

## First: does the VM have a desktop?

Seamless, Tear off window and the screen layout (extend, duplicate, off) only
work with a graphical desktop. Ubuntu Server has none and stays in a text console:
`yorvm-check.sh` then reports "no graphical desktop" for Screens and
"unknown (empty)" for Session X11. Then install a desktop first:

```
sudo apt install ubuntu-desktop-minimal
sudo reboot
```

That is a large download (a few GB). Note: **Ubuntu 25.10 and newer (so also
26.04) no longer have "Ubuntu on Xorg"**. GNOME there only runs on
Wayland, and then Seamless and Tear off window do not work (Wayland does not
release the window list). For Seamless therefore choose a desktop that does
X11, such as Xfce:

```
sudo apt install xfce4
sudo reboot
```

On the login screen choose "Xfce Session" via the gear icon. On Ubuntu 24.04 and
older "Ubuntu on Xorg" still works. On a text console without a desktop the
automatic resolution does not work reliably (see F58).

## Other packages

`yorvm-check.sh` reports FAIL if these are missing:

```
sudo apt install spice-vdagent openssh-server
```

`spice-vdagent` is for the shared clipboard, `openssh-server` for the
"Terminal (SSH)" button. Automatically installed VMs (Ubuntu or Debian via YorVM)
get them by themselves; a VM you installed by hand does not.

## Installing

```
sudo apt install x11-utils x11-xserver-utils
sudo sh /media/$USER/YORVMTOOLS/install-linux.sh
```

Then log out and log in again. For seamless choose an X11 session on the login
screen (Xfce Session, see above). The script:

- puts `yorvm-seamless` in `/usr/local/bin` and starts it at sign-in;
- gives the user access to the seamless port (udev rule);
- reports which packages are still missing (`x11-utils` for `xprop` and `xwininfo`,
  `x11-xserver-utils` for `xrandr`).

Check: `sh /media/$USER/YORVMTOOLS/yorvm-check.sh`. A line with FAIL
is an open task.

## What works where

| Feature | X11 | Wayland (GNOME) |
|---|---|---|
| Screen layout (extend, duplicate, off per screen) | yes (xrandr) | yes (gdctl) |
| Tear off window and Seamless | yes | no, not yet (Wayland does not release the window list) |
| Clipboard (spice-vdagent) | yes | yes |

On Wayland the app says this honestly (parity rule, docs/PARITY.md).

## Common problems

- **No `sda` in `lsblk`:** the VM still runs an old YorVM or has not been restarted
  since F57. Shut the VM down and start it again.
- **`install-linux.sh` not found:** the station is not attached, see above (`mount`).
- **Forgotten password:** YorVM does not keep it (it is deliberately deleted after the
  automatic installation). Make a new VM with a password you write down, or reset it via
  GRUB's recovery mode.
- **Seamless does nothing:** check with `yorvm-check.sh` whether the port, the agent and
  `x11-utils` are in order, and whether you are in an X11 session.
- **More information on an error:** the end of `%APPDATA%\YorVM\vms\<id>\qemu.log` on the host and the output of `yorvm-check.sh`.
