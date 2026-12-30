//! What only macOS can tell: whether this app has Full Disk Access, where System Settings' window is, and an app's icon.

use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSRunningApplication, NSWorkspace};
use objc2_core_graphics::{CGWindowListCopyWindowInfo, CGWindowListOption, kCGNullWindowID};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};
use parallax::gpui::{Bounds, Image, ImageFormat, Pixels, point, px, size};
use std::io::ErrorKind;
use std::path::Path;

const SETTINGS: &str = "com.apple.systempreferences";

/// macOS answers no app that asks for it, but opens this file only for one that has it. It is opened and closed, never
/// read, and trying never shows a dialog.
const GUARDED: &str = "/Library/Application Support/com.apple.TCC/TCC.db";

pub fn full_disk() -> Option<bool> {
    match std::fs::File::open(GUARDED) {
        Ok(_) => Some(true),
        Err(e) if e.kind() == ErrorKind::PermissionDenied => Some(false),
        Err(_) => None,
    }
}

/// Where System Settings' window is on the screen, from its top left; `None` until it shows. A window's place needs no
/// permission, and every other app's is passed over by its process.
pub fn settings_window() -> Option<Bounds<Pixels>> {
    let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(
        SETTINGS,
    ));
    let pid = apps.firstObject()?.processIdentifier();
    let options =
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let list = CGWindowListCopyWindowInfo(options, kCGNullWindowID)?;
    // SAFETY: the list is an array of dictionaries with string keys, and CFArray is NSArray (toll-free bridged).
    let list: &NSArray<NSDictionary<NSString>> =
        unsafe { &*std::ptr::from_ref(&*list).cast::<NSArray<NSDictionary<NSString>>>() };
    let number = |d: &NSDictionary<NSString>, key: &str| {
        d.objectForKey(&NSString::from_str(key))?
            .downcast::<NSNumber>()
            .ok()
            .map(|n| n.as_f64())
    };
    let area = |b: &Bounds<Pixels>| f32::from(b.size.width) * f32::from(b.size.height);
    list.iter()
        .filter(|w| number(w, "kCGWindowOwnerPID") == Some(f64::from(pid)))
        .filter(|w| number(w, "kCGWindowLayer") == Some(0.))
        .filter_map(|w| {
            let at = w.objectForKey(&NSString::from_str("kCGWindowBounds"))?;
            let at = at.downcast::<NSDictionary>().ok()?;
            // SAFETY: its keys are strings (`X`, `Y`, `Width`, `Height`).
            let at: &NSDictionary<NSString> =
                unsafe { &*std::ptr::from_ref(&*at).cast::<NSDictionary<NSString>>() };
            let of = |key| number(at, key).map(|n| px(n as f32));
            Some(Bounds::new(
                point(of("X")?, of("Y")?),
                size(of("Width")?, of("Height")?),
            ))
        })
        .max_by(|a, b| area(a).total_cmp(&area(b)))
}

/// The icon macOS shows for the app at `path`, `side` pixels wide or the next size up. As a PNG: its own TIFF is of a
/// kind GPUI doesn't read.
pub fn icon(path: &Path, side: isize) -> Option<Image> {
    let icon = NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(path.to_str()?));
    let sizes = NSBitmapImageRep::imageRepsWithData(&*icon.TIFFRepresentation()?);
    let size = (sizes.iter())
        .filter(|s| s.pixelsWide() >= side)
        .min_by_key(|s| s.pixelsWide())?
        .downcast::<NSBitmapImageRep>()
        .ok()?;
    // SAFETY: no properties are given, so there is none of a wrong type.
    let png = unsafe {
        size.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }?;
    Some(Image::from_bytes(ImageFormat::PNG, png.to_vec()))
}
