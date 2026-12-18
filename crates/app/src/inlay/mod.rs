//! What `see` shows in the scrollback: each thing over the rows it reserved, scrolling with the text. One file per
//! kind; this one keeps what they share: arrival, the trust gate, the frame, the right-click menu, the edge that
//! resizes, and what a change does to the command that made it (`Show::rewrite`).

mod media;
mod page;
mod picture;
mod table;
mod web;

use crate::live;
use crate::look::{Look, hsla};
use crate::menu::{Place, Row};
use crate::pane::TermPane;
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    AnyElement, App, ClickEvent, ClipboardItem, CornerShape, CursorStyle, Image, ImageFormat,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, Pixels, Point, SharedString, StatefulInteractiveElement, Styled, Task,
    WeakEntity, Window, anchored, deferred, div, point, px,
};
use parallax::icons::icon;
use seesaw_config::see::{CELLS, Kind, Show, Table, quote};
use seesaw_config::{Allow, InlayUi, TrustRules};
use seesaw_session::Remote;
use std::path::{Path, PathBuf};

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
    pub anchor: Option<seesaw_vt::Anchor>,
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
    /// It can't show, and why, in a few plain words.
    Broken(String),
    /// The person took it out: it draws nothing and nothing brings it back.
    Removed,
    Picture,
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
    Fetched(Result<PathBuf, String>),
    /// The person picked Remove.
    Remove,
}

/// Where a body goes next: decided by `Body::next`, done by `Shown::enter`.
#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    Ask,
    KeepOut(&'static str),
    Allow,
    /// Read it here, or fetch it first when it is a file on the Rex host.
    Open,
    /// The fetched file, to read from the cache.
    Arrive(PathBuf),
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
            (Body::Unread, Life::Click | Life::Fetched(_)) => None,

            (Body::Asking, Life::Trust(_, Let)) => Some(Next::Open),
            (Body::Asking, Life::Trust(_, Ask)) => None,
            (Body::Asking, Life::Trust(rule, Never)) => Some(Next::KeepOut(rule)),
            (Body::Asking, Life::Click) => Some(Next::Allow),
            (Body::Asking, Life::Fetched(_)) => None,

            (Body::KeptOut(_), Life::Trust(_, Let)) => Some(Next::Open),
            (Body::KeptOut(_), Life::Trust(_, Ask)) => Some(Next::Ask),
            (Body::KeptOut(_), Life::Trust(_, Never) | Life::Click | Life::Fetched(_)) => None,

            // The click let it in: whatever the rule says now, it opens.
            (Body::Allowed, Life::Trust(..)) => Some(Next::Open),
            (Body::Allowed, Life::Click | Life::Fetched(_)) => None,

            (Body::Fetching(_), Life::Fetched(Ok(path))) => Some(Next::Arrive(path)),
            (Body::Fetching(_), Life::Fetched(Err(why))) => Some(Next::Break(why)),
            (Body::Fetching(_), Life::Trust(..) | Life::Click) => None,

            (
                Body::Unread
                | Body::Asking
                | Body::KeptOut(_)
                | Body::Allowed
                | Body::Fetching(_)
                | Body::Broken(_)
                | Body::Picture
                | Body::Media(_)
                | Body::Web(_)
                | Body::Pdf(_)
                | Body::Table(_)
                | Body::Lines(_),
                Life::Remove,
            ) => Some(Next::Remove),

            (
                Body::Broken(_)
                | Body::Picture
                | Body::Media(_)
                | Body::Web(_)
                | Body::Pdf(_)
                | Body::Table(_)
                | Body::Lines(_),
                Life::Trust(..) | Life::Click | Life::Fetched(_),
            ) => None,

            (Body::Removed, Life::Trust(..) | Life::Click | Life::Fetched(_) | Life::Remove) => {
                None
            }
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
    Page(i32),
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
    /// A file from the Rex host arrived in the cache (its path), or didn't (why).
    Fetched(Result<PathBuf, String>),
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
    ("png", ImageFormat::Png),
    ("jpg", ImageFormat::Jpeg),
    ("jpeg", ImageFormat::Jpeg),
    ("webp", ImageFormat::Webp),
    ("gif", ImageFormat::Gif),
    ("svg", ImageFormat::Svg),
    ("bmp", ImageFormat::Bmp),
];

/// The only URL schemes a shown thing comes from over the network. Everything a program writes is untrusted: any
/// other `scheme://` (`file://`, `smb://`, ...) is refused, and a plain path is a file on this computer.
const SCHEMES: &[&str] = &["http", "https"];

/// What a refused address says.
const REFUSED: &str = "Only http and https addresses show here";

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
        Some((scheme, _)) if SCHEMES.iter().any(|s| scheme.eq_ignore_ascii_case(s)) => Source::Url,
        Some(_) => Source::Refused,
    }
}

/// Whether a page that now shows `url` was moved there by the person (a followed link), not by its own loading:
/// an allowed address that differs from `src` by more than a trailing slash or the `file://` a path is opened as.
pub fn followed(src: &str, url: &str) -> bool {
    let bare = |a: &str| a.trim_end_matches('/').to_owned();
    let here = format!("file://{src}");
    source(url) == Source::Url && bare(url) != bare(src) && bare(url) != bare(&here)
}

impl Shown {
    pub fn new(
        id: u64,
        (row, col): (u32, u16),
        anchor: Option<seesaw_vt::Anchor>,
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
        }
    }

    /// The host its trust rules are kept under: a page's own, else the one the command ran on.
    fn trust_host(&self) -> String {
        match source(&self.show.src) {
            Source::Url => self
                .show
                .src
                .split_once("://")
                .and_then(|(_, r)| r.split(['/', ':', '?']).next())
                .map_or_else(|| self.host.clone(), str::to_owned),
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

    /// Reads what it shows. Native views (films, pages) are made at their first draw, which has the window. A path
    /// must be a plain file (a folder for `see .`): a FIFO or a device would block the window forever.
    fn load(&self, ui: &InlayUi) -> Body {
        let src = self.show.src.as_str();
        let at = source(src);
        if at == Source::Path {
            let folder = self.show.kind == Kind::Files;
            match std::fs::metadata(src) {
                Err(e) => return Body::Broken(e.to_string()),
                Ok(m) if folder && !m.is_dir() => return Body::Broken("Not a folder".into()),
                Ok(m) if !folder && !m.is_file() => return Body::Broken("Not a file".into()),
                Ok(_) => {}
            }
        }
        let read = || -> Result<String, String> {
            use std::io::Read as _;
            let mut text = String::new();
            std::fs::File::open(src)
                .and_then(|f| f.take(ui.max_bytes).read_to_string(&mut text))
                .map_err(|e| e.to_string())?;
            Ok(text)
        };
        match (self.show.kind, at) {
            (_, Source::Refused) => Body::Broken(REFUSED.into()),
            (Kind::Image, Source::Path | Source::Url) => Body::Picture,
            (Kind::Pdf, Source::Path | Source::Url) => Body::Pdf(web::Pdf::Showing),
            (Kind::Film | Kind::Audio, Source::Path | Source::Url) => {
                Body::Media(media::Media::new(&self.show))
            }
            (Kind::Web, Source::Path | Source::Url) => Body::Web(web::Web::Unmade),
            (Kind::Files | Kind::Table | Kind::Plot | Kind::Page | Kind::Diff, Source::Url) => {
                Body::Broken("Only files on this computer show here for now".into())
            }
            (Kind::Files, Source::Path) => table::files(Path::new(src), &self.show, ui.max_rows),
            (Kind::Table | Kind::Plot, Source::Path) => match read() {
                Ok(text) => {
                    let mut t = Table::parse(&text);
                    if let Some(by) = self.show.flag("sort") {
                        t.sort(by)
                    }
                    Body::Table(t)
                }
                Err(e) => Body::Broken(e),
            },
            (Kind::Page | Kind::Diff, Source::Path) => match read() {
                Ok(text) => {
                    Body::Lines(text.lines().take(ui.max_rows).map(str::to_owned).collect())
                }
                Err(e) => Body::Broken(e),
            },
        }
    }

    /// Moves its life on: `Body::next` decides, this does. `fetch` is the Rex link and the pane, at a draw.
    fn live(
        &mut self,
        life: Life,
        ui: &InlayUi,
        fetch: Option<(&Remote, &WeakEntity<TermPane>)>,
        cx: &mut App,
    ) {
        let Some(next) = self.body.next(life) else {
            return;
        };
        self.body = match next {
            Next::Ask => Body::Asking,
            Next::KeepOut(rule) => Body::KeptOut(rule),
            Next::Allow => Body::Allowed,
            Next::Break(why) => Body::Broken(why),
            Next::Remove => {
                self.hand = Hand::Idle;
                Body::Removed
            }
            Next::Arrive(path) => {
                self.show.src = path.display().to_string();
                self.load(ui)
            }
            Next::Open => match fetch {
                // A file that isn't on this computer comes over from the Rex host, once, into the cache.
                Some((remote, pane))
                    if source(&self.show.src) == Source::Path
                        && !Path::new(&self.show.src).exists() =>
                {
                    let (remote, src, pane, id) =
                        (remote.clone(), self.show.src.clone(), pane.clone(), self.id);
                    // A fetched file is kept in the cache, so the cache's size is the most one may be (`maxBytes` is
                    // for text read into a page or table, and far too small for a picture or a film).
                    let limit = ui.cache_bytes;
                    Body::Fetching(cx.spawn(async move |cx| {
                        let got = match remote.download(&src, limit).await {
                            Err(e) => Err(format!("{e:?}")),
                            Ok(bytes) => {
                                let ending = Path::new(&src)
                                    .extension()
                                    .map_or(String::new(), |e| e.to_string_lossy().into_owned());
                                cx.background_executor()
                                    .spawn(async move { keep(&bytes, &ending, limit) })
                                    .await
                                    .map_err(|e| e.to_string())
                            }
                        };
                        let _ = pane.update(cx, |p, cx| p.inlay(id, Do::Fetched(got), cx));
                    }))
                }
                Some(_) | None => self.load(ui),
            },
        };
    }

    /// Moves the hand on: `Hand::next` decides, this does.
    fn hold(&mut self, grip: Grip) {
        let (hand, sizes) = self.hand.next(grip, (self.show.cols, self.show.rows));
        self.hand = hand;
        match sizes {
            Sizes::Same => {}
            Sizes::Set(cols, rows) => (self.show.cols, self.show.rows) = (cols, rows),
            Sizes::Write => {
                self.show.argv = self.show.rewrite("cols", Some(&self.show.cols.to_string()));
                // A picture or film keeps its shape from its width alone, unless the command named its height.
                if self.show.flag("rows").is_some()
                    || !matches!(self.show.kind, Kind::Image | Kind::Film)
                {
                    self.show.argv = self.show.rewrite("rows", Some(&self.show.rows.to_string()));
                }
            }
        }
    }

    /// Whether it may hold a live picture now: films off screen stop unless they follow.
    pub fn visible(&self, top: u32, rows: u32) -> bool {
        self.row.saturating_add(u32::from(self.show.rows)) > top
            && self.row < top.saturating_add(rows)
    }

    pub fn playing(&self) -> bool {
        matches!(&self.body, Body::Media(m) if m.playing())
    }

    /// It went off screen: a film stops where it is (unless it follows), and a drag or menu ends.
    pub fn rest(&mut self, cx: &mut App) {
        if let Body::Media(m) = &mut self.body {
            m.rest(cx)
        }
        self.hold(Grip::Rest);
    }

    /// Takes in what the person (or a film) did; says what the pane should type.
    pub fn act(&mut self, what: Do, look: &Look, cell: (Pixels, Pixels), cx: &mut App) -> Effect {
        let ui = &look.ui.inlay;
        let line = quote(&self.show.argv);
        match what {
            Do::Load => self.live(Life::Click, ui, None, cx),
            Do::Fetched(got) => self.live(Life::Fetched(got), ui, None, cx),
            Do::Return => return Effect::Reveal(self.row),
            Do::Went(url) => {
                if let Body::Web(page) = &mut self.body {
                    match page {
                        // Where its first load ends is the page's doing (a redirect, a slash), not the person's.
                        web::Web::Opening(s) => *page = web::Web::Open(s.clone()),
                        web::Web::Open(_) if followed(&self.show.src, &url) => {
                            self.show.argv = seesaw_config::see::with_source(&self.show.argv, &url);
                            self.show.src = url;
                        }
                        web::Web::Open(_) | web::Web::Unmade | web::Web::Failed(_) => {}
                    }
                }
            }
            Do::Close => self.hold(Grip::Close),
            Do::Menu(at) => self.hold(Grip::Menu(at)),
            Do::SizeFrom(at) => self.hold(Grip::From(at)),
            Do::Size(at) => self.hold(Grip::To(at, cell)),
            Do::SizeDone => self.hold(Grip::Done),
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
            Do::Page(by) => {
                let page = self.show.page().saturating_add_signed(by).max(1);
                self.show.argv = self.show.rewrite("page", Some(&page.to_string()));
                // Turning a page is the retry: a document that failed to load tries again.
                if let Body::Pdf(p) = &mut self.body {
                    *p = web::Pdf::Showing;
                }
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
                    | Body::Broken(_)
                    | Body::Removed
                    | Body::Picture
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
                self.hold(Grip::Close);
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
                let format = FORMATS.iter().find(|(e, _)| *e == ext).map(|(_, f)| *f);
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
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
                let home = seesaw_config::store::home_dir().unwrap_or_default();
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

/// Keeps `bytes` in the cache folder (`inlay` in `store::cache_dir`) under their content hash and `ending`, first
/// dropping the oldest files there until the folder stays under `limit` bytes. Gives the path. A file bigger than
/// the whole cache is refused before anything is dropped, so it can't empty the cache other things show from.
fn keep(bytes: &[u8], ending: &str, limit: u64) -> std::io::Result<PathBuf> {
    use std::hash::{Hash as _, Hasher as _};
    let size = bytes.len() as u64;
    if size > limit {
        return Err(std::io::Error::other("bigger than the whole cache"));
    }
    let dir = seesaw_config::store::cache_dir()
        .ok_or_else(|| std::io::Error::other("no cache folder"))?
        .join("inlay");
    std::fs::create_dir_all(&dir)?;
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hash);
    let path = dir.join(format!("{:016x}.{ending}", hash.finish()));
    if path.exists() {
        return Ok(path);
    }
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = std::fs::read_dir(&dir)?
        .flatten()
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
        if std::fs::remove_file(&old).is_ok() {
            total = total.saturating_sub(len);
        }
    }
    // Published by rename: a concurrent fetch of the same bytes never sees a half-written file.
    let fresh = dir.join(format!(".{:016x}.tmp", hash.finish()));
    std::fs::write(&fresh, bytes)?;
    std::fs::rename(&fresh, &path)?;
    Ok(path)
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
    top: u32,
    (cw, ch): (Pixels, Pixels),
    corner: Option<(Pixels, Pixels)>,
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
    s.live(Life::Trust(rule, allow), ui, remote.map(|r| (r, pane)), cx);
    let (w, h) = (
        f32::from(cw) * f32::from(s.show.cols),
        f32::from(ch) * f32::from(s.show.rows),
    );
    let (x, y, w, h) = match corner {
        Some((pw, _)) => {
            let fw = f32::from(cw) * f32::from(ui.follow_cols);
            let fh = fw * h / w.max(1.);
            (f32::from(pw) - fw - ui.follow_gap, ui.follow_gap, fw, fh)
        }
        None => (
            f32::from(cw) * f32::from(s.col),
            (s.row as f32 - top as f32) * f32::from(ch),
            w,
            h,
        ),
    };
    let size = (px(w), px(h));
    // A placeholder's words, its icon and its click come from the state alone.
    let body = match &mut s.body {
        Body::Removed => return div().into_any_element(),
        Body::Asking => placeholder(s, look, &ui.load, Some((pane, Do::Load))),
        Body::Unread | Body::Allowed => placeholder(s, look, &ui.loading, None),
        Body::Fetching(_) => placeholder(s, look, &ui.fetching, None),
        Body::KeptOut(rule) => {
            let why = format!("Trust rules keep {rule} out");
            placeholder(s, look, &why, None)
        }
        Body::Broken(why) => {
            let why = why.clone();
            placeholder(s, look, &why, None)
        }
        Body::Picture => picture::draw(&s.show, look),
        Body::Media(m) => media::draw(m, &s.show, id, size, look, pane, window, cx),
        Body::Web(page) => web::draw(page, &s.show, id, look, pane, window, cx),
        Body::Pdf(page) => web::pdf(page, &s.show, id, look, pane),
        Body::Table(t) => table::draw(t, &s.show, id, size, look, pane),
        Body::Lines(lines) => page::draw(lines, s.show.kind, look),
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
    div()
        .id(("inlay", id))
        .absolute()
        .left(px(x))
        .top(px(y))
        .w(px(w))
        .h(px(h))
        .rounded(px(ui.radius))
        .corner_shape(CornerShape::Continuous)
        .overflow_hidden()
        .bg(hsla(r.well))
        .occlude()
        .on_mouse_down(MouseButton::Right, open_menu)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(body)
        .when(corner.is_none(), |d| {
            d.child(grip("right")).child(grip("bottom"))
        })
        .children(menu)
        .children(sizing)
        .into_any_element()
}

/// The command line, rewritten, over the row it was typed on (the one above the thing), from where its first word
/// is in that row's `runs` to the row's end, on `ground`: the screen says what the command now is.
#[allow(clippy::too_many_arguments)]
pub fn retold(
    s: &Shown,
    runs: &[seesaw_vt::Run],
    top: u32,
    (cw, ch): (Pixels, Pixels),
    font_size: Pixels,
    ground: parallax::gpui::Hsla,
    look: &Look,
) -> Option<AnyElement> {
    let first = s.first.first()?;
    if s.show.argv == s.first || s.row == 0 || s.row - 1 < top {
        return None;
    }
    let mut text: Vec<char> = Vec::new();
    for run in runs {
        text.resize(usize::from(run.col), ' ');
        text.extend(run.text.chars());
    }
    let line: String = text.iter().collect();
    let col = line
        .find(first.as_str())
        .map(|b| line[..b].chars().count())?;
    Some(
        div()
            .absolute()
            .left(cw * col as f32)
            .right_0()
            .top(ch * (s.row - 1 - top) as f32)
            .h(ch)
            .flex()
            .items_center()
            .bg(ground)
            .font(look.mono(false, false))
            .text_size(font_size)
            .text_color(hsla(look.roles.ink))
            .whitespace_nowrap()
            .child(SharedString::from(quote(&s.show.argv)))
            .into_any_element(),
    )
}

/// The words a shown thing wears when it isn't showing: the source, and why. `click` is the one it takes, if its
/// state takes one; it wears the eye then, the shield otherwise.
fn placeholder(
    s: &Shown,
    look: &Look,
    why: &str,
    click: Option<(&WeakEntity<TermPane>, Do)>,
) -> AnyElement {
    let r = &look.roles;
    let name = match source(&s.show.src) {
        Source::Url | Source::Refused => s.show.src.clone(),
        Source::Path => Path::new(&s.show.src)
            .file_name()
            .map_or(s.show.src.clone(), |n| n.to_string_lossy().into_owned()),
    };
    let glyph = match click {
        Some(_) => "eye",
        None => "shield",
    };
    div()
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
                .child(name),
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

    /// Every body state, made fresh for each row (a body holds tasks and views, so it can't be copied).
    fn body(name: &str) -> Body {
        match name {
            "unread" => Body::Unread,
            "asking" => Body::Asking,
            "kept out" => Body::KeptOut("local_files"),
            "allowed" => Body::Allowed,
            "fetching" => Body::Fetching(Task::ready(())),
            "broken" => Body::Broken("gone".into()),
            "removed" => Body::Removed,
            "picture" => Body::Picture,
            "media" => Body::Media(media::Media::Unmade(0.)),
            "web" => Body::Web(web::Web::Unmade),
            "pdf" => Body::Pdf(web::Pdf::Showing),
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
        let came = || Life::Fetched(Ok(PathBuf::from("/c/a.png")));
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
            (
                "fetching",
                came(),
                Some(Next::Arrive(PathBuf::from("/c/a.png"))),
            ),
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
        ];
        for (src, want) in sources {
            assert_eq!(source(src), *want, "{src}");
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
        ];
        for (name, src, url, want) in links {
            assert_eq!(followed(src, url), *want, "{name}");
        }
    }
}
