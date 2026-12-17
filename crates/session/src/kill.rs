//! Ends a shell with everything it started, at once (SIGKILL): closing a terminal leaves nothing behind.

/// Kills `root`, everything descended from it, and everything still in its terminal session (what a shell disowned
/// keeps the shell's session id). Read again until nothing is left, as a program may start another meanwhile.
#[cfg(unix)]
pub fn kill_tree(root: i32) {
    use std::collections::{HashMap, HashSet};
    // 0, 1 and negatives would name our own group, init or everyone.
    if root <= 1 {
        return;
    }
    for _ in 0..8 {
        let Ok(ps) = std::process::Command::new("ps")
            .args(["-A", "-o", "pid=,ppid=,stat="])
            .output()
        else {
            break;
        };
        let parents: HashMap<i32, i32> = String::from_utf8_lossy(&ps.stdout)
            .lines()
            .filter_map(|l| {
                let mut w = l.split_whitespace();
                let (pid, parent) = (w.next()?.parse().ok()?, w.next()?.parse().ok()?);
                // A zombie is already dead.
                (!w.next()?.starts_with('Z')).then_some((pid, parent))
            })
            .collect();
        let mut doomed: HashSet<i32> = parents
            .keys()
            .copied()
            // SAFETY: getsid only reads; a pid that is gone gives -1.
            .filter(|p| *p == root || unsafe { libc::getsid(*p) } == root)
            .collect();
        while let Some(p) = parents
            .iter()
            .find(|(p, up)| doomed.contains(up) && !doomed.contains(p))
            .map(|(p, _)| *p)
        {
            doomed.insert(p);
        }
        if doomed.is_empty() {
            return;
        }
        for p in doomed {
            // SAFETY: plain kill(2) on a pid above 1, read just now.
            unsafe { libc::kill(p, libc::SIGKILL) };
        }
    }
    // SAFETY: as above; `root` is above 1.
    unsafe { libc::kill(root, libc::SIGKILL) };
}

#[cfg(windows)]
pub fn kill_tree(root: i32) {
    let _ = std::process::Command::new("taskkill")
        .args(["/F", "/T", "/PID", &root.to_string()])
        .output();
}
