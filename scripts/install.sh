#!/bin/sh
# Installs Scute for you (no sudo): the app, its `scee` helper, and on Linux the launcher entry and icons.
#   curl -fsSL https://github.com/xuckless/scute/releases/latest/download/install.sh | sh
#   ... | sh -s -- --uninstall        takes it away again (your config folder is left alone)
# SCUTE_VERSION=1.2.3 picks a release (default: the newest). Every file is checked against the release's SHA256SUMS
# before anything is installed. Windows: run the .exe installer from the release page instead.
set -eu
repo=${SCUTE_REPO:-xuckless/scute}
version=${SCUTE_VERSION:-}
prefix=${PREFIX:-$HOME/.local}
keep=${XDG_DATA_HOME:-$prefix/share}/scute

say() { printf 'scute: %s\n' "$*" >&2; }
die() { say "$*"; exit 1; }

if [ "${1:-}" = "--uninstall" ]; then
  case "$(uname -s)" in
    Linux)  [ -f "$keep/install-local.sh" ] || die "nothing to take away: no $keep/install-local.sh"
            sh "$keep/install-local.sh" --uninstall ;;
    Darwin) rm -rf "$HOME/Applications/Scute.app" "$prefix/bin/scute" "$prefix/bin/scee" ;;
  esac
  rm -rf "$keep"
  say "removed"
  exit 0
fi

# Which build fits this computer: one row per system and machine we release for.
case "$(uname -s) $(uname -m)" in
  "Linux x86_64")              triple=x86_64-unknown-linux-gnu ;;
  "Darwin arm64")              triple=aarch64-apple-darwin ;;
  "Darwin x86_64")             triple=x86_64-apple-darwin ;;
  *) die "no build for $(uname -s) $(uname -m) yet: https://github.com/$repo/releases" ;;
esac

case "$version" in
  "") base=https://github.com/$repo/releases/latest/download ;;
  *)  base=https://github.com/$repo/releases/download/v${version#v} ;;
esac

need() { command -v "$1" >/dev/null || die "needs $1"; }
need curl
need tar
if command -v sha256sum >/dev/null; then sum() { sha256sum "$1" | cut -d' ' -f1; }
else need shasum; sum() { shasum -a 256 "$1" | cut -d' ' -f1; }; fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM
get() { curl -fsSL --proto =https --proto-redir =https -o "$tmp/$1" "$base/$1" || die "could not fetch $base/$1"; }
# Fetches the release file of this machine that ends in `$1`, and checks it against SHA256SUMS.
fetch() {
  name=$(awk -v end="$triple$1" '{ n = $NF; sub(/^\*/, "", n) } substr(n, length(n) - length(end) + 1) == end { print n; exit }' "$tmp/SHA256SUMS")
  [ -n "$name" ] || die "the release has no $triple$1"
  get "$name"
  [ "$(sum "$tmp/$name")" = "$(awk -v n="$name" '{ f = $NF; sub(/^\*/, "", f) } f == n { print $1 }' "$tmp/SHA256SUMS")" ] \
    || die "$name does not match SHA256SUMS; nothing installed"
  echo "$tmp/$name"
}

get SHA256SUMS
archive=$(fetch .tar.gz)
tar -xzf "$archive" -C "$tmp"
dir=$(find "$tmp" -mindepth 1 -maxdepth 1 -type d -name 'scute-*' | head -1)
[ -n "$dir" ] || die "the archive has no scute folder"

case "$(uname -s)" in
  Linux)
    SCUTE_BUILD=$dir PREFIX=$prefix sh "$dir/scripts/install-local.sh"
    mkdir -p "$keep" && cp "$dir/scripts/install-local.sh" "$keep/"
    # The uninstaller finds the files it removes by name; it needs nothing else from the archive.
    ;;
  Darwin)
    dmg=$(fetch .dmg)
    mnt=$tmp/mnt
    hdiutil attach -nobrowse -quiet -mountpoint "$mnt" "$dmg"
    app=$(find "$mnt" -maxdepth 1 -name '*.app' | head -1)
    [ -n "$app" ] || { hdiutil detach -quiet "$mnt"; die "the dmg has no app"; }
    mkdir -p "$HOME/Applications" "$prefix/bin"
    rm -rf "$HOME/Applications/Scute.app"
    cp -R "$app" "$HOME/Applications/Scute.app"
    hdiutil detach -quiet "$mnt"
    install -m 755 "$dir/scee" "$prefix/bin/scee"
    ln -sf "$HOME/Applications/Scute.app/Contents/MacOS/scute" "$prefix/bin/scute"
    mkdir -p "$keep"
    ;;
esac

case ":$PATH:" in
  *":$prefix/bin:"*) ;;
  *) say "add $prefix/bin to your PATH to run scute and scee from a shell" ;;
esac
say "installed $(basename "$dir")"
