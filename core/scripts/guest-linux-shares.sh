#!/bin/sh
# YorVM: gedeelde mappen koppelen onder /mnt/<naam>. Draait bij elke start
# (systemd: yorvm-shares.service).
#  1. virtio-9p (snelst): als de computer onder Linux of macOS draait
#  2. WebDAV: als de computer onder Windows draait (daar bestaat 9p niet);
#     de lijst staat op het YorVM-station (label YORVMTOOLS)
found=0
for t in /sys/bus/virtio/drivers/9pnet_virtio/virtio*/mount_tag; do
  [ -f "$t" ] || continue
  tag=$(tr -d '\000' < "$t")
  [ -n "$tag" ] || continue
  found=1
  mkdir -p "/mnt/$tag"
  mountpoint -q "/mnt/$tag" || mount -t 9p -o trans=virtio,version=9p2000.L,msize=262144 "$tag" "/mnt/$tag" || true
done
[ "$found" = 1 ] && exit 0

dev=/dev/disk/by-label/YORVMTOOLS
[ -e "$dev" ] || exit 0
command -v mount.davfs >/dev/null 2>&1 || exit 0
mkdir -p /run/yorvm-tools
mountpoint -q /run/yorvm-tools || mount -o ro "$dev" /run/yorvm-tools || exit 0
[ -f /run/yorvm-tools/shares.txt ] || exit 0
# Geen wachtwoord vragen (de link bevat al een geheim token).
grep -q '^ask_auth' /etc/davfs2/davfs2.conf 2>/dev/null || echo 'ask_auth 0' >> /etc/davfs2/davfs2.conf
user=$(getent passwd 1000 | cut -d: -f1)
while read -r name url; do
  [ -n "$name" ] && [ -n "$url" ] || continue
  mkdir -p "/mnt/$name"
  mountpoint -q "/mnt/$name" && continue
  if [ -n "$user" ]; then
    mount -t davfs -o "uid=$user,gid=$(id -g "$user")" "$url" "/mnt/$name" </dev/null || true
  else
    mount -t davfs "$url" "/mnt/$name" </dev/null || true
  fi
done < /run/yorvm-tools/shares.txt
umount /run/yorvm-tools 2>/dev/null || true
exit 0
