//! Limpiador de disco.
//!
//! Reglas de seguridad:
//! - La limpieza solo borra lo definido en `rules::CATEGORIES`; la interfaz envía ids, nunca rutas.
//! - Quitar y mover solo aceptan rutas vistas en un análisis que pasan `actions::check`.
//! - Nunca se siguen enlaces.
//! - La red solo se usa para buscar actualizaciones firmadas en GitHub.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod api;
mod auto;
mod common;
mod dupes;
#[cfg_attr(not(windows), allow(dead_code))]
mod ntfs;
mod rules;
mod scan;
mod sistema;
mod suggest;
mod update;
#[cfg(test)]
mod tests;

use serde_json::Value;
use std::time::Duration;
use tauri::{Manager, WindowEvent};

#[tauri::command]
async fn api(app: tauri::AppHandle, name: String, body: Value) -> Result<Value, String> {
    if name == "quit" {
        if common::lk(&actions::JOB).running {
            return Err("Hay una tarea en curso. Cancélala antes de cerrar.".into());
        }
        app.exit(0);
        return Ok(Value::Null);
    }
    if name == "install_update" {
        return tauri::async_runtime::spawn_blocking(move || update::install(&app).map(|_| Value::Null).map_err(common::Fail::text))
            .await.map_err(|_| "Error interno.".to_string())?;
    }
    tauri::async_runtime::spawn_blocking(move || api::dispatch(&name, &body).map_err(common::Fail::text))
        .await.map_err(|_| "Error interno.".to_string())?
}

fn show(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = (w.show(), w.unminimize(), w.set_focus());
    }
}

/// Indica que la app está abierta; el sistema lo suelta solo al terminar el proceso.
fn open_lock() -> Option<std::fs::File> {
    let f = std::fs::File::create(common::data_dir().join("abierta.lock")).ok()?;
    f.try_lock().ok().map(|_| f)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    #[cfg(windows)]
    if args.get(1).is_some_and(|a| a == "--rapido") {
        if let [_, _, letters, dir] = args.as_slice() {
            if (1..=26).contains(&letters.len()) && letters.bytes().all(|b| b.is_ascii_uppercase()) && std::path::Path::new(dir).is_dir() {
                scan::fast_helper(letters, std::path::Path::new(dir));
            }
        }
        return;
    }
    if args.get(1).is_some_and(|a| a == "--auto") {
        let lock = open_lock();
        let open = lock.is_none();
        drop(lock);
        return auto::run_auto(open);
    }
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show(app)))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            app.manage(open_lock());
            scan::load_results();
            update::start(app.handle().clone());
            Ok(())
        })
        .on_window_event(|w, event| {
            // Al cerrar con trabajo en curso, la ventana se oculta y la app sale al terminar.
            if let WindowEvent::CloseRequested { api, .. } = event {
                if actions::working() {
                    api.prevent_close();
                    let (w, app) = (w.clone(), w.app_handle().clone());
                    let _ = w.hide();
                    std::thread::spawn(move || loop {
                        std::thread::sleep(Duration::from_secs(1));
                        if w.is_visible().unwrap_or(true) {
                            return;
                        }
                        if !actions::working() {
                            return app.exit(0);
                        }
                    });
                }
            }
        })
        .invoke_handler(tauri::generate_handler![api])
        .build(tauri::generate_context!())
        .expect("no se pudo iniciar la aplicación");
    app.run(|_app, _event| {
        #[cfg(target_os = "macos")]
        if let tauri::RunEvent::Reopen { .. } = _event {
            show(_app);
        }
    });
}
