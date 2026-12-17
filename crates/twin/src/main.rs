//! `seesaw-twin out.png [width height scale seconds]`: the real window, drawn offscreen by the wgpu renderer
//! (shaders and glass included, unlike the software compositor of `cargo parallax shot`), after `seconds` of life.

use parallax::gpui::{AppContext as _, HeadlessAppContext, px, size};
use parallax::widgets::Root;
use seesaw::shell::{Seesaw, fonts};
use seesaw_config::Design;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn main() -> anyhow::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize, d: f32| args.get(i).and_then(|a| a.parse().ok()).unwrap_or(d);
    let out = args.first().cloned().unwrap_or_else(|| "twin.png".into());
    let (w, h, scale, secs) = (arg(1, 1180.), arg(2, 760.), arg(3, 1.25), arg(4, 1.5));

    let text = Arc::new(gpui_wgpu::CosmicTextSystem::new("Geist Plus"));
    let mut cx = HeadlessAppContext::with_platform(
        text,
        Arc::new(()),
        gpui_platform::current_headless_renderer,
    );
    let design = Design::defaults()?;
    cx.update(fonts);
    let window = cx.open_window(size(px(w), px(h)), move |window, cx| {
        let app = cx.new(|cx| Seesaw::new(design, window, cx));
        cx.new(|cx| Root::new(app, window, cx))
    })?;
    cx.simulate_window_scale_factor_change(window.into(), scale);
    let began = Instant::now();
    while began.elapsed().as_secs_f32() < secs {
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))?;
        std::thread::sleep(Duration::from_millis(16));
    }
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))?;
    cx.capture_screenshot(window.into())?.save(&out)?;
    println!("{out}");
    Ok(())
}
