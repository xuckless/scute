# Changelog

All notable changes are here, newest first. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and the project follows [Semantic Versioning](https://semver.org/).

## [1.0.0] - 2026-12-17

The first release.

### Added

- A terminal on libghostty (parsing, selection, mouse reporting, semantic prompt marks, snapshot restore) drawn by
  Parallax, with the grid covering the whole sheet.
- Sessions in Rex through its public API, with a local PTY as the fallback behind the same interface.
- Tabs on any side, nested splits with a pane header, zoom for one pane, and more windows.
- An interface made of data: colours, type, motion, keys, trust and commands are JSON in `data/`, and your changes are
  merge patches in the config folder that every window follows as they change.
- Seven themes built from nine colours each, with every interface colour derived from them.
- Our own icons, menus, bar buttons and tabs; a Parallax look with continuous corners and flat milky frost.
- A dithered, ASCII cloud field behind the window.
- Pictures, video and web pages in the scrollback, shown by `see` and by the programs that know our escape sequence;
  trust rules decide what loads without a click.
- `see`, a small host helper that shows a file or address in the terminal.
- zsh prompt marks (OSC 133) added through our own `ZDOTDIR`, with your dotfiles left alone.
- Packages: the deb, AppImage and Arch package (tar and PKGBUILD) on Linux, with a launcher entry, icons and AppStream metadata;
  `scripts/install-local.sh` for a per-user install.
- Command line: `seesaw [folder]`, `seesaw -e program`, `--version`, `--help`.
- A log file with one old copy kept, and panics written to it.
- CI on Linux, macOS and Windows, and a release workflow that only ever makes a draft.

### Changed

- Release builds use thin LTO and are stripped.

<!-- LEAD: complete after merging the lanes. Everything below this line is yours to fill in, then delete this block.
  - settings pane (what it covers)
  - background dither: random seed, regenerate
  - terminal opacity setting
  - text polish pass
  - inlays: what shows now (images, video, web, charts, pdf...)
  - anything the other lanes added or left out
  - known issues for 1.0.0
-->
