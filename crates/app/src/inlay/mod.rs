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
    ParentElement, Pixels, Point, SharedString, StatefulInteractiveElement, Styled, WeakEntity,
    Window, anchored, deferred, div, point, px,
};
use parallax::icons::icon;
use seesaw_config::see::{Kind, Show, Table, quote};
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

/// What a shown thing holds once read.
pub enum Body {
    /// Waiting for its click (or for its first draw, which reads the trust rules).
    Waiting,
    /// Coming over from the Rex host it is on.
    Fetching,
    Picture,
    Media(media::Media),
    Web(web::Web),
    Pdf(web::Web),
    Table(Table),
    Lines(Vec<String>),
    /// It can't show, and why, in a few plain words.
    Broken(String),
}

/// The pointer's business with a shown thing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hand {
    Idle,
    /// Its right-click menu is open here.
    Menu(Point<Pixels>),
    /// Its corner is being dragged: from where, at what size.
    Sizing(Point<Pixels>, u16, u16),
}

/// What the person did to a shown thing.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    Load,
    Sort(usize),
    Play,
    Seek(f64),
    Sound,
    Page(i32),
    Size(Point<Pixels>),
    SizeDone,
    Menu(Point<Pixels>),
    Pick(Pick),
    Close,
    /// From a film: where it is, how long it is.
    Time(f64, f64),
    Fail(String),
    /// The corner film was clicked: back to where it is in the scrollback.
    Return,
    /// A page went to another address (a link was followed).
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

impl Shown {
    pub fn new(
        id: u64,
        (row, col): (u32, u16),
        anchor: Option<seesaw_vt::Anchor>,
        show: Show,
        host: String,
    ) -> Shown {
        Shown {
            id,
            row,
            col,
            first: show.argv.clone(),
            show,
            host,
            body: Body::Waiting,
            hand: Hand::Idle,
            anchor,
        }
    }

    fn remote(&self) -> bool {
        self.show.src.contains("://")
    }

    /// The host its trust rules are kept under: a page's own, else the one the command ran on.
    fn trust_host(&self) -> String {
        let after = self.show.src.split_once("://").map(|(_, r)| r);
        after
            .and_then(|r| r.split(['/', ':', '?']).next())
            .map_or_else(|| self.host.clone(), str::to_owned)
    }

    /// The trust rule this kind of thing is held by: (its `trust.json` name, what it allows).
    fn rule(&self, rules: &TrustRules) -> (&'static str, Allow) {
        match (self.show.kind, self.remote()) {
            (Kind::Web, _) => ("web_pages", rules.web_pages),
            (Kind::Film | Kind::Audio, _) => ("video", rules.video),
            (_, true) => ("remote_images", rules.remote_images),
            (_, false) => ("local_files", rules.local_files),
        }
    }

    /// Reads what it shows. Native views (films, pages) are made at their first draw, which has the window.
    fn load(&mut self, ui: &InlayUi) {
        let local = !self.remote();
        let read = |src: &str| -> Result<String, String> {
            use std::io::Read as _;
            let mut text = String::new();
            std::fs::File::open(src)
                .and_then(|f| f.take(ui.max_bytes).read_to_string(&mut text))
                .map_err(|e| e.to_string())?;
            Ok(text)
        };
        self.body = match (self.show.kind, local) {
            (Kind::Image, _) => Body::Picture,
            (Kind::Pdf, _) => Body::Pdf(web::Web::default()),
            (Kind::Film | Kind::Audio, _) => Body::Media(media::Media::new(&self.show)),
            (Kind::Web, _) => Body::Web(web::Web::default()),
            (_, false) => Body::Broken("Only files on this computer show here for now".into()),
            (Kind::Files, true) => table::files(Path::new(&self.show.src), &self.show),
            (Kind::Table | Kind::Plot, true) => match read(&self.show.src) {
                Ok(text) => {
                    let mut t = Table::parse(&text);
                    if let Some(by) = self.show.flag("sort") {
                        t.sort(by)
                    }
                    Body::Table(t)
                }
                Err(e) => Body::Broken(e),
            },
            (Kind::Page | Kind::Diff, true) => match read(&self.show.src) {
                Ok(text) => {
                    Body::Lines(text.lines().take(ui.max_rows).map(str::to_owned).collect())
                }
                Err(e) => Body::Broken(e),
            },
        };
    }

    /// Whether it may hold a live picture now: films off screen stop unless they follow.
    pub fn visible(&self, top: u32, rows: u32) -> bool {
        self.row + u32::from(self.show.rows) > top && self.row < top + rows
    }

    pub fn playing(&self) -> bool {
        matches!(&self.body, Body::Media(m) if m.playing)
    }

    /// Stops a film that went off screen and doesn't follow.
    pub fn rest(&mut self, cx: &mut App) {
        if let Body::Media(m) = &mut self.body {
            m.rest(cx)
        }
    }

    /// Takes in what the person (or a film) did; says what the pane should type.
    pub fn act(
        &mut self,
        what: Do,
        look: &Look,
        (cw, ch): (Pixels, Pixels),
        cx: &mut App,
    ) -> Effect {
        let line = quote(&self.show.argv);
        let rewrite = |s: &mut Shown, flag: &str, value: Option<String>| {
            s.show.argv = s.show.rewrite(flag, value.as_deref());
        };
        match what {
            Do::Load => self.load(&look.ui.inlay),
            Do::Return => return Effect::Reveal(self.row),
            Do::Fetched(Ok(path)) => {
                self.show.src = path.display().to_string();
                self.body = Body::Waiting;
            }
            Do::Fetched(Err(why)) => self.body = Body::Broken(why),
            Do::Went(url) => {
                let here = format!("file://{}", self.show.src);
                if url != self.show.src && url != here {
                    self.show.argv = seesaw_config::see::with_source(&self.show.argv, &url);
                    self.show.src = url;
                }
            }
            Do::Close => self.hand = Hand::Idle,
            Do::Menu(at) => self.hand = Hand::Menu(at),
            Do::Size(at) => {
                if let Hand::Sizing(from, cols, rows) = self.hand {
                    let dc = ((at.x - from.x) / cw).round() as i32;
                    let dr = ((at.y - from.y) / ch).round() as i32;
                    self.show.cols = (i32::from(cols) + dc).clamp(1, 1000) as u16;
                    self.show.rows = (i32::from(rows) + dr).clamp(1, 1000) as u16;
                } else {
                    self.hand = Hand::Sizing(at, self.show.cols, self.show.rows);
                }
            }
            Do::SizeDone => {
                self.hand = Hand::Idle;
                rewrite(self, "cols", Some(self.show.cols.to_string()));
                if self.show.flag("rows").is_some()
                    || !matches!(self.show.kind, Kind::Image | Kind::Film)
                {
                    rewrite(self, "rows", Some(self.show.rows.to_string()));
                }
            }
            Do::Sort(i) => {
                if let Body::Table(t) = &mut self.body {
                    let name = t.head.get(i).cloned().unwrap_or_default();
                    let by = match self.show.flag("sort") == Some(name.as_str()) {
                        true => format!("-{name}"),
                        false => name,
                    };
                    t.sort(&by);
                    rewrite(self, "sort", Some(by));
                }
            }
            Do::Page(by) => {
                let page = self
                    .show
                    .flag("page")
                    .and_then(|p| p.parse::<i32>().ok())
                    .unwrap_or(1);
                rewrite(self, "page", Some((page + by).max(1).to_string()));
            }
            Do::Fail(why) if !matches!(self.body, Body::Media(_)) => {
                if let Body::Web(page) | Body::Pdf(page) = &mut self.body {
                    let kind = self.show.kind.name();
                    page.failed = Some(match why.to_lowercase().contains("pdfium") {
                        true => look.ui.inlay.missing.get(kind).cloned().unwrap_or(why),
                        false => why,
                    });
                }
            }
            Do::Play | Do::Seek(_) | Do::Sound | Do::Time(..) | Do::Fail(_) => {
                if let Body::Media(m) = &mut self.body
                    && let Some(at) = m.act(&what, &look.ui.inlay, cx)
                {
                    rewrite(self, "at", Some(at));
                }
            }
            Do::Pick(pick) => {
                self.hand = Hand::Idle;
                return self.pick(pick, line, cx);
            }
        }
        Effect::None
    }

    fn pick(&mut self, pick: Pick, line: String, cx: &mut App) -> Effect {
        let path = PathBuf::from(&self.show.src);
        match pick {
            Pick::CopyCommand => cx.write_to_clipboard(ClipboardItem::new_string(line)),
            Pick::RunAgain => return Effect::Run(line),
            Pick::PutAtPrompt => return Effect::Type(line),
            Pick::OpenWithSystem if self.remote() => cx.open_url(&self.show.src),
            Pick::OpenWithSystem => cx.open_with_system(&path),
            Pick::CopyPicture => {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or_default()
                    .to_lowercase();
                let format = FORMATS.iter().find(|(e, _)| *e == ext).map(|(_, f)| *f);
                match (format, std::fs::read(&path)) {
                    (Some(f), Ok(bytes)) => cx
                        .write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(f, bytes))),
                    _ => log::warn!("inlay: can't copy {} as a picture", self.show.src),
                }
            }
            Pick::SaveCopy => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
                let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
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
            Pick::Remove => self.body = Body::Broken(String::new()),
        }
        Effect::None
    }
}

/// Keeps `bytes` in the cache folder (`$XDG_CACHE_HOME/seesaw/inlay`) under their content hash and `ending`, first
/// dropping the oldest files there until the folder stays under `limit` bytes. Gives the path.
fn keep(bytes: &[u8], ending: &str, limit: u64) -> std::io::Result<PathBuf> {
    use std::hash::{Hash as _, Hasher as _};
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .ok_or_else(|| std::io::Error::other("no cache folder"))?;
    let dir = base.join("seesaw/inlay");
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
    let mut total: u64 = files.iter().map(|f| f.1).sum::<u64>() + bytes.len() as u64;
    for (_, len, old) in files {
        if total <= limit {
            break;
        }
        if std::fs::remove_file(&old).is_ok() {
            total -= len;
        }
    }
    std::fs::write(&path, bytes)?;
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
    // A file that isn't on this computer comes over from the Rex host, once, into the cache.
    if let (Body::Waiting, Some(remote), false) = (&s.body, remote, s.remote())
        && !Path::new(&s.show.src).exists()
    {
        s.body = Body::Fetching;
        let (remote, src, limit, pane) = (
            remote.clone(),
            s.show.src.clone(),
            ui.cache_bytes,
            pane.clone(),
        );
        cx.spawn(async move |cx| {
            let got = remote
                .download(&src)
                .await
                .map_err(|e| format!("{e:?}"))
                .and_then(|bytes| {
                    let ending = Path::new(&src)
                        .extension()
                        .map_or(String::new(), |e| e.to_string_lossy().into_owned());
                    keep(&bytes, &ending, limit).map_err(|e| e.to_string())
                });
            let _ = pane.update(cx, |p, cx| p.inlay(id, Do::Fetched(got), cx));
        })
        .detach();
    }
    if matches!(s.body, Body::Waiting) {
        let (rule, allow) = s.rule(&live::design(cx).trust.rules_for(&s.trust_host()));
        match allow {
            Allow::Show => s.load(ui),
            Allow::Never => s.body = Body::Broken(format!("Trust rules keep {rule} out")),
            Allow::Click => {}
        }
    }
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
    let body = match &mut s.body {
        Body::Waiting => placeholder(s, look, pane, &ui.load, true),
        Body::Fetching => placeholder(s, look, pane, &ui.fetching, false),
        Body::Broken(why) if why.is_empty() => return div().into_any_element(),
        Body::Broken(why) => {
            let why = why.clone();
            placeholder(s, look, pane, &why, false)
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
        _ => None,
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
                let _ = pane.update(cx, |p, cx| p.inlay(id, Do::Size(ev.position), cx));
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

/// The words a shown thing wears when it isn't showing: the source, and why. A click loads it when `click`.
fn placeholder(
    s: &Shown,
    look: &Look,
    pane: &WeakEntity<TermPane>,
    why: &str,
    click: bool,
) -> AnyElement {
    let r = &look.roles;
    let name = Path::new(&s.show.src)
        .file_name()
        .map_or(s.show.src.clone(), |n| n.to_string_lossy().into_owned());
    let name = match s.remote() {
        true => s.show.src.clone(),
        false => name,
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
        .when(click, |d| {
            d.cursor_pointer()
                .hover(|d| d.bg(hsla(r.ink).opacity(look.ui.inlay.hover)))
                .on_click(tell(pane, s.id, Do::Load))
        })
        .child(icon(if click { "eye" } else { "shield" }).color(hsla(r.ink3)))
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
                    let _ = moved.update(cx, |p, cx| p.inlay(id, Do::Size(ev.position), cx));
                })
                .on_mouse_up(MouseButton::Left, move |_: &MouseUpEvent, _, cx| {
                    let _ = up.update(cx, |p, cx| p.inlay(id, Do::SizeDone, cx));
                }),
        ),
    )
    .with_priority(1)
    .into_any_element()
}
