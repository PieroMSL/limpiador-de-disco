//! Actualización automática desde los releases de GitHub. Solo se aceptan archivos firmados con la clave del proyecto.
use crate::common::*;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use tauri_plugin_updater::{Update, UpdaterExt};

/// Versión descargada que espera instalarse.
pub static READY: LazyLock<Mutex<Option<String>>> = LazyLock::new(Default::default);
static FILE: Mutex<Option<(Update, Vec<u8>)>> = Mutex::new(None);

/// Busca al abrir y cada 6 horas. Recién abierta y sin nada en curso, instala sola; si no, avisa en pantalla.
pub fn start(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        let opened = Instant::now();
        loop {
            if let Some((update, bytes)) = tauri::async_runtime::block_on(fetch(&app)) {
                let version = update.version.clone();
                *lk(&FILE) = Some((update, bytes));
                *lk(&READY) = Some(version.clone());
                // Cada versión se intenta sola una vez: si falla, no se queda reiniciando sin fin.
                let mark = data_dir().join("actualizacion.txt");
                let tried = std::fs::read_to_string(&mark).is_ok_and(|v| v == version);
                let quiet = opened.elapsed() < Duration::from_secs(30) && !crate::actions::working();
                if quiet && !tried && !cfg!(debug_assertions) && std::fs::write(&mark, &version).is_ok() {
                    let _ = install(&app);
                }
                return;
            }
            std::thread::sleep(Duration::from_secs(6 * 3600));
        }
    });
}

async fn fetch(app: &tauri::AppHandle) -> Option<(Update, Vec<u8>)> {
    let update = app.updater().ok()?.check().await.ok()??;
    // `download` comprueba la firma antes de devolver el archivo.
    let bytes = update.download(|_, _| {}, || {}).await.ok()?;
    Some((update, bytes))
}

/// En Windows el instalador cierra la app y la vuelve a abrir.
pub fn install(app: &tauri::AppHandle) -> Res<()> {
    if crate::actions::working() {
        return Err("Espera a que termine la tarea en curso.".into());
    }
    let file = lk(&FILE);
    let (update, bytes) = file.as_ref().ok_or("No hay ninguna actualización lista.")?;
    update.install(bytes).map_err(|e| format!("No se pudo actualizar: {e}"))?;
    app.restart()
}
