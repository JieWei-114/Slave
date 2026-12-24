//! Slave in any app: shortcuts that work everywhere, to speak (the words are typed where the
//! cursor is), to have the selected text read aloud, and to bring it into a chat. A small window
//! shows what goes on, and does the recording (src/pill/Pill.tsx).

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::string::{CFString, CFStringRef};
use core_graphics::event::{CGEvent, CGEventFlags, CGEventTapLocation};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardTypeString, NSPasteboardWriting};
use objc2_foundation::NSArray;
use slave_core::config::Voice;
use tauri::{AppHandle, Emitter, LogicalPosition, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

const PILL: &str = "pill";
const WIDTH: f64 = 260.0;
const HEIGHT: f64 = 44.0;
const DROP: &str = "Escape";
/// Of a selected text; more is cut off.
const MOST: usize = 50_000;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> bool;
    fn AXUIElementCreateSystemWide() -> CFTypeRef;
    fn AXUIElementCopyAttributeValue(of: CFTypeRef, name: CFStringRef, to: *mut CFTypeRef) -> i32;
}

/// These keys from now on; none if empty.
pub fn listen(app: &AppHandle, voice: &Voice) -> Result<(), String> {
    let shortcuts = app.global_shortcut();
    shortcuts.unregister_all().map_err(|e| e.to_string())?;
    if voice.keys().iter().all(|k| k.is_empty()) {
        return Ok(());
    }
    if app.get_webview_window(PILL).is_none() {
        WebviewWindowBuilder::new(app, PILL, WebviewUrl::App("pill.html".into()))
            .title("Slave listens")
            .inner_size(WIDTH, HEIGHT)
            .resizable(false)
            .decorations(false)
            .always_on_top(true)
            .visible_on_all_workspaces(true)
            // the app the user speaks into keeps the keyboard
            .focusable(false)
            .focused(false)
            .visible(false)
            .build()
            .and_then(|pill| pill.set_ignore_cursor_events(true))
            .map_err(|e| e.to_string())?;
    }
    let set = |keys: &str, act: fn(&AppHandle)| {
        if keys.is_empty() {
            return Ok(());
        }
        shortcuts
            .on_shortcut(keys, move |app, _, event| {
                // when they are let go: held, they would mix with the keys that copy
                if event.state == ShortcutState::Released {
                    act(app);
                }
            })
            .map_err(|e| format!("{keys} cannot be used: {e}"))
    };
    set(&voice.keys_speak, |app| {
        let _ = place(app);
        let _ = app.emit_to(PILL, "dictate", ());
    })?;
    set(&voice.keys_read, |app| {
        with_selected(app, |app, text| {
            let _ = place(app);
            let _ = app.emit_to(PILL, "read", text);
        });
    })?;
    set(&voice.keys_ask, |app| {
        with_selected(app, |app, text| {
            if let Some(main) = app.get_webview_window("main") {
                let _ = main.unminimize();
                let _ = main.show();
                let _ = main.set_focus();
            }
            let _ = app.emit_to("main", "ask", text);
        });
    })
}

/// Hands on what is selected in the app in front, or why it cannot be had.
fn with_selected(app: &AppHandle, then: fn(&AppHandle, Selected)) {
    let app = app.clone();
    std::thread::spawn(move || {
        let selected = match may_type(true) {
            true => selected().ok_or("Nothing is selected"),
            false => Err("Allow Slave in System Settings, Privacy & Security, Accessibility"),
        };
        let (text, error) = match selected {
            Ok(text) => (text.chars().take(MOST).collect(), None),
            Err(e) => (String::new(), Some(e)),
        };
        then(&app, Selected { text, error });
    });
}

#[derive(Clone, serde::Serialize)]
struct Selected {
    text: String,
    error: Option<&'static str>,
}

fn attribute(of: &CFType, name: &'static str) -> Option<CFType> {
    let name = CFString::from_static_string(name);
    let mut value: CFTypeRef = std::ptr::null();
    // SAFETY: both arguments outlive the call; on success the value is ours to release
    unsafe {
        let error = AXUIElementCopyAttributeValue(
            of.as_CFTypeRef(),
            name.as_concrete_TypeRef(),
            &raw mut value,
        );
        (error == 0 && !value.is_null()).then(|| CFType::wrap_under_create_rule(value))
    }
}

/// Asked of the app itself; one that does not tell is made to copy it.
fn selected() -> Option<String> {
    // SAFETY: a create function: the element is ours to release
    let all = unsafe { CFType::wrap_under_create_rule(AXUIElementCreateSystemWide()) };
    let told = attribute(&all, "AXFocusedUIElement")
        .and_then(|e| attribute(&e, "AXSelectedText"))
        .and_then(|t| t.downcast::<CFString>())
        .map(|t| t.to_string());
    told.filter(|t| !t.trim().is_empty()).or_else(copied)
}

/// Presses Command-C, and puts back what was on the clipboard.
fn copied() -> Option<String> {
    const C: u16 = 8;
    let board = NSPasteboard::generalPasteboard();
    let before: Vec<_> = board
        .pasteboardItems()
        .map_or(vec![], |items| items.iter().map(|item| duplicate(&item)).collect());
    let count = board.changeCount();
    let source = CGEventSource::new(CGEventSourceStateID::Private).ok()?;
    for down in [true, false] {
        let event = CGEvent::new_keyboard_event(source.clone(), C, down).ok()?;
        event.set_flags(CGEventFlags::CGEventFlagCommand);
        event.post(CGEventTapLocation::HID);
    }
    let changed = (0..40).any(|_| {
        std::thread::sleep(Duration::from_millis(15));
        board.changeCount() != count
    });
    if !changed {
        return None;
    }
    // SAFETY: a constant of AppKit
    let text = board.stringForType(unsafe { NSPasteboardTypeString }).map(|t| t.to_string());
    board.clearContents();
    if !before.is_empty() {
        let items: Vec<_> = before
            .into_iter()
            .map(objc2::runtime::ProtocolObject::<dyn NSPasteboardWriting>::from_retained)
            .collect();
        board.writeObjects(&NSArray::from_retained_slice(&items));
    }
    text.filter(|t| !t.trim().is_empty())
}

/// An item belongs to its clipboard, and is gone once that is cleared.
fn duplicate(item: &NSPasteboardItem) -> objc2::rc::Retained<NSPasteboardItem> {
    let new = NSPasteboardItem::new();
    for kind in item.types().iter() {
        if let Some(data) = item.dataForType(&kind) {
            new.setData_forType(&data, &kind);
        }
    }
    new
}

/// At the bottom of the screen the pointer is on.
fn place(app: &AppHandle) -> tauri::Result<()> {
    let Some(pill) = app.get_webview_window(PILL) else { return Ok(()) };
    let pointer = app.cursor_position()?;
    let screen = app.monitor_from_point(pointer.x, pointer.y)?.or(app.primary_monitor()?);
    if let Some(screen) = screen {
        let scale = screen.scale_factor();
        let (at, size) =
            (screen.position().to_logical::<f64>(scale), screen.size().to_logical::<f64>(scale));
        pill.set_position(LogicalPosition::new(
            at.x + (size.width - WIDTH) / 2.0,
            at.y + size.height - HEIGHT - 110.0,
        ))?;
    }
    pill.show()
}

/// While it records, Escape drops the recording; otherwise the key belongs to the other apps.
#[tauri::command]
pub async fn dictating(app: AppHandle, on: bool, shown: bool) -> Result<(), String> {
    let shortcuts = app.global_shortcut();
    if on && !shortcuts.is_registered(DROP) {
        shortcuts
            .on_shortcut(DROP, |app, _, event| {
                if event.state == ShortcutState::Pressed {
                    let _ = app.emit_to(PILL, "drop", ());
                }
            })
            .map_err(|e| e.to_string())?;
    } else if !on && shortcuts.is_registered(DROP) {
        shortcuts.unregister(DROP).map_err(|e| e.to_string())?;
    }
    match app.get_webview_window(PILL) {
        Some(pill) if !shown => pill.hide().map_err(|e| e.to_string()),
        _ => Ok(()),
    }
}

/// Whether macOS lets Slave type in other apps; with `ask` it asks the user.
#[tauri::command]
pub fn may_type(ask: bool) -> bool {
    let options = CFDictionary::from_CFType_pairs(&[(
        CFString::from_static_string("AXTrustedCheckOptionPrompt"),
        CFBoolean::from(ask),
    )]);
    // SAFETY: the dictionary outlives the call, which only reads it
    unsafe { AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef()) }
}

/// Types the words where the cursor is. Without the right to, they go to the clipboard: false.
#[tauri::command]
pub async fn write_here(text: String) -> Result<bool, String> {
    let typed = may_type(false);
    let work = move || if typed { type_out(&text) } else { copy(&text) };
    tauri::async_runtime::spawn_blocking(work).await.map_err(|e| e.to_string())??;
    Ok(typed)
}

/// An event carries at most 20 UTF-16 units.
fn pieces(text: &str) -> Vec<Vec<u16>> {
    let mut all: Vec<Vec<u16>> = vec![];
    for c in text.chars() {
        // a new line would send the message in many apps
        let c = if c.is_control() { ' ' } else { c };
        let mut units = [0; 2];
        let units = c.encode_utf16(&mut units);
        match all.last_mut() {
            Some(last) if last.len() + units.len() <= 20 => last.extend_from_slice(units),
            _ => all.push(units.to_vec()),
        }
    }
    all
}

fn type_out(text: &str) -> Result<(), String> {
    let source = CGEventSource::new(CGEventSourceStateID::Private);
    let source = source.map_err(|()| "typing is not possible now")?;
    for piece in pieces(text) {
        for down in [true, false] {
            let event = CGEvent::new_keyboard_event(source.clone(), 0, down);
            let event = event.map_err(|()| "typing is not possible now")?;
            // the shortcut's own keys may still be held
            event.set_flags(CGEventFlags::CGEventFlagNull);
            event.set_string_from_utf16_unchecked(&piece);
            event.post(CGEventTapLocation::HID);
        }
        // some apps lose what comes faster
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

fn copy(text: &str) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("the clipboard: {e}");
    let mut copy = Command::new("/usr/bin/pbcopy")
        // it reads its input as plain ASCII otherwise
        .env("LC_CTYPE", "UTF-8")
        .stdin(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    if let Some(mut to) = copy.stdin.take() {
        to.write_all(text.as_bytes()).map_err(failed)?;
    }
    copy.wait().map(drop).map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::pieces;

    #[test]
    fn long_text_is_cut_between_characters_and_never_presses_enter() {
        let text = format!("{}😀 改成 dark mode\n不要 push", "字".repeat(19));

        let all = pieces(&text);

        assert!(all.iter().all(|p| p.len() <= 20));
        let back: String = all.iter().map(|p| String::from_utf16(p).unwrap()).collect();
        assert_eq!(back, text.replace('\n', " "));
    }
}
