//! The row that lets a phone or another computer into this computer's Rex: a code to scan, the question whether the
//! device that asks is the one in hand, and the devices let in before.

use super::Settings;
use crate::controls::{Act, act, line};
use crate::live;
use crate::look::hsla;
use parallax::gpui::{
    AnyElement, App, Bounds, ClickEvent, ClipboardItem, Context, IntoElement, ParentElement,
    SharedString, Styled, Window, canvas, div, fill, point, px, size,
};
use scute_config::PairWords;
use scute_session::{Device, Pair, Pairing, Request, pair};
use std::time::Duration;

/// How often Rex is asked whether a device has come, while it may: it sends no word of it.
const WATCH: Duration = Duration::from_secs(1);
/// The code's quiet edge, in its own squares: a reader needs four.
const QUIET: usize = 4;

/// Where pairing stands. Every change goes through `Pairs::next`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum Pairs {
    /// Not heard from: no Rex here, which the row then says, or none that pairs: no row.
    #[default]
    Away,
    Known(Vec<Device>),
    /// A link is being made.
    Opening(Vec<Device>),
    /// The code is on show.
    Showing(String, Vec<Device>),
    /// A device asks.
    Asked(Request, Vec<Device>),
    /// The last press did nothing, and why.
    Failed(String, Vec<Device>),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Ask {
    /// The row came on show, or it is time to look again.
    Look,
    /// A button: what it asks of Rex.
    Press(Pair),
    Heard(Pairing, Option<String>),
    /// Rex isn't there, or can't pair.
    Unheard,
    Failed(String),
}

impl Pairs {
    fn devices(&self) -> &[Device] {
        match self {
            Pairs::Away => &[],
            Pairs::Known(d)
            | Pairs::Opening(d)
            | Pairs::Showing(_, d)
            | Pairs::Asked(_, d)
            | Pairs::Failed(_, d) => d,
        }
    }

    /// The next state, and what to ask Rex.
    pub(super) fn next(self, ask: Ask) -> (Pairs, Option<Pair>) {
        use Pairs::{Asked, Away, Failed, Known, Opening, Showing};
        match (self, ask) {
            // The link's own answer is on its way, and says as much.
            (now @ Opening(_), Ask::Look | Ask::Press(_)) => (now, None),
            (now @ (Away | Known(_) | Showing(..) | Asked(..) | Failed(..)), Ask::Look) => {
                (now, Some(Pair::Look))
            }
            (Away, Ask::Press(_)) => (Away, None),
            (now @ (Known(_) | Showing(..) | Asked(..) | Failed(..)), Ask::Press(Pair::Open)) => {
                (Opening(now.devices().to_vec()), Some(Pair::Open))
            }
            (now @ (Known(_) | Showing(..) | Asked(..) | Failed(..)), Ask::Press(pair)) => {
                (now, Some(pair))
            }
            (Opening(_), Ask::Heard(p, Some(link))) => (Showing(link, p.devices), None),
            // Read before the link was made: it says nothing of it.
            (now @ Opening(_), Ask::Heard(_, None)) => (now, None),
            (
                Showing(link, _),
                Ask::Heard(
                    Pairing {
                        open: true,
                        request: None,
                        devices,
                    },
                    _,
                ),
            ) => (Showing(link, devices), None),
            (
                Showing(..) | Asked(..),
                Ask::Heard(
                    Pairing {
                        request: Some(r),
                        devices,
                        ..
                    },
                    _,
                ),
            ) => (Asked(r, devices), None),
            // Let in, turned away, too late, or cancelled.
            (Showing(..), Ask::Heard(p, _)) | (Asked(..), Ask::Heard(p, _)) => {
                (Known(p.devices), None)
            }
            // One asks whose link was made elsewhere (`rex`, or this page before it was shut).
            (Away | Known(_) | Failed(..), Ask::Heard(p, _)) => match p.request {
                Some(r) => (Asked(r, p.devices), None),
                None => (Known(p.devices), None),
            },
            (_, Ask::Unheard) => (Away, None),
            (Away, Ask::Failed(_)) => (Away, None),
            (now, Ask::Failed(why)) => (Failed(why, now.devices().to_vec()), None),
        }
    }

    /// Whether Rex is asked again by itself.
    fn watched(&self) -> bool {
        match self {
            Pairs::Showing(..) | Pairs::Asked(..) => true,
            Pairs::Away | Pairs::Known(_) | Pairs::Opening(_) | Pairs::Failed(..) => false,
        }
    }
}

impl Settings {
    /// Looks how pairing stands, unless that is being watched already.
    pub(super) fn pairs_look(&mut self, cx: &mut Context<Self>) {
        if !self.pairs.watched() {
            self.pair_go(Ask::Look, cx)
        }
    }

    pub(super) fn pair_go(&mut self, ask: Ask, cx: &mut Context<Self>) {
        let look = ask == Ask::Look;
        let (now, job) = std::mem::take(&mut self.pairs).next(ask);
        self.pairs = now;
        cx.notify();
        if let Some(job) = job {
            let tuning = crate::shell::tuning(&live::design(cx).ui.rex);
            cx.spawn(async move |this, cx| {
                let answer = cx
                    .background_executor()
                    .spawn(async move { pair(job, &tuning).await })
                    .await;
                let answer = match answer {
                    Ok(Some((now, link))) => Ask::Heard(now, link),
                    Ok(None) => Ask::Unheard,
                    // A look that fails is Rex being away; a press that does is told.
                    Err(_) if look => Ask::Unheard,
                    Err(e) => Ask::Failed(e.to_string()),
                };
                let _ = this.update(cx, |s, cx| s.pair_go(answer, cx));
            })
            .detach();
        } else if self.pairs.watched() {
            // One look follows another's answer, so there is never more than one on its way.
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(WATCH).await;
                let _ = this.update(cx, |s, cx| {
                    if s.pairs.watched() {
                        s.pair_go(Ask::Look, cx)
                    }
                });
            })
            .detach();
        }
    }

    /// The rows: what can be done now, what belongs to it, and a row for each device let in.
    pub(super) fn pair_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (look, ui) = (&self.look, self.row_ui());
        let words = &live::design(cx).shell.rex.pair.clone();
        let row = |id: String, name: &str| {
            line(SharedString::from(id), look, &ui)
                .child(div().flex_none().w(look.g(ui.name)).child(name.to_owned()))
        };
        let quiet = |text: &str| {
            div()
                .flex_initial()
                .min_w_0()
                .text_color(hsla(look.roles.ink3))
                .child(text.to_owned())
        };
        let press = |id: &str, label: &str, kind: Act, ask: Pair| {
            let press = cx.listener(move |s, _, _, cx| s.pair_go(Ask::Press(ask.clone()), cx));
            let id = SharedString::from(id.to_owned());
            act(id, look, (None, label.to_owned()), kind, press)
        };
        let first = || row("pair".into(), &words.name);
        let open = |label: &str| press("pair-open", label, Act::Main, Pair::Open);
        let now: Vec<AnyElement> = match &self.pairs {
            Pairs::Away => {
                let Some((said, label)) = crate::card::rex::needed(&words.needs, cx) else {
                    return Vec::new();
                };
                let install = label.map(|label| {
                    let press = |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                        crate::card::rex::install(cx)
                    };
                    act("pair-needs", look, (None, label), Act::Main, press)
                });
                vec![
                    first()
                        .child(quiet(&said))
                        .children(install)
                        .into_any_element(),
                ]
            }
            Pairs::Known(_) => vec![
                first()
                    .child(quiet(&words.about))
                    .child(open(&words.open))
                    .into_any_element(),
            ],
            Pairs::Opening(_) => vec![first().child(quiet(&words.opening)).into_any_element()],
            Pairs::Showing(link, _) => {
                let copy = link.clone();
                let copy = act(
                    "pair-copy",
                    look,
                    (None, words.copy.clone()),
                    Act::Plain,
                    move |_, _, cx| crate::toast::copy(cx, ClipboardItem::new_string(copy.clone())),
                );
                vec![
                    first()
                        .child(quiet(&words.scan))
                        .child(copy)
                        .child(press("pair-cancel", &words.cancel, Act::Quiet, Pair::Close))
                        .into_any_element(),
                    row("pair-code".into(), "")
                        .py(look.g(ui.gap))
                        .children(self.code(link))
                        .into_any_element(),
                ]
            }
            Pairs::Asked(r, _) => {
                let said = |text: &str| {
                    text.replace("{name}", named(&r.name, words))
                        .replace("{code}", &r.code)
                };
                let (yes, no) = (Pair::Confirm(r.id.clone()), Pair::Reject(r.id.clone()));
                vec![
                    first()
                        .child(div().flex_initial().min_w_0().child(said(&words.asks)))
                        .child(press("pair-yes", &words.allow, Act::Main, yes))
                        .child(press("pair-no", &words.refuse, Act::Plain, no))
                        .into_any_element(),
                ]
            }
            Pairs::Failed(why, _) => vec![
                first()
                    .child(quiet(&words.failed.replace("{why}", why)))
                    .child(open(&words.again))
                    .into_any_element(),
            ],
        };
        let devices = self.pairs.devices().iter().map(|d| {
            let state = if d.connected { &words.on } else { &words.off };
            let id = format!("pair-remove {}", d.id);
            row(format!("pair {}", d.id), named(&d.name, words))
                .child(quiet(state))
                .child(press(
                    &id,
                    &words.remove,
                    Act::Plain,
                    Pair::Remove(d.id.clone()),
                ))
                .into_any_element()
        });
        now.into_iter().chain(devices).collect()
    }

    /// `link` as a code to scan: always dark on white, whatever the theme, and each square whole pixels.
    fn code(&self, link: &str) -> Option<AnyElement> {
        let code = qrcodegen::QrCode::encode_text(link, qrcodegen::QrCodeEcc::Low).ok()?;
        let side = code.size() as usize + 2 * QUIET;
        let square = f32::from(self.look.g(self.look.ui.settings.code)) / side as f32;
        let square = square.round().max(1.);
        let wide = px(square * side as f32);
        Some(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    // At a scale between two whole ones too.
                    let scale = window.scale_factor();
                    let s = (square * scale).floor() / scale;
                    window.paint_quad(fill(bounds, parallax::gpui::white()));
                    for y in 0..code.size() {
                        for x in (0..code.size()).filter(|x| code.get_module(*x, y)) {
                            let at = |n: i32| px(s * (n as f32 + QUIET as f32));
                            let at = bounds.origin + point(at(x), at(y));
                            let dark = Bounds::new(at, size(px(s), px(s)));
                            window.paint_quad(fill(dark, parallax::gpui::black()));
                        }
                    }
                },
            )
            .size(wide)
            .into_any_element(),
        )
    }
}

/// A device by its name, or by what one without is called.
fn named<'a>(name: &'a str, words: &'a PairWords) -> &'a str {
    if name.is_empty() {
        &words.unnamed
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_and_ask() {
        use Pairs::{Asked, Away, Failed, Known, Opening, Showing};
        let phone = || {
            vec![Device {
                id: "p".into(),
                name: "phone".into(),
                connected: true,
            }]
        };
        let r = || Request {
            id: "t".into(),
            name: "tablet".into(),
            code: "123456".into(),
        };
        let heard = |open, request, devices| {
            Ask::Heard(
                Pairing {
                    open,
                    request,
                    devices,
                },
                None,
            )
        };
        let states = || {
            [
                Away,
                Known(vec![]),
                Opening(vec![]),
                Showing("l".into(), vec![]),
                Asked(r(), vec![]),
                Failed("no".into(), vec![]),
            ]
        };
        let look = |s| (s, Some(Pair::Look));
        let stay = |s| (s, None);
        let opening = || (Opening(vec![]), Some(Pair::Open));
        let gone = |s| (s, Some(Pair::Close));
        let [away, known, open, showing, asked, failed] = states();
        let table = [
            (
                Ask::Look,
                [
                    look(away.clone()),
                    look(known.clone()),
                    stay(open.clone()),
                    look(showing.clone()),
                    look(asked.clone()),
                    look(failed.clone()),
                ],
            ),
            (
                Ask::Press(Pair::Open),
                [
                    stay(away.clone()),
                    opening(),
                    stay(open.clone()),
                    opening(),
                    opening(),
                    opening(),
                ],
            ),
            (
                Ask::Press(Pair::Close),
                [
                    stay(away.clone()),
                    gone(known.clone()),
                    stay(open.clone()),
                    gone(showing.clone()),
                    gone(asked.clone()),
                    gone(failed.clone()),
                ],
            ),
            (
                Ask::Heard(Pairing::default(), Some("new".into())),
                [
                    stay(known.clone()),
                    stay(known.clone()),
                    stay(Showing("new".into(), vec![])),
                    stay(known.clone()),
                    stay(known.clone()),
                    stay(known.clone()),
                ],
            ),
            (
                heard(true, None, vec![]),
                [
                    stay(known.clone()),
                    stay(known.clone()),
                    stay(open.clone()),
                    stay(showing.clone()),
                    stay(known.clone()),
                    stay(known.clone()),
                ],
            ),
            (
                heard(true, Some(r()), vec![]),
                [
                    stay(asked.clone()),
                    stay(asked.clone()),
                    stay(open.clone()),
                    stay(asked.clone()),
                    stay(asked.clone()),
                    stay(asked.clone()),
                ],
            ),
            (
                heard(false, None, phone()),
                [
                    stay(Known(phone())),
                    stay(Known(phone())),
                    stay(open.clone()),
                    stay(Known(phone())),
                    stay(Known(phone())),
                    stay(Known(phone())),
                ],
            ),
            (Ask::Unheard, states().map(|_| stay(Away))),
            (
                Ask::Failed("no".into()),
                [
                    stay(Away),
                    stay(failed.clone()),
                    stay(failed.clone()),
                    stay(failed.clone()),
                    stay(failed.clone()),
                    stay(failed.clone()),
                ],
            ),
        ];
        for (ask, wants) in table {
            for (state, want) in states().into_iter().zip(wants) {
                let name = format!("{state:?} + {ask:?}");
                assert_eq!(state.next(ask.clone()), want, "{name}");
            }
        }
    }
}
