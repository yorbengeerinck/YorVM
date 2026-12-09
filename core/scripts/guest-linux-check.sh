#!/bin/sh
# YorVM check inside a Linux VM: is everything of YorVM in there and does it work?
# Run as the logged-in user:  sh /media/$USER/YORVMTOOLS/yorvm-check.sh
# Every new feature adds a check here.
ok=0; failed=0
res() { # $1 result (OK/FAIL/SKIPPED) $2 test $3 info
  printf '%-13s %-40s %s\n' "$1" "$2" "$3"
  case "$1" in OK) ok=$((ok + 1)) ;; FAIL) failed=$((failed + 1)) ;; esac
}
has() { command -v "$1" >/dev/null 2>&1; }

[ -d /sys/module/virtio_gpu ] && res OK "Display driver (virtio-gpu)" "loaded" || res FAIL "Display driver (virtio-gpu)" "module virtio_gpu not loaded"
if [ -e /dev/virtio-ports/com.redhat.spice.0 ]; then
  if pgrep -x spice-vdagent >/dev/null 2>&1 || pgrep -x spice-vdagentd >/dev/null 2>&1; then res OK "Clipboard (spice-vdagent)" "running"
  else res FAIL "Clipboard (spice-vdagent)" "install and start spice-vdagent"; fi
else res SKIPPED "Clipboard (spice-vdagent)" "shared clipboard is off for this VM"; fi
if [ -e /dev/virtio-ports/org.yorvm.seamless.0 ]; then
  [ -w /dev/virtio-ports/org.yorvm.seamless.0 ] && res OK "Seamless port" "writable" || res FAIL "Seamless port" "no write permission: sudo sh install-linux.sh"
  [ -x /usr/local/bin/yorvm-seamless ] && res OK "Seamless agent installed" "/usr/local/bin/yorvm-seamless" || res FAIL "Seamless agent installed" "sudo sh install-linux.sh"
  pgrep -f yorvm-seamless >/dev/null 2>&1 && res OK "Seamless agent running" "" || res FAIL "Seamless agent running" "log out and back in"
  case "${XDG_SESSION_TYPE:-}" in
    x11) res OK "Session X11" "" ;;
    wayland) res FAIL "Session X11" "Wayland: seamless needs an X11 session (Ubuntu 25.10+ has GNOME only on Wayland: install xfce4, choose Xfce Session)" ;;
    *) res SKIPPED "Session X11" "unknown (${XDG_SESSION_TYPE:-empty})" ;;
  esac
  has xprop && has xwininfo && res OK "x11-utils (xprop, xwininfo)" "" || res FAIL "x11-utils (xprop, xwininfo)" "sudo apt install x11-utils"
else res SKIPPED "Seamless" "no seamless port (VM not started in the app?)"; fi
if has xrandr && [ -n "${DISPLAY:-}" ] && [ "${XDG_SESSION_TYPE:-}" != wayland ]; then
  n=$(xrandr --listmonitors 2>/dev/null | head -n 1 | sed 's/[^0-9]//g')
  res OK "Screens (xrandr)" "${n:-?} active; extend/duplicate per screen in YorVM"
elif has gdctl; then
  res OK "Screens (gdctl, GNOME)" "extend/duplicate per screen in YorVM"
elif [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
  res FAIL "Screens" "xrandr or gdctl is missing: sudo apt install x11-xserver-utils"
else
  res SKIPPED "Screens" "no graphical desktop (in a text console all screens show the same)"
fi
found=0
for t in /sys/bus/virtio/drivers/9pnet_virtio/virtio*/mount_tag; do
  [ -f "$t" ] || continue
  tag=$(tr -d '\000' < "$t"); found=1
  mountpoint -q "/mnt/$tag" && res OK "Shared folder: $tag" "/mnt/$tag" || res FAIL "Shared folder: $tag" "not mounted (yorvm-shares.service)"
done
[ "$found" = 0 ] && res SKIPPED "Shared folders (9p)" "no 9p folders (Windows host uses WebDAV)"
if pgrep -x sshd >/dev/null 2>&1; then res OK "SSH server (Terminal (SSH) in YorVM)" "running"
else res FAIL "SSH server (Terminal (SSH) in YorVM)" "sudo apt install openssh-server"; fi
pgrep -x qemu-ga >/dev/null 2>&1 && res OK "QEMU guest agent" "running" || res SKIPPED "QEMU guest agent" "not active"
echo "Result: $ok OK, $failed failed."
