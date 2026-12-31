//! The icon in the theme's colours on Windows: every window wears it, and with it its button in the taskbar. scute.exe
//! keeps the brand's own (packaging/windows/scute.rc), which a window goes back to when it wears none.

use image::{ExtendedColorType, ImageEncoder as _, codecs::png::PngEncoder};
use parallax::gpui::{App, DevicePixels, SvgSize, Window, size};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconFromResourceEx, DestroyIcon, GetSystemMetrics, HICON, ICON_BIG, ICON_SMALL,
    LR_DEFAULTCOLOR, SM_CXICON, SM_CXSMICON, SYSTEM_METRICS_INDEX, SendMessageW, WM_SETICON,
};

/// The sizes Windows asks a window for, and how wide each is on this screen.
const SIZES: [(u32, SYSTEM_METRICS_INDEX); 2] = [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)];

/// The version of the icon format, as Windows documents it for `CreateIconFromResourceEx`.
const FORMAT: u32 = 0x0003_0000;

/// The icons all windows share, in the order of `SIZES`. Windows only borrows them: they go when nothing wears them.
pub struct Icons([HICON; 2]);

impl Icons {
    pub fn drawn(svg: &str, cx: &App) -> Option<Icons> {
        let renderer = cx.svg_renderer();
        let drawing = renderer.parse_svg(svg.as_bytes()).ok()?;
        let icon = |(_, metric): (u32, SYSTEM_METRICS_INDEX)| {
            // SAFETY: asks the system for a number.
            let side = unsafe { GetSystemMetrics(metric) };
            let square = SvgSize::ExactSize(size(DevicePixels(side), DevicePixels(side)));
            let picture = renderer.render_parsed(&drawing, square).ok()?;
            let mut pixels = picture.as_bytes(0)?.to_vec();
            // GPUI keeps blue first.
            pixels
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .for_each(|p| p.swap(0, 2));
            let (mut png, side) = (Vec::new(), side.unsigned_abs());
            PngEncoder::new(&mut png)
                .write_image(&pixels, side, side, ExtendedColorType::Rgba8)
                .ok()?;
            // SAFETY: `png` is a whole picture, which Windows copies.
            unsafe { CreateIconFromResourceEx(&png, true, FORMAT, 0, 0, LR_DEFAULTCOLOR) }.ok()
        };
        let [big, small] = SIZES.map(icon);
        Some(Icons([big?, small?]))
    }
}

impl Drop for Icons {
    fn drop(&mut self) {
        for icon in self.0 {
            // SAFETY: made by `drawn`, and no window wears it any more.
            let _ = unsafe { DestroyIcon(icon) };
        }
    }
}

/// Puts `icons` on a window; none for the program's own.
pub fn put(icons: Option<&Icons>, window: &Window) {
    let Ok(RawWindowHandle::Win32(handle)) =
        HasWindowHandle::window_handle(window).map(|h| h.as_raw())
    else {
        return;
    };
    let hwnd = HWND(handle.hwnd.get() as _);
    for (i, (which, _)) in SIZES.into_iter().enumerate() {
        let icon = icons.map_or(0, |icons| icons.0[i].0 as isize);
        // SAFETY: `window` is open, and its icons outlive what it wears (`Worn`).
        unsafe {
            SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(which as usize)),
                Some(LPARAM(icon)),
            )
        };
    }
}
