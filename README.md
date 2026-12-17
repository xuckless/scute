# Seesaw

A terminal for people who want more than text. The shell runs in [Rex](https://www.superlogical.com/rex) (or a local
PTY), [libghostty](https://github.com/ghostty-org/ghostty) parses it, [Parallax](https://parallaxrs.dev) draws it.
Programs can put pictures, video, web pages and charts in the scrollback, and changing one with the mouse rewrites the
command that made it.

Early prototype. Not ready for use.

## Build

Rust (see `rust-toolchain.toml` once added) and Zig 0.17 (libghostty is compiled from source).

```sh
cargo test --workspace
cargo run -p seesaw-session --example probe          # headless: Rex if it runs, else a local shell
```

Licensed under Apache-2.0.
