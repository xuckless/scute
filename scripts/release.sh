#!/usr/bin/env bash
# Release binaries for every platform, in target/dist with a SHA256SUMS.
#   scripts/release.sh          this machine: its installers and a portable archive (seesaw + see + licences)
#   scripts/release.sh all      this machine, then macOS and Windows built by the release workflow on GitHub for the
#                               pushed HEAD, downloaded next to it. Nothing is published: a tag makes a draft release.
# The release workflow runs the first form on each runner, so one script makes every platform's files.
# Needs cargo-parallax 0.10.1 and cargo-packager 0.11.8 (see .github/workflows/release.yml); `all` needs gh.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
triple=$(rustc -vV | sed -n 's/^host: //p')
dist=target/dist

# What each OS makes: its installers, run from `dir` (cargo parallax packs one binary, so `see` rides in the
# archive), the kinds of file they leave under target/, and the archive format. Add a platform as a row here.
case "$(uname -s)" in
  Linux)  dir=.; installers="scripts/package.sh deb appimage pacman"; kinds="deb AppImage zst"
          archive=tar.gz; exe="" ;;
  Darwin) dir=crates/app; installers="cargo parallax package macos"; kinds="dmg"
          archive=tar.gz; exe="" ;;
  MINGW*|MSYS*|CYGWIN*)
          dir=crates/app; installers="cargo parallax package windows --format nsis --format wix"; kinds="exe msi"
          archive=zip; exe=".exe" ;;
  *) echo "release.sh: no row for $(uname -s)" >&2; exit 1 ;;
esac

here() {
  rm -rf "$dist" && mkdir -p "$dist"
  cargo build --release --locked -p seesaw -p see
  stamp=target/release/.release-stamp
  touch "$stamp"
  (cd "$dir" && $installers)
  for kind in $kinds; do
    find target -maxdepth 5 -type f -name "*.$kind" -newer "$stamp" -not -path "*/deps/*" -not -path "*/build/*" \
      -exec cp {} "$dist/" \;
  done
  name=seesaw-$version-$triple
  stage=target/release/$name
  rm -rf "$stage" && mkdir -p "$stage"
  cp "target/release/seesaw$exe" "target/release/see$exe" LICENSE NOTICE "$stage/"
  cp -R licenses "$stage/licenses"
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
  for os in macos-arm64 macos-x86_64 windows; do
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
