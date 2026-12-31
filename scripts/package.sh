#!/bin/sh
# Linux packages (deb, AppImage, Arch) and the Windows installers (nsis: the setup .exe, wix: the .msi), with `scee`
# next to `scute`. Output: target/release (outside git). Needs cargo-packager 0.11 (cargo install cargo-packager
# --locked); for the AppImage: file. `cargo parallax package` packs one binary and passes none of cargo-packager's
# pictures, icon or template through, so this goes to cargo-packager directly, with packaging/packager.json. The Mac's
# dmg is made by scripts/release.sh.
#   scripts/package.sh [deb] [appimage] [pacman]     on Linux; default: deb and appimage
#   scripts/package.sh nsis wix                      on Windows, in Git's shell; signed when scripts/sign.sh can
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
formats=${*:-deb appimage}
flags=""
for f in $formats; do flags="$flags --formats $f"; done
cargo build --release --locked -p scute -p scee
scripts/pdfium.sh target/release
case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*)
    # A path Windows' programs can read; and the JSON below is no path for Git's shell to rewrite.
    root=$(pwd -W); export MSYS2_ARG_CONV_EXCL='*'
    for bin in scute scee; do scripts/sign.sh "target/release/$bin.exe"; done ;;
  *) root=$(pwd) ;;
esac
# cargo-packager takes the config as a raw JSON string; the version comes from Cargo.toml.
config=$(sed -e "s|\"productName\"|\"version\": \"$version\", \"productName\"|" -e "s|@ROOT@|$root|" packaging/packager.json)
# The AppImage tools unpack themselves instead of mounting through FUSE, so libfuse2 isn't needed.
export APPIMAGE_EXTRACT_AND_RUN=1
# linuxdeploy's bundled strip cannot read the RELR sections of current distributions' libraries.
pack() {
  # shellcheck disable=SC2086
  NO_STRIP=1 cargo packager --config "$config" $flags
}
# cargo-packager saves its AppImage tools as mode 764, which appimagetool refuses; fix the modes and go again.
pack || { chmod a+rx "${XDG_CACHE_HOME:-$HOME/.cache}"/.cargo-packager/AppImage/* && pack; }
