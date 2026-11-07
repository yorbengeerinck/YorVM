#!/bin/sh
# YorVM: host klaarzetten voor virtuele machines (draait als root).
set -u
# KVM en USB-apparaten bruikbaar voor wie aan de computer ingelogd is
# (systemd-logind "uaccess"; geen groep, dus geen opnieuw inloggen nodig).
mkdir -p /etc/udev/rules.d
cat > /etc/udev/rules.d/70-yorvm.rules <<'RULES'
# YorVM: ingelogde gebruiker mag KVM en USB-apparaten aan VM's geven.
KERNEL=="kvm", TAG+="uaccess"
SUBSYSTEM=="usb", ENV{DEVTYPE}=="usb_device", TAG+="uaccess"
RULES
udevadm control --reload-rules 2>/dev/null || true
udevadm trigger --subsystem-match=misc --subsystem-match=usb 2>/dev/null || true
# Bridged netwerk: QEMU's hulpprogramma mag VM's aan een brug hangen.
for h in /usr/lib/qemu/qemu-bridge-helper /usr/libexec/qemu-bridge-helper /usr/lib/qemu-bridge-helper; do
  [ -f "$h" ] && chmod u+s "$h"
done
mkdir -p /etc/qemu
touch /etc/qemu/bridge.conf
grep -qx 'allow all' /etc/qemu/bridge.conf || echo 'allow all' >> /etc/qemu/bridge.conf
chmod 644 /etc/qemu/bridge.conf
# Bridged via wifi: hulpprogramma met alleen CAP_NET_RAW (geen root).
wb=""
for a in "$@"; do case "$a" in --wifibridge=*) wb="${a#--wifibridge=}" ;; esac; done
[ -z "$wb" ] && [ -x /usr/bin/yorvm-wifibridge ] && wb=/usr/bin/yorvm-wifibridge
if [ -n "$wb" ] && [ -x "$wb" ]; then
  install -D -o root -g root -m 755 "$wb" /usr/local/libexec/yorvm/yorvm-wifibridge
  setcap cap_net_raw+ep /usr/local/libexec/yorvm/yorvm-wifibridge 2>/dev/null || true
fi
# QEMU zelf (AppImage) en TPM voor Windows 11. Niet tijdens dpkg/rpm-installatie:
# dan houdt de pakketbeheerder de lock vast (het .deb-pakket regelt het via "depends").
case "${1:-}" in --postinst|configure|1|2) exit 0 ;; esac
if ! command -v qemu-img >/dev/null 2>&1; then
  if command -v apt-get >/dev/null 2>&1; then apt-get install -y qemu-system-x86 qemu-system-arm qemu-utils ovmf qemu-efi-aarch64 >/dev/null 2>&1 || true
  elif command -v dnf >/dev/null 2>&1; then dnf install -y qemu-kvm qemu-img edk2-ovmf >/dev/null 2>&1 || true
  elif command -v pacman >/dev/null 2>&1; then pacman -S --noconfirm qemu-full edk2-ovmf >/dev/null 2>&1 || true
  fi
fi
if ! command -v swtpm >/dev/null 2>&1; then
  if command -v apt-get >/dev/null 2>&1; then apt-get install -y swtpm swtpm-tools >/dev/null 2>&1 || true
  elif command -v dnf >/dev/null 2>&1; then dnf install -y swtpm swtpm-tools >/dev/null 2>&1 || true
  elif command -v pacman >/dev/null 2>&1; then pacman -S --noconfirm swtpm >/dev/null 2>&1 || true
  fi
fi
exit 0
