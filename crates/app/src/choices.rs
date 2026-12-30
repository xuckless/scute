//! Your choices: what Scute may ask about and what closing does, in plain words, off until turned on, but for reading the
//! clipboard, which programs may not do until it is allowed.
//! The welcome's last step shows them, and the settings' Privacy page for good. What each choice sets is data
//! (`settings.json` `choices`).

use crate::live;
use parallax::gpui::App;
use scute_config::walk::Choice;

pub fn on(c: &Choice, cx: &App) -> bool {
    c.set
        .iter()
        .all(|(path, [_, on])| live::value(cx, path).0 == Some(on))
}

pub fn turn(c: &Choice, to: bool, cx: &mut App) {
    for (path, values) in &c.set {
        if let Err(e) = live::set(cx, path, values[usize::from(to)].clone()) {
            log::warn!("{path}: {e}");
        }
    }
}
