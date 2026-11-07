#!/bin/sh
# YorVM: alle gedeelde mappen (virtio-9p) koppelen onder /mnt/<naam>.
# Draait bij elke start (systemd: yorvm-shares.service).
for t in /sys/bus/virtio/drivers/9pnet_virtio/virtio*/mount_tag; do
  [ -f "$t" ] || continue
  tag=$(tr -d '\000' < "$t")
  [ -n "$tag" ] || continue
  mkdir -p "/mnt/$tag"
  mountpoint -q "/mnt/$tag" || mount -t 9p -o trans=virtio,version=9p2000.L,msize=262144 "$tag" "/mnt/$tag" || true
done
exit 0
