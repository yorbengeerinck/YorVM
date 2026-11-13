#!/bin/sh
# YorVM seamless-agent voor Linux-guests (X11). Schrijft elke 0,2 s een regel
# JSON met de zichtbare vensters (van boven naar onder) naar de virtio-poort
# van YorVM. Wayland laat vensterposities niet uitlezen en wordt niet ondersteund.
port=${YORVM_SEAMLESS_PORT:-/dev/virtio-ports/org.yorvm.seamless.0}
command -v xprop >/dev/null 2>&1 || exit 0
command -v xwininfo >/dev/null 2>&1 || exit 0
[ -n "$DISPLAY" ] || exit 0

esc() { printf '%s' "$1" | tr -d '\000-\037' | sed 's/\\/\\\\/g; s/"/\\"/g' | cut -c1-200; }
num() { echo "$1" | sed -n "s/.*$2: *\([-0-9]*\).*/\1/p" | head -n 1; }

while :; do
  if [ ! -w "$port" ]; then sleep 5; continue; fi
  ids=$(xprop -root _NET_CLIENT_LIST_STACKING 2>/dev/null | sed -n 's/.*# //p' | tr -d ',')
  out=""
  n=0
  for id in $ids; do
    case "$(xprop -id "$id" _NET_WM_STATE 2>/dev/null)" in *_NET_WM_STATE_HIDDEN*) continue ;; esac
    case "$(xprop -id "$id" _NET_WM_WINDOW_TYPE 2>/dev/null)" in *DESKTOP*) continue ;; esac
    geo=$(xwininfo -id "$id" 2>/dev/null) || continue
    x=$(num "$geo" "Absolute upper-left X"); y=$(num "$geo" "Absolute upper-left Y")
    w=$(num "$geo" "Width"); h=$(num "$geo" "Height")
    [ -n "$x" ] && [ -n "$y" ] && [ "${w:-0}" -ge 2 ] && [ "${h:-0}" -ge 2 ] || continue
    # Rand en titelbalk van de vensterbeheerder erbij (anders valt de titelbalk weg).
    ext=$(xprop -id "$id" _NET_FRAME_EXTENTS 2>/dev/null | sed -n 's/.*= //p' | tr -d ' ')
    if [ -n "$ext" ]; then
      l=${ext%%,*}; r=${ext#*,}; t=${r#*,}; b=${t#*,}; r=${r%%,*}; t=${t%%,*}
      x=$((x - l)); y=$((y - t)); w=$((w + l + r)); h=$((h + t + b))
    fi
    # xprop toont " en \ zelf al geescaped: eerst terugzetten, dan voor JSON escapen.
    title=$(xprop -id "$id" _NET_WM_NAME 2>/dev/null | sed -n 's/^[^"]*"\(.*\)"$/\1/p' | sed 's/\\"/"/g; s/\\\\/\\/g')
    item=$(printf '{"id":%d,"x":%d,"y":%d,"w":%d,"h":%d,"t":"%s"}' "$id" "$x" "$y" "$w" "$h" "$(esc "$title")")
    out="$item${out:+,$out}"
    n=$((n + 1)); [ "$n" -ge 64 ] && break
  done
  printf '{"w":[%s]}\n' "$out" > "$port" 2>/dev/null || sleep 2
  [ -n "$YORVM_SEAMLESS_ONCE" ] && exit 0
  sleep 0.2
done
