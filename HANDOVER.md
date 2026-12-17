# Handover (2026-12-17, 1.0 build)

Read AGENTS.md first (rules, locked decisions), then this, then TODO.md. Everything is on branch `v1`; `main` is
untouched and nothing is pushed.

## Owner's standing rules

- Change only what was asked; ask before any other visual or layout change.
- No caps, no subtitles, no mono fonts outside the grid. Flat milky frost, no bezels. Our own widgets only.
- Commit locally only. No co-author or AI attribution lines, also not through agents.
- Don't build every worktree: the machine runs out of memory. Check with `skink code diagnostics`, build in one place.

## How it fits together now

- `crates/config/src/store.rs`: `data/*.json` is what ships; `~/.config/seesaw/*.json` holds merge patches over it. A value
  that can't be costs only its own section. `crates/app/src/live.rs` is the running copy every window follows.
- A new field in `data/ui.json` (and its serde struct) is a setting by itself. Names, ranges and sections:
  `data/settings.json`. Tests fail when a leaf has no section or an action is in no shortcut group.
- Actions: one row in `ACTIONS` (`shell.rs`), words and icon in `ui.json` `actions`, key in `keys`.
- Menus close through `shut_menu`, which gives the keys back. Panes give up only `grid_chords`: menu keys such as Enter
  are always the program's (tested).
- Tool marks: `data/programs/marks.json`, made by `scripts/icons.py`; licences in NOTICE.
- The shell setup: `crates/kit`, `data/shell.json`, `data/shell/`. `crates/kit/tests/agnoster.rs` compares the Starship preset with
  Oh My Zsh's agnoster cell by cell.
- See it: `scripts/shot.sh out.png 1400x900 3 "text:ls" key:enter` runs the real window in a private GNOME Shell and drives it.

## Open

See "Known gaps" in CHANGELOG.md and TODO.md. The app icon is a placeholder.
