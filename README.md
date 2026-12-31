<h1 align="center"><img src="assets/brand/scute-wordmark.svg" height="110" alt="Scute"></h1>

<p align="center">A terminal with pictures, films and web pages in it.<br>Free, for Linux, macOS and Windows.</p>

<p align="center">
<a href="#install">Install</a> &nbsp;·&nbsp;
<a href="#uninstall">Uninstall</a> &nbsp;·&nbsp;
<a href="#show-things">Show things</a> &nbsp;·&nbsp;
<a href="#reference">Reference</a> &nbsp;·&nbsp;
<a href="CHANGELOG.md">What's new</a>
</p>

<p align="center"><img src="assets/readme/picture.webp" width="860" alt="A terminal on the left, and the picture it opened on the right"></p>

- **Media beside the shell.** Pictures, films, songs, PDFs, tables, charts and web pages open beside your commands.
- **Commands that follow the mouse.** Drag a film to another moment, and the command that opened it changes to match.
- **Tabs and splits.** Hold one tab over another and let go, and they share the window.
- **Other computers and your phone.** Shells keep running in [Rex](https://www.superlogical.com/rex), and open from any machine you reach over ssh.
- **AI agents.** They can show you things, and send each other messages.
- **Themes.** 49 of them, with frosted glass if you want it, and every setting can be changed.

<p align="center"><img src="assets/readme/themes.webp" width="860" alt="The themes in Scute's settings, each shown as a small terminal"></p>

## Install

**Linux and macOS**

```sh
curl -fsSL https://github.com/xuckless/scute/releases/latest/download/install.sh | sh
```

**Windows**, in PowerShell

```powershell
irm https://github.com/xuckless/scute/releases/latest/download/install.ps1 | iex
```

No sudo and no admin: it installs for you alone, and checks every file first. To update, run the same line again or press
Update in the settings.

**Or download a file** from the [latest release](https://github.com/xuckless/scute/releases/latest):

| System | Files |
|---|---|
| Linux, x86-64 | `.deb`, AppImage, `.tar.gz` |
| macOS, Apple silicon and Intel | `.dmg`, `.tar.gz` |
| Windows, x86-64 | `.exe` for you alone, `.msi` for everyone, `.zip` |

<details>
<summary><b>If your system warns about the file</b></summary>
<br>

The files aren't signed yet. The commands above avoid most of the warnings.

- **macOS** says it could not verify Scute. Open System Settings, Privacy & Security, and press Open Anyway.
- **Windows** says it protected your PC. Press More info, then Run anyway.

</details>

<details>
<summary><b>What goes where, and picking a version</b></summary>
<br>

| System | The app | Commands |
|---|---|---|
| Linux | `~/.local/bin`, with a launcher entry and icons | `scute`, `scee` in `~/.local/bin` |
| macOS | `~/Applications/Scute.app` | `scute`, `scee` in `~/.local/bin` |
| Windows | `%LOCALAPPDATA%\Programs\scute`, with a Start menu entry | `scute`, `scee` on your `PATH` |

Set `SCUTE_VERSION=1.0.0` (on Windows `$env:SCUTE_VERSION`) for a release other than the newest. The `.dmg` is the one
download without `scee`.

Linux is where Scute is made and used every day. It is also tried on a real Mac. The Windows build is
tried in Windows 11, in a virtual machine without a graphics card.

</details>

## Uninstall

Your settings stay where they are.

**Linux and macOS**

```sh
curl -fsSL https://github.com/xuckless/scute/releases/latest/download/install.sh | sh -s -- --uninstall
```

**Windows**, in PowerShell

```powershell
& ([scriptblock]::Create((irm https://github.com/xuckless/scute/releases/latest/download/install.ps1))) -Uninstall
```

Installed from a package? Remove it the way your system removes apps.

## Show things

```sh
scee photo.jpg
scee film.mp4
scee results.csv --as plot
scee https://example.com
```

Click what opened and it takes the keyboard: space plays a film, the arrows skip. Escape goes back to the terminal.

<details>
<summary><b>More about scee</b></summary>
<br>

`scee photo.jpg --in line --cols 80` shows it in the text instead, 80 columns wide. `scee --help` has every kind and flag.

A picture or film is shown by its extension; any other web address is a page. `scee` only prints a short escape sequence
(and with `--in line` blank rows for it to sit in), so it is safe to run anywhere. It is small and has no window code, so
it also runs on the hosts you log in to.

In a page, `releaseKeys` gives the keys back, as pages get all you type.

</details>

<details>
<summary><b>Agents</b></summary>
<br>

AI agents can use `scee` too: it shows the thing beside the terminal they sit in. In Rex they can also talk to each
other, here and on machines you reach over ssh:

```sh
scee --agents                                   # who is running, where, and what they are doing
scee --tell work@studio "text" --with file.log  # sends it, waits, prints the answer
```

The other side needs only Rex. A message says that it comes from an agent, not from you. "Scute skill", under Shell and
Rex in the settings, tells Claude Code, Codex and OpenCode about all of this, and takes it back at one press.

</details>

## Reference

<details>
<summary><b>Keyboard shortcuts</b></summary>
<br>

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

</details>

<details>
<summary><b>Settings files</b></summary>
<br>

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

</details>

<details>
<summary><b>Your shell and prompt</b></summary>
<br>

Scute marks prompts (OSC 133) for zsh, bash, fish and nushell through its own startup files, and never edits your
dotfiles.

A shell with no prompt of its own shows an agnoster prompt in zsh, bash, fish and PowerShell from the first start, with nothing to
install: folder, git branch (yellow when anything is changed) and a mark when the last command failed. A Starship with
no config of yours looks the same. A prompt you set up (your own Starship config, an Oh My Zsh theme, Powerlevel10k, a
`PS1` of your own) stays as it is. `{ "preset": "plain" }` in `shell.json` turns this off. It needs a font with
Powerline symbols (Scute's own has them). Nushell keeps its own prompt. A Rex session shows it once the
line from `scee --init` is in your shell's startup file; PowerShell needs no such line.

"Shell and Rex" in the settings sets up [Starship](https://starship.rs) and
[Sheldon](https://sheldon.cli.rs) in one click, each download pinned and checked: a faster stand-in for Oh My Zsh, with
a prompt that can look like its agnoster theme. Fish, nushell and PowerShell get the prompt but no plugins. There is no
Sheldon for Windows, so it isn't offered there.

</details>

<details>
<summary><b>Rex, other machines and phones</b></summary>
<br>

Scute uses Rex, the terminal session server, when it is running (`rex server status`), through its public API on
`unix:///run/user/$UID/rex/server.sock` (a named pipe on Windows). Without Rex, or when it
can't be reached, the shell runs in a local PTY behind the same interface, and everything else works the same. Set
`REX_SERVER` to use another socket.

The sessions menu also lists the machines saved in your ssh config. Pick one: its Rex sessions join the menu, or, without
Rex there, a shell opens over ssh. To use this computer's terminals from an iPhone or iPad with the Rex app, press "Pair a
device" under Shell and Rex in the settings, scan the code and check the number.

</details>

<details>
<summary><b>Privacy and trust</b></summary>
<br>

Scute never asks "are you sure?" on its own. Closing a tab ends every program in it, pasting pastes, and pictures, films
and web pages that a program shows load at once. That also means any program you run, here or on a computer you are
logged in to, can open a web address. What you last copied is the exception: programs can't read it until you turn off
"Keep what you copied private". The first start shows every safety popup with a switch, all off; they and that switch
stay in the settings under "Privacy".

The finer rules are data in `trust.json` and take `show`, `click` or `never`. You can change a rule for one host:

```json
{ "hosts": { "example.com": { "web_pages": "click", "clipboard_read": "show" } } }
```

</details>

<details>
<summary><b>Command line and logs</b></summary>
<br>

```sh
scute                  # a window with your shell
scute ~/Dev            # the first shell starts in this folder
scute -e htop          # run a program in the first pane instead of the shell
scute --version
```

Logs and panics go to `scute.log` in the state folder (`~/.local/state/scute` on Linux, `~/Library/Logs/scute` on
macOS, `%LOCALAPPDATA%\scute` on Windows). The old log is kept as `scute.log.1`. `RUST_LOG=debug` says more.

</details>

## Build it yourself

You need Rust 1.100, Zig 0.17 and a C compiler.

```sh
cargo build --release -p scute -p scee
scripts/install-local.sh              # Linux: both in ~/.local/bin, with the launcher entry
scripts/install-local.sh --uninstall
```

<details>
<summary><b>Libraries and first steps</b></summary>
<br>

`rust-toolchain.toml` picks Rust for you. libghostty is built from source, and the first build downloads Ghostty's
source, so it needs the network.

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

</details>

<details>
<summary><b>Video and web pages on Linux</b></summary>
<br>

The engines are the system's, opened when first needed. Without them the terminal works and those views say what is
missing.

| What | Needs | Fedora | Debian | Arch |
|---|---|---|---|---|
| Video | GStreamer 1.24 or later and its plugins | `gstreamer1-plugins-base gstreamer1-plugins-good` | `gstreamer1.0-plugins-base gstreamer1.0-plugins-good` | `gst-plugins-base gst-plugins-good` |
| Web pages | WPE WebKit 2.54 or later and bubblewrap | `wpewebkit bubblewrap` | `libwpewebkit-2.0-1 bubblewrap` | `wpewebkit bubblewrap` |

Fedora and Arch ship WPE WebKit 2.54 today. Debian has it only in unstable and testing (stable has 2.48, too old). Views
need a Wayland session; on X11 they stay placeholders. Fedora leaves H.264 to third-party repositories. PDFs need nothing:
PDFium comes with Scute (building it yourself, run `scripts/pdfium.sh target/release`).

</details>

<details>
<summary><b>Making packages</b></summary>
<br>

`scripts/package.sh [deb] [appimage] [pacman]` makes the Linux packages with `scee` next to `scute`, the launcher entry,
icons and licences (it needs `cargo install cargo-packager --locked`; the AppImage also needs libfuse2 and `file`).
The files go to `target/release`. `cargo parallax package windows|macos`, run in `crates/app`, makes the others; it
reads `crates/app/parallax.toml`.

`scripts/release.sh` makes this machine's packages and archive in `target/dist` with a `SHA256SUMS`;
`scripts/release.sh all` takes the other platforms' files from the release workflow's last run. Pushing a `v*` tag runs
that workflow on Linux, macOS (one universal build) and Windows, and it leaves a draft release to check and publish.

</details>

## Made with

[libghostty](https://github.com/ghostty-org/ghostty) reads the terminal and [Parallax](https://parallaxrs.dev) draws it.
Scute works with [Rex](https://www.superlogical.com/rex), and without it too.

Apache-2.0. Fonts, ported code and every dependency's licence are listed in [`NOTICE`](NOTICE) and [`licenses/`](licenses).
