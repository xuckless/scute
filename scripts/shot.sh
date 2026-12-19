#!/usr/bin/env bash
# shot.sh out.png [WxH] [seconds] [steps...]: the real Scute window (target/debug/scute, GPU shaders and glass
# included) in a private headless GNOME Shell on its own D-Bus and Wayland display, then a screenshot of it. Nothing of
# the desktop session is touched. SCUTE_CONFIG=dir copies dir in as the config folder (ui.json patches and so on);
# SCUTE_KEEP=dir copies the config folder out at the end (to see what was saved). SCUTE_BIN overrides the binary.
# Needs gnome-shell, dbus-run-session and python3-gobject.
#
# Steps drive the window through Mutter's RemoteDesktop on the private bus, in order, before the final screenshot.
# With steps the window is maximized first; x,y are window pixels (as in the screenshot):
#   key:ctrl+shift+e   a chord (ctrl shift alt super, then a key: a letter, enter, escape, tab, f5, comma, ...)
#   text:hello world   typed as it is
#   move:x,y  click:x,y  dclick:x,y  rclick:x,y  drag:x,y:x2,y2  wheel:x,y:-3 (negative scrolls up)
#   down:x,y  up       press and let go of the left button (moves in between drag, with shots mid-way)
#   wait:500           milliseconds
#   shot:/abs/b.png    a screenshot now, too
#   restart            quits the app and starts it again on the same config folder
set -euo pipefail
out=$(realpath -m "${1:?usage: shot.sh out.png [WxH] [seconds] [steps...]}")
size=${2:-1280x800}
secs=${3:-4}
shift $(($# < 3 ? $# : 3))
root=$(cd "$(dirname "$0")/.." && pwd)
bin=${SCUTE_BIN:-$root/target/debug/scute}
[ -x "$bin" ] || { echo "no $bin: cargo build -p scute" >&2; exit 1; }
scratch=$(mktemp -d "${TMPDIR:-/tmp}/scute-shot.XXXXXX")
chmod 700 "$scratch"
trap 'rm -rf "$scratch"' EXIT
mkdir -p "$scratch/run" "$scratch/config/glib-2.0/settings" "$scratch/data" "$scratch/cache" "$scratch/state"
chmod 700 "$scratch/run"
# The shell keeps its settings in a scratch keyfile, never the desktop's dconf; no welcome tour.
printf '[org/gnome/shell]\nwelcome-dialog-last-shown-version='"'"'999'"'"'\n' >"$scratch/config/glib-2.0/settings/keyfile"
[ -n "${SCUTE_CONFIG:-}" ] && cp -r "$SCUTE_CONFIG" "$scratch/config/scute"
printf '%s\n' "$@" >"$scratch/steps"

# Inside the private bus: the shell, the app on its display, the steps, then the picture of the app's window alone.
# The Shell lets only a few bus names take screenshots; on our own bus we may own one
# (org.gnome.SettingsDaemon.MediaKeys).
export OUT=$out SIZE=$size SECS=$secs BIN=$bin SCRATCH=$scratch
XDG_RUNTIME_DIR=$scratch/run XDG_CONFIG_HOME=$scratch/config XDG_DATA_HOME=$scratch/data \
  XDG_CACHE_HOME=$scratch/cache XDG_STATE_HOME=$scratch/state GSETTINGS_BACKEND=keyfile dbus-run-session -- bash -c '
  display=scute-shot-$$
  # PipeWire carries the screen-cast stream that absolute pointer motion is given in.
  pipewire >"$SCRATCH/pipewire.log" 2>&1 &
  gnome-shell --headless --no-x11 --virtual-monitor "$SIZE" --wayland-display "$display" >"$SCRATCH/shell.log" 2>&1 &
  shell=$!
  for _ in $(seq 100); do [ -S "$XDG_RUNTIME_DIR/$display" ] && break; sleep 0.1; done
  sleep 2
  # How the app starts, kept for `restart`.
  printf "%s\n" "WAYLAND_DISPLAY=$display REX_SERVER= XDG_CONFIG_HOME=$SCRATCH/config \"$BIN\" >>\"$SCRATCH/app.log\" 2>&1 & echo \$! >\"$SCRATCH/app.pid\"" >"$SCRATCH/start"
  bash "$SCRATCH/start"
  sleep "$SECS"
  python3 -I - <<PY
import struct, subprocess, sys, time
from gi.repository import Gio, GLib

bus = Gio.bus_get_sync(Gio.BusType.SESSION)
def call(dest, path, iface, method, args=None):
    return bus.call_sync(dest, path, iface, method, args, None, 0, 10000)
call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "RequestName",
     GLib.Variant("(su)", ("org.gnome.SettingsDaemon.MediaKeys", 6)))
# Out of the overview the shell starts in, then a moment for the window to settle.
call("org.gnome.Shell", "/org/gnome/Shell", "org.freedesktop.DBus.Properties", "Set",
     GLib.Variant("(ssv)", ("org.gnome.Shell", "OverviewActive", GLib.Variant("b", False))))
time.sleep(1.5)

def shot(path):
    ok, got = call("org.gnome.Shell.Screenshot", "/org/gnome/Shell/Screenshot", "org.gnome.Shell.Screenshot",
                   "ScreenshotWindow", GLib.Variant("(bbbs)", (False, False, False, path))).unpack()
    print(got if ok else "screenshot failed", file=sys.stdout if ok else sys.stderr)
    return ok

steps = [s for s in open("$SCRATCH/steps").read().split("\n") if s]
if steps:
    rd = "org.gnome.Mutter.RemoteDesktop"
    session = call(rd, "/org/gnome/Mutter/RemoteDesktop", rd, "CreateSession").unpack()[0]
    def act(method, sig, *args):
        call(rd, session, rd + ".Session", method, GLib.Variant(sig, args))
    # Absolute motion is given in a screen-cast stream of the monitor; without one, relative from the top-left.
    stream = None
    try:
        sid = call(rd, session, "org.freedesktop.DBus.Properties", "Get",
                   GLib.Variant("(ss)", (rd + ".Session", "SessionId"))).unpack()[0]
        sc = "org.gnome.Mutter.ScreenCast"
        cast = call(sc, "/org/gnome/Mutter/ScreenCast", sc, "CreateSession",
                    GLib.Variant("(a{sv})", ({"remote-desktop-session-id": GLib.Variant("s", sid)},))).unpack()[0]
        state = call("org.gnome.Mutter.DisplayConfig", "/org/gnome/Mutter/DisplayConfig",
                     "org.gnome.Mutter.DisplayConfig", "GetCurrentState").unpack()
        connector = state[1][0][0][0]
        stream = call(sc, cast, sc + ".Session", "RecordMonitor",
                      GLib.Variant("(sa{sv})", (connector, {}))).unpack()[0]
    except GLib.Error as e:
        print(f"no screen cast ({e.message}); pointer moves relatively", file=sys.stderr)
    act("Start", "()")
    # Keysyms by name; a single character is its own.
    NAMES = {"ctrl": 0xffe3, "shift": 0xffe1, "alt": 0xffe9, "super": 0xffeb, "escape": 0xff1b, "esc": 0xff1b,
             "enter": 0xff0d, "return": 0xff0d, "tab": 0xff09, "backspace": 0xff08, "delete": 0xffff,
             "up": 0xff52, "down": 0xff54, "left": 0xff51, "right": 0xff53, "home": 0xff50, "end": 0xff57,
             "pageup": 0xff55, "pagedown": 0xff56, "space": 0x20, "plus": 0x2b, "comma": 0x2c, "minus": 0x2d,
             **{f"f{i}": 0xffbd + i for i in range(1, 13)}}
    def sym(name):
        return NAMES.get(name.lower(), ord(name[0]) if len(name) == 1 else 0)
    def tap(syms):
        for s in syms:
            act("NotifyKeyboardKeysym", "(ub)", s, True)
        time.sleep(0.03)
        for s in reversed(syms):
            act("NotifyKeyboardKeysym", "(ub)", s, False)
        time.sleep(0.05)
    def png_size(path):
        with open(path, "rb") as f:
            return struct.unpack(">II", f.read(24)[16:24])
    probe = "$SCRATCH/probe.png"
    def settle():
        # Maximized, the window fills the work area: its origin is the monitor less the window.
        tap([NAMES["super"], NAMES["up"]])
        for _ in range(20):
            time.sleep(0.5)
            if shot(probe):
                break
        mw, mh = map(int, "$SIZE".split("x"))
        ww, wh = png_size(probe)
        return (mw - ww, mh - wh)
    origin = settle()
    at = None
    # The first motion only makes the pointer appear; give it a moment before the steps.
    if stream:
        for _ in range(3):
            act("NotifyPointerMotionAbsolute", "(sdd)", stream, origin[0] + 1.0, origin[1] + 1.0)
            time.sleep(0.2)
    def move(x, y):
        global at
        if stream:
            act("NotifyPointerMotionAbsolute", "(sdd)", stream, origin[0] + x, origin[1] + y)
            time.sleep(0.03)
            return
        if at is None:
            act("NotifyPointerMotionRelative", "(dd)", -20000.0, -20000.0)
            at = (0.0, 0.0)
        tx, ty = origin[0] + x, origin[1] + y
        act("NotifyPointerMotionRelative", "(dd)", tx - at[0], ty - at[1])
        at = (tx, ty)
        time.sleep(0.03)
    def button(b, down):
        act("NotifyPointerButton", "(ib)", b, down)
        time.sleep(0.08)
    def point(s):
        x, y = s.split(",")
        return float(x), float(y)
    LEFT, RIGHT = 0x110, 0x111
    for step in steps:
        kind, _, arg = step.partition(":")
        if kind == "key":
            tap([sym(p) for p in arg.split("+")])
        elif kind == "text":
            for c in arg:
                tap([sym(c)])
        elif kind in ("move", "click", "dclick", "rclick"):
            move(*point(arg))
            b = RIGHT if kind == "rclick" else LEFT
            for _ in range({"move": 0, "click": 1, "rclick": 1, "dclick": 2}[kind]):
                button(b, True)
                button(b, False)
        elif kind == "drag":
            a, b = arg.split(":")
            (x0, y0), (x1, y1) = point(a), point(b)
            move(x0, y0)
            button(LEFT, True)
            for i in range(1, 21):
                move(x0 + (x1 - x0) * i / 20, y0 + (y1 - y0) * i / 20)
                time.sleep(0.02)
            button(LEFT, False)
        elif kind == "down":
            move(*point(arg))
            button(LEFT, True)
        elif kind == "up":
            button(LEFT, False)
        elif kind == "wheel":
            a, n = arg.rsplit(":", 1)
            move(*point(a))
            act("NotifyPointerAxisDiscrete", "(ui)", 0, int(n))
        elif kind == "wait":
            time.sleep(int(arg) / 1000)
        elif kind == "shot":
            shot(arg)
        elif kind == "restart":
            subprocess.run(["kill", open("$SCRATCH/app.pid").read().strip()])
            time.sleep(1.5)
            subprocess.run(["bash", "$SCRATCH/start"])
            time.sleep(float("$SECS"))
            origin, at = settle(), None
        else:
            print(f"unknown step {step}", file=sys.stderr)
        time.sleep(0.15)
    time.sleep(0.5)
sys.exit(0 if shot("$OUT") else 1)
PY
  status=$?
  [ -n "${SCUTE_KEEP:-}" ] && { mkdir -p "$SCUTE_KEEP"; cp -r "$SCRATCH/config/scute/." "$SCUTE_KEEP/" 2>/dev/null || true; }
  kill $(cat "$SCRATCH/app.pid") $shell %1 2>/dev/null; wait $shell 2>/dev/null
  [ $status = 0 ] || { tail -n 20 "$SCRATCH/app.log" "$SCRATCH/shell.log" >&2; }
  exit $status
'
