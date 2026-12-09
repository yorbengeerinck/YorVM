#!/bin/sh
set -eu
dev="$1"; br="$2"
command -v nmcli >/dev/null 2>&1 || { echo "NetworkManager (nmcli) is missing" >&2; exit 3; }
if ! nmcli -t -f NAME con show | grep -qx "$br"; then
  nmcli con add type bridge ifname "$br" con-name "$br" bridge.stp no >/dev/null
  nmcli con add type bridge-slave ifname "$dev" master "$br" con-name "$br-$dev" >/dev/null
fi
nmcli con up "$br" >/dev/null
nmcli con up "$br-$dev" >/dev/null
