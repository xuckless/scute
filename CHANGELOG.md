# Changelog

All notable changes are here, newest first. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and the project follows [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [1.2.1] - 2026-12-30

Mostly repairs for Windows, tried by hand in Windows 11. On Windows, Scute says once what was fixed; everywhere else the
update is quiet.

### Added

- Windows: Rex. Scute finds the Rex server on this computer, keeps terminals running in it and brings them back, and
  opens other computers over ssh, their Rex sessions included.
- Windows: PowerShell has the agnoster prompt, with your folder and git branch, and tells Scute where each command starts and
  ends, its status and the folder. Your own prompt stays, and no line in your profile is needed.
- PDFs open with nothing to install on Windows and Linux: PDFium comes with Scute.
- Settings that need Rex say so, with an Install button beside them, when Rex isn't on this computer. The sessions menu has
  one too.

### Fixed

- Windows: MP4 and other films play. They stopped with an error about a network path.
- Windows: closing a tab, a pane or the window no longer opens empty command windows.
- Windows: Starship's agnoster prompt shows the git branch and ends as it should. It relied on `sh`, which Windows
  doesn't have.
- Windows: the taskbar shows Scute's icon, in the colours of your theme, and changes with it.
- Windows: the command button sits next to the window buttons, without a gap.
- Windows: a tab is named after its shell, not after the path of `powershell.exe`.
- Windows: pictures and films an AI agent opens with `scee` show in your terminal, and the agent is told how it went.
- Windows: Sheldon is no longer offered; it has no Windows version.
- `scee` opens files with spaces in their names, also without quotes: `scee my film.mp4`.
- The status hook for AI agents ends without an error where there is no terminal.

## [1.2.0] - 2026-12-30

### Changed

- Close pane is on Cmd+Option+W (Ctrl+Shift+Alt+W elsewhere), no longer on Backspace, and Delete this session has no
  shortcut until you give it one: neither is a slip of the finger away. On a Mac, Cmd+Backspace erases the line you typed.
- A closing shortcut held down closes one thing, and a double click on a tab's cross closes one tab.
- With "Ask before closing" on, every way of closing asks: panes, sessions, the crosses in the menus and quitting too, and
  also for scripts and builds Scute has no icon for. It is still off until you turn it on.
- Tabs slide like workspaces, up and down when they are at the side, and the pill glides to the active one. New panes pop
  open, closed ones fade away, and the others glide to their new places.
- Windows: Scute draws its own bar, and the menu bar is gone. Minimize, maximize and close are where and how Windows 11
  has them: against the corner, as tall as the bar, close red under the pointer. Alt+Space opens the window menu. Alt+F4 closes the window instead of
  going to the program.
- Mac: Cmd+, opens the settings, as Cmd+E still does, and the shortcuts are on Cmd+/.
- Closing one of several windows ends its programs, as closing its tabs would. Sessions you opened whole keep running.
- Every setting has a plain name, long pages scroll smoothly, and the keyboard brings what it reaches into view.
- The settings have a new layout. The pages are in three groups down the side: Everyday, Looks and Scute. Each page
  shows what most people look for; everything else on it is in an Advanced fold, and the raw values have pages of their
  own under Advanced.
- A number has a slider with a mark at the value Scute comes with, and a field with minus and plus. Hold one of them to
  keep going, press the value to type it, drag it sideways, or use the arrow keys (Shift for ten steps). Press the
  slider twice to go back. The wheel changes a number only once you have moved the pointer onto it.
- The welcome is one pane of frosted glass that keeps its size and place: the steps on top, the buttons below, and only
  what is between them changes. Themes are picked from their pictures, and every button and switch ends at the same edge.
- A long list, such as the fonts, opens at a press and is searched by typing. Lists have no scrollbar.
- Shadows are real: a fine edge and a tight, short fade under each tab, button, card, menu and pane. The pattern no longer
  has a shadow painted into it, which could show where nothing stood. How strong they are is under Colours and shader.
- Cards stand out from the page, and a switch that is off is easy to see in every theme.
- While you hold Terminal opacity or Terminal frost, the settings are as see-through as the terminal will be. A row's
  help shows over its name and no longer covers its value. Its reset shows when the pointer is on the row.
- While the settings or the welcome are open, the bar's last button is the cross that shuts them. The page has none of its
  own.
- Finding what a key does is a button of words on the Shortcuts page, no longer an icon beside the search.
- Themes are cards, each a small terminal in its own colours. Press one to wear it, or its pen to change its colours.
- Your choices are now on the Privacy page, and Recommendations on Shell and Rex.
- The settings work from the keyboard: Tab and the arrows go from control to control.
- Mac: the menu bar has File, Edit, View, Panes, Window and Help instead of fourteen menus, with the Hide, Quit, Minimize
  and Zoom of any Mac app and their keys.
- A tab's icon is that of the program running in it, or of the one that started it (`git log` is Git, not its pager).
  Words in a title no longer pick it.
- Behind another window Scute draws at full pace, where it was held to 30 frames a second, and the pattern goes on
  moving. A tab's pulse rests there.
- The rows of Menus and bar have names, and the bar's buttons and the menus' rows are chosen from a list of actions.

### Added

- The machines saved in your ssh config are listed in the sessions menu. Press one: its Rex sessions join the menu if it
  has Rex, or a shell there opens in a tab. Nothing contacts a machine until you press it.
- Pair a phone or tablet: Settings, Shell and Rex, shows a code for the Rex app to scan, asks whether the device shows
  the right number, and lists the ones you let in, each with Remove.
- Agents can talk to each other, also from one machine to another over ssh, through Rex: `scee --agents` lists them,
  `scee --tell name@machine "text"` sends a message, a file with it if you like, and prints the answer. A message says that
  it comes from an agent and not from you.
- A skill that tells AI agents what they can do in Scute and Rex. Settings, Shell and Rex, adds it for Claude Code, Codex
  and OpenCode at one press, from one copy, and removes it again. An agent that is set up gets one line about it when it starts.
- A web address in the terminal opens beside it at a plain click, as `scee` shows it. Right click it for "Open in
  browser", or have every link go there: Settings, General, "Web links open". Files still open with Ctrl (Cmd on a Mac)
  held, and so do links in programs that use the mouse themselves.
- Hold a dragged tab over another one and let go: the two become one tab, side by side.
- Right-click a folder and choose Open in Scute, in the Mac's Finder, the Windows Explorer, KDE's Dolphin and GNOME's
  Files (which needs nautilus-python). On a Mac you can also drop a folder on the Dock icon.
- After an update a few short pages let you try what is new right there: wear a theme, hold one tab onto another, open a
  link beside the terminal, and set up Rex where you have none.
  What's new, in Help, the command menu and Updates and about, shows them again. New people get the whole welcome.
- Motion, under Layout and motion: Off, Calm or Lively, how fast, and where a new pane grows from. It is Off where your
  system asks for less motion, until you choose.
- Install the Rex server from the settings, fetched from Superlogical when you press it, and remove it again. The same
  row says whether it runs, and starts or stops it.
- Add `scee`'s line to your shell from the settings, and take it out again.
- Choose the shell that new tabs start, and which Rex server to use.
- Keep a prompt of your own, and turn suggestions or command colours off.
- The licences are in Updates and about.
- Make your own: a copy of the theme you wear, with its colours open.
- Reset all changes, at the foot of the settings' side. It asks once first.
- A page's title has a reset for that page alone when something on it differs.
- The search finds themes by name.
- More tabs than fit have an arrow at each end, lit where more wait. The wheel scrolls them.
- In a split, a pane's arrow button opens it in a tab of its own, right beside this one, still running. Zoom stays in
  the pane's menu and on its shortcut.
- A cleaner app icon: smooth plates instead of dots, the same drawing at every size. The installers' pictures match.
- The app icon takes your theme's colours in the welcome, the about page and, on a Mac, in the Dock while Scute runs.
- Splitting again the same way keeps the panes even, also in a Rex session: thirds, then quarters. Sizes you set yourself stay.
- In a narrow pane the header's buttons are in one menu, so none is cut off.
- Short notes such as Copied show at the bottom middle of the window.
- The prompt's blocks take each theme's own colours, and follow when you change the theme.
- Icons turn into one another: play to pause, a menu's button to its cross.

### Fixed

- Sessions on a Mac open from another machine: Scute looked for its Rex in the wrong place. It also finds it whatever
  shell that machine logs in with.
- A session on another machine comes back by itself after its ssh connection drops.
- A machine that can't be reached says why, in the menu, where it said nothing.
- A terminal you also have open on a phone takes your window's size again as soon as you type in it here.
- `scee` run by an AI agent shows the thing beside its terminal. Before, it ended up in the agent's own notes. An agent's
  state shows in its tab again too.
- An empty `REX_SERVER` counts as none.
- Mac: a window with many tabs comes back with all of them. Some were lost, as macOS refuses terminals made at once.
- Tabs down the side keep their height however many there are, and scroll, where they shrank to fit.
- Mac: in full screen the bar starts at the window's edge, not after room for buttons that aren't there.
- A split's pane without the keys keeps the same glass as the other: only its text dims.
- A new pane no longer starts with a stray `%` in zsh.
- The welcome shows in the first window only, not again in each new one.
- A drawing (SVG) shown with `scee` can no longer load other files, and one that is far too large or deep is refused.
- Animated GIFs move, and so do drawings with CSS animations. A picture from a web address shows.
- Starting Scute again opens a new window in the one already running, from the folder you are in. Two at once wrote over
  each other's saved tabs.
- A command rewritten by the mouse shows also when its quotes hold a line break, and no old text shines through it in a
  pane out of focus.
- Stopping Rex's server holds on Linux, where systemd started it again at once, and a server is found where there is no
  runtime folder.
- A switch's knob no longer stays large and on its old side after a press.
- Larger terminal text no longer makes the menus, settings and text boxes larger: the interface has a size of its own.
- A tab's name is changed in a real text field: it starts picked whole, the caret goes anywhere, and a press elsewhere
  keeps it.
- The settings open at once: they no longer wait for the list of fonts, and what they list is found much faster.
- Dragging a slider no longer writes the shell's prompt files at every step.
- The words in a menu's filter are in the middle of the field, with room under it.
- What you do while Rex is reconnecting is no longer lost, your panes are yours again afterwards, and a pane that opens
  at that moment waits for it.
- An accent typed as the first key after a film, a picture or a table combines.
- A download that a web page can't do in Scute opens in your browser.
- `clear` removes pictures even when more output follows at once, and a changed command shows when it wraps.
- Text fields treat emoji and accented letters as one.
- "Go to folder" works with fish and with names that start with a dash.
- The find count follows new output.
- A program left holding a closed terminal no longer keeps it open inside Scute, and an ssh host that never answers is
  given up in time.
- A full-screen window comes back full screen, and the smallest window size is right on high-density screens.
- A `rex` in `~/.local/bin` is found even when it isn't on the PATH.
- Giving the theme you wear another name no longer takes it off.
- The window can be dragged by its frame, wherever the pattern shows, and not by the bar alone.
- Mac: the pattern no longer goes flat after a while (Parallax 0.11.2).
- Mac: a shell without Rex shows its program's icon in its tab.
- Frosted glass that goes flat on a busy computer keeps its colour.
- The welcome says None where no wallpaper is chosen, and no longer says that everything on its last page is off.

## [1.1.2] - 2026-12-29

### Changed

- Built on Parallax 0.11.
- The installers have a look of their own. The Mac's `.dmg` opens on Scute and Applications with an arrow between them.
  The Windows setup is one small window: Install, then Start Scute. It asks for no admin, updates over an older version
  without uninstalling it or closing an open Scute, and removing Scute keeps your settings unless you tick otherwise. The
  `.msi` has our pictures. Both Windows installers now carry `scee`.
- Programs can no longer read what you last copied (OSC 52), here or over SSH, until you allow it: turn off "Keep what
  you copied private" under Your choices, or allow one host in `trust.json`. Pasting works as before.
- A pane's header has Zoom and Close only in a split: a lone pane is closed by its tab. Each `pane.buttons` row says when
  it shows (`when`: `always` or `split`).
- A pane's header takes a colour only from a full-screen program, and fades from one colour to the next.
- A shell with no prompt of its own now shows an agnoster prompt, and so does a Starship with no config of yours. Your
  own prompt is left as it is; `preset` `plain` in `shell.json` turns it off.

### Added

- The panel `scee` opens beside a terminal takes the keyboard. Click it, or reach it with the pane shortcuts, as if it
  were a pane: a film or song plays, skips, changes its volume and jumps by key; a picture zooms and moves; a document
  turns its pages; a table or text scrolls; a web page gets every key, typing included. Escape gives the keys back (in a
  page, `releaseKeys`), so does a click anywhere else, and a key the panel has no use for goes to its terminal. The keys
  and how far they skip are in the settings.
- Groundwork for Rex 1.1's block plugins. New Rex block, in the command menu, lists what the server can make (a shell
  today; a newer Rex's file browser and your own blocks by themselves) and opens it beside the active pane. Not yet
  tried against a 1.1 server.
- 42 more themes, among them Tokyo Night, Catppuccin, Dracula, Nord, Gruvbox and Solarized. `themes.json` in your config
  folder now lays over the shipped list by name, so changing one theme no longer hides the new ones.

### Fixed

- A shown thing's control bar, page and message have the round corners of the panel or frame they are in.
- The background took a fifth or more of a Mac's GPU for as long as the window was in front. It is painted only where no
  pane covers it now, in a floating window and over an unblurred wallpaper too, more cheaply under a see-through pane,
  and its steps no longer draw the bar and the panes again. It looks the same.
- An idle window woke 24 times a second for a film that wasn't playing, and drew itself anew every 0.7 s.
- The background missed a step now and then, and ran a little slower than `backdrop.fps`.
- Over a hundred bugs found in a review of the whole app. The ones that lost something or acted in the wrong place:
  - A second window's tabs replaced the first one's in the saved state. Every window's tabs are kept now, and come back
    together in one window.
  - Closing a pane could leave its background programs running.
  - Session and machine menus act on the server the row is from, and dragging, renaming, zooming and reopening a tab no
    longer act on another one.
  - A trust rule could be passed by with another spelling of the host's name.
  - Two saves of the settings at once could spoil the file, and an edit made by hand was written over.
- On a Mac, Scute never found Rex, and ran every shell without it; nor did it when started from a Rex pane.
- After a restart, a Rex session opened whole no longer followed changes made elsewhere.
- On a Mac, Option's accents (Option+E, then E) came out as two characters.
- A double click on the bar's empty room did nothing; it fills the window, or what your Mac is set to do.
- Inspect layout opened an empty panel.
- A picture or film shown in the line of a pane narrower than it lost its right side.
- On a Mac, the first prompt of a zsh tab said a command had failed before any had run.
- A shell outside Rex no longer takes itself for the Rex pane Scute was started from.
- A coloured prompt on the last row ran down into the strip below it.
- Shortcuts on a number or symbol key (Tab 1 to 9, text size, Next pane, the shortcuts list) did nothing on Linux, and
  typed stray characters into the shell.
- Clicking the find field sent what was typed to the terminal.
- Films stop when their pane leaves the screen.
- `scee` handles `?`, `#`, `--` and pipes in file names, and no longer prints a file name's control characters.
- AltGr types its character instead of a Ctrl+Alt shortcut.
- macOS and Windows get their own shortcuts where the system keeps the usual one, and Windows can check for updates. The
  Windows ones have not been tried on a real machine yet.
- The pane header flickered with the program's top row: when two colours shared it about evenly, when a program cleared
  and repainted slowly, and when coloured output scrolled by. It now follows only a colour that clearly leads, and rests
  while the row keeps changing. It also took a new colour late, as it waited for something else to draw.
- The header's name and icons can be read on any colour a program gives it, and in a see-through terminal a program's
  colour is as solid in the header as in its own cells.
- A block in a Rex session that isn't a terminal (its file copies and tunnels, a plugin's block) had an unrelated local
  shell shown in its place. It shows its terminal if it has one, or says that Scute can't show it yet, and is left
  running in Rex.

## [1.1.1] - 2026-12-28

### Fixed

- The scrollback kept only a few hundred rows, whatever `scroll.scrollback` said. It now keeps about that many (10,000
  as shipped); `scroll.scrollbackBytes` at 0 is no limit in bytes.
- A failed AppImage update deleted the folder the AppImage was in, with everything else in it.
- Closing one pane of a Rex session on this machine quit Scute on a Mac, and did nothing on Linux.
- A new tab in a Rex session opened whole was made but not shown, and typing went on in the old one.
- A program that could not be ended was not always reported.
- `install.sh` could be published with Windows line endings, which no shell reads.

## [1.1.0] - 2026-12-21

### Added

- Files dropped on a pane still type their paths, and a small menu at the pointer now offers Copy here and Move here:
  into the folder the pane is in. Nothing there is written over (a taken name gets a number), and typing on closes the
  menu. `mouse.dropMenu` turns it off. For folders on this computer; files don't go to another machine yet.
- A closed tab's programs run on for a minute, and Reopen closed tab brings it back as it was, still running
  (`tabs.keepClosed`, in Settings under Tabs; 0 ends them at once, as before). In a Rex session opened whole, Rex holds
  them, for about a minute. Closing the window still ends everything.
- Split any pane, any way: right-click a pane, or its header (also when a program has the mouse), for Split right, left,
  down and up, Zoom and Close pane. `splitLeft` and `splitUp` can have shortcuts too.
- `scee` shows things in a split beside the terminal that asked, not in its text: the next one takes the same place, the
  border drags, and the keys stay in the terminal. `--in line` shows one in the text as before; Settings, Panes has
  the choice for all (`inlay.opens`: `split` or `line`).
- New tabs and splits start in the folder of the pane they were opened from, Rex's included (`tabs.startIn`, in
  Settings under Tabs: `here` or `home`).
- Tabs drag like real tabs: the dragged one lifts and follows the pointer, the others slide aside to make room,
  and it eases into its place when let go. Dropped on a pane of the tab on show, it becomes a split on that side
  (the half it would take is frosted while it is over it). Dragged far from the tabs, or out of the window, it opens
  in a window of its own. Both can be turned off in Settings under Tabs (`tabs.dropSplit`, `tabs.tearOff`,
  `tabs.tearOffAt`).

### Changed

- The window no longer waits for anything slow. A tab, a split or the tabs of the last time show at once and their
  shells open meanwhile (what is typed before then is kept, in order); a server that takes its time no longer freezes
  the window. Closing a tab and finding a program's icon happen off the window's thread too.
- A Rex session opened whole is kept by Rex: resizing, swapping, zooming, focusing, renaming and reordering its tabs
  and splits, and dropping a tab beside a pane, are told to Rex, so they are the same in every client and after a
  restart. They used to last only until Rex's next change. Names and zoom set elsewhere show here.
- Clear and Reset clear Rex's own copy of the terminal too, so the old history no longer comes back with the next
  attach.
- A program that floods the screen no longer holds up drawing or keys, in its own tab or behind another. Output is
  taken in short turns, a tab behind another draws nothing for it, and a pane is drawn again only when it changed.

### Fixed

- After Ctrl+C on a program that had the mouse, the shell could seem to hang: the mouse still reported to it, and every
  move was typed at the prompt and run as commands. A prompt now ends what such a program left on (mouse reports and a
  held screen).
- Clicking a tab right after the row changed under the pointer selects that tab, not the one that was there before.
- A Rex link said it was ready a moment before it took requests, so the very first call could fail with "Rex is
  reconnecting".
- `clear` and Ctrl+L take away the pages, pictures and films that were on the screen; a full-screen program clearing
  its own screen leaves them.
- zsh on macOS no longer puts the kit's folder on PATH twice when it is reached through a link (`/var` is
  `/private/var` there).

## [1.0.3] - 2026-12-19

### Fixed

- The pane header no longer flickers with the program's top row: it showed the frame before the newest (so it ran
  out of step with the row), and it blinked with every redraw that clears the row first. It now takes a colour once it
  has held for `pane.headerSettleMs` (150 ms) and redraws as soon as it does.

## [1.0.2] - 2026-12-18

### Added

- Updates: each start asks GitHub, quietly, whether a newer Scute is out, and says so in a short note. Settings,
  Updates shows the version you have and what is out, with one button: Update (where the install script or an
  AppImage put Scute), or the release page (packages the system owns), then Restart. Nothing updates by itself; "Check
  at start" turns the check off.

## [1.0.1] - 2026-12-18

### Added

- `install.ps1` installs Scute on Windows for one person (no admin), checked against `SHA256SUMS`:
  `irm https://github.com/xuckless/scute/releases/latest/download/install.ps1 | iex`.

### Fixed

- A cursor that only moves is drawn at once: a space typed at the end of a line, or a trailing space deleted, in
  programs that only move the cursor for it (Claude Code), showed late.
- `scee` shows films, pictures and pages in a Rex session too; it took a Rex shell for a terminal that can't.
- The shell setup finds your own Starship and Sheldon in `~/.local/bin` and the like when Scute was started from the
  launcher, and leaves your own `starship.toml` and Sheldon plugins in charge instead of covering them with its own.

## [1.0.0] - 2026-12-18

The first release. Scute was called Seesaw while it was made: its config, data, state and cache folders move to their
new names once, on the first start (Sheldon's paths follow).

### Added

- Your choices: the first start lists every safety popup and what closing a tab does, in plain words, each with a switch.
- A cross on every session and tab row ends it at once and leaves the menu open; a chevron or a right click opens its
  small menu beside the pointer, and names are edited in place.
- Closing a tab or pane ends every program in it, and a shell that exits takes its pane with it.
- The window's size, tabs, splits and running shells are saved as they change and come back, also after a crash.
- The mark, the app icon and the README pictures, all drawn by `scripts/brand.py`.
- A terminal on libghostty (parsing, selection, mouse reporting, semantic prompt marks, snapshot restore) drawn by
  Parallax, with the grid covering the whole sheet.
- Sessions in Rex through its public API, with a local PTY as the fallback behind the same interface.
- Tabs on any side, nested splits with a pane header, zoom for one pane, and more windows.
- An interface made of data: colours, type, motion, keys, trust and commands are JSON in `data/`, and your changes are
  merge patches in the config folder that every window follows as they change.
- Seven themes built from nine colours each, with every interface colour derived from them.
- Our own icons, menus, bar buttons and tabs; a Parallax look with continuous corners and flat milky frost.
- A dithered, ASCII cloud field behind the window.
- Pictures, video and web pages in the scrollback, shown by `scee` and by the programs that know our escape sequence;
  trust rules decide what loads without a click.
- `scee`, a small host helper that shows a file or address in the terminal.
- zsh prompt marks (OSC 133) added through our own `ZDOTDIR`, with your dotfiles left alone.
- Packages: a deb, an AppImage and a portable archive on Linux, with a launcher entry, icons and AppStream metadata; a
  dmg and an archive on macOS; an installer and an MSI on Windows. `install.sh` installs the archive for one person,
  checked against `SHA256SUMS`; `scripts/install-local.sh` does the same from a build of your own.
- Command line: `scute [folder]`, `scute -e program`, `--version`, `--help`.
- A log file with one old copy kept, and panics written to it.
- CI on Linux, macOS and Windows, and a release workflow that only ever makes a draft.
- Settings (Ctrl+Shift+E): every value of every data file with a fitting control, found by name or by pressing a key.
  Shortcuts are recorded in place and clashes are named. Changes can be copied, imported, reset one at a time or all.
- The background is made from a seed; "New background" draws a new one. A picture of your own can lie under it.
- A see-through terminal: opacity and frost for the panes, opacity and blur for the window.
- Text drawn on the device's pixels: sprites for box drawing, blocks, braille and Powerline, bundled colour emoji,
  real bold and italic faces, every underline style, blink, minimum contrast.
- Scrolling by pixels with a scrollbar to hold, find, jumps between prompts, links and paths, word and block selection.
- Kitty, iTerm2 and Sixel pictures from any program.
- Inline tables, charts, songs, films, documents and web pages with `scee`; local files show at once, the rest wait for
  a click.
- A command palette, tabs that can be named, moved, muted and restored, panes resized by hand or by key,
  notifications, and answers to agents in place.
- Rex sessions and remote hosts over ssh from the sessions menu; sessions open whole and stay in step with other
  clients; lost connections come back by themselves.
- Marks for over 200 tools on tabs, menus and pane headers, by the program really in front.
- Recommendations: Starship, Sheldon and skink set up in one click, each download pinned and checked, no dotfile
  edited. The prompt can be the same as Oh My Zsh's agnoster.
- Shell integration for zsh, bash, fish and nushell.
- The layout inspector (Ctrl+Shift+I).

### Changed

- Release builds use thin LTO and are stripped.

- Wallpapers: your own pictures under or instead of the dither, and films or GIFs that move while the window is in
  front (with ffmpeg; without it, their first frame).
- Files clicked in the terminal can open in skink, in a tab of their own and at their line (off by default).
- Move a tab to a new window; change any shortcut from the palette.

### Known gaps

- Songs show a plain bar, not their waveform.
- Films as wallpaper have only been measured at 1080p; a change to their frame rate counts from the next film.
- Documents need PDFium, which is not bundled.
- Kitty pictures set behind the text are drawn over it.
- The layout inspector's side panel is empty (a Parallax fault); its marks on the page work.
- Windows and macOS: the shared crates are checked, the app itself has not been run there.
- The shell kit (Starship, Sheldon) is set up on this machine only, not on remote hosts; fish and Nushell get the
  prompt but no plugins; Sheldon has no build for Intel Macs; Windows has no shell integration yet.
- The macOS and Windows installers hold Scute alone; `scee` comes with the archives and the install script.
