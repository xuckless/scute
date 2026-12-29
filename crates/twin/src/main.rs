//! `scute-twin out.png [width height scale seconds]`: the real window, drawn offscreen by the wgpu renderer, after
//! `seconds` of life, then each step that follows: a left click at `x,y` (logical px), a chord `key:ctrl-shift-e`,
//! `type:words` typed (`;` is Enter), `wait:n` (n x 20 frames), `inspect` (Parallax's layout inspector).
//! `scute-twin roles`: every theme's colour roles as JSON, for design mockups (design/).
//! `SCUTE_MARKS=<theme>`: instead of the window, every program's tile and menu sign on that theme (a contact sheet).

use parallax::gpui::{
    AppContext as _, Context, IntoElement, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, PlatformInput, Render, Styled, TestAppContext, Window, div, point,
    px, size,
};
use parallax::widgets::Root;
use scute::look::{Look, hsla};
use scute::programs::{glyph, sign, tile};
use scute::shell::{Scute, fonts};
use scute_config::Design;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Most `wait:n` steps one run takes (n x 20 frames each): a typo like `wait:99999999` is refused, not hung on.
const MAX_WAIT: u32 = 1000;

const FRAME: Duration = Duration::from_millis(16);

fn main() -> anyhow::Result<()> {
    // The twin draws a local shell, never the owner's Rex sessions: attaching would take their terminal over at the
    // twin's size. An empty socket path doesn't exist, so the session falls back to local.
    // SAFETY: first thing in main, before any other thread exists.
    unsafe { std::env::set_var("REX_SERVER", "") };
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    // A number that isn't one (or isn't sane) is a usage error, never a silent default: the twin
    // exists to judge by screenshot, and a mistyped step must not pass as a good picture.
    let number = |s: &str| -> anyhow::Result<f32> {
        let v: f32 = s
            .parse()
            .map_err(|_| anyhow::anyhow!("{s} is not a number"))?;
        anyhow::ensure!((0. ..=100_000.).contains(&v), "{s} is out of range");
        Ok(v)
    };
    let arg = |i: usize, d: f32| -> anyhow::Result<f32> {
        match args.get(i) {
            None => Ok(d),
            Some(s) => {
                let v = number(s)?;
                anyhow::ensure!(v > 0., "{s} is out of range");
                Ok(v)
            }
        }
    };
    let out = args.first().cloned().unwrap_or_else(|| "twin.png".into());
    if out == "roles" {
        let design = Design::defaults()?;
        let all: serde_json::Map<String, serde_json::Value> = design
            .themes
            .iter()
            .map(|t| {
                Ok((
                    t.name.clone(),
                    serde_json::to_value(t.roles(&design.ui.derive))?,
                ))
            })
            .collect::<Result<_, serde_json::Error>>()?;
        println!("{}", serde_json::Value::Object(all));
        return Ok(());
    }
    let (w, h, scale, secs) = (arg(1, 1180.)?, arg(2, 760.)?, arg(3, 1.25)?, arg(4, 1.5)?);

    let text = Arc::new(gpui_wgpu::CosmicTextSystem::new("Geist Plus"));
    let mut cx = TestAppContext::builder()
        .with_text_system(text)
        .with_renderer_factory(gpui_platform::current_headless_renderer)
        .build();
    cx.update(fonts);
    cx.update(|cx| scute::live::install(None, cx))?;
    let sheet = std::env::var("SCUTE_MARKS").ok();
    let window = cx.open_headless_window(size(px(w), px(h)), move |window, cx| {
        let app = cx.new(|cx| Scute::new(window, cx));
        match sheet {
            Some(theme) => {
                let mut design = Design::defaults().unwrap_or_else(|e| panic!("{e}"));
                design.ui.theme = theme;
                let look = Look::new(&design, scute::look::Screen::of(window, cx));
                look.apply(cx);
                let sheet = cx.new(|_| Sheet(look));
                cx.new(|cx| Root::new(sheet, window, cx))
            }
            None => cx.new(|cx| Root::new(app, window, cx)),
        }
    })?;
    cx.platform()
        .window(window.into())
        .ok_or_else(|| anyhow::anyhow!("no window"))?
        .simulate_scale_factor_change(scale);
    // A headless app's clock and display are its own: each frame moves both by hand.
    let frame = |cx: &mut TestAppContext| -> anyhow::Result<()> {
        cx.run_until_parked_with_frame();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))?;
        cx.advance_clock(FRAME);
        std::thread::sleep(FRAME);
        Ok(())
    };
    let began = Instant::now();
    while began.elapsed().as_secs_f32() < secs {
        frame(&mut cx)?;
    }
    let frames = |cx: &mut TestAppContext| -> anyhow::Result<()> {
        for _ in 0..20 {
            frame(cx)?;
        }
        Ok(())
    };
    for at in args.iter().skip(5) {
        // `inspect` opens Parallax's layout inspector (it picks what the next click's pointer is over).
        #[cfg(debug_assertions)]
        if at == "inspect" {
            cx.update_window(window.into(), |_, window, cx| {
                parallax::widgets::inspector::toggle(window, cx)
            })?;
            frames(&mut cx)?;
            continue;
        }
        // `key:ctrl-shift-e` presses a chord (GPUI's keystroke syntax) instead of clicking.
        if let Some(spec) = at.strip_prefix("key:") {
            let keystroke = parallax::gpui::Keystroke::parse(spec.to_owned().leak())
                .map_err(|e| anyhow::anyhow!("{spec}: {e:?}"))?;
            let down = PlatformInput::KeyDown(parallax::gpui::KeyDownEvent {
                keystroke,
                is_held: false,
                prefer_character_input: false,
            });
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_event(down, cx)
            })?;
            frames(&mut cx)?;
            continue;
        }
        // `type:words` types them into the focused pane, `;` as Enter.
        if let Some(words) = at.strip_prefix("type:") {
            for c in words.chars() {
                let key = match c {
                    ';' => "enter".to_owned(),
                    ' ' => "space".to_owned(),
                    c => c.to_string(),
                };
                let keystroke = Keystroke {
                    key,
                    key_char: (c != ';').then(|| c.to_string()),
                    ..Default::default()
                };
                cx.update_window(window.into(), |_, window, cx| {
                    window.dispatch_keystroke(keystroke, cx)
                })?;
            }
            frames(&mut cx)?;
            continue;
        }
        if let Some(wait) = at.strip_prefix("wait:") {
            let n: u32 = wait
                .parse()
                .map_err(|_| anyhow::anyhow!("{at}: wait count is not a number"))?;
            anyhow::ensure!(n <= MAX_WAIT, "{at}: wait count is at most {MAX_WAIT}");
            for _ in 0..n {
                frames(&mut cx)?;
            }
            continue;
        }
        let Some((x, y)) = at.split_once(',') else {
            anyhow::bail!("{at}: unknown step (steps are x,y | key:… | type:… | wait:n | inspect)");
        };
        let position = point(px(number(x)?), px(number(y)?));
        let input = [
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                ..Default::default()
            }),
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position,
                click_count: 1,
                ..Default::default()
            }),
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position,
                click_count: 1,
                ..Default::default()
            }),
        ];
        for event in input {
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_event(event, cx)
            })?;
            frames(&mut cx)?;
        }
    }
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))?;
    // Straight-alpha BGRA, as GPUI's renderers read back; PNG wants RGBA.
    let shot = cx.capture_screenshot(window.into())?;
    let size = shot.size();
    let mut pixels = shot.into_bytes();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    image::RgbaImage::from_raw(size.width.0 as u32, size.height.0 as u32, pixels)
        .ok_or_else(|| anyhow::anyhow!("the screenshot's size and pixels disagree"))?
        .save(&out)?;
    println!("{out}");
    Ok(())
}

/// Every program's tab tile and, beside it, its one-colour sign as menus and headers show it.
struct Sheet(Look);

impl Render for Sheet {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let look = &self.0;
        let programs = &look.ui.programs;
        let all = scute_config::marks()
            .iter()
            .chain(&programs.known)
            .chain([&programs.shell]);
        div()
            .size_full()
            .bg(hsla(look.roles.ground))
            .p(px(12.))
            .flex()
            .flex_wrap()
            .gap(px(10.))
            .children(all.enumerate().map(|(i, p)| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(tile(look, &p.name, None, None, ("ping", i)))
                    .child(sign(look, &glyph(programs, &p.name), hsla(look.roles.ink2)))
            }))
    }
}
