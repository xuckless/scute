//! Seesaw: a terminal for more than text.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() -> Result<(), parallax::platform::Error> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn,seesaw=info"))
        .init();
    parallax::run(seesaw::shell::open)
}
