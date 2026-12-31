#!/bin/sh
# Puts PDFium, which draws documents on Linux and Windows, into a folder with its licences: the build pinned here, checked
# against its sha256. Scute looks beside itself, then in ../lib/scute (crates/app/build.rs); a Mac has PDFKit.
#   scripts/pdfium.sh target/release
set -eu
out=$1
release=chromium/8244
# One row per system and machine we release for: the archive, its sha256, the library in it.
case "$(uname -s) $(uname -m)" in
  "Linux x86_64")  set -- pdfium-linux-x64 ad5d71bf468039425f6022ddcb1e4e30059dba4f5b72c65a22cd1f9b4d9aff44 lib/libpdfium.so ;;
  "Linux aarch64") set -- pdfium-linux-arm64 b9337879acbcac2d0369d7ff4b8d55a8bb6a32bfa1a77736743bcb5c2c64bfda lib/libpdfium.so ;;
  MINGW*x86_64|MSYS*x86_64|CYGWIN*x86_64)
                   set -- pdfium-win-x64 10b05c6add7e0cdc5d675321b794215356c3ec48bff410c673d62a83538b798b bin/pdfium.dll ;;
  *) echo "pdfium.sh: no row for $(uname -s) $(uname -m)" >&2; exit 1 ;;
esac
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM
curl -fsSL --proto =https --proto-redir =https -o "$tmp/pdfium.tgz" \
  "https://github.com/bblanchon/pdfium-binaries/releases/download/$(echo $release | sed 's|/|%2F|')/$1.tgz"
echo "$2  $tmp/pdfium.tgz" | sha256sum -c - >/dev/null || { echo "pdfium.sh: $1.tgz is not the pinned one" >&2; exit 1; }
tar -xzf "$tmp/pdfium.tgz" -C "$tmp"
mkdir -p "$out"
install -m 644 "$tmp/$3" "$out/"
# PDFium's own licence and those of what is linked into it.
for f in "$tmp/LICENSE" "$tmp"/licenses/*; do
  case $f in *.html) ;; *) printf '==== %s ====\n\n' "${f##*/}"; cat "$f"; echo ;; esac
done > "$out/pdfium-licenses.txt"
install -m 644 "$tmp/licenses/rust-library.html" "$out/pdfium-licenses-rust.html"
