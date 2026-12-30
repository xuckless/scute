//! Scute: a terminal for more than text.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use scute::args::{self, Parsed};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

/// A log file past this many bytes is moved to `scute.log.1` (one old file is kept) when the app starts.
const LOG_LIMIT: u64 = 2 * 1024 * 1024;

/// Where logs go: the state folder of the OS (`$XDG_STATE_HOME/scute`, the Library's Logs, `%LOCALAPPDATA%`).
fn state_dir() -> Option<PathBuf> {
    let var = |v: &str| {
        std::env::var_os(v)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    };
    let home = || var("HOME");
    let dir = if cfg!(target_os = "macos") {
        home()?.join("Library/Logs")
    } else if cfg!(windows) {
        var("LOCALAPPDATA")?
    } else {
        var("XDG_STATE_HOME").or_else(|| home().map(|h| h.join(".local/state")))?
    };
    Some(dir.join("scute"))
}

/// Opens `scute.log` for appending after moving a big one aside; `None` when there is nowhere to write.
fn log_file() -> Option<File> {
    let dir = state_dir()?;
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join("scute.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > LOG_LIMIT) {
        // A failed move only means the log keeps growing until the next start.
        let _ = std::fs::rename(&path, dir.join("scute.log.1"));
    }
    OpenOptions::new().create(true).append(true).open(path).ok()
}

/// Every log line goes to the file and to stderr.
struct Tee(File);

impl Write for Tee {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        // stderr may be closed (a launcher); the file is the record.
        let _ = std::io::stderr().write_all(buf);
        self.0.write_all(buf).map(|()| buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

fn main() -> Result<(), parallax::platform::Error> {
    // `env::args` panics on a word that isn't UTF-8; this says so.
    let words: Result<Vec<String>, _> = (std::env::args_os().skip(1))
        .map(std::ffi::OsString::into_string)
        .collect();
    let parsed = words
        .map_err(|word| format!("not UTF-8: {}", word.to_string_lossy()))
        .and_then(args::parse);
    let launch = match parsed {
        Ok(Parsed::Version) => {
            println!("scute {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Ok(Parsed::Help) => {
            println!("{}", args::HELP);
            return Ok(());
        }
        Ok(Parsed::Run(launch)) => launch,
        Err(complaint) => {
            eprintln!("scute: {complaint} (scute --help)");
            std::process::exit(2);
        }
    };
    // The window opens after this, on the same thread, so the global is set before anything reads it.
    if let Ok(mut l) = args::LAUNCH.lock() {
        *l = launch.clone();
    }

    // Before the log file makes today's state folder: folders of the app's former name move first.
    let moved = scute_config::store::move_former_folders();
    let mut logger = env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("warn,scute=info"),
    );
    if let Some(file) = log_file() {
        logger.target(env_logger::Target::Pipe(Box::new(Tee(file))));
    }
    logger.init();
    // A panic goes to the log with where it happened, then on to the usual report.
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!(
            "panic: {info}\n{}",
            std::backtrace::Backtrace::force_capture()
        );
        usual(info);
    }));
    log::info!("scute {} starts", env!("CARGO_PKG_VERSION"));
    for m in moved {
        log::info!("{m}");
    }
    scute::instance::run(launch)
}
