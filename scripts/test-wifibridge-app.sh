#!/usr/bin/env bash
# End-to-end test as a user would do it: system setting, then a VM with
# "Bridged: wifi" started via yorvm-cli (same code as the app). As root.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$ROOT/target/debug"
NS=yvap; WL=yvwl0; AP=yvap0
export YORVM_HOME=$(mktemp -d)
export YORVM_WIFI_IFACES=$WL   # the veth does not announce itself as wifi
cleanup() {
  [ -n "${CLI:-}" ] && kill "$CLI" 2>/dev/null || true
  pkill -f "yorvm-wifibridge --iface $WL" 2>/dev/null || true
  pkill -f "qemu-system-x86_64 -name Wifi" 2>/dev/null || true
  ip netns del $NS 2>/dev/null || true
  ip link del $WL 2>/dev/null || true
  rm -rf "$YORVM_HOME"
}
trap cleanup EXIT
cleanup 2>/dev/null; export YORVM_HOME=$(mktemp -d)
ip netns add $NS
ip link add $WL type veth peer name $AP
ip link set $AP netns $NS
ip link set $WL up
ip -n $NS addr add 192.168.77.1/24 dev $AP
ip -n $NS link set $AP up
ip netns exec $NS ethtool -K $AP tx off >/dev/null 2>&1 || true
WLMAC=$(cat /sys/class/net/$WL/address)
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

# 1. System setting (as "Set up now" or the .deb package does)
sh "$ROOT/core/scripts/linux-setup.sh" --wifibridge="$BIN/yorvm-wifibridge" >/dev/null
getcap /usr/local/libexec/yorvm/yorvm-wifibridge
# 2. VM with bridged via wifi
"$BIN/yorvm-cli" create linux-x86 "Wifi Test" >/dev/null
CFG="$YORVM_HOME/wifi-test/vm.json"
python3 - "$CFG" "$WL" <<'PY'
import json,sys
p,wl=sys.argv[1],sys.argv[2]; c=json.load(open(p)); c['network']={'bridged':wl}; c['memory_mb']=256; c['cpus']=1
json.dump(c,open(p,'w'))
PY
"$BIN/yorvm-cli" start wifi-test --headless >"$YORVM_HOME/cli.log" 2>&1 &
CLI=$!
for i in $(seq 1 90); do
  if grep -q "DHCPACK" "$LOG"; then
    echo "OK: VM (via YorVM, bridged over wifi) got an address:"; grep DHCPACK "$LOG" | head -1
    ip netns exec $NS nft list ruleset | grep -o 'packets [0-9]*' | sed 's/^/Foreign MAC blocked: /'
    exit 0
  fi
  if ! kill -0 $CLI 2>/dev/null; then echo "FAILED: yorvm-cli stopped"; cat "$YORVM_HOME/cli.log"; exit 1; fi
  sleep 1
done
echo "FAILED"; grep -E "DHCP(DISCOVER|OFFER)" "$LOG" | head -4; cat "$YORVM_HOME/cli.log"; exit 1
