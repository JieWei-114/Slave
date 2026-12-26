#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod dictation;
mod leave;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::Value;
use slave_core::api;
use slave_core::runtime::push::News;
use slave_core::runtime::{Event, Notice, Runtime, Timing};
use tauri::menu::{Menu, MenuItem};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent};
use tauri_plugin_dialog::{
    DialogExt, MessageDialogButtons, MessageDialogKind, MessageDialogResult,
};
use tauri_plugin_notification::NotificationExt;

#[tauri::command]
async fn call(
    app: AppHandle,
    runtime: State<'_, Arc<Runtime>>,
    name: String,
    args: Value,
) -> Result<Value, String> {
    let before = runtime.config();
    let answer = api::call(&runtime, &name, args).await?;
    // keys another app has: then nothing of it is kept
    if name == "set_config"
        && let Err(e) = dictation::listen(&app, &runtime.config().voice)
    {
        runtime.set_config((*before).clone())?;
        dictation::listen(&app, &before.voice)?;
        return Err(e);
    }
    Ok(answer)
}

#[tauri::command]
async fn pick_folder(app: AppHandle) -> Option<String> {
    let (answer, picked) = tokio::sync::oneshot::channel();
    app.dialog().file().pick_folder(move |folder| {
        let _ = answer.send(folder);
    });
    picked.await.ok().flatten().map(|folder| folder.to_string())
}

/// How long a model in training has to put down a checkpoint when Slave closes.
const LAST: Duration = Duration::from_secs(10);
const CLOSE: &str = "Close anyway";

/// The usual one, but its Quit closes the window: the system's own ends Slave without a question.
fn menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let menu = Menu::default(app)?;
    if let Some(first) = menu.items()?.first().and_then(|m| m.as_submenu()) {
        first.remove_at(first.items()?.len().saturating_sub(1))?;
        first.append(&MenuItem::with_id(app, "quit", "Quit Slave", true, Some("Cmd+Q"))?)?;
    }
    Ok(menu)
}

/// Whether Slave may close at once. If something is still at work, the user is asked.
fn may_close(app: &AppHandle) -> bool {
    static ASKING: AtomicBool = AtomicBool::new(false);
    let at_work = app.state::<Arc<Runtime>>().goes_on();
    let at_work =
        at_work.unwrap_or_else(|e| vec![format!("It cannot be told what is at work: {e}")]);
    if at_work.is_empty() {
        return true;
    }
    if ASKING.swap(true, Ordering::Relaxed) {
        return false;
    }
    let mut ask = app
        .dialog()
        .message(format!("{}.\n\nClosing Slave ends this.", at_work.join(".\n")))
        .title("Something is still at work")
        .kind(MessageDialogKind::Warning)
        // the first is what the Enter key takes
        .buttons(MessageDialogButtons::OkCancelCustom("Keep open".into(), CLOSE.into()));
    if let Some(window) = app.get_webview_window("main") {
        ask = ask.parent(&window);
    }
    let app = app.clone();
    ask.show_with_result(move |answer| {
        ASKING.store(false, Ordering::Relaxed);
        if answer == MessageDialogResult::Custom(CLOSE.into()) {
            // a model in training takes a moment to stop
            for window in app.webview_windows().values() {
                let _ = window.hide();
            }
            app.exit(0);
        }
    });
    false
}

/// That a chat waits, unless Slave is in front: there it is seen.
fn tell_unseen(app: &AppHandle, news: &News) {
    let front = app.get_webview_window("main").is_some_and(|w| w.is_focused().unwrap_or(false));
    if front {
        return;
    }
    let told = app.notification().builder().title(&news.title).body(&news.body).show();
    if let Err(e) = told {
        eprintln!("not told: {e}");
    }
}

/// There is no window yet to say it in.
fn say(error: &str) {
    const ALERT: &str =
        "on run argv\ndisplay alert \"Slave cannot open\" message (item 1 of argv)\nend run";
    let asked =
        std::process::Command::new("/usr/bin/osascript").args(["-e", ALERT, error]).status();
    if let Err(e) = asked {
        eprintln!("Slave cannot open: {error} ({e})");
    }
}

fn main() {
    slave_core::run_if_asked();
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .menu(menu)
        .on_menu_event(|app, event| {
            if event.id() == "quit" && may_close(app) {
                app.exit(0);
            }
        })
        .invoke_handler(tauri::generate_handler![
            call,
            pick_folder,
            dictation::dictating,
            dictation::write_here,
            dictation::may_type
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            let sink = Box::new(move |notice: Notice| {
                if let Event::News { news } = &notice.event {
                    let told =
                        handle.notification().builder().title(&news.title).body(&news.body).show();
                    if let Err(e) = told {
                        eprintln!("not told: {e}");
                    }
                }
                if let Event::Waits { news } = &notice.event {
                    let (handle, news) = (handle.clone(), news.clone());
                    // apart: it waits for the window's own thread, which may wait for this one
                    tauri::async_runtime::spawn_blocking(move || tell_unseen(&handle, &news));
                    return;
                }
                let _ = handle.emit("notice", notice);
            });
            let data = app.path().app_data_dir()?;
            let runtime = Runtime::new(&data, Timing::default(), sink).inspect_err(|e| say(e))?;
            tauri::async_runtime::spawn(Runtime::keep_time(Arc::downgrade(&runtime)));
            let pages = app.asset_resolver();
            runtime.serve_pages(Box::new(move |path| {
                pages.get(path.into()).map(|page| (page.bytes, page.mime_type))
            }));
            tauri::async_runtime::spawn(Runtime::open_phone(runtime.clone()));
            if let Err(e) = dictation::listen(app.handle(), &runtime.config().voice) {
                eprintln!("speaking in any app: {e}");
            }
            app.manage(runtime);
            if let Err(e) = leave::ask_first(app.handle()) {
                eprintln!("a quit from the Dock will not ask: {e}");
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Slave could not start");
    app.run(|app, event| match event {
        RunEvent::WindowEvent { label, event: WindowEvent::CloseRequested { api, .. }, .. }
            if label == "main" =>
        {
            if !may_close(app) {
                api.prevent_close();
            }
        }
        // the small window for dictation would keep Slave running unseen
        RunEvent::WindowEvent { label, event: WindowEvent::Destroyed, .. } if label == "main" => {
            app.exit(0);
        }
        RunEvent::Exit => {
            let runtime = app.state::<Arc<Runtime>>();
            runtime.end_training(LAST);
            runtime.shutdown();
        }
        _ => {}
    });
}
