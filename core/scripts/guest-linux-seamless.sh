#!/bin/sh
# YorVM agent for Linux guests. Two jobs over the virtio port of YorVM:
# 1. Screen layout: YorVM sends {"layout":["extend","mirror","off"]} (screen 2,
#    3, 4). The agent sets the monitors of the VM like a real PC:
#    own desktop (extend), same as screen 1 (duplicate) or off.
#    X11 via xrandr, GNOME on Wayland via gdctl.
# 2. Seamless (X11 only): every 0.2 s a line of JSON with the visible windows.
port=${YORVM_SEAMLESS_PORT:-/dev/virtio-ports/org.yorvm.seamless.0}

esc() { printf '%s' "$1" | tr -d '\000-\037' | sed 's/\\/\\\\/g; s/"/\\"/g' | cut -c1-200; }
num() { echo "$1" | sed -n "s/.*$2: *\([-0-9]*\).*/\1/p" | head -n 1; }

# Names of the outputs of the virtual graphics card, in order (Virtual-1, ...).
outputs_x11() { xrandr --query 2>/dev/null | awk '$2 == "connected" { print $1 }' | sort -V; }
outputs_gnome() { gdctl show 2>/dev/null | sed -n 's/^[^A-Za-z]*Monitor \([^ ]*\).*/\1/p' | sort -V | uniq; }

# Apply the layout.  = the modes for screens 2..n, separated by spaces.
apply_layout() {
  modes=$1
  if [ -n "$DISPLAY" ] && command -v xrandr >/dev/null 2>&1 && [ -z "$WAYLAND_DISPLAY" ]; then
    set -- $(outputs_x11)
    first=$1; prev=$1; i=0
    xrandr --output "$first" --auto --primary 2>/dev/null
    shift
    for out in "$@"; do
      i=$((i + 1))
      m=$(echo "$modes" | cut -d' ' -f"$i")
      case "$m" in
        mirror) xrandr --output "$out" --auto --same-as "$first" 2>/dev/null ;;
        off) xrandr --output "$out" --off 2>/dev/null ;;
        *) xrandr --output "$out" --auto --right-of "$prev" 2>/dev/null; prev=$out ;;
      esac
    done
  elif command -v gdctl >/dev/null 2>&1; then
    set -- $(outputs_gnome)
    first=$1; shift
    # Screen 1 plus the duplicated screens together form the first logical
    # screen; each extended screen goes to the right of the previous one.
    main="--logical-monitor --primary --monitor $first"
    rest=""; prev=$first; i=0
    for out in "$@"; do
      i=$((i + 1))
      m=$(echo "$modes" | cut -d' ' -f"$i")
      case "$m" in
        mirror) main="$main --monitor $out" ;;
        off) ;;
        *) rest="$rest --logical-monitor --monitor $out --right-of $prev"; prev=$out ;;
      esac
    done
    # shellcheck disable=SC2086
    gdctl set $main $rest >/dev/null 2>&1
  fi
}

# Read lines from YorVM (runs next to the seamless loop, on the same open port).
reader() {
  while IFS= read -r line; do
    case "$line" in
      *'"layout"'*)
        modes=$(printf '%s' "$line" | sed -n 's/.*"layout":\[\([^]]*\)\].*/\1/p' | tr -d '" ' | tr ',' ' ')
        apply_layout "$modes"
        ;;
    esac
  done
}

while [ ! -w "$port" ]; do sleep 5; done
# Open once for reading and writing: a virtio port allows only one opener.
exec 3<>"$port"
reader <&3 &

seamless=1
command -v xprop >/dev/null 2>&1 && command -v xwininfo >/dev/null 2>&1 && [ -n "$DISPLAY" ] || seamless=0
[ -n "$WAYLAND_DISPLAY" ] && seamless=0

while :; do
  if [ "$seamless" = 1 ]; then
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
      # Add the border and title bar of the window manager (otherwise the title bar is lost).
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
    printf '{"w":[%s]}\n' "$out" >&3 2>/dev/null || sleep 2
    [ -n "$YORVM_SEAMLESS_ONCE" ] && exit 0
    sleep 0.2
  else
    [ -n "$YORVM_SEAMLESS_ONCE" ] && exit 0
    sleep 5
  fi
done
