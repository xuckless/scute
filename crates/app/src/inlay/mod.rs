//! What `scee` shows in the scrollback: each thing over the rows it reserved, scrolling with the text. One file per
//! kind; this one keeps what they share: arrival, the trust gate, the frame, the right-click menu, the edge that
//! resizes, and what a change does to the command that made it (`Show::rewrite`).

pub(crate) mod keys;
pub(crate) mod media;
mod page;
mod picture;
mod table;
pub(crate) mod web;

use crate::live;
use crate::look::{Look, hsla};
use crate::menu::{Place, Row};
use crate::pane::TermPane;
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    AnyElement, App, ClickEvent, ClipboardItem, CornerShape, Corners, CursorStyle, Div, Image,
    ImageFormat, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, Pixels, Point, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Task, WeakEntity, Window, anchored, deferred, div, point,
    px,
};
use parallax::icons::icon;
use scute_config::scee::{CELLS, Kind, Show, Table, quote};
use scute_config::{Allow, InlayUi, TrustRules};
use scute_session::{Remote, default_socket};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Something shown in the scrollback, anchored to the screen row it arrived on.
pub struct Shown {
    pub id: u64,
    pub row: u32,
    pub col: u16,
    pub show: Show,
    /// The command as it arrived, before any change rewrote it.
    pub first: Vec<String>,
    /// The host the command ran on, for its trust rules.
    pub host: String,
    pub body: Body,
    /// What the pointer is doing to it.
    pub hand: Hand,
    /// Its first cell, followed through scrolling, reflow and trim; `None` where the terminal couldn't track it.
    pub anchor: Option<scute_vt::Anchor>,
    /// Which file read is the one awaited: a `Loading` body answers only to its own.
    stamp: u64,
    /// The cached file it shows, held so the cache won't drop it.
    lease: Lease,
    /// How far the rows of a table or a text are scrolled.
    scroll: ScrollHandle,
}

/// The cache file a shown thing stands on. Its pin keeps eviction off it while it shows; a file that vanishes anyway
/// is fetched again once, and a second loss is a broken body.
pub enum Lease {
    /// It stands on no cache file.
    Own,
    /// A fetched file (its pin), and the path on the Rex host it came from.
    Cached { pin: Pin, from: String },
    /// Its file vanished: fetched again, once, and not yet here.
    Gone,
    /// The file fetched again after it vanished once, and where from.
    Again { pin: Pin, from: String },
}

/// Where a shown thing stands at a draw.
#[derive(Clone, Copy)]
pub enum Stands {
    /// Over its rows, the screen's first row being this one.
    Rows(u32),
    /// A film whose rows scrolled off: in the corner of a pane this wide.
    Corner(Pixels),
    /// All of a split of its own.
    Pane,
}

/// Where a shown thing is in its life: one value, with what each state holds. Every move is a row in `Body::next`.
pub enum Body {
    /// Just arrived: its trust rule is read at its first draw.
    Unread,
    /// Its trust rule says to ask: waiting for the click.
    Asking,
    /// The named trust rule keeps it out. Read again at each draw, so "Always for this host" lets it in.
    KeptOut(&'static str),
    /// Let in by a click: read, or fetched from the Rex host, at its next draw (which has the Rex link).
    Allowed,
    /// Coming over from the Rex host it is on. Dropping the task (removed, or the pane gone) stops the download.
    Fetching(Task<()>),
    /// Being read from this computer, off the window's thread. `stamp` names the read: another one (or none) makes
    /// an answer late, and it is dropped. Dropping the task (removed, or the pane gone) stops the wait.
    Loading {
        task: Task<()>,
        stamp: u64,
    },
    /// It can't show, and why, in a few plain words.
    Broken(String),
    /// The person took it out: it draws nothing and nothing brings it back.
    Removed,
    Picture(picture::View),
    Media(media::Media),
    Web(web::Web),
    Pdf(web::Pdf),
    Table(Table),
    Lines(Vec<String>),
}

/// What happens in a body's life.
#[derive(Clone, Debug, PartialEq)]
pub enum Life {
    /// A draw read its trust rule (its `trust.json` name, and what it allows).
    Trust(&'static str, Allow),
    /// The person clicked the placeholder.
    Click,
    /// A file from the Rex host arrived in the cache (its path), or didn't (why).
    Fetched(Result<Pin, String>),
    /// A read off the window's thread ended (the stamp it was started with, and what it read or why not).
    Loaded(u64, Result<Read, String>),
    /// The file it stands on is gone from the cache, the first time.
    Vanished,
    /// The file it stands on is gone again after being fetched a second time.
    Lost,
    /// The person picked Remove.
    Remove,
    /// The page went on to another host (a redirect, a followed link): that host's rule, and what it allows.
    Moved(&'static str, Allow),
}

/// Where a body goes next: decided by `Body::next`, done by `Shown::enter`.
#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    Ask,
    KeepOut(&'static str),
    Allow,
    /// Read it here, or fetch it first when it is a file on the Rex host.
    Open,
    /// The fetched file (pinned), to read from the cache.
    Arrive(Pin),
    /// What the read found.
    Read(Read),
    /// Fetch the vanished file again.
    Refetch,
    Break(String),
    Remove,
}

impl Body {
    /// Every (state, happening) pair, written out: `None` stays. A new behaviour is a new arm here, never a branch
    /// at a call site. Only a fetch's own result moves `Fetching`, so a late result can't bring back a removed
    /// thing, and nothing is fetched before its trust rule says so.
    pub fn next(&self, life: Life) -> Option<Next> {
        use Allow::{Click as Ask, Never, Show as Let};
        match (self, life) {
            (Body::Unread, Life::Trust(_, Let)) => Some(Next::Open),
            (Body::Unread, Life::Trust(_, Ask)) => Some(Next::Ask),
            (Body::Unread, Life::Trust(rule, Never)) => Some(Next::KeepOut(rule)),
            (
                Body::Unread,
                Life::Click
                | Life::Fetched(_)
                | Life::Loaded(..)
                | Life::Vanished
                | Life::Lost
                | Life::Moved(..),
            ) => None,

            (Body::Asking, Life::Trust(_, Let)) => Some(Next::Open),
            (Body::Asking, Life::Trust(_, Ask)) => None,
            (Body::Asking, Life::Trust(rule, Never)) => Some(Next::KeepOut(rule)),
            (Body::Asking, Life::Click) => Some(Next::Allow),
            (
                Body::Asking,
                Life::Fetched(_) | Life::Loaded(..) | Life::Vanished | Life::Lost | Life::Moved(..),
            ) => None,

            (Body::KeptOut(_), Life::Trust(_, Let)) => Some(Next::Open),
            (Body::KeptOut(_), Life::Trust(_, Ask)) => Some(Next::Ask),
            (
                Body::KeptOut(_),
                Life::Trust(_, Never)
                | Life::Click
                | Life::Fetched(_)
                | Life::Loaded(..)
                | Life::Vanished
                | Life::Lost
                | Life::Moved(..),
            ) => None,

            // The click let it in: whatever the rule says now, it opens.
            (Body::Allowed, Life::Trust(..)) => Some(Next::Open),
            (
                Body::Allowed,
                Life::Click
                | Life::Fetched(_)
                | Life::Loaded(..)
                | Life::Vanished
                | Life::Lost
                | Life::Moved(..),
            ) => None,

            (Body::Fetching(_), Life::Fetched(Ok(pin))) => Some(Next::Arrive(pin)),
            (Body::Fetching(_), Life::Fetched(Err(why))) => Some(Next::Break(why)),
            (
                Body::Fetching(_),
                Life::Trust(..)
                | Life::Click
                | Life::Loaded(..)
                | Life::Vanished
                | Life::Lost
                | Life::Moved(..),
            ) => None,

            // Only the read that was started answers: a late one (a read since replaced) is dropped.
            (Body::Loading { stamp, .. }, Life::Loaded(by, got)) => match *stamp == by {
                true => Some(got.map_or_else(Next::Break, Next::Read)),
                false => None,
            },
            (
                Body::Loading { .. },
                Life::Trust(..)
                | Life::Click
                | Life::Fetched(_)
                | Life::Vanished
                | Life::Lost
                | Life::Moved(..),
            ) => None,

            // A file the body stands on is fetched again once, then it is broken.
            (Body::Picture(_) | Body::Media(_) | Body::Web(_) | Body::Pdf(_), Life::Vanished) => {
                Some(Next::Refetch)
            }
            (Body::Picture(_) | Body::Media(_) | Body::Web(_) | Body::Pdf(_), Life::Lost) => {
                Some(Next::Break(GONE.into()))
            }
            // What is read into memory doesn't need its file any more.
            (Body::Broken(_) | Body::Table(_) | Body::Lines(_), Life::Vanished | Life::Lost) => {
                None
            }

            // A page that is now another host's is held by that host's rule; only a page goes anywhere.
            (Body::Web(_), Life::Moved(rule, Never)) => Some(Next::KeepOut(rule)),
            (Body::Web(_), Life::Moved(_, Ask)) => Some(Next::Ask),
            (Body::Web(_), Life::Moved(_, Let)) => None,
            (
                Body::Broken(_)
                | Body::Picture(_)
                | Body::Media(_)
                | Body::Pdf(_)
                | Body::Table(_)
                | Body::Lines(_),
                Life::Moved(..),
            ) => None,

            (
                Body::Unread
                | Body::Asking
                | Body::KeptOut(_)
                | Body::Allowed
                | Body::Fetching(_)
                | Body::Loading { .. }
                | Body::Broken(_)
                | Body::Picture(_)
                | Body::Media(_)
                | Body::Web(_)
                | Body::Pdf(_)
                | Body::Table(_)
                | Body::Lines(_),
                Life::Remove,
            ) => Some(Next::Remove),

            (
                Body::Broken(_)
                | Body::Picture(_)
                | Body::Media(_)
                | Body::Web(_)
                | Body::Pdf(_)
                | Body::Table(_)
                | Body::Lines(_),
                Life::Trust(..) | Life::Click | Life::Fetched(_) | Life::Loaded(..),
            ) => None,

            (
                Body::Removed,
                Life::Trust(..)
                | Life::Click
                | Life::Fetched(_)
                | Life::Loaded(..)
                | Life::Vanished
                | Life::Lost
                | Life::Remove
                | Life::Moved(..),
            ) => None,
        }
    }
}

/// The pointer's business with a shown thing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hand {
    Idle,
    /// Its right-click menu is open here.
    Menu(Point<Pixels>),
    /// Its corner is being dragged: from where, and its size in cells when the drag began.
    Sizing(Point<Pixels>, u16, u16),
}

/// What the pointer does, as the hand sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grip {
    Menu(Point<Pixels>),
    Close,
    /// The edge was pressed here.
    From(Point<Pixels>),
    /// The pointer moved here while pressed, over cells this big.
    To(Point<Pixels>, (Pixels, Pixels)),
    /// The press ended.
    Done,
    /// It went off screen.
    Rest,
}

/// What a grip does to the size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sizes {
    Same,
    /// Show it at this many cells now.
    Set(u16, u16),
    /// A drag that changed the size ended: the command says the new size.
    Write,
}

impl Hand {
    /// Every (hand, grip) pair, written out. `now` is its size in cells. A new behaviour is a new arm here.
    pub fn next(self, grip: Grip, now: (u16, u16)) -> (Hand, Sizes) {
        // A drag that ends (or is begun again) writes the command only if it changed the size.
        let ended = |c: u16, r: u16| match now == (c, r) {
            true => Sizes::Same,
            false => Sizes::Write,
        };
        match (self, grip) {
            (Hand::Idle, Grip::Menu(at)) => (Hand::Menu(at), Sizes::Same),
            (Hand::Idle, Grip::From(at)) => (Hand::Sizing(at, now.0, now.1), Sizes::Same),
            (Hand::Idle, Grip::Close | Grip::To(..) | Grip::Done | Grip::Rest) => {
                (Hand::Idle, Sizes::Same)
            }

            (Hand::Menu(_), Grip::Menu(at)) => (Hand::Menu(at), Sizes::Same),
            (Hand::Menu(_), Grip::Close | Grip::Rest) => (Hand::Idle, Sizes::Same),
            (Hand::Menu(_), Grip::From(at)) => (Hand::Sizing(at, now.0, now.1), Sizes::Same),
            (Hand::Menu(m), Grip::To(..) | Grip::Done) => (Hand::Menu(m), Sizes::Same),

            (Hand::Sizing(..), Grip::Menu(_) | Grip::Close) => (self, Sizes::Same),
            // A press while dragging means the release was lost: that drag ends, a new one begins.
            (Hand::Sizing(_, c, r), Grip::From(at)) => {
                (Hand::Sizing(at, now.0, now.1), ended(c, r))
            }
            (Hand::Sizing(from, c, r), Grip::To(at, (cw, ch))) => {
                // Cells moved, as a whole number; a zero cell (no layout yet) moves nothing.
                let by = |d: Pixels, cell: Pixels, was: u16| {
                    let n = (d / cell).round();
                    let n = if n.is_finite() { n as i32 } else { 0 };
                    let lo = i32::from(*CELLS.start());
                    let hi = i32::from(*CELLS.end());
                    let v = i32::from(was).saturating_add(n).clamp(lo, hi);
                    u16::try_from(v).unwrap_or(*CELLS.end())
                };
                let size = Sizes::Set(by(at.x - from.x, cw, c), by(at.y - from.y, ch, r));
                (self, size)
            }
            (Hand::Sizing(_, c, r), Grip::Done | Grip::Rest) => (Hand::Idle, ended(c, r)),
        }
    }
}

/// What the person did to a shown thing.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// The placeholder that asks was clicked.
    Load,
    Sort(usize),
    /// A film's or song's bar, or its player.
    Media(media::Act),
    Page(web::Turn),
    /// A document opened: how many pages it has.
    Pages(u32),
    /// A picture's zoom and place, from the panel's keys.
    Look(picture::Look),
    /// The rows of a table or a text, from the panel's keys.
    Scroll(Scroll),
    /// The edge was pressed here: a drag begins.
    SizeFrom(Point<Pixels>),
    Size(Point<Pixels>),
    SizeDone,
    Menu(Point<Pixels>),
    Pick(Pick),
    Close,
    /// A page or document failed to load.
    Fail(String),
    /// The corner film was clicked: back to where it is in the scrollback.
    Return,
    /// A page finished loading this address (its first, or a followed link).
    Went(String),
    /// A file from the Rex host arrived in the cache (pinned), or didn't (why).
    Fetched(Result<Pin, String>),
    /// A read off the window's thread ended: the stamp it was started with, and what it read or why not.
    Loaded(u64, Result<Read, String>),
}

/// How rows scroll by a key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scroll {
    /// By this many rows, down.
    Rows(f32),
    /// By this many times what shows.
    Pages(f32),
    Start,
    End,
}

impl Scroll {
    /// How far down (px) after it, from `now`, with rows `row` high, `shown` of them on show and `end` the furthest.
    fn from(self, now: f32, row: f32, shown: f32, end: f32) -> f32 {
        match self {
            Scroll::Rows(n) => now + n * row,
            // A row stays, to read on from.
            Scroll::Pages(n) => now + n * (shown - row).max(row),
            Scroll::Start => 0.,
            Scroll::End => end,
        }
        .clamp(0., end.max(0.))
    }
}

/// The rows of a shown thing's menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    CopyCommand,
    RunAgain,
    PutAtPrompt,
    SaveCopy,
    CopyPicture,
    OpenWithSystem,
    Always,
    Remove,
}

/// Each pick's name in `ui.json` `inlay.menu`. Add a row (and a `Pick`) to teach the menu a new thing to do.
const PICKS: &[(&str, Pick)] = &[
    ("copyCommand", Pick::CopyCommand),
    ("runAgain", Pick::RunAgain),
    ("putAtPrompt", Pick::PutAtPrompt),
    ("saveCopy", Pick::SaveCopy),
    ("copyPicture", Pick::CopyPicture),
    ("openWithSystem", Pick::OpenWithSystem),
    ("always", Pick::Always),
    ("remove", Pick::Remove),
];

/// What the pane does after a change: type a line at the prompt, with Enter or without.
pub enum Effect {
    None,
    Type(String),
    Run(String),
    /// Scroll so this screen row is in view.
    Reveal(u32),
}

/// Picture formats the clipboard takes, by ending.
const FORMATS: &[(&str, ImageFormat)] = &[
    ("png", ImageFormat::PNG),
    ("jpg", ImageFormat::JPEG),
    ("jpeg", ImageFormat::JPEG),
    ("webp", ImageFormat::WEBP),
    ("gif", ImageFormat::GIF),
    ("svg", ImageFormat::SVG),
    ("bmp", ImageFormat::BMP),
];

/// The only URL schemes a shown thing comes from over the network. Everything a program writes is untrusted: any
/// other `scheme://` (`file://`, `smb://`, ...) is refused, and a plain path is a file on this computer.
const SCHEMES: &[&str] = &["http", "https"];

/// What a refused address says.
const REFUSED: &str = "Only http and https addresses show here";

/// What a body says when the file it stands on is gone for the second time.
const GONE: &str = "The file is gone";

/// What a shown thing's source is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// A file on this computer, or on the Rex host the command ran on.
    Path,
    /// An address on one of `SCHEMES`.
    Url,
    /// An address on any other scheme.
    Refused,
}

pub fn source(src: &str) -> Source {
    match src.split_once("://") {
        None => Source::Path,
        // An address with no host a browser would find is refused: no host's rules could hold it.
        Some((scheme, _))
            if SCHEMES.iter().any(|s| scheme.eq_ignore_ascii_case(s))
                && scute_config::host_of(src).is_some() =>
        {
            Source::Url
        }
        Some(_) => Source::Refused,
    }
}

/// Whether a page that now shows `url` was moved there by the person (a followed link), not by its own loading:
/// an allowed address that differs from `src` by more than a trailing slash or the `file://` a path is opened as.
pub fn followed(src: &str, url: &str) -> bool {
    let bare = |a: &str| a.trim_end_matches('/').to_owned();
    let here = web::file_url(src);
    source(url) == Source::Url && bare(url) != bare(src) && bare(url) != bare(&here)
}

impl Shown {
    pub fn new(
        id: u64,
        (row, col): (u32, u16),
        anchor: Option<scute_vt::Anchor>,
        show: Show,
        host: String,
    ) -> Shown {
        let body = match source(&show.src) {
            Source::Refused => Body::Broken(REFUSED.into()),
            Source::Path | Source::Url => Body::Unread,
        };
        Shown {
            id,
            row,
            col,
            first: show.argv.clone(),
            show,
            host,
            body,
            hand: Hand::Idle,
            anchor,
            stamp: 0,
            lease: Lease::Own,
            scroll: ScrollHandle::new(),
        }
    }

    /// The host its trust rules are kept under: a page's own, else the one the command ran on.
    fn trust_host(&self) -> String {
        match source(&self.show.src) {
            Source::Url => scute_config::host_of(&self.show.src).unwrap_or_default(),
            Source::Path | Source::Refused => self.host.clone(),
        }
    }

    /// The trust rule this kind of thing is held by: (its `trust.json` name, what it allows).
    fn rule(&self, rules: &TrustRules) -> (&'static str, Allow) {
        match (self.show.kind, source(&self.show.src)) {
            (Kind::Web, Source::Url) => ("web_pages", rules.web_pages),
            (Kind::Film | Kind::Audio, Source::Url) => ("video", rules.video),
            (_, Source::Url) => ("remote_images", rules.remote_images),
            (_, Source::Path | Source::Refused) => ("local_files", rules.local_files),
        }
    }

    /// What it shows when nothing is read: native views (films, pages) are made at their first draw, which has the
    /// window. A kind that needs a file on this computer and has none says so.
    fn shape(&self) -> Body {
        match self.show.kind {
            Kind::Image => Body::Picture(picture::FITS),
            Kind::Pdf => Body::Pdf(web::Pdf::Showing(None)),
            Kind::Film | Kind::Audio => Body::Media(media::Media::new(&self.show)),
            Kind::Web => Body::Web(web::Web::Unmade),
            Kind::Files | Kind::Table | Kind::Plot | Kind::Page | Kind::Diff => {
                Body::Broken("Only files on this computer show here for now".into())
            }
        }
    }

    /// What to read for a file on this computer: no I/O here, `Job::run` does it off the window's thread.
    fn job(&self, ui: &InlayUi) -> Job {
        Job {
            src: self.show.src.clone(),
            kind: self.show.kind,
            sort: self.show.flag("sort").map(str::to_owned),
            max_bytes: ui.max_bytes,
            max_rows: ui.max_rows,
            cut: ui.cut.clone(),
        }
    }

    /// The first thing wrong with the cache file it stands on, if any: a stat of a file that is ours.
    fn vanished(&self) -> Option<Life> {
        let gone = || !Path::new(&self.show.src).exists();
        match &self.lease {
            Lease::Cached { .. } => gone().then_some(Life::Vanished),
            Lease::Again { .. } => gone().then_some(Life::Lost),
            Lease::Own | Lease::Gone => None,
        }
    }

    /// Moves its life on: `Body::next` decides, this does. `link` is the Rex link (if any) and the pane, at a draw:
    /// only a draw opens things.
    fn live(
        &mut self,
        life: Life,
        ui: &InlayUi,
        link: Option<(&Option<Remote>, &WeakEntity<TermPane>)>,
        cx: &mut App,
    ) {
        let Some(next) = self.body.next(life) else {
            return;
        };
        self.body = match next {
            Next::Ask => Body::Asking,
            Next::KeepOut(rule) => Body::KeptOut(rule),
            Next::Allow => Body::Allowed,
            Next::Remove => {
                self.hand = Hand::Idle;
                self.lease = Lease::Own;
                Body::Removed
            }
            Next::Break(why) => {
                self.lease = Lease::Own;
                Body::Broken(why)
            }
            Next::Arrive(pin) => {
                let from = std::mem::replace(&mut self.show.src, pin.path().display().to_string());
                self.lease = match self.lease {
                    Lease::Gone => Lease::Again { pin, from },
                    Lease::Own | Lease::Cached { .. } | Lease::Again { .. } => {
                        Lease::Cached { pin, from }
                    }
                };
                // Opened at its next draw, which has the pane.
                Body::Allowed
            }
            Next::Refetch => {
                if let Lease::Cached { from, .. } = &self.lease {
                    self.show.src = from.clone();
                }
                self.lease = Lease::Gone;
                Body::Allowed
            }
            Next::Read(read) => match read {
                Read::Table(t) => Body::Table(t),
                Read::Lines(l) => Body::Lines(l),
                Read::Ready => self.shape(),
            },
            Next::Open => {
                let Some((remote, pane)) = link else {
                    return;
                };
                match (source(&self.show.src), remote) {
                    (Source::Refused, _) => Body::Broken(REFUSED.into()),
                    (Source::Url, _) => self.shape(),
                    // A file that isn't on this computer comes over from the Rex host, once, into the cache. Another
                    // host's path is always fetched: the same one here is another file. Once fetched, it is here.
                    (Source::Path, Some(remote))
                        if matches!(self.lease, Lease::Own | Lease::Gone)
                            && (!default_socket().is_some_and(|s| s == remote.link.socket())
                                || !Path::new(&self.show.src).exists()) =>
                    {
                        let (remote, src, pane, id) =
                            (remote.clone(), self.show.src.clone(), pane.clone(), self.id);
                        // A fetched file is kept in the cache, so the cache's size is the most one may be
                        // (`maxBytes` is for text read into a page or table, far too small for a picture or film).
                        let limit = ui.cache_bytes;
                        Body::Fetching(cx.spawn(async move |cx| {
                            let got = match remote.download(&src, limit).await {
                                Err(e) => Err(format!("{e:?}")),
                                Ok(bytes) => {
                                    let ending =
                                        Path::new(&src).extension().map_or(String::new(), |e| {
                                            e.to_string_lossy().into_owned()
                                        });
                                    cx.background_executor()
                                        .spawn(async move {
                                            let dir = scute_config::store::cache_dir().ok_or_else(
                                                || std::io::Error::other("no cache folder"),
                                            )?;
                                            keep(&dir.join("inlay"), &bytes, &ending, limit)
                                        })
                                        .await
                                        .map_err(|e| e.to_string())
                                }
                            };
                            let _ = pane.update(cx, |p, cx| p.inlay(id, Do::Fetched(got), cx));
                        }))
                    }
                    (Source::Path, Some(_) | None) => {
                        self.stamp += 1;
                        let (job, stamp, pane, id) =
                            (self.job(ui), self.stamp, pane.clone(), self.id);
                        Body::Loading {
                            stamp,
                            task: cx.spawn(async move |cx| {
                                let got = cx
                                    .background_executor()
                                    .spawn(async move { job.run() })
                                    .await;
                                let _ = pane
                                    .update(cx, |p, cx| p.inlay(id, Do::Loaded(stamp, got), cx));
                            }),
                        }
                    }
                }
            }
        };
    }

    /// Moves the hand on: `Hand::next` decides, this does.
    fn hold(&mut self, grip: Grip, cx: &App) {
        let (hand, sizes) = self.hand.next(grip, (self.show.cols, self.show.rows));
        self.hand = hand;
        match sizes {
            Sizes::Same => {}
            Sizes::Set(cols, rows) => (self.show.cols, self.show.rows) = (cols, rows),
            // The command says what `scee` will read back: only a size its kind has a flag for in `commands.json`,
            // within that flag's range, and shown at that size.
            Sizes::Write => {
                let commands = &live::design(cx).commands;
                let kind = self.show.kind.name();
                for flag in ["cols", "rows"] {
                    let range = (commands.values().filter(|c| c.inlay == kind))
                        .find_map(|c| c.flags.get(flag));
                    let Some(range) = range else {
                        continue;
                    };
                    let size = match flag {
                        "cols" => &mut self.show.cols,
                        _ => &mut self.show.rows,
                    };
                    *size = f64::from(*size)
                        .max(range.min.unwrap_or(1.))
                        .min(range.max.unwrap_or(f64::MAX)) as u16;
                    let said = size.to_string();
                    self.show.argv = self.show.rewrite(flag, Some(&said));
                }
            }
        }
    }

    /// Whether it may hold a live picture now: films off screen stop unless they follow.
    pub fn visible(&self, top: u32, rows: u32) -> bool {
        self.row.saturating_add(u32::from(self.show.rows)) > top
            && self.row < top.saturating_add(rows)
    }

    /// The person took it out.
    pub fn removed(&self) -> bool {
        matches!(self.body, Body::Removed)
    }

    /// Where it came from: the path on the Rex host for a fetched file (`src` is then its cache file).
    fn origin(&self) -> &str {
        match &self.lease {
            Lease::Cached { from, .. } | Lease::Again { from, .. } => from,
            Lease::Own | Lease::Gone => &self.show.src,
        }
    }

    /// What it is called: its file's name, or its address.
    pub fn name(&self) -> String {
        let origin = self.origin();
        match source(origin) {
            Source::Url | Source::Refused => origin.to_owned(),
            Source::Path => Path::new(origin)
                .file_name()
                .map_or(origin.to_owned(), |n| n.to_string_lossy().into_owned()),
        }
    }

    pub fn playing(&self) -> bool {
        matches!(&self.body, Body::Media(m) if m.playing())
    }

    /// Where a film or song is, or is going; `None` for anything else.
    pub fn at(&self) -> Option<f64> {
        match &self.body {
            Body::Media(m) => Some(m.at()),
            Body::Unread
            | Body::Asking
            | Body::KeptOut(_)
            | Body::Allowed
            | Body::Fetching(_)
            | Body::Loading { .. }
            | Body::Broken(_)
            | Body::Removed
            | Body::Picture(_)
            | Body::Web(_)
            | Body::Pdf(_)
            | Body::Table(_)
            | Body::Lines(_) => None,
        }
    }

    /// Whether its right-click menu is open.
    pub fn menu_open(&self) -> bool {
        matches!(self.hand, Hand::Menu(_))
    }

    /// What it has a use for, of the keys pressed while its panel has them.
    pub fn takes(&self) -> keys::Takes {
        use keys::Takes;
        match (&self.body, self.show.kind) {
            (Body::Media(_), _) => Takes::Film,
            (Body::Picture(_), _) => Takes::Picture,
            (Body::Pdf(web::Pdf::Showing(_)), _) => Takes::Pdf,
            // A plot shows all of itself: there is nothing to scroll.
            (Body::Table(_), Kind::Plot) => Takes::Nothing,
            (Body::Table(_) | Body::Lines(_), _) => Takes::Rows,
            // What failed is only words, with no view to give the keys to.
            (Body::Pdf(web::Pdf::Failed(_)) | Body::Web(web::Web::Failed(_)), _) => Takes::Nothing,
            (Body::Web(web::Web::Unmade | web::Web::Opening(_) | web::Web::Open(_)), _) => {
                Takes::Page
            }
            (
                Body::Unread
                | Body::Asking
                | Body::KeptOut(_)
                | Body::Allowed
                | Body::Fetching(_)
                | Body::Loading { .. }
                | Body::Broken(_)
                | Body::Removed,
                _,
            ) => Takes::Nothing,
        }
    }

    /// It went off screen: a film stops where it is (unless it follows), and a drag or menu ends.
    pub fn rest(&mut self, cx: &mut App) {
        if let Body::Media(m) = &mut self.body {
            m.rest(cx)
        }
        self.hold(Grip::Rest, cx);
    }

    /// Takes in what the person (or a film) did; says what the pane should type.
    pub fn act(&mut self, what: Do, look: &Look, cell: (Pixels, Pixels), cx: &mut App) -> Effect {
        let ui = &look.ui.inlay;
        let line = quote(&self.show.argv);
        match what {
            Do::Load => self.live(Life::Click, ui, None, cx),
            Do::Fetched(got) => self.live(Life::Fetched(got), ui, None, cx),
            Do::Loaded(stamp, got) => self.live(Life::Loaded(stamp, got), ui, None, cx),
            Do::Return => return Effect::Reveal(self.row),
            Do::Went(url) => {
                if let Body::Web(page) = &mut self.body {
                    let elsewhere = source(&url) == Source::Url
                        && scute_config::host_of(&url) != scute_config::host_of(&self.show.src);
                    let follows = match page {
                        // Where its first load ends is the page's doing (a redirect, a slash), not the person's.
                        web::Web::Opening(s) => {
                            *page = web::Web::Open(s.clone());
                            false
                        }
                        web::Web::Open(_) => followed(&self.show.src, &url),
                        web::Web::Unmade | web::Web::Failed(_) => false,
                    };
                    if follows {
                        self.show.argv = scute_config::scee::with_source(&self.show.argv, &url);
                    }
                    // It is where it went from here: its rules are that host's, and it stands on no cache file.
                    if follows || elsewhere {
                        self.show.src = url;
                        self.lease = Lease::Own;
                    }
                    if elsewhere {
                        let rules = live::design(cx).trust.rules_for(&self.trust_host());
                        let (rule, allow) = self.rule(&rules);
                        self.live(Life::Moved(rule, allow), ui, None, cx);
                    }
                }
            }
            Do::Close => self.hold(Grip::Close, cx),
            Do::Menu(at) => self.hold(Grip::Menu(at), cx),
            Do::SizeFrom(at) => self.hold(Grip::From(at), cx),
            Do::Size(at) => self.hold(Grip::To(at, cell), cx),
            Do::SizeDone => self.hold(Grip::Done, cx),
            Do::Sort(i) => {
                if let Body::Table(t) = &mut self.body {
                    let name = t.head.get(i).cloned().unwrap_or_default();
                    // Sorted by index (duplicate headers included); the command still names it.
                    let down = self.show.flag("sort") == Some(name.as_str());
                    let by = match down {
                        true => format!("-{name}"),
                        false => name,
                    };
                    t.sort_at(i, down);
                    self.show.argv = self.show.rewrite("sort", Some(&by));
                }
            }
            Do::Page(turn) => {
                if let Body::Pdf(p) = &mut self.body {
                    let pages = match p {
                        web::Pdf::Showing(pages) => *pages,
                        web::Pdf::Failed(_) => None,
                    };
                    // Turning a page is the retry: a document that failed to load tries again.
                    *p = web::Pdf::Showing(pages);
                    let page = turn.from(self.show.page(), pages);
                    self.show.argv = self.show.rewrite("page", Some(&page.to_string()));
                }
            }
            Do::Pages(n) => {
                if let Body::Pdf(web::Pdf::Showing(pages)) = &mut self.body {
                    *pages = Some(n);
                }
            }
            Do::Look(how) => {
                if let Body::Picture(view) = &mut self.body {
                    *view = view.after(how, ui.zoom_most);
                }
            }
            Do::Scroll(how) => {
                let (now, end) = (self.scroll.offset(), self.scroll.max_offset().y);
                let shown = self.scroll.bounds().size.height;
                let down = how.from(
                    -f32::from(now.y),
                    look.ui.kind.row,
                    shown.into(),
                    end.into(),
                );
                self.scroll.set_offset(point(now.x, px(-down)));
            }
            Do::Fail(said) => {
                let kind = self.show.kind.name();
                match &mut self.body {
                    // Only the first load failing fails the widget; a followed link to a dead host
                    // stays in-page instead of taking the whole page down with it.
                    Body::Web(page) if matches!(page, web::Web::Opening(_) | web::Web::Unmade) => {
                        *page = web::Web::Failed(web::why(kind, &said, look))
                    }
                    Body::Web(_) => {}
                    Body::Pdf(page) => *page = web::Pdf::Failed(web::why(kind, &said, look)),
                    // Only a page or a document says this; anything else has nothing to fail.
                    Body::Unread
                    | Body::Asking
                    | Body::KeptOut(_)
                    | Body::Allowed
                    | Body::Fetching(_)
                    | Body::Loading { .. }
                    | Body::Broken(_)
                    | Body::Removed
                    | Body::Picture(_)
                    | Body::Media(_)
                    | Body::Table(_)
                    | Body::Lines(_) => {}
                }
            }
            Do::Media(act) => {
                if let Body::Media(m) = &mut self.body
                    && let Some(at) = m.act(act, cx)
                {
                    self.show.argv = self.show.rewrite("at", Some(&at));
                }
            }
            Do::Pick(pick) => {
                self.hold(Grip::Close, cx);
                return self.pick(pick, line, ui, cx);
            }
        }
        Effect::None
    }

    fn pick(&mut self, pick: Pick, line: String, ui: &InlayUi, cx: &mut App) -> Effect {
        let path = PathBuf::from(&self.show.src);
        match pick {
            Pick::CopyCommand => crate::toast::copy(cx, ClipboardItem::new_string(line)),
            Pick::RunAgain => return Effect::Run(line),
            Pick::PutAtPrompt => return Effect::Type(line),
            Pick::OpenWithSystem => match source(&self.show.src) {
                Source::Url => cx.open_url(&self.show.src),
                Source::Path => cx.open_with_system(&path),
                Source::Refused => {}
            },
            Pick::CopyPicture => {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or_default()
                    .to_lowercase();
                let format = FORMATS
                    .iter()
                    .find(|(e, _)| *e == ext)
                    .map(|(_, f)| f.clone());
                // A clipboard picture is read whole, here, now: refuse what would hang the window.
                let read = match std::fs::metadata(&path) {
                    Ok(m) if m.len() <= 64 << 20 => std::fs::read(&path),
                    _ => Err(std::io::Error::other("too big to copy")),
                };
                match (format, read) {
                    (Some(f), Ok(bytes)) => crate::toast::copy(
                        cx,
                        ClipboardItem::new_image(&Image::from_bytes(f, bytes)),
                    ),
                    _ => log::warn!("inlay: can't copy {} as a picture", self.show.src),
                }
            }
            Pick::SaveCopy => {
                let name = Path::new(self.origin())
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned());
                let home = scute_config::store::home_dir().unwrap_or_default();
                let asked = cx.prompt_for_new_path(&home, name.as_deref());
                cx.background_executor()
                    .spawn(async move {
                        if let Ok(Ok(Some(to))) = asked.await
                            && let Err(e) = std::fs::copy(&path, &to)
                        {
                            log::warn!("inlay: save a copy: {e}");
                        }
                    })
                    .detach();
            }
            Pick::Always => {
                let rule = self.rule(&live::design(cx).trust.rules).0;
                let at = format!("trust/hosts/{}/{rule}", self.trust_host());
                if let Err(e) = live::set(cx, &at, serde_json::json!("show")) {
                    log::warn!("inlay: {e}");
                }
            }
            Pick::Remove => self.live(Life::Remove, ui, None, cx),
        }
        Effect::None
    }
}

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
    src: String,
    kind: Kind,
    sort: Option<String>,
    max_bytes: u64,
    max_rows: usize,
    /// What says rows were left out (`ui.json` `inlay.cut`).
    cut: String,
}

/// `ui.json` `inlay.cut` with how many rows show, and of how many.
fn cut_words(words: &str, shown: usize, total: usize) -> String {
    words
        .replacen("{}", &shown.to_string(), 1)
        .replacen("{}", &total.to_string(), 1)
}

impl Job {
    /// A path must be a plain file (a folder for `scee .`): a FIFO or a device would block for ever.
    fn run(self) -> Result<Read, String> {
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

/// The cache files something is showing, and how many things show each. Eviction leaves these alone.
static PINS: Mutex<BTreeMap<PathBuf, usize>> = Mutex::new(BTreeMap::new());

fn pins() -> std::sync::MutexGuard<'static, BTreeMap<PathBuf, usize>> {
    PINS.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A cache file in use: it stays while any pin on it lives.
#[derive(Debug)]
pub struct Pin(PathBuf);

impl Pin {
    /// Counts `path` as in use, in the `held` map the caller has locked.
    fn on(held: &mut BTreeMap<PathBuf, usize>, path: PathBuf) -> Pin {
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
fn keep(dir: &Path, bytes: &[u8], ending: &str, limit: u64) -> std::io::Result<Pin> {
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

/// `d` with these corners, in our curve.
pub fn rounded(d: Div, corners: Corners<Pixels>) -> Div {
    d.rounded_tl(corners.top_left)
        .rounded_tr(corners.top_right)
        .rounded_br(corners.bottom_right)
        .rounded_bl(corners.bottom_left)
        .corner_shape(CornerShape::Continuous)
}

/// A click that tells the pane, for every control a shown thing has.
pub fn tell(
    pane: &WeakEntity<TermPane>,
    id: u64,
    what: Do,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let pane = pane.clone();
    move |_, _, cx| {
        cx.stop_propagation();
        let _ = pane.update(cx, |p, cx| p.inlay(id, what.clone(), cx));
    }
}

/// One of our bar buttons, as the window bar has them: an icon on a little frost, a wash on hover.
pub fn button(
    id: (&'static str, u64),
    glyph: &'static str,
    label: &'static str,
    look: &Look,
    on: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let r = &look.roles;
    let wash = |a: f32| hsla(r.ink).opacity(if look.light { a * 1.6 } else { a });
    div()
        .id(id)
        .flex_none()
        .size(px(look.ui.inlay.bar - 4.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(look.ui.inlay.button_radius))
        .corner_shape(CornerShape::Continuous)
        .cursor_pointer()
        .hover(|d| d.bg(wash(0.08)))
        .active(|d| d.bg(wash(0.14)))
        .aria_label(label)
        .on_click(on)
        .child(icon(glyph).color(hsla(r.ink)))
        .into_any_element()
}

/// `s` at its place on a screen whose first row is `top`, over cells of `cell` (as drawn: stretched edge to edge).
/// `corner` puts it in the pane's corner instead (a film that follows).
#[allow(clippy::too_many_arguments)]
pub fn draw(
    s: &mut Shown,
    stands: Stands,
    (cw, ch): (Pixels, Pixels),
    look: &Look,
    pane: &WeakEntity<TermPane>,
    remote: Option<&Remote>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let r = &look.roles;
    let ui = &look.ui.inlay;
    let id = s.id;
    // Its trust rule, read at every draw so a changed rule (or "Always for this host") takes effect at once.
    let rules = live::design(cx).trust.rules_for(&s.trust_host());
    let (rule, allow) = s.rule(&rules);
    if let Some(gone) = s.vanished() {
        s.live(gone, ui, None, cx);
    }
    let remote = remote.cloned();
    s.live(Life::Trust(rule, allow), ui, Some((&remote, pane)), cx);
    let (w, h) = (
        f32::from(cw) * f32::from(s.show.cols),
        f32::from(ch) * f32::from(s.show.rows),
    );
    let place = |x: f32, y: f32, w: f32, h: f32| div().left(px(x)).top(px(y)).w(px(w)).h(px(h));
    let frame = match stands {
        Stands::Corner(pw) => {
            let fw = f32::from(cw) * f32::from(ui.follow_cols);
            let fh = fw * h / w.max(1.);
            let x = f32::from(pw) - fw - ui.follow_gap;
            place(x, ui.follow_gap, fw, fh)
        }
        Stands::Rows(top) => place(
            f32::from(cw) * f32::from(s.col),
            (s.row as f32 - top as f32) * f32::from(ch),
            w,
            h,
        ),
        Stands::Pane => div().inset_0().size_full(),
    };
    // Every kind cuts its own ground to these: the panel's bottom ones are its sheet's, its header has the top.
    let corners = match stands {
        Stands::Corner(_) | Stands::Rows(_) => Corners::all(px(ui.radius)),
        Stands::Pane => Corners {
            bottom_left: px(look.ui.pane.radius),
            bottom_right: px(look.ui.pane.radius),
            ..Corners::default()
        },
    };
    // A placeholder's words, its icon and its click come from the state alone.
    let body = match &mut s.body {
        Body::Removed => return div().into_any_element(),
        Body::Asking => placeholder(s, corners, look, &ui.load, Some((pane, Do::Load))),
        Body::Unread | Body::Allowed => placeholder(s, corners, look, &ui.loading, None),
        Body::Fetching(_) => placeholder(s, corners, look, &ui.fetching, None),
        Body::Loading { .. } => placeholder(s, corners, look, &ui.loading, None),
        Body::KeptOut(rule) => {
            let why = format!("Trust rules keep {rule} out");
            placeholder(s, corners, look, &why, None)
        }
        Body::Broken(why) => {
            let why = why.clone();
            placeholder(s, corners, look, &why, None)
        }
        Body::Picture(view) => picture::draw(&s.show, *view, look),
        Body::Media(m) => media::draw(m, &s.show, id, corners, look, pane, window, cx),
        Body::Web(page) => web::draw(page, &s.show, id, corners, look, pane, window, cx),
        Body::Pdf(page) => web::pdf(page, &s.show, id, corners, look, pane),
        Body::Table(t) => table::draw(t, &s.show, id, &s.scroll, look, pane),
        Body::Lines(lines) => page::draw(lines, s.show.kind, &s.scroll, look),
    };
    let menu = match s.hand {
        Hand::Menu(at) => Some(menu(s, at, look, pane)),
        Hand::Idle | Hand::Sizing(..) => None,
    };
    let sizing = matches!(s.hand, Hand::Sizing(..)).then(|| resizing(pane, id));
    let grip = |side: &'static str| {
        let pane = pane.clone();
        div()
            .id(("inlay-grip", id))
            .absolute()
            .right_0()
            .bottom_0()
            .when(side == "right", |d| d.top_0().w(px(ui.edge_width)))
            .when(side == "bottom", |d| d.left_0().h(px(ui.edge_width)))
            .cursor(match side {
                "right" => CursorStyle::ResizeLeftRight,
                _ => CursorStyle::ResizeUpDown,
            })
            .hover(|d| d.bg(hsla(r.accent).opacity(ui.edge)))
            .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let _ = pane.update(cx, |p, cx| p.inlay(id, Do::SizeFrom(ev.position), cx));
            })
    };
    let open_menu = {
        let pane = pane.clone();
        move |ev: &MouseDownEvent, _: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            let _ = pane.update(cx, |p, cx| p.inlay(id, Do::Menu(ev.position), cx));
        }
    };
    rounded(frame, corners)
        .id(("inlay", id))
        .absolute()
        .overflow_hidden()
        .bg(hsla(r.well))
        .occlude()
        .on_mouse_down(MouseButton::Right, open_menu)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        // The corner film takes you back to its rows; its own buttons keep their clicks.
        .when(matches!(stands, Stands::Corner(_)), |d| {
            d.cursor_pointer().on_click(tell(pane, id, Do::Return))
        })
        .child(body)
        .when(matches!(stands, Stands::Rows(_)), |d| {
            d.child(grip("right")).child(grip("bottom"))
        })
        .children(menu)
        .children(sizing)
        .into_any_element()
}

/// The command line, rewritten, over the rows it was typed on (`lines`, from its first, ending above the thing),
/// from where its first word is in the first of them, on `ground`: the screen says what the command now is.
#[allow(clippy::too_many_arguments)]
pub fn retold(
    s: &Shown,
    lines: &[Vec<scute_vt::Run>],
    (from, cols): (u32, u16),
    (cw, ch): (Pixels, Pixels),
    font_size: Pixels,
    ground: parallax::gpui::Hsla,
    look: &Look,
) -> Vec<AnyElement> {
    let (Some(first), Some(runs)) = (s.first.first(), lines.first()) else {
        return Vec::new();
    };
    if s.removed() || s.show.argv == s.first {
        return Vec::new();
    }
    let mut text: Vec<char> = Vec::new();
    for run in runs {
        text.resize(usize::from(run.col), ' ');
        text.extend(run.text.chars());
    }
    let line: String = text.iter().collect();
    // The command's own word, set off by blanks: not the same letters inside the prompt (`~/scee $ scee x`).
    let blank = |c: Option<char>| c.is_none_or(char::is_whitespace);
    let found = line.match_indices(first.as_str()).find(|(at, word)| {
        blank(line[..*at].chars().next_back()) && blank(line[at + word.len()..].chars().next())
    });
    let Some(col) = found.map(|(b, _)| line[..b].chars().count()) else {
        return Vec::new();
    };
    let command = quote(&s.show.argv);
    let mut rest = command.chars();
    (0..lines.len())
        .map(|row| {
            let left = if row == 0 { col } else { 0 };
            // What doesn't fit stays on the last row, cut at the edge.
            let room = match row + 1 == lines.len() {
                true => usize::MAX,
                false => usize::from(cols).saturating_sub(left),
            };
            let part: String = rest.by_ref().take(room).collect();
            div()
                .absolute()
                .left(cw * left as f32)
                .right_0()
                .top(ch * (from as f32 + row as f32))
                .h(ch)
                .flex()
                .items_center()
                .overflow_hidden()
                .bg(ground)
                .font(look.mono(false, false))
                .text_size(font_size)
                .text_color(hsla(look.roles.ink))
                .whitespace_nowrap()
                .child(SharedString::from(part))
                .into_any_element()
        })
        .collect()
}

/// The words a shown thing wears when it isn't showing: the source, and why. `click` is the one it takes, if its
/// state takes one; it wears the eye then, the shield otherwise.
fn placeholder(
    s: &Shown,
    corners: Corners<Pixels>,
    look: &Look,
    why: &str,
    click: Option<(&WeakEntity<TermPane>, Do)>,
) -> AnyElement {
    let r = &look.roles;
    let glyph = match click {
        Some(_) => "eye",
        None => "shield",
    };
    rounded(div(), corners)
        .id(("inlay-wait", s.id))
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(look.ui.inlay.gap))
        .px(px(look.ui.inlay.pad))
        .backdrop(look.milk(look.ui.inlay.frost))
        .text_size(px(look.ui.kind.size))
        .font_family(SharedString::from(look.ui.kind.text.clone()))
        .when_some(click, |d, (pane, what)| {
            d.cursor_pointer()
                .hover(|d| d.bg(hsla(r.ink).opacity(look.ui.inlay.hover)))
                .on_click(tell(pane, s.id, what))
        })
        .child(icon(glyph).color(hsla(r.ink3)))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(hsla(r.ink))
                .child(s.name()),
        )
        .child(
            div()
                .flex_none()
                .text_color(hsla(r.ink3))
                .child(SharedString::from(why.to_owned())),
        )
        .into_any_element()
}

/// The right-click menu of a shown thing, in our menu.
fn menu(s: &Shown, at: Point<Pixels>, look: &Look, pane: &WeakEntity<TermPane>) -> AnyElement {
    let kind = s.show.kind.name();
    let rows = look
        .ui
        .inlay
        .menu
        .iter()
        .filter(|row| row.kinds.is_empty() || row.kinds.iter().any(|k| k == kind))
        .filter_map(|row| {
            let pick = PICKS.iter().find(|(n, _)| *n == row.does)?.1;
            Some(Row::Item {
                icon: row.icon.clone().into(),
                label: row.label.clone().into(),
                keys: String::new(),
                on: false,
                lit: false,
                pick,
            })
        })
        .collect();
    let id = s.id;
    let (pick, close) = (pane.clone(), pane.clone());
    crate::menu::panel(
        "inlay-menu",
        look,
        rows,
        Place::At(at),
        move |p, _, cx| {
            let _ = pick.update(cx, |pane, cx| pane.inlay(id, Do::Pick(p), cx));
        },
        move |_, cx| {
            let _ = close.update(cx, |pane, cx| pane.inlay(id, Do::Close, cx));
        },
    )
}

/// While a corner is dragged, the whole window follows the pointer for it, as the menu's layer does for a press.
fn resizing(pane: &WeakEntity<TermPane>, id: u64) -> AnyElement {
    let (moved, up) = (pane.clone(), pane.clone());
    deferred(
        anchored().position(point(px(0.), px(0.))).child(
            div()
                .id(("inlay-sizing", id))
                .w(px(1e5))
                .h(px(1e5))
                .occlude()
                .on_mouse_move(move |ev: &MouseMoveEvent, _, cx| {
                    // The release can land outside the window and never come: a move without the button ends it.
                    let what = match ev.pressed_button {
                        Some(MouseButton::Left) => Do::Size(ev.position),
                        Some(_) | None => Do::SizeDone,
                    };
                    let _ = moved.update(cx, |p, cx| p.inlay(id, what, cx));
                })
                .on_mouse_up(MouseButton::Left, move |_: &MouseUpEvent, _, cx| {
                    let _ = up.update(cx, |p, cx| p.inlay(id, Do::SizeDone, cx));
                }),
        ),
    )
    .with_priority(1)
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pin on `path`, taken and released in one statement (a lock held across a table of rows would deadlock).
    fn pin(path: &str) -> Pin {
        let mut held = pins();
        Pin::on(&mut held, path.into())
    }

    /// Every body state, made fresh for each row (a body holds tasks and views, so it can't be copied).
    fn body(name: &str) -> Body {
        match name {
            "unread" => Body::Unread,
            "asking" => Body::Asking,
            "kept out" => Body::KeptOut("local_files"),
            "allowed" => Body::Allowed,
            "fetching" => Body::Fetching(Task::ready(())),
            "loading" => Body::Loading {
                task: Task::ready(()),
                stamp: 3,
            },
            "broken" => Body::Broken("gone".into()),
            "removed" => Body::Removed,
            "picture" => Body::Picture(picture::FITS),
            "media" => Body::Media(media::Media::Unmade(0.)),
            "web" => Body::Web(web::Web::Unmade),
            "pdf" => Body::Pdf(web::Pdf::Showing(None)),
            "table" => Body::Table(Table::default()),
            "lines" => Body::Lines(Vec::new()),
            other => panic!("no body state {other}"),
        }
    }

    #[test]
    fn a_body_lives_by_its_table() {
        let show = || Life::Trust("web_pages", Allow::Show);
        let ask = || Life::Trust("web_pages", Allow::Click);
        let never = || Life::Trust("web_pages", Allow::Never);
        let came = || Life::Fetched(Ok(pin("/c/a.png")));
        let lost = || Life::Fetched(Err("refused".into()));
        let open = Some(Next::Open);
        let gone = Some(Next::Remove);
        let rows: Vec<(&str, Life, Option<Next>)> = vec![
            // state, happening, next
            ("unread", show(), open.clone()),
            ("unread", ask(), Some(Next::Ask)),
            ("unread", never(), Some(Next::KeepOut("web_pages"))),
            ("unread", Life::Click, None),
            ("unread", came(), None),
            ("unread", lost(), None),
            ("unread", Life::Remove, gone.clone()),
            ("asking", show(), open.clone()),
            ("asking", ask(), None),
            ("asking", never(), Some(Next::KeepOut("web_pages"))),
            ("asking", Life::Click, Some(Next::Allow)),
            ("asking", came(), None),
            ("asking", lost(), None),
            ("asking", Life::Remove, gone.clone()),
            ("kept out", show(), open.clone()),
            ("kept out", ask(), Some(Next::Ask)),
            ("kept out", never(), None),
            ("kept out", Life::Click, None),
            ("kept out", came(), None),
            ("kept out", lost(), None),
            ("kept out", Life::Remove, gone.clone()),
            ("allowed", show(), open.clone()),
            ("allowed", ask(), open.clone()),
            ("allowed", never(), open.clone()),
            ("allowed", Life::Click, None),
            ("allowed", came(), None),
            ("allowed", lost(), None),
            ("allowed", Life::Remove, gone.clone()),
            ("fetching", show(), None),
            ("fetching", ask(), None),
            ("fetching", never(), None),
            ("fetching", Life::Click, None),
            ("fetching", came(), Some(Next::Arrive(pin("/c/a.png")))),
            ("fetching", lost(), Some(Next::Break("refused".into()))),
            ("fetching", Life::Remove, gone.clone()),
            ("broken", show(), None),
            ("broken", ask(), None),
            ("broken", never(), None),
            ("broken", Life::Click, None),
            ("broken", came(), None),
            ("broken", lost(), None),
            ("broken", Life::Remove, gone.clone()),
            ("removed", show(), None),
            ("removed", ask(), None),
            ("removed", never(), None),
            ("removed", Life::Click, None),
            ("removed", came(), None),
            ("removed", lost(), None),
            ("removed", Life::Remove, None),
        ];
        // A read answers only the body that started it: its own stamp (3) moves it, a late one is dropped.
        let read = Read::Lines(vec!["a".into()]);
        let rows = rows.into_iter().chain([
            ("loading", show(), None),
            ("loading", ask(), None),
            ("loading", never(), None),
            ("loading", Life::Click, None),
            ("loading", came(), None),
            ("loading", lost(), None),
            (
                "loading",
                Life::Loaded(3, Ok(read.clone())),
                Some(Next::Read(read.clone())),
            ),
            (
                "loading",
                Life::Loaded(3, Err("no".into())),
                Some(Next::Break("no".into())),
            ),
            ("loading", Life::Loaded(2, Ok(read.clone())), None),
            ("loading", Life::Loaded(2, Err("no".into())), None),
            ("loading", Life::Vanished, None),
            ("loading", Life::Lost, None),
            ("loading", Life::Remove, gone.clone()),
            (
                "web",
                Life::Moved("web_pages", Allow::Never),
                Some(Next::KeepOut("web_pages")),
            ),
            (
                "web",
                Life::Moved("web_pages", Allow::Click),
                Some(Next::Ask),
            ),
            ("web", Life::Moved("web_pages", Allow::Show), None),
            ("picture", Life::Moved("web_pages", Allow::Never), None),
        ]);
        // Every other state ignores a read's answer; only a body on a cache file reacts to the file going.
        let every = [
            "unread", "asking", "kept out", "allowed", "fetching", "broken", "removed", "picture",
            "media", "web", "pdf", "table", "lines",
        ];
        let rows = rows.into_iter().chain(every.iter().flat_map(|s| {
            let on_file = ["picture", "media", "web", "pdf"].contains(s);
            [
                (*s, Life::Loaded(3, Ok(Read::Ready)), None),
                (*s, Life::Vanished, on_file.then_some(Next::Refetch)),
                (*s, Life::Lost, on_file.then(|| Next::Break(GONE.into()))),
            ]
        }));
        // The shown kinds all live alike: only Remove moves them.
        let shown = ["picture", "media", "web", "pdf", "table", "lines"];
        let rows = rows.into_iter().chain(shown.iter().flat_map(|s| {
            [
                (*s, show(), None),
                (*s, ask(), None),
                (*s, never(), None),
                (*s, Life::Click, None),
                (*s, came(), None),
                (*s, lost(), None),
                (*s, Life::Remove, gone.clone()),
            ]
        }));
        for (state, life, want) in rows {
            let said = format!("{state} + {life:?}");
            assert_eq!(body(state).next(life), want, "{said}");
        }
    }

    #[test]
    fn a_hand_holds_by_its_table() {
        let p = |x: f32, y: f32| point(px(x), px(y));
        let cell = (px(10.), px(10.));
        let now = (10, 5);
        let start = Hand::Sizing(p(0., 0.), 10, 5);
        let moved = Hand::Sizing(p(0., 0.), 8, 5);
        let menu = Hand::Menu(p(1., 1.));
        let rows: &[(&str, Hand, Grip, Hand, Sizes)] = &[
            // name, hand, grip, next hand, what the size does
            (
                "idle menu",
                Hand::Idle,
                Grip::Menu(p(5., 5.)),
                Hand::Menu(p(5., 5.)),
                Sizes::Same,
            ),
            (
                "idle close",
                Hand::Idle,
                Grip::Close,
                Hand::Idle,
                Sizes::Same,
            ),
            (
                "idle press",
                Hand::Idle,
                Grip::From(p(3., 4.)),
                Hand::Sizing(p(3., 4.), 10, 5),
                Sizes::Same,
            ),
            (
                "idle move is no drag",
                Hand::Idle,
                Grip::To(p(50., 50.), cell),
                Hand::Idle,
                Sizes::Same,
            ),
            (
                "idle release writes nothing",
                Hand::Idle,
                Grip::Done,
                Hand::Idle,
                Sizes::Same,
            ),
            ("idle rest", Hand::Idle, Grip::Rest, Hand::Idle, Sizes::Same),
            (
                "menu again elsewhere",
                menu,
                Grip::Menu(p(9., 9.)),
                Hand::Menu(p(9., 9.)),
                Sizes::Same,
            ),
            ("menu close", menu, Grip::Close, Hand::Idle, Sizes::Same),
            (
                "menu press",
                menu,
                Grip::From(p(3., 4.)),
                Hand::Sizing(p(3., 4.), 10, 5),
                Sizes::Same,
            ),
            (
                "menu move",
                menu,
                Grip::To(p(50., 50.), cell),
                menu,
                Sizes::Same,
            ),
            ("menu release", menu, Grip::Done, menu, Sizes::Same),
            (
                "menu rest closes",
                menu,
                Grip::Rest,
                Hand::Idle,
                Sizes::Same,
            ),
            (
                "sizing ignores menu",
                start,
                Grip::Menu(p(9., 9.)),
                start,
                Sizes::Same,
            ),
            (
                "sizing ignores close",
                start,
                Grip::Close,
                start,
                Sizes::Same,
            ),
            (
                "sizing press, unchanged",
                start,
                Grip::From(p(3., 4.)),
                Hand::Sizing(p(3., 4.), 10, 5),
                Sizes::Same,
            ),
            (
                "sizing press, changed",
                moved,
                Grip::From(p(3., 4.)),
                Hand::Sizing(p(3., 4.), 10, 5),
                Sizes::Write,
            ),
            (
                "sizing move",
                start,
                Grip::To(p(30., 20.), cell),
                start,
                Sizes::Set(13, 7),
            ),
            (
                "sizing move rounds",
                start,
                Grip::To(p(14., -4.), cell),
                start,
                Sizes::Set(11, 5),
            ),
            (
                "sizing move to the least",
                start,
                Grip::To(p(-1e6, -1e6), cell),
                start,
                Sizes::Set(1, 1),
            ),
            (
                "sizing move to the most",
                start,
                Grip::To(p(1e9, 1e9), cell),
                start,
                Sizes::Set(1000, 1000),
            ),
            (
                "sizing move, no cell yet",
                start,
                Grip::To(p(30., 20.), (px(0.), px(0.))),
                start,
                Sizes::Set(10, 5),
            ),
            (
                "sizing move, nan",
                start,
                Grip::To(p(f32::NAN, f32::INFINITY), cell),
                start,
                Sizes::Set(10, 5),
            ),
            (
                "sizing release, unchanged",
                start,
                Grip::Done,
                Hand::Idle,
                Sizes::Same,
            ),
            (
                "sizing release, changed",
                moved,
                Grip::Done,
                Hand::Idle,
                Sizes::Write,
            ),
            (
                "sizing rest, unchanged",
                start,
                Grip::Rest,
                Hand::Idle,
                Sizes::Same,
            ),
            (
                "sizing rest, changed",
                moved,
                Grip::Rest,
                Hand::Idle,
                Sizes::Write,
            ),
        ];
        for (name, hand, grip, next, sizes) in rows {
            assert_eq!(hand.next(*grip, now), (*next, *sizes), "{name}");
        }
    }

    #[test]
    fn rows_scroll_by_their_table() {
        // how, how far down now, how far after it: rows 20 high, 100 on show, 500 the furthest
        let rows = [
            (Scroll::Rows(1.), 0., 20.),
            (Scroll::Rows(-1.), 10., 0.),
            (Scroll::Rows(1.), 490., 500.),
            (Scroll::Pages(1.), 0., 80.),
            (Scroll::Pages(-1.), 100., 20.),
            (Scroll::Start, 300., 0.),
            (Scroll::End, 0., 500.),
        ];
        for (how, now, want) in rows {
            assert_eq!(how.from(now, 20., 100., 500.), want, "{how:?} from {now}");
        }
        // Everything shows: nowhere to go.
        assert_eq!(Scroll::Pages(1.).from(0., 20., 100., 0.), 0.);
    }

    #[test]
    fn sources_and_followed_links() {
        let sources: &[(&str, Source)] = &[
            ("/tmp/a.png", Source::Path),
            ("a b.png", Source::Path),
            ("http://x.io/a", Source::Url),
            ("HTTPS://x.io/a", Source::Url),
            ("file:///etc/passwd", Source::Refused),
            ("smb://host/share", Source::Refused),
            ("javascript://x", Source::Refused),
            ("://x", Source::Refused),
            ("https://", Source::Refused),
        ];
        for (src, want) in sources {
            assert_eq!(source(src), *want, "{src}");
        }
        // Every spelling of an address is held by one host's rules.
        let hosts: &[(&str, &str)] = &[
            ("https://EVIL.com/x", "evil.com"),
            ("https://evil.com./x", "evil.com"),
            ("https://evil.com#tag", "evil.com"),
            ("https://evil.com?q", "evil.com"),
            ("https://example.com:443@evil.com/x", "evil.com"),
            ("https://evil.com\\@example.com/", "evil.com"),
            ("http://evil.com:8080/", "evil.com"),
            ("http://%65vil.com/", "evil.com"),
            ("http://b\u{fc}cher.de/", "xn--bcher-kva.de"),
            ("http://[::1]:80/", "[::1]"),
        ];
        for (src, want) in hosts {
            assert_eq!(scute_config::host_of(src).as_deref(), Some(*want), "{src}");
        }
        let links: &[(&str, &str, &str, bool)] = &[
            // name, src, the page's address now, rewrites the command
            ("a slash added", "https://x.io", "https://x.io/", false),
            ("the same", "https://x.io/a", "https://x.io/a", false),
            (
                "a local page as opened",
                "/tmp/p.html",
                "file:///tmp/p.html",
                false,
            ),
            ("a followed link", "https://x.io/a", "https://x.io/b", true),
            ("off a local page", "/tmp/p.html", "https://x.io/", true),
            (
                "to a local file",
                "https://x.io/",
                "file:///etc/passwd",
                false,
            ),
            ("to another scheme", "https://x.io/", "ftp://x.io/", false),
            (
                "a local page with a hash",
                "/tmp/a#b.html",
                "file:///tmp/a%23b.html",
                false,
            ),
            (
                "a local page with a space",
                "/tmp/a b.html",
                "file:///tmp/a b.html",
                false,
            ),
            (
                "a local page with a percent",
                "/tmp/100%.html",
                "file:///tmp/100%25.html",
                false,
            ),
            (
                "off a local page with a hash",
                "/tmp/a#b.html",
                "https://x.io/",
                true,
            ),
        ];
        for (name, src, url, want) in links {
            assert_eq!(followed(src, url), *want, "{name}");
        }
    }

    /// A scratch folder that goes away with the test.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let dir = std::env::temp_dir().join(format!("scute-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Scratch(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_cache_keeps_by_use_and_never_drops_what_shows() {
        let dir = Scratch::new("cache");
        let dir = dir.0.as_path();
        // FNV-1a of "a" is fixed for good: names must not change between builds.
        let a = keep(dir, b"a", "png", 10).unwrap();
        assert_eq!(a.path(), dir.join("af63dc4c8601ec8c.png"));
        // Another writer's unfinished file is left alone, however full the cache is.
        let temp = dir.join(".0000.1.0.tmp");
        std::fs::write(&temp, b"half").unwrap();
        // `b` is written and let go; `c` is shown. Room for `d` costs the oldest file nothing shows.
        let b = keep(dir, b"bbbb", "x", 10).unwrap().path().to_owned();
        let c = keep(dir, b"cccc", "x", 10).unwrap();
        let d = keep(dir, b"dddddd", "x", 10).unwrap();
        assert!(!b.exists(), "an unshown file goes first");
        assert!(a.path().exists() && c.path().exists() && temp.exists());
        // When everything left is shown, the write still happens (a soft overshoot).
        let e = keep(dir, b"eeeeee", "x", 10).unwrap();
        assert!(a.path().exists() && c.path().exists() && d.path().exists() && e.path().exists());
        // A hit counts as a use: it is the newest now.
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        let file = std::fs::OpenOptions::new()
            .append(true)
            .open(c.path())
            .unwrap();
        file.set_modified(old).unwrap();
        let again = keep(dir, b"cccc", "x", 10).unwrap();
        assert!(std::fs::metadata(again.path()).unwrap().modified().unwrap() > old);
        // Bigger than the whole cache: refused, and nothing was dropped.
        assert!(keep(dir, &[0; 11], "x", 10).is_err());
        assert!(a.path().exists());
        // A pin is gone with its last holder.
        let held = pins().get(a.path()).copied();
        assert_eq!(held, Some(1));
        drop(a);
        assert!(pins().get(&dir.join("af63dc4c8601ec8c.png")).is_none());
    }
}
