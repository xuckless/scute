//! The terminal of the nearest program above us that has one, for an agent's command: what it prints is kept by the
//! agent, and it has no terminal of its own, but the agent sits in one.

use std::fs::{File, OpenOptions};

#[cfg(unix)]
pub fn terminal() -> Option<File> {
    let ps = |what: &str, pid: &str| {
        let out = std::process::Command::new("ps")
            .args(["-o", what, "-p", pid])
            .output();
        out.map_or(String::new(), |o| {
            String::from_utf8_lossy(&o.stdout).trim().to_owned()
        })
    };
    let mut pid = std::process::id().to_string();
    while !matches!(pid.as_str(), "" | "0" | "1") {
        let tty = std::path::Path::new("/dev").join(ps("tty=", &pid));
        // `ps` says `?` (or `??` on a Mac) where there is none.
        if let Ok(tty) = OpenOptions::new().write(true).open(tty) {
            return Some(tty);
        }
        pid = ps("ppid=", &pid);
    }
    None
}

/// An agent on Windows starts its commands in a console of their own with no window, where nobody looks. A terminal's
/// has one (a stand-in, never shown), so the first console with a window, going up, is the person's.
#[cfg(windows)]
pub fn terminal() -> Option<File> {
    use std::os::windows::io::AsRawHandle as _;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Console::{
        AttachConsole, CONSOLE_MODE, ENABLE_PROCESSED_OUTPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING,
        FreeConsole, GetConsoleMode, GetConsoleWindow, GetStdHandle, STD_ERROR_HANDLE,
        STD_OUTPUT_HANDLE, SetConsoleMode, SetStdHandle,
    };
    let mut parents = parents()?;
    let mut pid = std::process::id();
    // SAFETY: only reads.
    let ours = [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].map(|of| (of, unsafe { GetStdHandle(of) }));
    // SAFETY: plain calls; nothing here holds the console let go of.
    while unsafe { GetConsoleWindow() }.is_invalid() {
        // Taken out as it is passed, so a number used again can't lead round in a circle.
        pid = parents.remove(&pid)?;
        unsafe {
            let _ = FreeConsole();
            let _ = AttachConsole(pid);
        }
    }
    // A console attached to takes our outputs too: what we say goes to the agent again.
    for (of, handle) in ours {
        // SAFETY: the handle is the one that stood there, which nobody closes.
        unsafe { SetStdHandle(of, handle.ok()?) }.ok()?;
    }
    let console = (OpenOptions::new().read(true).write(true))
        .open("CONOUT$")
        .ok()?;
    let (handle, mut mode) = (HANDLE(console.as_raw_handle()), CONSOLE_MODE::default());
    // SAFETY: the handle is the open file's. The mode makes the console read escape codes rather than print them.
    unsafe {
        GetConsoleMode(handle, &mut mode).ok()?;
        let reads = ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING;
        SetConsoleMode(handle, mode | reads).ok()?;
    }
    Some(console)
}

/// Every process with the one that started it.
#[cfg(windows)]
fn parents() -> Option<std::collections::HashMap<u32, u32>> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut parents = std::collections::HashMap::new();
    // SAFETY: `entry` says its own size and outlives the calls; the snapshot is closed once read.
    unsafe {
        let all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut more = Process32FirstW(all, &mut entry);
        while more.is_ok() {
            parents.insert(entry.th32ProcessID, entry.th32ParentProcessID);
            more = Process32NextW(all, &mut entry);
        }
        let _ = CloseHandle(all);
    }
    Some(parents)
}
