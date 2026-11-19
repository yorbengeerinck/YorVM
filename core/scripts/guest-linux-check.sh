#!/bin/sh
# YorVM-controle in een Linux-VM: zit alles van YorVM erin en werkt het?
# Uitvoeren als de aangemelde gebruiker:  sh /media/$USER/YORVMTOOLS/yorvm-check.sh
# Bij elke nieuwe functie komt hier een controle bij.
ok=0; fout=0
res() { # $1 uitslag (OK/FOUT/OVERGESLAGEN) $2 test $3 info
  printf '%-13s %-40s %s\n' "$1" "$2" "$3"
  case "$1" in OK) ok=$((ok + 1)) ;; FOUT) fout=$((fout + 1)) ;; esac
}
has() { command -v "$1" >/dev/null 2>&1; }

[ -d /sys/module/virtio_gpu ] && res OK "Beelddriver (virtio-gpu)" "geladen" || res FOUT "Beelddriver (virtio-gpu)" "module virtio_gpu niet geladen"
if [ -e /dev/virtio-ports/com.redhat.spice.0 ]; then
  if pgrep -x spice-vdagent >/dev/null 2>&1 || pgrep -x spice-vdagentd >/dev/null 2>&1; then res OK "Klembord (spice-vdagent)" "draait"
  else res FOUT "Klembord (spice-vdagent)" "installeer en start spice-vdagent"; fi
else res OVERGESLAGEN "Klembord (spice-vdagent)" "gedeeld klembord staat uit voor deze VM"; fi
if [ -e /dev/virtio-ports/org.yorvm.seamless.0 ]; then
  [ -w /dev/virtio-ports/org.yorvm.seamless.0 ] && res OK "Seamless-poort" "beschrijfbaar" || res FOUT "Seamless-poort" "geen schrijfrecht: sudo sh installeer-linux.sh"
  [ -x /usr/local/bin/yorvm-seamless ] && res OK "Seamless-agent geinstalleerd" "/usr/local/bin/yorvm-seamless" || res FOUT "Seamless-agent geinstalleerd" "sudo sh installeer-linux.sh"
  pgrep -f yorvm-seamless >/dev/null 2>&1 && res OK "Seamless-agent draait" "" || res FOUT "Seamless-agent draait" "meld je af en weer aan"
  case "${XDG_SESSION_TYPE:-}" in
    x11) res OK "Sessie X11" "" ;;
    wayland) res FOUT "Sessie X11" "Wayland: seamless vraagt een X11-sessie (Ubuntu 25.10+ heeft GNOME alleen op Wayland: installeer xfce4, kies Xfce Session)" ;;
    *) res OVERGESLAGEN "Sessie X11" "onbekend (${XDG_SESSION_TYPE:-leeg})" ;;
  esac
  has xprop && has xwininfo && res OK "x11-utils (xprop, xwininfo)" "" || res FOUT "x11-utils (xprop, xwininfo)" "sudo apt install x11-utils"
else res OVERGESLAGEN "Seamless" "geen seamless-poort (VM niet in de app gestart?)"; fi
if has xrandr && [ -n "${DISPLAY:-}" ] && [ "${XDG_SESSION_TYPE:-}" != wayland ]; then
  n=$(xrandr --listmonitors 2>/dev/null | head -n 1 | sed 's/[^0-9]//g')
  res OK "Schermen (xrandr)" "${n:-?} actief; uitbreiden/dupliceren per scherm in YorVM"
elif has gdctl; then
  res OK "Schermen (gdctl, GNOME)" "uitbreiden/dupliceren per scherm in YorVM"
elif [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
  res FOUT "Schermen" "xrandr of gdctl ontbreekt: sudo apt install x11-xserver-utils"
else
  res OVERGESLAGEN "Schermen" "geen grafisch bureaublad (in een tekstconsole tonen alle schermen hetzelfde)"
fi
found=0
for t in /sys/bus/virtio/drivers/9pnet_virtio/virtio*/mount_tag; do
  [ -f "$t" ] || continue
  tag=$(tr -d '\000' < "$t"); found=1
  mountpoint -q "/mnt/$tag" && res OK "Gedeelde map: $tag" "/mnt/$tag" || res FOUT "Gedeelde map: $tag" "niet gekoppeld (yorvm-shares.service)"
done
[ "$found" = 0 ] && res OVERGESLAGEN "Gedeelde mappen (9p)" "geen 9p-mappen (Windows-host gebruikt WebDAV)"
if pgrep -x sshd >/dev/null 2>&1; then res OK "SSH-server (Terminal (SSH) in YorVM)" "draait"
else res FOUT "SSH-server (Terminal (SSH) in YorVM)" "sudo apt install openssh-server"; fi
pgrep -x qemu-ga >/dev/null 2>&1 && res OK "QEMU-guest-agent" "draait" || res OVERGESLAGEN "QEMU-guest-agent" "niet actief"
echo "Resultaat: $ok in orde, $fout fout."
