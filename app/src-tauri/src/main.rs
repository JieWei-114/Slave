#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;

use serde_json::Value;
use slave_core::api;
use slave_core::runtime::{Runtime, Timing};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State};
use tauri_plugin_dialog::DialogExt;

#[tauri::command]
async fn call(
    runtime: State<'_, Arc<Runtime>>,
    name: String,
    args: Value,
) -> Result<Value, String> {
    api::call(&runtime, &name, args).await
}

#[tauri::command]
async fn pick_folder(app: AppHandle) -> Option<String> {
    let (answer, picked) = tokio::sync::oneshot::channel();
    app.dialog().file().pick_folder(move |folder| {
        let _ = answer.send(folder);
    });
    picked.await.ok().flatten().map(|folder| folder.to_string())
}

fn main() {
    slave_core::run_if_asked();
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![call, pick_folder])
        .setup(|app| {
            let handle = app.handle().clone();
            let sink = Box::new(move |notice| {
                let _ = handle.emit("notice", notice);
            });
            let data = app.path().app_data_dir()?;
            let runtime = Runtime::new(&data, Timing::default(), sink)?;
            tauri::async_runtime::spawn(Runtime::keep_time(Arc::downgrade(&runtime)));
            let pages = app.asset_resolver();
            runtime.serve_pages(Box::new(move |path| {
                pages.get(path.into()).map(|page| (page.bytes, page.mime_type))
            }));
            tauri::async_runtime::spawn(Runtime::open_phone(runtime.clone()));
            app.manage(runtime);
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Slave could not start");
    app.run(|app, event| {
        if let RunEvent::Exit = event {
            app.state::<Arc<Runtime>>().shutdown();
        }
    });
}
