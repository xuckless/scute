#!/usr/bin/env bash
# bench.sh OUTDIR [runs]: Seesaw (release) against Ptyxis (GNOME's terminal) and Ghostty, one after the other, each in a
# private headless GNOME Shell of the same size (shot.sh), with its default settings; `seesaw-still` is Seesaw with the
# background's motion off. Waits for a quiet machine before each. Results: OUTDIR/<name>-<run>.json.
set -euo pipefail
out=$(realpath -m "${1:?usage: bench.sh OUTDIR [runs]}"); runs=${2:-3}
root=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$out"
declare -A start=(
  [seesaw]="$root/target/release/seesaw -e"
  [seesaw-still]="$root/target/release/seesaw -e"
  [ptyxis]="ptyxis --standalone --"
  [ghostty]="ghostty --gtk-single-instance=false --confirm-close-surface=false -e"
)
for run in $(seq "$runs"); do
  for name in ${NAMES:-seesaw seesaw-still ptyxis ghostty}; do
    wrap=$(mktemp "$out/start.XXXX")
    cat >"$wrap" <<W
#!/usr/bin/env bash
export BENCH_DISPLAY=\$WAYLAND_DISPLAY GDK_BACKEND=wayland
exec ${start[$name]} python3 -I "$root/scripts/bench.py" "$out/$name-$run.json" \$\$ \$(date +%s.%N)
W
    chmod +x "$wrap"
    config=
    [ "$name" = seesaw-still ] && { config=$out/still; mkdir -p "$config"; echo '{"backdrop":{"fps":0}}' >"$config/ui.json"; }
    # Quiet: under 5% of all cores busy over five seconds (gives up waiting after five minutes).
    for _ in $(seq 60); do
      busy=$(vmstat 5 2 | awk 'END { print 100 - $15 }'); [ "$busy" -lt 5 ] && break
    done
    echo "$name $run: machine ${busy}% busy"
    SEESAW_CONFIG=$config SEESAW_BIN=$wrap "$root/scripts/shot.sh" "$out/$name-$run.png" 1400x900 3 "wait:${WAIT:-70000}" >"$out/$name-$run.log" 2>&1 || true
    rm -f "$wrap"
    [ -s "$out/$name-$run.json" ] && echo "$name $run done" || echo "$name $run: no result, see $out/$name-$run.log"
  done
done
