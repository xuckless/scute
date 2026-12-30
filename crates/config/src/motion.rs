//! `ui.json` `motion`: how much of the interface moves, how fast, and the numbers of each mode.

use serde::{Deserialize, Serialize};

/// Durations in milliseconds; `out` and `in_out` are cubic Béziers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Motion {
    pub open: f32,
    pub close: f32,
    #[serde(rename = "move")]
    pub moving: f32,
    pub arrive: f32,
    pub hover: f32,
    pub press: f32,
    pub stagger: f32,
    pub pulse: f32,
    pub out: [f32; 4],
    pub in_out: [f32; 4],
    /// How much moves. The times above are the Lively ones: every mode and the speed scale them (`Motion::worn`).
    pub mode: Pace,
    /// How fast it all moves, percent: 200 takes half the time.
    pub speed: f32,
    /// Where a new pane grows from.
    pub pane_from: PaneFrom,
    pub paces: Paces,
}

/// How much moves: nothing, a little, or as much as it can. `System` is what nobody chose: Lively, and Off where the
/// system asks for less motion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Pace {
    System,
    Off,
    Calm,
    Lively,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PaneFrom {
    /// The edge it shares with the pane it was split from.
    Edge,
    Middle,
}

/// What each mode moves, and for how long.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Paces {
    pub off: Moves,
    pub calm: Moves,
    pub lively: Moves,
}

/// The window's motion in one mode; times in milliseconds at full speed.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Moves {
    /// What the other times of `Motion` (menus, sheets, popups) are multiplied by.
    pub scale: f32,
    /// A switch of tabs: how long, how far to the side a tab away sits (1 is the whole stage), and how much of it
    /// shows from there.
    pub slide: f32,
    pub travel: f32,
    pub away: f32,
    /// The pill going to the active tab.
    pub pill: f32,
    /// A new pane growing from this share of its size.
    pub pop: f32,
    pub pop_from: f32,
    /// A closed pane shrinking to this share of its size as it fades.
    pub shut: f32,
    pub shut_to: f32,
    /// Panes going to their new places.
    pub glide: f32,
    /// A pane resting or waking.
    pub dim: f32,
    /// The cubic Bézier all of these follow.
    pub ease: [f32; 4],
}

impl Motion {
    /// The mode in force: what was chosen, else the system's wish (`still`: it asks for less motion).
    pub fn pace(&self, still: bool) -> Pace {
        match (self.mode, still) {
            (Pace::System, true) => Pace::Off,
            (Pace::System, false) => Pace::Lively,
            (chosen, _) => chosen,
        }
    }

    /// The times as they are worn: every one scaled by the mode in force and the speed, and that mode's moves.
    pub fn worn(&self, still: bool) -> (Motion, Moves) {
        let mut moves = match self.pace(still) {
            Pace::Off => self.paces.off,
            Pace::Calm => self.paces.calm,
            Pace::Lively | Pace::System => self.paces.lively,
        };
        let per = 100. / self.speed.clamp(25., 300.);
        let k = per * moves.scale;
        let mut m = self.clone();
        for t in [
            &mut m.open,
            &mut m.close,
            &mut m.moving,
            &mut m.arrive,
            &mut m.hover,
            &mut m.stagger,
        ] {
            *t *= k;
        }
        for t in [
            &mut moves.slide,
            &mut moves.pill,
            &mut moves.pop,
            &mut moves.shut,
            &mut moves.glide,
            &mut moves.dim,
        ] {
            *t *= per;
        }
        (m, moves)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shipped() -> Motion {
        let ui: serde_json::Value = serde_json::from_str(crate::DEFAULT_UI).unwrap();
        serde_json::from_value(ui["motion"].clone()).unwrap()
    }

    #[test]
    fn a_mode_nobody_chose_is_the_systems_wish() {
        for (mode, still, want) in [
            (Pace::System, false, Pace::Lively),
            (Pace::System, true, Pace::Off),
            (Pace::Off, false, Pace::Off),
            (Pace::Off, true, Pace::Off),
            (Pace::Calm, false, Pace::Calm),
            (Pace::Calm, true, Pace::Calm),
            (Pace::Lively, false, Pace::Lively),
            (Pace::Lively, true, Pace::Lively),
        ] {
            let m = Motion { mode, ..shipped() };
            assert_eq!(m.pace(still), want, "{mode:?}, still {still}");
        }
    }

    #[test]
    fn times_are_worn_by_mode_and_speed() {
        // (mode, speed, a menu's open, a tab's slide)
        for (mode, speed, open, slide) in [
            (Pace::Lively, 100., 180., 420.),
            (Pace::Lively, 200., 90., 210.),
            (Pace::Lively, 25., 720., 1680.),
            (Pace::Lively, 1000., 60., 140.),
            (Pace::Calm, 100., 180., 260.),
            (Pace::Off, 100., 0., 0.),
        ] {
            let m = Motion {
                mode,
                speed,
                ..shipped()
            };
            let (worn, moves) = m.worn(false);
            assert_eq!(
                (worn.open, moves.slide),
                (open, slide),
                "{mode:?} at {speed}"
            );
        }
    }
}
