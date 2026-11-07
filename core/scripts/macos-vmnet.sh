#!/bin/sh
set -eu
src="$1"; ifname="$2"
dir="/Library/Application Support/YorVM"
mkdir -p "$dir" /var/run/yorvm
# Binary naar een plek die alleen root kan wijzigen (draait als root).
install -o root -g wheel -m 755 "$src" "$dir/socket_vmnet"
label="app.yorvm.vmnet.$ifname"
plist="/Library/LaunchDaemons/$label.plist"
cat > "$plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>$label</string>
  <key>ProgramArguments</key><array>
    <string>$dir/socket_vmnet</string>
    <string>--vmnet-mode=bridged</string>
    <string>--vmnet-interface=$ifname</string>
    <string>--socket-group=staff</string>
    <string>/var/run/yorvm/vmnet.$ifname.sock</string>
  </array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
</dict></plist>
PLIST
chown root:wheel "$plist"; chmod 644 "$plist"
launchctl bootout system "$plist" 2>/dev/null || true
launchctl bootstrap system "$plist"
