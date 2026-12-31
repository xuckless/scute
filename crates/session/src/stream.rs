//! The one place Rex's transports are named: a Unix socket, or on Windows a named pipe, and there another machine's
//! socket through an ssh of its own (`forward/stdio.rs`).

use std::io::Result;
use std::path::Path;

#[cfg(unix)]
pub(crate) use tokio::net::UnixStream as Stream;

/// Whether a server may be reached at `at`, without connecting: a socket is a file, which outlives a server that died.
#[cfg(unix)]
pub fn there(at: &Path) -> bool {
    at.exists()
}

#[cfg(unix)]
pub(crate) async fn dial(at: &Path) -> Result<Stream> {
    Stream::connect(at).await
}

#[cfg(windows)]
pub use windows::there;
#[cfg(windows)]
pub(crate) use windows::{Stream, dial, own_pipe};

#[cfg(windows)]
mod windows {
    use super::{Path, Result};
    use ::windows::Win32::Foundation::{
        CloseHandle, ERROR_PIPE_BUSY, ERROR_SEM_TIMEOUT, HANDLE, HLOCAL, LocalFree,
    };
    use ::windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use ::windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use ::windows::Win32::System::Pipes::{NMPWAIT_NOWAIT, WaitNamedPipeW};
    use ::windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    use ::windows::core::{HSTRING, PWSTR};
    use std::path::PathBuf;
    use std::pin::Pin;
    use std::task::{Context, Poll};
    use std::time::Duration;
    use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
    use tokio::process::{Child, ChildStdin, ChildStdout, Command};

    /// Between two tries while every instance of a pipe is taken.
    const BUSY_WAIT: Duration = Duration::from_millis(20);

    pub(crate) enum Stream {
        Pipe(NamedPipeClient),
        /// The ssh ends when this goes.
        Ssh {
            _ssh: Box<Child>,
            to: ChildStdin,
            from: ChildStdout,
        },
    }

    pub(crate) async fn dial(at: &Path) -> Result<Stream> {
        if let Some(ssh) = crate::forward::through(at) {
            let mut child = Command::from(ssh).kill_on_drop(true).spawn()?;
            return match (child.stdin.take(), child.stdout.take()) {
                (Some(to), Some(from)) => Ok(Stream::Ssh {
                    _ssh: Box::new(child),
                    to,
                    from,
                }),
                (None, _) | (_, None) => Err(std::io::ErrorKind::BrokenPipe.into()),
            };
        }
        loop {
            match ClientOptions::new().open(at) {
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32) => {
                    tokio::time::sleep(BUSY_WAIT).await
                }
                pipe => return pipe.map(Stream::Pipe),
            }
        }
    }

    impl AsyncRead for Stream {
        fn poll_read(
            self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<Result<()>> {
            match self.get_mut() {
                Stream::Pipe(p) => Pin::new(p).poll_read(cx, buf),
                Stream::Ssh { from, .. } => Pin::new(from).poll_read(cx, buf),
            }
        }
    }

    impl AsyncWrite for Stream {
        fn poll_write(
            self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<Result<usize>> {
            match self.get_mut() {
                Stream::Pipe(p) => Pin::new(p).poll_write(cx, buf),
                Stream::Ssh { to, .. } => Pin::new(to).poll_write(cx, buf),
            }
        }

        fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<()>> {
            match self.get_mut() {
                Stream::Pipe(p) => Pin::new(p).poll_flush(cx),
                Stream::Ssh { to, .. } => Pin::new(to).poll_flush(cx),
            }
        }

        fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<()>> {
            match self.get_mut() {
                Stream::Pipe(p) => Pin::new(p).poll_shutdown(cx),
                Stream::Ssh { to, .. } => Pin::new(to).poll_shutdown(cx),
            }
        }
    }

    /// Whether a server may be reached at `at`, without connecting: asking a pipe for its attributes, as `Path::exists`
    /// does, takes up one of its connections.
    pub fn there(at: &Path) -> bool {
        if crate::forward::through(at).is_some() {
            return true;
        }
        let name = HSTRING::from(at);
        // SAFETY: the name outlives the call, which only reads it.
        let free = unsafe { WaitNamedPipeW(&name, NMPWAIT_NOWAIT) }.as_bool();
        free || std::io::Error::last_os_error().raw_os_error() == Some(ERROR_SEM_TIMEOUT.0 as i32)
    }

    /// Where a person's Rex listens on Windows: a pipe named for their account.
    pub(crate) fn own_pipe() -> Option<PathBuf> {
        let sid = sid().inspect_err(|e| log::warn!("whose account this is: {e}"));
        Some(PathBuf::from(format!(r"\\.\pipe\rex-{}", sid.ok()?)))
    }

    /// This account's identifier, like `S-1-5-21-...-1000`.
    fn sid() -> ::windows::core::Result<String> {
        // SAFETY: the token is closed once read; the buffer is as long as Windows says, aligned for what is read from
        // it, and outlives the pointers into it; the string is copied before it is freed.
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
            let mut len = 0;
            // Only says how long it is, as an error.
            let _ = GetTokenInformation(token, TokenUser, None, 0, &mut len);
            let mut buf = vec![0u64; (len as usize).div_ceil(size_of::<u64>())];
            let read = GetTokenInformation(
                token,
                TokenUser,
                Some(buf.as_mut_ptr().cast()),
                len,
                &mut len,
            );
            let _ = CloseHandle(token);
            read?;
            let user = &*buf.as_ptr().cast::<TOKEN_USER>();
            let mut text = PWSTR::null();
            ConvertSidToStringSidW(user.User.Sid, &mut text)?;
            let sid = text.to_string();
            LocalFree(Some(HLOCAL(text.0.cast())));
            Ok(sid?)
        }
    }
}
