//! Films and songs on the system's player (GStreamer here), under our own bar: play, a scrub of slices, the time,
//! sound. Pausing or scrubbing writes `--at` into the command. A song is the bar alone.

use super::{Do, button, tell};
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
use seesaw_config::InlayUi;
use seesaw_config::see::{Kind, Show, clock, seconds};
use std::cell::Cell;
use std::rc::Rc;

/// A film or a song: its player once made, and what it last said.
pub struct Media {
    player: Option<NativeObject<VideoPlayer>>,
    pub playing: bool,
    muted: bool,
    at: f64,
    length: f64,
    /// Where `--at` asked it to start.
    start: f64,
    failed: Option<String>,
}

impl Media {
    pub fn new(show: &Show) -> Media {
        Media {
            player: None,
            playing: false,
            muted: false,
            at: 0.,
            length: 0.,
            start: show.flag("at").and_then(seconds).unwrap_or(0.),
            failed: None,
        }
    }

    /// Takes a change; gives the new `--at` when the command should say it.
    pub fn act(&mut self, what: &Do, _ui: &InlayUi, cx: &mut App) -> Option<String> {
        let player = self.player.clone();
        match *what {
            Do::Play => {
                self.playing = !self.playing;
                let playing = self.playing;
                if let Some(p) = player {
                    p.update_props(cx, |v| v.playing = playing);
                }
                return (!playing).then(|| clock(self.at));
            }
            Do::Seek(t) => {
                self.at = t;
                if let Some(p) = player {
                    p.send_command(VideoPlayerCommand::SeekToSeconds(t), cx);
                }
                return Some(clock(t));
            }
            Do::Sound => {
                self.muted = !self.muted;
                let muted = self.muted;
                if let Some(p) = player {
                    p.update_props(cx, |v| v.muted = muted);
                }
            }
            Do::Time(at, length) => (self.at, self.length) = (at, length),
            Do::Fail(ref why) => self.failed = Some(why.clone()),
            _ => {}
        }
        None
    }

    /// Stops it where it is: it went off screen and doesn't follow.
    pub fn rest(&mut self, cx: &mut App) {
        if self.playing {
            self.playing = false;
            if let Some(p) = &self.player {
                p.update_props(cx, |v| v.playing = false);
            }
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
        if self.player.is_some() || self.failed.is_some() {
            return;
        }
        self.muted = ui.muted;
        self.playing = ui.autoplay;
        let props = VideoPlayer::new(show.src.clone())
            .playing(ui.autoplay)
            .volume(ui.volume)
            .muted(ui.muted)
            .looping(ui.looping)
            .seconds_between_time_updates(ui.tick);
        match NativeObject::new(props, window, cx) {
            Ok(player) => {
                let (pane, start, weak) = (pane.clone(), self.start, player.downgrade());
                // Ready once: go to `--at` (or the start), which shows the first frame and the length before play.
                let sought = Rc::new(Cell::new(false));
                player.on_event(move |e, cx| {
                    let what = match e {
                        VideoPlayerEvent::PlaybackTimeUpdated(t) => {
                            Do::Time(t.position_seconds, t.duration_seconds)
                        }
                        VideoPlayerEvent::PlaybackFailed(why) => Do::Fail(why.to_string()),
                        VideoPlayerEvent::PlaybackStatusChanged(PlaybackStatus::Ready)
                            if !sought.get() =>
                        {
                            sought.set(true);
                            if let Some(p) = weak.upgrade() {
                                p.send_command(VideoPlayerCommand::SeekToSeconds(start), cx);
                            }
                            return;
                        }
                        VideoPlayerEvent::PlaybackStatusChanged(PlaybackStatus::Ended) => Do::Play,
                        _ => return,
                    };
                    let _ = pane.update(cx, |p, cx| p.inlay(id, what, cx));
                });
                self.player = Some(player);
            }
            Err(e) => self.failed = Some(format!("No player here: {e}")),
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw(
    m: &mut Media,
    show: &Show,
    id: u64,
    (_, h): (Pixels, Pixels),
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
    let picture = match (&m.player, &m.failed) {
        (_, Some(why)) => div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(hsla(r.ink3))
            .child(SharedString::from(why.clone()))
            .into_any_element(),
        (Some(p), None) if film => Inlay::new(
            ("film", id),
            VideoView::new(p.clone()).fit(VideoFit::Contain),
        )
        .placeholder(div().size_full().bg(hsla(r.well)))
        .background_color(hsla(r.well))
        .corner_radii(px(ui.radius))
        .size_full()
        .into_any_element(),
        _ => div().into_any_element(),
    };
    // The scrub: `wave_bars` slices, each a press away from its moment; those played wear the accent.
    let bars = ui.wave_bars.max(1);
    let done = if m.length > 0. { m.at / m.length } else { 0. };
    let slices = (0..bars).map(|i| {
        let t = i as f64 / bars as f64;
        div()
            .id(("scrub", id * 10_000 + i as u64))
            .flex_1()
            .h_full()
            .flex()
            .items_center()
            .cursor_pointer()
            .on_click(tell(pane, id, Do::Seek(t * m.length)))
            .child(div().w_full().h(px(ui.scrub)).bg(
                hsla(if t < done { r.accent } else { r.ink3 }).opacity(if t < done {
                    1.
                } else {
                    ui.unplayed
                }),
            ))
    });
    let bar = div()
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
            if m.playing { "pause" } else { "play" },
            "Play",
            look,
            tell(pane, id, Do::Play),
        ))
        .child(div().flex_1().h_full().flex().children(slices))
        .child(words(format!("{} / {}", clock(m.at), clock(m.length))))
        .child(button(
            ("sound", id),
            if m.muted { "mute" } else { "sound" },
            "Sound",
            look,
            tell(pane, id, Do::Sound),
        ));
    div()
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .child(div().flex_1().min_h_0().child(picture))
        .when(film || h > px(0.), |d| d.child(bar))
        .into_any_element()
}
