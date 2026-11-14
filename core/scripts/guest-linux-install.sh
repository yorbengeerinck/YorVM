#!/bin/sh
# YorVM: hulpprogramma's in een Linux-VM installeren. Uitvoeren als root vanaf
# het YorVM-station:  sudo sh /media/$USER/YORVMTOOLS/installeer-linux.sh
set -e
d=$(dirname "$0")
install -m 755 "$d/yorvm-seamless.sh" /usr/local/bin/yorvm-seamless
# De seamless-poort mag door de aangemelde gebruiker beschreven worden.
echo 'SUBSYSTEM=="virtio-ports", ATTR{name}=="org.yorvm.seamless.0", MODE="0666"' > /etc/udev/rules.d/70-yorvm-seamless.rules
udevadm control --reload-rules 2>/dev/null || true
udevadm trigger --subsystem-match=virtio-ports 2>/dev/null || true
mkdir -p /etc/xdg/autostart
printf '[Desktop Entry]\nType=Application\nName=YorVM seamless\nExec=/usr/local/bin/yorvm-seamless\nNoDisplay=true\nX-GNOME-Autostart-enabled=true\n' > /etc/xdg/autostart/yorvm-seamless.desktop
command -v xprop >/dev/null 2>&1 && command -v xwininfo >/dev/null 2>&1 || echo "Let op: installeer het pakket x11-utils (xprop en xwininfo)."
command -v xrandr >/dev/null 2>&1 || command -v gdctl >/dev/null 2>&1 || echo "Let op: installeer x11-xserver-utils (xrandr) voor uitbreiden/dupliceren van schermen."
echo "Klaar. Meld je af en weer aan. Schermindeling werkt op X11 en GNOME (Wayland); seamless alleen op X11."
