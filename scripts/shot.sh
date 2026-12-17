#!/usr/bin/env bash
# shot.sh out.png [WxH] [seconds]: the real Seesaw window (target/debug/seesaw, GPU shaders and glass included) in a
# private headless GNOME Shell on its own D-Bus and Wayland display, then a screenshot of it. Nothing of the desktop
# session is touched. SEESAW_CONFIG=dir copies dir in as the config folder (ui.json patches and so on).
# SEESAW_BIN overrides the binary. Needs gnome-shell, dbus-run-session and python3-gobject.
set -euo pipefail
out=$(realpath -m "${1:?usage: shot.sh out.png [WxH] [seconds]}")
size=${2:-1280x800}
secs=${3:-4}
root=$(cd "$(dirname "$0")/.." && pwd)
bin=${SEESAW_BIN:-$root/target/debug/seesaw}
[ -x "$bin" ] || { echo "no $bin: cargo build -p seesaw" >&2; exit 1; }
scratch=$(mktemp -d "${TMPDIR:-/tmp}/seesaw-shot.XXXXXX")
chmod 700 "$scratch"
trap 'rm -rf "$scratch"' EXIT
mkdir -p "$scratch/run" "$scratch/config/glib-2.0/settings" "$scratch/data" "$scratch/cache" "$scratch/state"
chmod 700 "$scratch/run"
# The shell keeps its settings in a scratch keyfile, never the desktop's dconf; no welcome tour.
printf '[org/gnome/shell]\nwelcome-dialog-last-shown-version='"'"'999'"'"'\n' >"$scratch/config/glib-2.0/settings/keyfile"
[ -n "${SEESAW_CONFIG:-}" ] && cp -r "$SEESAW_CONFIG" "$scratch/config/seesaw"

# Inside the private bus: the shell, the app on its display, then the picture of the app's window alone. The Shell
# lets only a few bus names take screenshots; on our own bus we may own one (org.gnome.SettingsDaemon.MediaKeys).
export OUT=$out SIZE=$size SECS=$secs BIN=$bin SCRATCH=$scratch
XDG_RUNTIME_DIR=$scratch/run XDG_CONFIG_HOME=$scratch/config XDG_DATA_HOME=$scratch/data \
  XDG_CACHE_HOME=$scratch/cache XDG_STATE_HOME=$scratch/state GSETTINGS_BACKEND=keyfile dbus-run-session -- bash -c '
  display=seesaw-shot-$$
  gnome-shell --headless --no-x11 --virtual-monitor "$SIZE" --wayland-display "$display" >"$SCRATCH/shell.log" 2>&1 &
  shell=$!
  for _ in $(seq 100); do [ -S "$XDG_RUNTIME_DIR/$display" ] && break; sleep 0.1; done
  sleep 2
  WAYLAND_DISPLAY=$display REX_SERVER="" XDG_CONFIG_HOME=$SCRATCH/config \
    "$BIN" >"$SCRATCH/app.log" 2>&1 &
  app=$!
  sleep "$SECS"
  python3 -I - <<PY
import sys
from gi.repository import Gio, GLib
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
bus.call_sync("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "RequestName",
              GLib.Variant("(su)", ("org.gnome.SettingsDaemon.MediaKeys", 6)), None, 0, -1)
# Out of the overview the shell starts in, then a moment for the window to settle.
bus.call_sync("org.gnome.Shell", "/org/gnome/Shell", "org.freedesktop.DBus.Properties", "Set",
              GLib.Variant("(ssv)", ("org.gnome.Shell", "OverviewActive", GLib.Variant("b", False))), None, 0, -1)
import time
time.sleep(1.5)
ok, path = bus.call_sync("org.gnome.Shell.Screenshot", "/org/gnome/Shell/Screenshot", "org.gnome.Shell.Screenshot",
                         "ScreenshotWindow", GLib.Variant("(bbbs)", (False, False, False, "$OUT")), None, 0, 10000).unpack()
print(path if ok else "screenshot failed", file=sys.stdout if ok else sys.stderr)
sys.exit(0 if ok else 1)
PY
  status=$?
  kill $app $shell 2>/dev/null; wait $app $shell 2>/dev/null
  [ $status = 0 ] || { tail -n 20 "$SCRATCH/app.log" "$SCRATCH/shell.log" >&2; }
  exit $status
'
