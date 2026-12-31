#!/bin/sh
# Installs Scute for the current user under ~/.local (XDG_DATA_HOME and PREFIX are honoured), or removes it.
#   scripts/install-local.sh              install the release build (cargo build --release -p scute -p scee first)
#   scripts/install-local.sh --uninstall  remove what was installed
# Nothing outside ~/.local is touched; your config folder is left alone.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
id=cc.skink.Scute
prefix=${PREFIX:-$HOME/.local}
data=${XDG_DATA_HOME:-$prefix/share}
bin=$prefix/bin
lib=$prefix/lib/scute
src=${SCUTE_BUILD:-$here/target/release}
pk=$here/packaging/linux
sizes="16 24 32 48 64 128 256 512"
# "Open in Scute" on a folder, in KDE's Dolphin and in GNOME's Files.
dolphin=$data/kio/servicemenus
nautilus=$data/nautilus-python/extensions

refresh() {
  command -v update-desktop-database >/dev/null && update-desktop-database "$data/applications" 2>/dev/null || true
  command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t "$data/icons/hicolor" 2>/dev/null || true
}

if [ "${1:-}" = "--uninstall" ]; then
  rm -f "$bin/scute" "$bin/scee" "$data/applications/$id.desktop" "$data/metainfo/$id.metainfo.xml" \
    "$data/icons/hicolor/scalable/apps/$id.svg" "$data/icons/hicolor/scalable/apps/skink.svg" \
    "$dolphin/$id.desktop" "$nautilus/scute.py"
  for s in $sizes; do rm -f "$data/icons/hicolor/${s}x${s}/apps/$id.png"; done
  rm -rf "$lib"
  # What the app writes again for itself; the rest there (wallpapers, the agents' hook) is the person's.
  rm -rf "$data/scute/bin" "$data/scute/shell" "$data/scute/kit"
  refresh
  echo "scute removed from $prefix"
  exit 0
fi

for f in scute scee; do
  [ -x "$src/$f" ] || { echo "no $src/$f: run cargo build --release -p scute -p scee" >&2; exit 1; }
done
install -d "$bin" "$data/applications" "$data/metainfo" "$data/icons/hicolor/scalable/apps" "$dolphin" "$nautilus"
install -m 755 "$src/scute" "$src/scee" "$bin/"
# PDFium, when it is there (scripts/pdfium.sh); without it documents say what they need.
for f in "$src"/*pdfium*; do [ ! -f "$f" ] || install -D -m 644 "$f" "$lib/${f##*/}"; done
# The launcher starts the installed copy even when ~/.local/bin is not on the desktop's PATH.
# Quoted for a path with spaces (the desktop entry spec), and with sed's own `&`, `|` and `\` escaped.
exec=$(printf '%s' "\"$bin/scute\"" | sed 's/[&|\\]/\\&/g')
sed "s|^Exec=scute|Exec=$exec|" "$pk/$id.desktop" > "$data/applications/$id.desktop"
sed "s|^Exec=scute|Exec=$exec|" "$pk/dolphin.desktop" > "$dolphin/$id.desktop"
# KDE runs a service menu of the person's own only when it is marked executable.
chmod 755 "$dolphin/$id.desktop"
install -m 644 "$pk/nautilus.py" "$nautilus/scute.py"
install -m 644 "$pk/$id.metainfo.xml" "$data/metainfo/"
install -m 644 "$pk/icons/$id.svg" "$here/data/apps/skink.svg" "$data/icons/hicolor/scalable/apps/"
for s in $sizes; do
  install -d "$data/icons/hicolor/${s}x${s}/apps"
  install -m 644 "$pk/icons/${s}x${s}/$id.png" "$data/icons/hicolor/${s}x${s}/apps/"
done
refresh
echo "scute and scee are in $bin"
