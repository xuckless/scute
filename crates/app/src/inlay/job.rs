//! Reading what a shown thing shows, off the window's thread.

use super::*;

/// What a read off the window's thread found.
#[derive(Clone, Debug, PartialEq)]
pub enum Read {
    Table(Table),
    Lines(Vec<String>),
    /// The file is fine to show, and its body is made without reading it (a picture, film, page or document).
    Ready,
}

/// A file on this computer to read, with everything it needs copied in: it runs where the window isn't.
pub struct Job {
    pub(super) src: String,
    pub(super) kind: Kind,
    pub(super) sort: Option<String>,
    pub(super) max_bytes: u64,
    pub(super) max_rows: usize,
    /// What says rows were left out (`ui.json` `inlay.cut`).
    pub(super) cut: String,
}

/// `ui.json` `inlay.cut` with how many rows show, and of how many.
pub(super) fn cut_words(words: &str, shown: usize, total: usize) -> String {
    words
        .replacen("{}", &shown.to_string(), 1)
        .replacen("{}", &total.to_string(), 1)
}

impl Job {
    /// A path must be a plain file (a folder for `scee .`): a FIFO or a device would block for ever.
    pub(super) fn run(self) -> Result<Read, String> {
        use std::io::Read as _;
        let folder = self.kind == Kind::Files;
        let meta = std::fs::metadata(&self.src).map_err(|e| e.to_string())?;
        match (folder, meta.is_dir(), meta.is_file()) {
            (true, false, _) => return Err("Not a folder".into()),
            (false, _, false) => return Err("Not a file".into()),
            (true, true, _) | (false, _, true) => {}
        }
        let text = || -> Result<String, String> {
            let mut bytes = Vec::new();
            std::fs::File::open(&self.src)
                .and_then(|f| f.take(self.max_bytes).read_to_end(&mut bytes))
                .map_err(|e| e.to_string())?;
            // The cap may fall inside a character: what is before it is the text.
            String::from_utf8(bytes).or_else(|e| match e.utf8_error() {
                cut if cut.error_len().is_none() => {
                    let mut bytes = e.into_bytes();
                    bytes.truncate(cut.valid_up_to());
                    String::from_utf8(bytes).map_err(|e| e.to_string())
                }
                _ => Err(e.to_string()),
            })
        };
        match self.kind {
            Kind::Files => table::files(
                Path::new(&self.src),
                self.sort.as_deref().unwrap_or("name"),
                self.max_rows,
            )
            .map(Read::Table),
            Kind::Table | Kind::Plot => text().map(|text| {
                let mut t = Table::parse(&text);
                if let Some(by) = &self.sort {
                    t.sort(by)
                }
                Read::Table(t)
            }),
            Kind::Page | Kind::Diff => text().map(|text| {
                let mut lines: Vec<String> = (text.lines().take(self.max_rows))
                    .map(str::to_owned)
                    .collect();
                let total = text.lines().count();
                if total > lines.len() {
                    lines.push(cut_words(&self.cut, lines.len(), total));
                }
                Read::Lines(lines)
            }),
            Kind::Image | Kind::Pdf | Kind::Film | Kind::Audio | Kind::Web => Ok(Read::Ready),
        }
    }
}
