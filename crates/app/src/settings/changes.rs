//! What acts on all the settings: copy them, import them, open their folder, reset them.

use super::Settings;
use super::mode::{Event, Mode};
use crate::field::FieldEvent;
use crate::live;
use parallax::gpui::{App, ClipboardItem, Context};
use scute_config::store::{FILES, config_dir, diff, merge};
use serde_json::Value;

/// The settings' own rail rows: what acts on all of them.
pub(super) const WHOLE: &[(&str, &str, Whole)] = &[
    ("copy", "Copy all as JSON", Whole::Copy),
    ("paste", "Import", Whole::Import),
    ("package", "Open the config folder", Whole::Folder),
    ("reset", "Reset everything", Whole::Reset),
];

#[derive(Clone, Copy)]
pub(super) enum Whole {
    Copy,
    Import,
    Folder,
    Reset,
}

impl Settings {
    /// Everything the person changed, as one JSON object of patches by file.
    fn changes(cx: &App) -> Value {
        Value::Object(
            FILES
                .iter()
                .filter_map(|(file, _)| {
                    let (now, shipped) = live::value(cx, file);
                    Some(((*file).to_owned(), diff(shipped?, now?)?))
                })
                .collect(),
        )
    }

    /// Lays a patch of patches (`changes`) over the settings: from pasted text, or from the file it names.
    fn import(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = match serde_json::from_str::<Value>(text) {
            Ok(_) => text.to_owned(),
            Err(_) => std::fs::read_to_string(text.trim()).unwrap_or_default(),
        };
        let Ok(Value::Object(files)) = serde_json::from_str::<Value>(&text) else {
            self.notes.insert(
                "import".into(),
                "Not settings JSON, nor a file of it".into(),
            );
            return cx.notify();
        };
        self.notes.remove("import");
        for (file, patch) in files {
            let now = live::value(cx, &file).0.cloned().unwrap_or(Value::Null);
            self.change(&file, &file, merge(&now, &patch), cx);
            if let Some(e) = self.notes.get(&file).cloned() {
                self.notes.insert("import".into(), e);
            }
        }
    }

    /// What a press on one of the `WHOLE` rows does.
    pub(super) fn whole(&mut self, what: Whole, cx: &mut Context<Self>) {
        match what {
            Whole::Copy => {
                let all = format!("{:#}", Settings::changes(cx));
                crate::toast::copy(cx, ClipboardItem::new_string(all))
            }
            Whole::Import => {
                let typing = self.field(
                    "",
                    "Paste settings JSON, or a file's path",
                    |s, ev, text, cx| {
                        if *ev == FieldEvent::Submit {
                            s.import(text, cx)
                        }
                    },
                    cx,
                );
                self.go(Event::Open(Mode::Import(typing)), cx)
            }
            Whole::Folder => {
                if let Some(dir) = config_dir() {
                    let _ = std::fs::create_dir_all(&dir);
                    cx.open_with_system(&dir)
                }
            }
            Whole::Reset => {
                for (file, _) in FILES {
                    self.reset(file, cx)
                }
            }
        }
    }
}
