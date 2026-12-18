#!/usr/bin/env bash
# Release binaries for every platform, in target/dist with a SHA256SUMS.
#   scripts/release.sh          this machine: its installers and a portable archive (scute + scee + licences)
#   scripts/release.sh all      this machine, then macOS and Windows built by the release workflow on GitHub for the
#                               pushed HEAD, downloaded next to it. Nothing is published: a tag makes a draft release.
# The release workflow runs the first form on each runner, so one script makes every platform's files.
# Needs cargo-parallax 0.10.1 and cargo-packager 0.11.8 (see .github/workflows/release.yml); `all` needs gh.
set -euo pipefail
cd "$(dirname "$0")/.."
# Ghostty's build asks git for tags where it builds (under target/), finds ours, takes them for its own release tags
# and stops. Git must not look above target/; outside a repository Ghostty builds as it does from crates.io.
export GIT_CEILING_DIRECTORIES="$(pwd -W 2>/dev/null || pwd)/target"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
triple=$(rustc -vV | sed -n 's/^host: //p')
dist=target/dist

# Both Mac architectures from one Mac: scee built for each and joined. The app itself can only be built by cargo
# parallax there (its plugins' Swift), which makes it universal (crates/app/parallax.toml).
universal_scee() {
  rustup target add aarch64-apple-darwin x86_64-apple-darwin
  for t in aarch64-apple-darwin x86_64-apple-darwin; do cargo build --release --locked -p scee --target "$t"; done
  mkdir -p target/universal-apple-darwin/release
  lipo -create -output target/universal-apple-darwin/release/scee \
    target/aarch64-apple-darwin/release/scee target/x86_64-apple-darwin/release/scee
}

# The Mac's dmg, made here: cargo parallax's leaves hdiutil to guess the image's size, and the guess is too small
# for a universal app ("No space left on device"). Twice the app's size is room enough before compression.
mac_dmg() {
  (cd crates/app && cargo parallax build macos --release)
  app=target/parallax/macos/scute/Scute.app
  hdiutil create -volname Scute -srcfolder "$app" -size "$(( $(du -sm "$app" | cut -f1) * 2 + 20 ))m" -ov \
    -format UDZO target/parallax/macos/scute/Scute.dmg
}

# What each OS makes: the build of the archive's binaries and where they land (`bins`: scute, then scee), its
# installers, run from `dir` (cargo parallax packs one binary, so `scee` rides in the archive), the kinds of file
# they leave under target/, what else the archive carries (Linux: what scripts/install.sh needs to put the launcher
# entry and icons in place), and the archive format. Add a platform as a row here. Every file is named
# scute-<version>-<triple>.<kind>, which is how scripts/install.sh finds its own.
case "$(uname -s)" in
  Linux)  build="cargo build --release --locked -p scute -p scee"; bins="target/release/scute target/release/scee"
          dir=.; installers="scripts/package.sh deb appimage"; kinds="deb AppImage"
          extra="scripts/install-local.sh packaging/linux data/apps/skink.svg"
          archive=tar.gz ;;
  Darwin) build=universal_scee; triple=universal-apple-darwin
          bins="target/parallax/macos/scute/Scute.app/Contents/MacOS/scute target/universal-apple-darwin/release/scee"
          dir=.; installers=mac_dmg; kinds="dmg"
          extra=""; archive=tar.gz ;;
  MINGW*|MSYS*|CYGWIN*)
          build="cargo build --release --locked -p scute -p scee"; bins="target/release/scute.exe target/release/scee.exe"
          dir=crates/app; installers="cargo parallax package windows --format nsis --format wix"; kinds="exe msi"
          extra=""; archive=zip ;;
  *) echo "release.sh: no row for $(uname -s)" >&2; exit 1 ;;
esac

here() {
  rm -rf "$dist" && mkdir -p "$dist"
  $build
  stamp=target/release/.release-stamp
  touch "$stamp"
  (cd "$dir" && $installers)
  name=scute-$version-$triple
  for kind in $kinds; do
    find target -maxdepth 5 -type f -name "*.$kind" -newer "$stamp" -not -path "*/deps/*" -not -path "*/build/*" -not -path "$dist/*" \
      -exec cp {} "$dist/$name.$kind" \;
  done
  stage=target/release/$name
  rm -rf "$stage" && mkdir -p "$stage"
  # shellcheck disable=SC2086
  cp $bins LICENSE NOTICE "$stage/"
  cp -R licenses "$stage/licenses"
  # shellcheck disable=SC2086
  for f in $extra; do mkdir -p "$stage/$(dirname "$f")" && cp -R "$f" "$stage/$f"; done
  # The installers ride along, so the newest release also serves `.../releases/latest/download/install.sh` (and .ps1).
  cp scripts/install.sh scripts/install.ps1 "$dist/"
  case $archive in
    tar.gz) tar -C target/release -czf "$dist/$name.tar.gz" "$name" ;;
    zip)    (cd target/release && 7z a -tzip -bso0 "../../$dist/$name.zip" "$name") ;;
  esac
  sums
}

sums() {
  (cd "$dist" && rm -f SHA256SUMS && { command -v sha256sum >/dev/null && sha256sum -- * || shasum -a 256 -- *; } \
    > ../SHA256SUMS.tmp && mv ../SHA256SUMS.tmp SHA256SUMS)
  ls -l "$dist"
}

elsewhere() {
  branch=$(git rev-parse --abbrev-ref HEAD)
  [ "$(git rev-parse HEAD)" = "$(git rev-parse "@{u}" 2>/dev/null || true)" ] \
    || { echo "release.sh all: push $branch first; GitHub builds what is pushed" >&2; exit 1; }
  gh workflow run release.yml --ref "$branch"
  sleep 5
  run=$(gh run list --workflow release.yml --branch "$branch" --limit 1 --json databaseId -q '.[0].databaseId')
  gh run watch "$run" --exit-status || echo "release.sh all: run $run had failures; downloading what was made" >&2
  for os in macos windows; do
    gh run download "$run" --name "dist-$os" --dir "$dist" || echo "release.sh all: no files from $os" >&2
  done
  rm -f "$dist/SHA256SUMS"
  sums
}

case "${1:-}" in
  "")  here ;;
  all) here; elsewhere ;;
  *) echo "usage: scripts/release.sh [all]" >&2; exit 2 ;;
esac
