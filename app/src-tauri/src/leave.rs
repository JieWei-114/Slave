//! Quit as macOS asks for it: from the Dock, at logout, from another program. The window library
//! takes no part in that, so Slave would end without a question.

use std::sync::OnceLock;

use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::{NSApplication, NSApplicationTerminateReply};
use tauri::{AppHandle, Manager};

static APP: OnceLock<AppHandle> = OnceLock::new();

/// From now on macOS asks before it ends Slave. Called once, when the app has its delegate.
pub fn ask_first(app: &AppHandle) -> Result<(), &'static str> {
    let main = MainThreadMarker::new().ok_or("not on the main thread")?;
    let delegate = NSApplication::sharedApplication(main).delegate().ok_or("no delegate")?;
    APP.set(app.clone()).map_err(|_| "asked for twice")?;
    let object: &AnyObject = (*delegate).as_ref();
    let class: *const AnyClass = object.class();
    // SAFETY: the signature is that of applicationShouldTerminate: (an NSUInteger from one object),
    // which "Q@:@" says too. Adding a method to a class in use is allowed, and one that is
    // already there is left alone.
    let added = unsafe {
        let answer: extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> _ = should_terminate;
        let answer: Imp = std::mem::transmute(answer);
        objc2::ffi::class_addMethod(
            class.cast_mut(),
            sel!(applicationShouldTerminate:),
            answer,
            c"Q@:@".as_ptr(),
        )
    };
    if added.as_bool() { Ok(()) } else { Err("something else answers it already") }
}

extern "C-unwind" fn should_terminate(
    _: &AnyObject,
    _: Sel,
    _: *mut AnyObject,
) -> NSApplicationTerminateReply {
    let Some(app) = APP.get() else { return NSApplicationTerminateReply::TerminateNow };
    if super::may_close(app) {
        return NSApplicationTerminateReply::TerminateNow;
    }
    // the question is on the window, which may be behind others or in the Dock
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
    NSApplicationTerminateReply::TerminateCancel
}
