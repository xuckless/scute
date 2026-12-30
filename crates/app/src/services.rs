//! "Open in Scute" in the Finder's menu on a folder: a macOS service, named in Cargo.toml (`NSServices`), whose message
//! comes to the one object here.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, ClassType, DefinedClass, MainThreadMarker, define_class, msg_send};
use objc2_app_kit::{NSApplication, NSPasteboard};
use objc2_foundation::{NSArray, NSObject, NSString, NSURL};
use parallax::gpui::App;
use std::path::PathBuf;

define_class!(
    // SAFETY: NSObject asks nothing of its subclasses, and this one has no Drop.
    #[unsafe(super(NSObject))]
    #[ivars = async_channel::Sender<PathBuf>]
    struct Service;

    impl Service {
        #[unsafe(method(openInScute:userData:error:))]
        fn open_in_scute(&self, board: &NSPasteboard, _data: &NSString, _error: *mut AnyObject) {
            for folder in folders(board) {
                let _ = self.ivars().try_send(folder);
            }
        }
    }
);

/// The folders on `board`.
fn folders(board: &NSPasteboard) -> Vec<PathBuf> {
    // SAFETY: an array of classes, NSURL alone, and no options.
    let urls = unsafe {
        board.readObjectsForClasses_options(&NSArray::from_slice(&[NSURL::class()]), None)
    };
    (urls.iter().flatten())
        .filter_map(|url| url.downcast::<NSURL>().ok()?.to_file_path())
        .collect()
}

/// Hears the service for as long as Scute runs.
pub fn listen(cx: &mut App) {
    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    let (sent, heard) = async_channel::unbounded();
    let service = Service::alloc().set_ivars(sent);
    // SAFETY: NSObject's own init.
    let service: Retained<Service> = unsafe { msg_send![super(service), init] };
    // SAFETY: the object answers the one message Cargo.toml names, and the application keeps it.
    unsafe { NSApplication::sharedApplication(main).setServicesProvider(Some(&service)) }
    cx.spawn(async move |cx| {
        while let Ok(folder) = heard.recv().await {
            cx.update(|cx| crate::instance::open_folder(folder, cx));
        }
    })
    .detach();
}
