//! Films and songs on the system's player (GStreamer here), under our own bar: play, a scrub of slices, the time,
//! sound. Pausing or scrubbing writes `--at` into the command; so do the panel's keys, once they rest. A song is the bar
//! alone.

use super::{Do, button, rounded, tell};
use crate::look::{Look, hsla};
use crate::pane::TermPane;
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    AnyElement, App, Corners, InteractiveElement, IntoElement, ParentElement, Pixels, SharedString,
    StatefulInteractiveElement, Styled, WeakEntity, Window, div, px,
};
use parallax_inlay::{Inlay, NativeObject};
use parallax_inlay_video::{
    PlaybackStatus, VideoFit, VideoPlayer, VideoPlayerCommand, VideoPlayerEvent, VideoView,
};
use scute_config::InlayUi;
use scute_config::scee::{Kind, Show, clock, seconds};
use std::cell::Cell;
use std::rc::Rc;

/// A film or a song: one value for what it is now, with what each state holds.
pub enum Media {
    /// Not made yet: the player needs the window, so it is made at the first draw. Holds where `--at` asks it to
    /// start.
    Unmade(f64),
    /// No player could be made, or it stopped with an error: why, in a few words, and where a retry starts.
    Failed(String, f64),
    /// Playing or paused on the system's player. `length` is 0 until the player says a real one.
    Live {
        player: NativeObject<VideoPlayer>,
        playing: bool,
        muted: bool,
        volume: f64,
        /// Where it is, or is going.
        at: f64,
        length: f64,
        seek: Seek,
    },
}

/// The furthest a key goes in a film this long, seconds: just short of the end, where there is still a picture. At the
/// end itself the player has none, and would go on showing the one before.
fn last(length: f64) -> f64 {
    (length - 0.1).max(0.)
}

/// The player goes to one place at a time: a held key or a drag asks for more than it can show, and only the last of
/// those is worth going to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seek {
    Rest,
    /// On its way.
    Going,
    /// On its way to one place, and to go on to this one.
    Then(f64),
}

/// What moves a `Seek`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Go {
    To(f64),
    /// The player told where it is.
    Told,
}

impl Seek {
    /// Every (seek, go) pair, written out: the state after it, and where to send the player now.
    fn next(self, go: Go) -> (Seek, Option<f64>) {
        match (self, go) {
            (Seek::Rest, Go::To(t)) => (Seek::Going, Some(t)),
            (Seek::Going | Seek::Then(_), Go::To(t)) => (Seek::Then(t), None),
            (Seek::Rest | Seek::Going, Go::Told) => (Seek::Rest, None),
            (Seek::Then(t), Go::Told) => (Seek::Going, Some(t)),
        }
    }
}

/// What happens to a film or song: from its bar, or from its player.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Play,
    Seek(f64),
    /// By this many seconds, from a key: the command says it later (`Say`).
    Skip(f64),
    /// To this share of its length (0..1), from a key.
    Part(f64),
    /// Louder or quieter by this much (0..1).
    Volume(f64),
    /// The keys that moved it have rested: the command says this place.
    Say(f64),
    Sound,
    /// From the player: where it is, how long it is.
    Time(f64, f64),
    /// From the player: it reached its end and stopped there.
    Ended,
    Fail(String),
}

impl Media {
    pub fn new(show: &Show) -> Media {
        Media::Unmade(show.flag("at").and_then(seconds).unwrap_or(0.))
    }

    pub fn playing(&self) -> bool {
        match self {
            Media::Live { playing, .. } => *playing,
            Media::Unmade(_) | Media::Failed(..) => false,
        }
    }

    /// Where it is, or is going.
    pub fn at(&self) -> f64 {
        match self {
            Media::Unmade(t) | Media::Failed(_, t) | Media::Live { at: t, .. } => *t,
        }
    }

    /// Takes a change; gives the new `--at` when the command should say it. Every (state, act) is written out:
    /// a new act is a new arm here, never a branch elsewhere.
    pub fn act(&mut self, what: Act, cx: &mut App) -> Option<String> {
        // Where a retry starts: where it was to start, or had got to.
        let from = self.at();
        let Media::Live {
            player,
            playing,
            muted,
            volume,
            at,
            length,
            seek,
        } = self
        else {
            return match what {
                // A player that never was can still say why it isn't.
                Act::Fail(why) => {
                    *self = Media::Failed(why, from);
                    None
                }
                // Play on a failure is the retry: back to unmade, made again at the next draw.
                Act::Play => {
                    if matches!(self, Media::Failed(..)) {
                        *self = Media::Unmade(from);
                    }
                    None
                }
                Act::Seek(_)
                | Act::Skip(_)
                | Act::Part(_)
                | Act::Volume(_)
                | Act::Say(_)
                | Act::Sound
                | Act::Time(..)
                | Act::Ended => None,
            };
        };
        let go = |seek: &mut Seek, go: Go, cx: &mut App| {
            let (next, to) = seek.next(go);
            *seek = next;
            if let Some(t) = to {
                player.send_command(VideoPlayerCommand::SeekToSeconds(t), cx);
            }
        };
        match what {
            Act::Play => {
                *playing = !*playing;
                let now = *playing;
                player.update_props(cx, |v| v.playing = now);
                (!now).then(|| clock(*at))
            }
            // A scrub press only exists once the length is known (`draw`), so `t` is inside the film.
            Act::Seek(t) => {
                *at = t;
                go(seek, Go::To(t), cx);
                Some(clock(t))
            }
            // Nowhere to go until its length is known; past either end is the end.
            Act::Skip(_) | Act::Part(_) if *length <= 0. => None,
            Act::Skip(by) => {
                *at = (*at + by).clamp(0., last(*length));
                go(seek, Go::To(*at), cx);
                None
            }
            Act::Part(share) => {
                *at = (share * *length).min(last(*length));
                go(seek, Go::To(*at), cx);
                None
            }
            Act::Say(t) => Some(clock(t)),
            Act::Volume(by) => {
                *volume = (*volume + by).clamp(0., 1.);
                let now = *volume;
                player.update_props(cx, |v| v.volume = now);
                None
            }
            Act::Sound => {
                *muted = !*muted;
                let now = *muted;
                player.update_props(cx, |v| v.muted = now);
                None
            }
            // A player may say NaN, infinity or 0 for a stream it can't measure: only a real length is kept.
            Act::Time(now, long) => {
                go(seek, Go::Told, cx);
                // On the way to another place it is said to be there already.
                if now.is_finite() && *seek == Seek::Rest {
                    *at = now.max(0.);
                }
                if long.is_finite() && long > 0. {
                    *length = long;
                }
                None
            }
            // The end stops it where it is; the command already says where it started, so nothing is rewritten.
            Act::Ended => {
                *playing = false;
                None
            }
            Act::Fail(why) => {
                *self = Media::Failed(why, from);
                None
            }
        }
    }

    /// Stops it where it is: it went off screen and doesn't follow.
    pub fn rest(&mut self, cx: &mut App) {
        if let Media::Live {
            player, playing, ..
        } = self
            && *playing
        {
            *playing = false;
            player.update_props(cx, |v| v.playing = false);
        }
    }

    /// The player, made at the first draw (it needs the window). Its news comes back to the pane as `Do`s.
    fn make(
        &mut self,
        show: &Show,
        id: u64,
        ui: &InlayUi,
        pane: &WeakEntity<TermPane>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Media::Unmade(start) = *self else {
            return;
        };
        let props = VideoPlayer::new(show.src.clone())
            .playing(ui.autoplay)
            .volume(ui.volume)
            .muted(ui.muted)
            .looping(ui.looping)
            .seconds_between_time_updates(ui.tick);
        *self = match NativeObject::new(props, window, cx) {
            Ok(player) => {
                let pane = pane.clone();
                // Ready once: go to `--at` (or the start), which shows the first frame and the length before play.
                let sought = Rc::new(Cell::new(false));
                player.on_event(move |player, e, cx| {
                    let what = match e {
                        VideoPlayerEvent::PlaybackTimeUpdated(t) => {
                            Act::Time(t.position_seconds, t.duration_seconds)
                        }
                        VideoPlayerEvent::PlaybackFailed(why) => Act::Fail(why.to_string()),
                        VideoPlayerEvent::PlaybackStatusChanged(PlaybackStatus::Ready)
                            if !sought.get() =>
                        {
                            sought.set(true);
                            player.send_command(VideoPlayerCommand::SeekToSeconds(start), cx);
                            return;
                        }
                        VideoPlayerEvent::PlaybackStatusChanged(PlaybackStatus::Ended) => {
                            Act::Ended
                        }
                        _ => return,
                    };
                    let _ = pane.update(cx, |p, cx| p.inlay(id, Do::Media(what), cx));
                });
                Media::Live {
                    player,
                    playing: ui.autoplay,
                    muted: ui.muted,
                    volume: ui.volume,
                    at: start,
                    length: 0.,
                    seek: Seek::Rest,
                }
            }
            Err(e) => Media::Failed(format!("No player here: {e}"), start),
        };
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw(
    m: &mut Media,
    show: &Show,
    id: u64,
    corners: Corners<Pixels>,
    look: &Look,
    pane: &WeakEntity<TermPane>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let r = &look.roles;
    let ui = &look.ui.inlay;
    m.make(show, id, ui, pane, window, cx);
    let film = show.kind == Kind::Film;
    let words = |s: String| {
        div()
            .flex_none()
            .text_color(hsla(r.ink2))
            .child(SharedString::from(s))
    };
    let (playing, muted, at, length) = match &*m {
        Media::Live {
            playing,
            muted,
            at,
            length,
            ..
        } => (*playing, *muted, *at, *length),
        Media::Unmade(start) => (false, ui.muted, *start, 0.),
        Media::Failed(..) => (false, ui.muted, 0., 0.),
    };
    let picture = match &*m {
        Media::Failed(why, _) => div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(hsla(r.ink3))
            .child(SharedString::from(why.clone()))
            .into_any_element(),
        Media::Live { player, .. } if film => Inlay::new(
            ("film", id),
            VideoView::new(player.clone()).fit(VideoFit::Contain),
        )
        .placeholder(div().size_full().bg(hsla(r.well)))
        .background_color(hsla(r.well))
        .corner_radii(px(ui.radius))
        .size_full()
        .into_any_element(),
        // A song has no picture; a player not made yet has none to show.
        Media::Live { .. } | Media::Unmade(_) => div().into_any_element(),
    };
    // The scrub: `wave_bars` slices, each a press away from its moment; those played wear the accent. Until the
    // player says how long it is there is nowhere to go, so the slices take no press.
    let bars = ui.wave_bars.max(1);
    let known = length > 0.;
    let done = if known { at / length } else { 0. };
    let slices = (0..bars).map(|i| {
        let t = i as f64 / bars as f64;
        div()
            .id(("scrub", id * 10_000 + i as u64))
            .flex_1()
            .h_full()
            .flex()
            .items_center()
            .when(known, |d| {
                d.cursor_pointer()
                    .on_click(tell(pane, id, Do::Media(Act::Seek(t * length))))
            })
            .child(div().w_full().h(px(ui.scrub)).bg(
                hsla(if t < done { r.accent } else { r.ink3 }).opacity(if t < done {
                    1.
                } else {
                    ui.unplayed
                }),
            ))
    });
    // Its frost is cut to the frame's corners by its own: the frame's clip may not reach a backdrop.
    let bar = rounded(
        div(),
        Corners {
            top_left: px(0.),
            top_right: px(0.),
            ..corners
        },
    )
    .h(px(ui.bar))
    .flex_none()
    .px(px(ui.gap / 3.))
    .flex()
    .items_center()
    .gap(px(ui.gap))
    .text_size(px(look.ui.kind.size - 1.))
    .font_family(SharedString::from(look.ui.kind.text.clone()))
    .backdrop(look.milk(ui.frost))
    .child(button(
        ("play", id),
        if playing { "pause" } else { "play" },
        "Play",
        look,
        tell(pane, id, Do::Media(Act::Play)),
    ))
    .child(div().flex_1().h_full().flex().children(slices))
    .child(words(format!("{} / {}", clock(at), clock(length))))
    .child(button(
        ("sound", id),
        if muted { "mute" } else { "sound" },
        "Sound",
        look,
        tell(pane, id, Do::Media(Act::Sound)),
    ));
    div()
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .child(div().flex_1().min_h_0().child(picture))
        .child(bar)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_player_goes_to_one_place_at_a_time() {
        use Seek::{Going, Rest, Then};
        // the seek, what happened, the seek after it, where the player is sent
        let rows = [
            (Rest, Go::To(5.), Going, Some(5.)),
            (Rest, Go::Told, Rest, None),
            (Going, Go::To(5.), Then(5.), None),
            (Going, Go::Told, Rest, None),
            (Then(5.), Go::To(6.), Then(6.), None),
            (Then(5.), Go::Told, Going, Some(5.)),
        ];
        for (seek, go, next, sent) in rows {
            assert_eq!(seek.next(go), (next, sent), "{seek:?} + {go:?}");
        }
    }
}
