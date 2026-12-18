# Handover (2026-12-18, 1.0.0)

Read AGENTS.md first (rules, locked decisions), then this, then TODO.md (both local, not in the repo). Work is on
`main`; the repo is public and 1.0.0 is the first release (`scripts/release.sh`, a `v*` tag, see AGENTS.md "Release").

## Owner's standing rules

- Change only what was asked; ask before any other visual or layout change.
- No caps, no subtitles, no mono fonts outside the grid. Flat milky frost, no bezels. Our own widgets only.
- Commit freely; push, tag and release only when the owner says. No co-author or AI attribution lines, also not
  through agents.
- Don't build every worktree: the machine runs out of memory. Check with `skink code diagnostics`, build in one place.

## How it fits together now

- `crates/config/src/store.rs`: `data/*.json` is what ships; `~/.config/scute/*.json` holds merge patches over it. A value
  that can't be costs only its own section. `crates/app/src/live.rs` is the running copy every window follows.
- A new field in `data/ui.json` (and its serde struct) is a setting by itself. Names, ranges and sections:
  `data/settings.json`. Tests fail when a leaf has no section or an action is in no shortcut group.
- Actions: one row in `ACTIONS` (`shell.rs`), words and icon in `ui.json` `actions`, key in `keys`.
- Menus close through `shut_menu`, which gives the keys back. Panes give up only `grid_chords`: menu keys such as Enter
  are always the program's (tested).
- Tool marks: `data/programs/marks.json`, made by `scripts/icons.py`; licences in NOTICE.
- The shell setup: `crates/kit`, `data/shell.json`, `data/shell/`. `crates/kit/tests/agnoster.rs` compares the Starship preset with
  Oh My Zsh's agnoster cell by cell.
- See it: `scripts/shot.sh out.png 1400x900 6 key:escape "text:ls" key:enter` runs the real window in a private GNOME
  Shell and drives it (escape closes the first-start sheet).
- Old name: Seesaw. `store::move_former_folders` moves its folders once at start; nothing else should say it.

## Open

See "Known gaps" in CHANGELOG.md and TODO.md.
