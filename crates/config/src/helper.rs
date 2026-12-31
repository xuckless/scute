//! Programs Scute runs for itself.

use std::ffi::OsStr;
use std::process::Command;

/// A command for a program that works out of sight. Windows opens a console window for one started by an app that has
/// none, unless told not to: start every helper through this.
pub fn helper(program: impl AsRef<OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}
