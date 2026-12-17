#!/bin/sh
# Writes licences/THIRD-PARTY.md: every crate that is built for Linux, Windows or macOS, grouped by licence.
# Run it after the dependencies change. Needs cargo and awk.
set -eu
cd "$(dirname "$0")/.."
out=licenses/THIRD-PARTY.md
tmp=$(mktemp)
for target in x86_64-unknown-linux-gnu x86_64-pc-windows-msvc aarch64-apple-darwin; do
  cargo tree --workspace -e normal,build --target "$target" --prefix none --format '{l}|{p}' --locked
done | grep -v '(/' | sort -u > "$tmp"
{
  echo "# Third-party crates"
  echo
  echo "Made by scripts/third-party.sh from the lockfile. Seesaw's own crates are left out. Each crate's licence text"
  echo "comes with its source on crates.io. Where a crate offers a choice (\`A OR B\`) we take the permissive one."
  echo "Crates under MPL-2.0 are used unmodified, as they come from crates.io."
  echo
  awk -F'|' '{ n[$1]++ } END { for (l in n) print n[l] "\t" l }' "$tmp" | sort -t "$(printf '\t')" -k1,1nr -k2 | while IFS="$(printf '\t')" read -r count lic; do
    echo "## $lic ($count)"
    echo
    awk -F'|' -v l="$lic" '$1 == l { sub(/ v/, " ", $2); sub(/ \(.*/, "", $2); print "- " $2 }' "$tmp" | sort -u
    echo
  done
} > "$out"
rm -f "$tmp"
echo "wrote $out"
