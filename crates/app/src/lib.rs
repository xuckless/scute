//! Scute: a terminal for more than text. The window and its parts; `main.rs` opens it, `crates/twin` draws it
//! offscreen on the GPU to check pixels.

pub mod args;
pub mod card;
pub mod choices;
pub mod chrome;
pub mod controls;
pub mod drop;
pub mod field;
pub mod find;
pub mod grid;
pub mod icon;
pub mod inlay;
pub mod instance;
pub mod kitty;
pub mod live;
pub mod look;
pub mod menu;
pub mod metrics;
pub mod notify;
pub mod palette;
pub mod pane;
pub mod permission;
pub mod pick;
pub mod programs;
pub mod restore;
#[cfg(target_os = "macos")]
pub mod services;
pub mod settings;
pub mod shell;
pub mod sprites;
pub mod toast;
pub mod update;
pub mod wallpaper;
