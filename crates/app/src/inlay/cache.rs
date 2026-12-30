//! Files fetched for shown things, kept by their content while anything shows them.

use super::*;

/// The cache files something is showing, and how many things show each. Eviction leaves these alone.
pub(super) static PINS: Mutex<BTreeMap<PathBuf, usize>> = Mutex::new(BTreeMap::new());

pub(super) fn pins() -> std::sync::MutexGuard<'static, BTreeMap<PathBuf, usize>> {
    PINS.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A cache file in use: it stays while any pin on it lives.
#[derive(Debug)]
pub struct Pin(PathBuf);

impl Pin {
    /// Counts `path` as in use, in the `held` map the caller has locked.
    pub(super) fn on(held: &mut BTreeMap<PathBuf, usize>, path: PathBuf) -> Pin {
        *held.entry(path.clone()).or_default() += 1;
        Pin(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Clone for Pin {
    fn clone(&self) -> Pin {
        Pin::on(&mut pins(), self.0.clone())
    }
}

impl PartialEq for Pin {
    fn eq(&self, other: &Pin) -> bool {
        self.0 == other.0
    }
}

impl Drop for Pin {
    fn drop(&mut self) {
        let mut held = pins();
        if let Some(n) = held.get_mut(&self.0) {
            *n -= 1;
            if *n == 0 {
                held.remove(&self.0);
            }
        }
    }
}

/// Keeps `bytes` in the cache folder `dir` under their content hash (FNV-1a, stable across builds) and `ending`,
/// first dropping the files there that nothing shows, least recently used first, until the folder stays under
/// `limit` bytes (when everything left is shown the folder overshoots: nothing blocks). Gives the file, pinned. A
/// file bigger than the whole cache is refused before anything is dropped. A hit counts as a use. Dotfiles are
/// other fetches' unfinished work and are never touched.
pub(super) fn keep(dir: &Path, bytes: &[u8], ending: &str, limit: u64) -> std::io::Result<Pin> {
    static TEMPS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let size = bytes.len() as u64;
    if size > limit {
        return Err(std::io::Error::other("bigger than the whole cache"));
    }
    std::fs::create_dir_all(dir)?;
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    });
    let path = dir.join(format!("{hash:016x}.{ending}"));
    let pin = {
        let mut held = pins();
        if path.exists() {
            if let Ok(f) = std::fs::OpenOptions::new().append(true).open(&path) {
                let _ = f.set_modified(std::time::SystemTime::now());
            }
            return Ok(Pin::on(&mut held, path));
        }
        let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = std::fs::read_dir(dir)?
            .flatten()
            .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
            .filter_map(|e| {
                let m = e.metadata().ok()?;
                Some((m.modified().ok()?, m.len(), e.path()))
            })
            .collect();
        files.sort();
        let mut total = files.iter().fold(size, |sum, f| sum.saturating_add(f.1));
        for (_, len, old) in files {
            if total <= limit {
                break;
            }
            if !held.contains_key(&old) && std::fs::remove_file(&old).is_ok() {
                total = total.saturating_sub(len);
            }
        }
        Pin::on(&mut held, path.clone())
    };
    // Published by rename from a name only this write has: a concurrent fetch never sees a half-written file.
    let n = TEMPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let fresh = dir.join(format!(".{hash:016x}.{}.{n}.tmp", std::process::id()));
    std::fs::write(&fresh, bytes)
        .and_then(|()| std::fs::rename(&fresh, &path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&fresh);
        })?;
    Ok(pin)
}
