#!/bin/sh
# Linux packages from `cargo parallax package`, with `see` put next to `seesaw` inside each one.
# Output: target/release/packages (outside git). Needs cargo-parallax, and for AppImage: libfuse2 and file.
#   scripts/package.sh [deb] [appimage] [pacman]     default: deb and appimage
set -eu
cd "$(dirname "$0")/.."
formats=${*:-deb appimage}
flags=""
for f in $formats; do flags="$flags --format $f"; done
cargo build --release --locked -p see
# shellcheck disable=SC2086
(cd crates/app && cargo parallax package linux $flags)
