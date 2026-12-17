//! `seesaw-twin out.png [width height scale seconds]`: the real window, drawn offscreen by the wgpu renderer, after
<<<<<<< HEAD
//! `seconds` of life, then a left click at each `x,y` that follows (logical px), `type:words` typed (`;` is Enter), `wait:n` n×20 frames. `seesaw-twin roles`: every theme's colour roles as JSON, for design mockups (design/).
=======
//! `seconds` of life, then a left click at each `x,y` that follows (logical px), or a chord pressed for each `key:ctrl-shift-e`. `seesaw-twin roles`: every theme's colour roles as JSON, for design mockups (design/).
>>>>>>> v1

use parallax::gpui::{
    AppContext as _, HeadlessAppContext, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PlatformInput, point, px, size,
};
use parallax::widgets::Root;
use seesaw::shell::{Seesaw, fonts};
use seesaw_config::Design;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn main() -> anyhow::Result<()> {
    // The twin draws a local shell, never the owner's Rex sessions: attaching would take their terminal over at the
    // twin's size. An empty socket path doesn't exist, so the session falls back to local.
    // SAFETY: first thing in main, before any other thread exists.
    unsafe { std::env::set_var("REX_SERVER", "") };
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize, d: f32| args.get(i).and_then(|a| a.parse().ok()).unwrap_or(d);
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
    let (w, h, scale, secs) = (arg(1, 1180.), arg(2, 760.), arg(3, 1.25), arg(4, 1.5));

    let text = Arc::new(gpui_wgpu::CosmicTextSystem::new("Geist Plus"));
    let mut cx = HeadlessAppContext::with_platform(
        text,
        Arc::new(()),
        gpui_platform::current_headless_renderer,
    );
    cx.update(fonts);
    cx.update(|cx| seesaw::live::install(None, cx))?;
    let window = cx.open_window(size(px(w), px(h)), move |window, cx| {
        let app = cx.new(|cx| Seesaw::new(window, cx));
        cx.new(|cx| Root::new(app, window, cx))
    })?;
    cx.simulate_window_scale_factor_change(window.into(), scale);
    let began = Instant::now();
    while began.elapsed().as_secs_f32() < secs {
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))?;
        std::thread::sleep(Duration::from_millis(16));
    }
    let frames = |cx: &mut HeadlessAppContext| -> anyhow::Result<()> {
        for _ in 0..20 {
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))?;
            std::thread::sleep(Duration::from_millis(16));
        }
        Ok(())
    };
    for at in args.iter().skip(5) {
<<<<<<< HEAD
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
            for _ in 0..wait.parse::<u32>().unwrap_or(1) {
                frames(&mut cx)?;
            }
=======
        // `inspect` opens Parallax's layout inspector (it picks what the next click's pointer is over).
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
>>>>>>> v1
            continue;
        }
        let Some((x, y)) = at.split_once(',') else {
            continue;
        };
        let position = point(px(x.parse()?), px(y.parse()?));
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
    cx.capture_screenshot(window.into())?.save(&out)?;
    println!("{out}");
    Ok(())
}
