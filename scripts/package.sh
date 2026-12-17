#!/bin/sh
# Linux packages (deb, AppImage, Arch) with `see` next to `seesaw`, the launcher entry, icons and licences.
# Output: target/release (outside git). Needs cargo-packager 0.11 (cargo install cargo-packager --locked).
# For the AppImage: libfuse2 and file. `cargo parallax package linux` packs one binary only, so Linux goes through
# cargo-packager directly with packaging/packager.json; `cargo parallax package windows|macos` is used elsewhere.
#   scripts/package.sh [deb] [appimage] [pacman]     default: deb and appimage
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
formats=${*:-deb appimage}
flags=""
for f in $formats; do flags="$flags --formats $f"; done
cargo build --release --locked -p seesaw -p see
# cargo-packager takes the config as a raw JSON string; the version comes from Cargo.toml.
config=$(sed "s|\"productName\"|\"version\": \"$version\", \"productName\"|" packaging/packager.json)
# linuxdeploy's bundled strip cannot read the RELR sections of current distributions' libraries.
pack() {
  # shellcheck disable=SC2086
  NO_STRIP=1 cargo packager --config "$config" $flags
}
# cargo-packager saves its AppImage tools as mode 764, which appimagetool refuses; fix the modes and go again.
pack || { chmod a+rx "${XDG_CACHE_HOME:-$HOME/.cache}"/.cargo-packager/AppImage/* && pack; }
