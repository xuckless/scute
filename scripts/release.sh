#!/usr/bin/env bash
# Release binaries for every platform, in target/dist with a SHA256SUMS.
#   scripts/release.sh          this machine: its installers and a portable archive (scute + scee + licences)
#   scripts/release.sh all      this machine, then macOS and Windows built by the release workflow on GitHub for the
#                               pushed HEAD, downloaded next to it. Nothing is published: a tag makes a draft release.
# The release workflow runs the first form on each runner, so one script makes every platform's files.
# Needs cargo-parallax 0.11.1 and cargo-packager 0.11.8 (see .github/workflows/release.yml); `all` needs gh.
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

# The Mac's app, then its dmg, made here: cargo parallax's dmg has no layout, and leaves hdiutil to guess a size that is
# too small for a universal app. Each is signed and notarized before the next step and not touched after it. Both take
# names only, and find what they stand for in this Mac's keychain (no key or password passes through here):
#   SCUTE_MAC_CERTIFICATE   the certificate, as `security find-identity -v -p codesigning` prints it
#                           ("Developer ID Application: ...")
#   SCUTE_MAC_NOTARY        the keychain profile that `xcrun notarytool store-credentials` saved
# Without the second they are signed and not notarized; without either the app is signed for no one (ad hoc), the dmg
# not at all, and macOS warns about both.
mac_dmg() {
  certificate=${SCUTE_MAC_CERTIFICATE:-} notary=${SCUTE_MAC_NOTARY:-}
  case "${certificate:+certificate}-${notary:+notary}" in
    certificate-notary) echo "release.sh: signing as $certificate and notarizing with the profile $notary" ;;
    certificate-) echo "release.sh: signing as $certificate; not notarized, SCUTE_MAC_NOTARY is not set" ;;
    -) echo "release.sh: not signed and not notarized, SCUTE_MAC_CERTIFICATE and SCUTE_MAC_NOTARY are not set" ;;
    -notary) echo "release.sh: SCUTE_MAC_NOTARY needs SCUTE_MAC_CERTIFICATE: Apple notarizes signed files only" >&2; exit 1 ;;
  esac
  # cargo parallax reads the certificate's name from parallax.toml alone; the file is put back whatever happens.
  toml=crates/app/parallax.toml kept=target/parallax.toml.kept
  cp "$toml" "$kept"
  trap 'cp "$kept" "$toml"' EXIT
  [ -z "$certificate" ] || awk -v name="$certificate" \
    '{ print } $0 == "[macos]" { print "signing_identity = \"" name "\"" }' "$kept" > "$toml"
  (cd crates/app && cargo parallax build macos --release ${notary:+--notarize "$notary"})
  cp "$kept" "$toml"
  trap - EXIT

  tools=target/dmgbuild dmg=target/parallax/macos/scute/Scute.dmg
  python3 -m venv --clear "$tools"
  "$tools/bin/pip" install --quiet --disable-pip-version-check --no-deps --only-binary :all: --require-hashes \
    -r packaging/mac/requirements.txt
  "$tools/bin/dmgbuild" -s packaging/mac/dmg.py -D app=target/parallax/macos/scute/Scute.app Scute "$dmg"
  [ -z "$certificate" ] || codesign --force --timestamp --sign "$certificate" "$dmg"
  if [ -n "$notary" ]; then
    # A dmg Apple turns down gets no ticket, so stapling stops the release; `xcrun notarytool log <id>` says why.
    xcrun notarytool submit "$dmg" --keychain-profile "$notary" --wait
    xcrun stapler staple "$dmg"
    xcrun stapler validate "$dmg"
    spctl --assess --type open --context context:primary-signature -vv "$dmg"
  fi
}

# What each OS makes: the build of the archive's binaries and where they land (`bins`: scute, then scee), its
# installers, the kinds of file they leave under target/, what else the archive carries (Linux: what
# scripts/install.sh needs to put the launcher entry and icons in place), what lies beside the programs in it (PDFium), and
# the archive format. Add a platform as a row here. Every file is named
# scute-<version>-<triple>.<kind>, which is how scripts/install.sh finds its own.
case "$(uname -s)" in
  Linux)  build="cargo build --release --locked -p scute -p scee"; bins="target/release/scute target/release/scee"
          installers="scripts/package.sh deb appimage"; kinds="deb AppImage"
          extra="scripts/install-local.sh packaging/linux data/apps/skink.svg"
          beside="target/release/*pdfium*"
          archive=tar.gz ;;
  Darwin) build=universal_scee; triple=universal-apple-darwin
          bins="target/parallax/macos/scute/Scute.app/Contents/MacOS/scute target/universal-apple-darwin/release/scee"
          installers=mac_dmg; kinds="dmg"
          extra=""; beside=""; archive=tar.gz ;;
  MINGW*|MSYS*|CYGWIN*)
          build="cargo build --release --locked -p scute -p scee"; bins="target/release/scute.exe target/release/scee.exe"
          installers="scripts/package.sh nsis wix"; kinds="exe msi"
          extra=""; beside="target/release/*pdfium*"; archive=zip ;;
  *) echo "release.sh: no row for $(uname -s)" >&2; exit 1 ;;
esac

here() {
  rm -rf "$dist" && mkdir -p "$dist"
  $build
  stamp=target/release/.release-stamp
  touch "$stamp"
  $installers
  name=scute-$version-$triple
  for kind in $kinds; do
    # The programs themselves are newer than the stamp once signed.
    find target -maxdepth 5 -type f -name "*.$kind" -not -name scute.exe -not -name scee.exe -newer "$stamp" \
      -not -path "*/deps/*" -not -path "*/build/*" -not -path "$dist/*" \
      -exec cp {} "$dist/$name.$kind" \;
  done
  stage=target/release/$name
  rm -rf "$stage" && mkdir -p "$stage"
  # shellcheck disable=SC2086
  cp $bins $beside LICENSE NOTICE "$stage/"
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
