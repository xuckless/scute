<h1 align="center"><img src="assets/brand/scute-wordmark.svg" height="120" alt="Scute"></h1>

<p align="center"><img src="assets/brand/two-way.svg" width="640" alt="Dragging a film's playhead rewrites the command that opened it"></p>

A terminal for people who want more than text. The shell runs in [Rex](https://www.superlogical.com/rex) (or a local
PTY), [libghostty](https://github.com/ghostty-org/ghostty) reads it, and [Parallax](https://parallaxrs.dev) draws it.
Programs can put pictures, video, web pages and charts in the scrollback. Changing one with the mouse rewrites the
command that made it, so the command line stays the record of what happened.

The whole interface is data (JSON), and you can edit it while the app runs.

Linux is where it is made and used every day. The macOS and Windows builds come from the same release, but nobody has
run them on real hardware yet.

## Install

For you alone, no sudo or admin; every file is checked against the release's `SHA256SUMS` before anything is installed.

Linux (x86-64) and macOS (Apple silicon and Intel):

```sh
curl -fsSL https://github.com/xuckless/scute/releases/latest/download/install.sh | sh
curl -fsSL https://github.com/xuckless/scute/releases/latest/download/install.sh | sh -s -- --uninstall
```

Linux gets `scute` and `scee` in `~/.local/bin` with the launcher entry and icons; macOS gets `Scute.app` in
`~/Applications` and both commands in `~/.local/bin`.

Windows (x86-64), in PowerShell:

```powershell
irm https://github.com/xuckless/scute/releases/latest/download/install.ps1 | iex
& ([scriptblock]::Create((irm https://github.com/xuckless/scute/releases/latest/download/install.ps1))) -Uninstall
```

That puts `scute` and `scee` in `%LOCALAPPDATA%\Programs\scute`, on your PATH, with a Start menu entry.
`SCUTE_VERSION=1.0.0` (on Windows `$env:SCUTE_VERSION`) picks a release instead of the newest. Your settings are left
alone on uninstall.

The [releases page](https://github.com/xuckless/scute/releases) also has packages: a `.deb`, an AppImage and an archive
on Linux, a universal `.dmg` and an archive on macOS, a setup `.exe` (for you alone, no admin), an `.msi` (for every
user, asks for admin) and a zip on Windows. All but the `.dmg` carry `scee` next to `scute`. Files that aren't signed yet
bring up a warning: macOS says it could not verify Scute, and Open Anyway is in System Settings under Privacy & Security;
Windows says it protected your PC, and Run anyway is under More info.

From a build you made yourself, on Linux:

```sh
cargo build --release -p scute -p scee
scripts/install-local.sh              # scute and scee in ~/.local/bin, with the launcher entry and icons
scripts/install-local.sh --uninstall
```

## Build

You need Rust 1.100 (`rust-toolchain.toml` picks it for you), Zig 0.17 (libghostty is built from source; the first build
downloads Ghostty's source, so it needs the network) and a C compiler.

Linux build libraries:

| Distro | Command |
|---|---|
| Fedora | `sudo dnf install gcc pkgconf-pkg-config fontconfig-devel freetype-devel wayland-devel libxkbcommon-x11-devel libxcb-devel vulkan-loader mesa-vulkan-drivers` |
| Debian, Ubuntu | `sudo apt install build-essential pkg-config libfontconfig-dev libfreetype-dev libwayland-dev libx11-xcb-dev libxkbcommon-x11-dev libxcb1-dev libvulkan-dev mesa-vulkan-drivers` |
| Arch | `sudo pacman -S base-devel fontconfig freetype2 wayland libxkbcommon-x11 libxcb vulkan-icd-loader` and your GPU's Vulkan driver |

Zig 0.17 is too new for most distributions: take it from [ziglang.org](https://ziglang.org/download/) and put it on
your `PATH`.

```sh
cargo run -p scute                   # debug build
cargo run --release -p scute -- ~/Dev          # start in a folder
cargo test --workspace
```

### Pictures, video and web pages (optional)

The engines are the system's, opened when first needed. Without them the terminal works and those views say what is
missing.

| What | Needs | Fedora | Debian | Arch |
|---|---|---|---|---|
| Video | GStreamer 1.24 or later and its plugins | `gstreamer1-plugins-base gstreamer1-plugins-good` | `gstreamer1.0-plugins-base gstreamer1.0-plugins-good` | `gst-plugins-base gst-plugins-good` |
| Web pages | WPE WebKit 2.54 or later and bubblewrap | `wpewebkit bubblewrap` | `libwpewebkit-2.0-1 bubblewrap` | `wpewebkit bubblewrap` |

Fedora and Arch ship WPE WebKit 2.54 today. Debian has it only in unstable and testing (stable has 2.48, too old). Views
need a Wayland session; on X11 they stay placeholders. Fedora leaves H.264 to third-party repositories.

## Packages

`scripts/package.sh [deb] [appimage] [pacman]` makes the Linux packages with `scee` next to `scute`, the launcher entry,
icons and licences (it needs `cargo install cargo-packager --locked`; the AppImage also needs libfuse2 and `file`).
The files go to `target/release`. `cargo parallax package windows|macos`, run in `crates/app`, makes the others; it
reads `crates/app/parallax.toml`.

`scripts/release.sh` makes this machine's packages and archive in `target/dist` with a `SHA256SUMS`;
`scripts/release.sh all` takes the other platforms' files from the release workflow's last run. Pushing a `v*` tag runs
that workflow on Linux, macOS (one universal build) and Windows, and it leaves a draft release to check and publish.

## scee

`scee` asks Scute to show something in a split beside the terminal:

```sh
scee photo.jpg
scee film.mp4
scee https://example.com
scee photo.jpg --in line --cols 80   # in the scrollback, 80 columns wide
```

A picture or film is shown by its extension; any other web address is a page. `scee` only prints a short escape
sequence (and with `--in line` blank rows for it to sit in), so it is safe to run anywhere. It is small and has no
window code, so it also runs on the hosts you log in to.

Click the split and it takes the keyboard: space plays a film, the arrows skip, a page gets all you type. Escape gives
the keys back to the terminal (in a page, `releaseKeys`). [Keys](#keys) has them all.

### Agents

AI agents can use `scee` too: it shows the thing beside the terminal they sit in. In Rex they can also talk to each
other, here and on machines you reach over ssh:

```sh
scee --agents                                   # who is running, where, and what they are doing
scee --tell work@studio "text" --with file.log  # sends it, waits, prints the answer
```

The other side needs only Rex. A message says that it comes from an agent, not from you. "Scute skill", under Shell and
Rex in the settings, tells Claude Code, Codex and OpenCode about all of this, and takes it back at one press.

## Your shell

Scute marks prompts (OSC 133) for zsh, bash, fish and nushell through its own startup files, and never edits your
dotfiles.

A shell with no prompt of its own shows an agnoster prompt in zsh, bash and fish from the first start, with nothing to
install: folder, git branch (yellow when anything is changed) and a mark when the last command failed. A Starship with
no config of yours looks the same. A prompt you set up (your own Starship config, an Oh My Zsh theme, Powerlevel10k, a
`PS1` of your own) stays as it is. `{ "preset": "plain" }` in `shell.json` turns this off. It needs a font with
Powerline symbols (Scute's own has them). Nushell and Windows PowerShell keep their own prompt, and a Rex session shows
it once the line from `scee --init` is in your shell's startup file.

"Shell and Rex" in the settings sets up [Starship](https://starship.rs) and
[Sheldon](https://sheldon.cli.rs) in one click, each download pinned and checked: a faster stand-in for Oh My Zsh, with
a prompt that can look like its agnoster theme. Fish and nushell get the prompt but no plugins yet; Windows has no
shell integration yet.

## Settings

The bundled defaults are in `data/` (`themes.json`, `ui.json`, `commands.json`, `trust.json`, `icons.json`). Your
changes go in the same file names in the config folder:

- Linux: `~/.config/scute` (or `$XDG_CONFIG_HOME/scute`)
- macOS: `~/.config/scute`
- Windows: `%APPDATA%\scute`

A file there holds only what you want to change, as a JSON merge patch over the default (RFC 7386): objects merge,
`null` removes a key, and an array replaces the whole array. A new version's defaults still reach you for everything
you left alone.

`themes.json` is the exception: it is a list laid over the shipped themes by name. A theme with a shipped name replaces
that one, a new name is added after them, and the ones you don't mention stay, so new themes reach you. Shipped themes
can be changed and reset, but not renamed or removed. For example `~/.config/scute/ui.json`:

```json
{ "theme": "walnut", "backdrop": { "fps": 6 } }
```

Scute reads the files again when they change, and every open window follows. A file that doesn't parse is skipped and the default
stays. Delete a file to go back to the defaults.

## Keys

App shortcuts are Ctrl+Shift on Linux and Windows and Cmd on macOS. Plain Ctrl always goes to the program in the
terminal. The table is `keys` in `ui.json`, so every shortcut can be changed; `mod` stands for the pair above. The
table below is made by `scripts/keys-table.py` from that file.

<!-- keys:start -->
| Key | Does |
|---|---|
| mod+k | Find a command |
| mod+b | Show or hide tabs |
| mod+shift+b | Move the tabs |
| mod+e | Settings |
| mod+d | Split right |
| mod+shift+d | Split down |
| mod+] | Next pane |
| mod+shift+w | Close pane |
| mod+j | Next agent waiting |
| mod+t | New tab |
| mod+w | Close tab |
| mod+tab | Next tab |
| mod+shift+tab | Previous tab |
| mod+c | Copy |
| mod+v | Paste |
| mod+= | Bigger text |
| mod+- | Smaller text |
| mod+0 | Actual text size |
| mod+y | Next theme |
| mod+n | New window |
| mod+shift+enter | Zoom pane |
| mod+shift+y | New background |
| mod+f | Find |
| mod+g | Find older |
| mod+shift+g | Find newer |
| mod+shift+f | Close find |
| mod+up | Previous prompt |
| mod+down | Next prompt |
| mod+home | Scroll to top |
| mod+end | Scroll to bottom |
| shift+pageup | Page up |
| shift+pagedown | Page down |
| mod+a | Select all |
| mod+o | Copy last output |
| mod+l | Clear |
| mod+r | Reset terminal |
| mod+, | Keyboard shortcuts |
| mod+i | Inspect layout |
| ctrl+shift+escape | Give the keys back to the terminal |
| mod+shift+t | Reopen closed tab |
| mod+shift+r | Rename tab |
| mod+1 | Tab 1 |
| mod+2 | Tab 2 |
| mod+3 | Tab 3 |
| mod+4 | Tab 4 |
| mod+5 | Tab 5 |
| mod+6 | Tab 6 |
| mod+7 | Tab 7 |
| mod+8 | Tab 8 |
| mod+9 | Last tab |
| mod+shift+left | Pane on the left |
| mod+shift+right | Pane on the right |
| mod+shift+up | Pane above |
| mod+shift+down | Pane below |
| mod+shift+h | Widen pane to the left |
| mod+shift+l | Widen pane to the right |
| mod+shift+k | Grow pane upward |
| mod+shift+j | Grow pane downward |
| mod+shift+0 | Even out panes |
| mod+shift+s | Swap panes |
| f11 | Full screen |
| down | Next row |
| up | Previous row |
| mod+enter | Change shortcut |
| enter | Pick the row |
| escape | Close the menu |
| backspace | Erase a letter |
| mod+shift+o | Go to folder |
| mod+shift+pageup | Move tab left |
| mod+shift+pagedown | Move tab right |
| mod+shift+u | Mark as unread |
| escape | Panel: give the keys back to the terminal |
| space, k | Film and sound: play or pause |
| left, j | Film and sound: skip back |
| right, l | Film and sound: skip ahead |
| shift+left | Film and sound: skip back a little |
| shift+right | Film and sound: skip ahead a little |
| up | Film and sound: louder |
| down | Film and sound: quieter |
| m | Film and sound: sound off or on |
| home | Film and sound: to the start |
| end | Film and sound: to the end |
| 0 | Film and sound: to 0 % |
| 1 | Film and sound: to 10 % |
| 2 | Film and sound: to 20 % |
| 3 | Film and sound: to 30 % |
| 4 | Film and sound: to 40 % |
| 5 | Film and sound: to 50 % |
| 6 | Film and sound: to 60 % |
| 7 | Film and sound: to 70 % |
| 8 | Film and sound: to 80 % |
| 9 | Film and sound: to 90 % |
| =, shift+= | Picture: closer |
| - | Picture: further away |
| 0 | Picture: fit |
| left | Picture: move left |
| right | Picture: move right |
| up | Picture: move up |
| down | Picture: move down |
| right, down, pagedown | Document: next page |
| left, up, pageup | Document: previous page |
| home | Document: first page |
| end | Document: last page |
| up | Table and text: scroll up |
| down | Table and text: scroll down |
| pageup | Table and text: page up |
| pagedown | Table and text: page down |
| home | Table and text: to the top |
| end | Table and text: to the bottom |
<!-- keys:end -->

## Trust

Scute never asks "are you sure?" on its own. Closing a tab ends every program in it, pasting pastes, and pictures, films
and web pages that a program shows load at once. That also means any program you run, here or on a computer you are
logged in to, can open a web address. What you last copied is the exception: programs can't read it until you turn off
"Keep what you copied private". The first start shows every safety popup with a switch, all off; they and that switch
stay in the settings under "Privacy".

The finer rules are data in `trust.json` and take `show`, `click` or `never`. You can change a rule for one host:

```json
{ "hosts": { "example.com": { "web_pages": "click", "clipboard_read": "show" } } }
```

## Rex

Scute uses Rex, the terminal session server, when it is running (`rex server status`), through its public API on
`unix:///run/user/$UID/rex/server.sock`. Without Rex, or when it
can't be reached, the shell runs in a local PTY behind the same interface, and everything else works the same. Set
`REX_SERVER` to use another socket.

The sessions menu also lists the machines saved in your ssh config. Pick one: its Rex sessions join the menu, or, without
Rex there, a shell opens over ssh. To use this computer's terminals from an iPhone or iPad with the Rex app, press "Pair a
device" under Shell and Rex in the settings, scan the code and check the number.

## Command line

```sh
scute                  # a window with your shell
scute ~/Dev            # the first shell starts in this folder
scute -e htop          # run a program in the first pane instead of the shell
scute --version
```

Logs and panics go to `scute.log` in the state folder (`~/.local/state/scute` on Linux, `~/Library/Logs/scute` on
macOS, `%LOCALAPPDATA%\scute` on Windows). The old log is kept as `scute.log.1`. `RUST_LOG=debug` says more.

## Licence

Apache-2.0. Bundled fonts, ported code and every dependency's licence are listed in `NOTICE` and `licenses/`.
