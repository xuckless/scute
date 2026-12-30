//! The skill that tells agents what Scute can do. One real copy in Scute's data folder, and a link to it in the skills
//! folder of each kind of agent this computer has, so one write renews it and one press takes it all away.

use scute_config::store::write_atomic;
use std::path::{Path, PathBuf};

const TEXT: &str = include_str!("../../../data/agents/scute/SKILL.md");
/// The real copy, in the data folder: there while the skill is added.
pub const SKILL_DIR: &str = "agents/scute";
const FILE: &str = "SKILL.md";
/// The skills folders, under home, each with the folders that say an agent reading it is here.
const READERS: &[(&str, &[&str])] = &[
    (".claude/skills", &[".claude"]),
    // Codex, OpenCode and Pi share this one.
    (
        ".agents/skills",
        &[".agents", ".codex", ".config/opencode", ".pi"],
    ),
];

/// Where the skill goes on this computer: a link for each kind of agent here.
pub fn links(home: &Path) -> impl Iterator<Item = PathBuf> {
    (READERS.iter())
        .filter(|(_, signs)| signs.iter().any(|s| home.join(s).is_dir()))
        .map(|(dir, _)| home.join(dir).join("scute"))
}

/// Whether what is at `link` is ours: a link to our copy, or the plain copy older versions (and Windows) put there.
pub(crate) fn ours(link: &Path, real: &Path) -> bool {
    match std::fs::read_link(link) {
        Ok(to) => to == real,
        Err(_) => {
            let text = std::fs::read_to_string(link.join(FILE)).unwrap_or_default();
            let files = std::fs::read_dir(link).map_or(0, Iterator::count);
            files == 1 && text.starts_with("---\nname: scute\n")
        }
    }
}

fn unlink(link: &Path) -> std::io::Result<()> {
    match link.is_symlink() {
        true => std::fs::remove_file(link),
        false => std::fs::remove_dir_all(link),
    }
}

/// Adds the skill for every kind of agent here. A skill of the person's own by that name stays.
pub fn add_skill(home: &Path, data: &Path) -> std::io::Result<()> {
    let real = data.join(SKILL_DIR);
    write_atomic(&real.join(FILE), TEXT.as_bytes())?;
    for link in links(home) {
        if ours(&link, &real) {
            unlink(&link)?;
        }
        if link.is_symlink() || link.exists() {
            log::info!("{} is somebody else's; left alone", link.display());
            continue;
        }
        if let Some(dir) = link.parent() {
            std::fs::create_dir_all(dir)?;
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&real, &link)?;
        // Windows lets only an administrator link, so it is a copy there.
        #[cfg(not(unix))]
        write_atomic(&link.join(FILE), TEXT.as_bytes())?;
    }
    Ok(())
}

/// Takes the skill away everywhere.
pub fn remove_skill(home: &Path, data: &Path) -> std::io::Result<()> {
    let real = data.join(SKILL_DIR);
    for link in links(home).filter(|l| ours(l, &real)) {
        unlink(&link)?;
    }
    match real.exists() {
        true => std::fs::remove_dir_all(real),
        false => Ok(()),
    }
}
