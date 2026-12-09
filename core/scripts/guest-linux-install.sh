#!/bin/sh
# YorVM: install the helper tools in a Linux VM. Run as root from
# the YorVM station:  sudo sh /media/$USER/YORVMTOOLS/install-linux.sh
set -e
d=$(dirname "$0")
install -m 755 "$d/yorvm-seamless.sh" /usr/local/bin/yorvm-seamless
# The seamless port may be written to by the logged-in user.
echo 'SUBSYSTEM=="virtio-ports", ATTR{name}=="org.yorvm.seamless.0", MODE="0666"' > /etc/udev/rules.d/70-yorvm-seamless.rules
udevadm control --reload-rules 2>/dev/null || true
udevadm trigger --subsystem-match=virtio-ports 2>/dev/null || true
mkdir -p /etc/xdg/autostart
printf '[Desktop Entry]\nType=Application\nName=YorVM seamless\nExec=/usr/local/bin/yorvm-seamless\nNoDisplay=true\nX-GNOME-Autostart-enabled=true\n' > /etc/xdg/autostart/yorvm-seamless.desktop
command -v xprop >/dev/null 2>&1 && command -v xwininfo >/dev/null 2>&1 || echo "Note: install the package x11-utils (xprop and xwininfo)."
command -v xrandr >/dev/null 2>&1 || command -v gdctl >/dev/null 2>&1 || echo "Note: install x11-xserver-utils (xrandr) to extend/duplicate screens."
echo "Done. Log out and back in. Screen layout works on X11 and GNOME (Wayland); seamless only on X11."
