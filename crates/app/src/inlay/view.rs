//! A shown thing drawn: its picture, film, page or table, its menu, and the rewritten command above it.

use super::*;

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
        .child(icon(glyph).morphs(id).color(hsla(r.ink)))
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
        Body::Picture(view) => picture::draw(&s.show, id, *view, look, window, cx)
            .unwrap_or_else(|why| placeholder(s, corners, look, why, None)),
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
pub(super) fn placeholder(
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
pub(super) fn menu(
    s: &Shown,
    at: Point<Pixels>,
    look: &Look,
    pane: &WeakEntity<TermPane>,
) -> AnyElement {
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
pub(super) fn resizing(pane: &WeakEntity<TermPane>, id: u64) -> AnyElement {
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
