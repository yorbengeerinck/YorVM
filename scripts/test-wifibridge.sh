#!/usr/bin/env bash
# End-to-end test of bridged-via-wifi (Linux, as root).
# Recreates a wifi access point in its own network namespace:
#  - DHCP server (dnsmasq) like a home router
#  - a filter that, just like real wifi, only lets through frames with the MAC address of the
#    "wifi card"
# An empty VM (iPXE) asks for an address via YorVM's wifibridge.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$ROOT/target/debug"
NS=yvap; WL=yvwl0; AP=yvap0
cleanup() {
  [ -n "${HELPER:-}" ] && kill "$HELPER" 2>/dev/null || true
  [ -n "${QEMU:-}" ] && kill "$QEMU" 2>/dev/null || true
  [ -n "${SWITCH:-}" ] && kill "$SWITCH" 2>/dev/null || true
  ip netns del $NS 2>/dev/null || true
  ip link del $WL 2>/dev/null || true
}
trap cleanup EXIT
cleanup
ip netns add $NS
ip link add $WL type veth peer name $AP
ip link set $AP netns $NS
ip link set $WL up
ip -n $NS addr add 192.168.77.1/24 dev $AP
ip -n $NS link set $AP up
# As with real wifi hardware: frames arrive with a full checksum
# (with a virtual veth card the kernel would otherwise calculate it later).
ip netns exec $NS ethtool -K $AP tx off >/dev/null 2>&1 || true
WLMAC=$(cat /sys/class/net/$WL/address)
# "Wifi": only frames from the wifi card itself
ip netns exec $NS nft -f - <<NFT
table netdev wifi {
  chain in {
    type filter hook ingress device $AP priority 0;
    ether saddr != $WLMAC counter drop
  }
}
NFT
LOG=$(mktemp)
ip netns exec $NS dnsmasq --no-daemon --interface=$AP --bind-interfaces --port=0 \
  --dhcp-range=192.168.77.100,192.168.77.150,1h --log-dhcp --dhcp-leasefile=/dev/null >"$LOG" 2>&1 &
# Switch (as in YorVM) via a small helper of the test binary
PORTFILE=$(mktemp)
"$BIN/yorvm-cli" switch >"$PORTFILE" &
SWITCH=$!
for i in $(seq 1 50); do [ -s "$PORTFILE" ] && break; sleep 0.1; done
PORT=$(head -1 "$PORTFILE")
YORVM_DEBUG=1 "$BIN/yorvm-wifibridge" --iface $WL --switch 127.0.0.1:$PORT &
HELPER=$!
VMMAC=52:54:00:77:00:01
qemu-system-x86_64 -machine q35 -m 256 -display none -nodefaults -vga none \
  -netdev stream,id=n0,server=off,addr.type=inet,addr.host=127.0.0.1,addr.port=$PORT \
  -device virtio-net-pci,netdev=n0,mac=$VMMAC -boot n &
QEMU=$!
(timeout 15 tcpdump -n -e -c 6 -i $WL "udp port 67 or udp port 68" >/tmp/td.txt 2>&1 &)
for i in $(seq 1 90); do
  if grep -q "DHCPACK.*$VMMAC" "$LOG"; then
    echo "OK: the VM got an address from the 'router' via the wifi bridge:"
    grep "DHCPACK.*$VMMAC" "$LOG" | head -1
    DROPS=$(ip netns exec $NS nft list ruleset | grep -o 'packets [0-9]*' | head -1)
    echo "Frames with a foreign MAC blocked by the 'wifi': $DROPS"
    exit 0
  fi
  sleep 1
done
echo "FAILED: no DHCPACK for $VMMAC"; grep -E "DHCP(DISCOVER|OFFER|REQUEST|ACK|NAK)" "$LOG"; ip netns exec $NS nft list ruleset | grep counter; exit 1
