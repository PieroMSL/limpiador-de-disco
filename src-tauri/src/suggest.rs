//! Qué conviene borrar en cada disco. Aquí también se decide qué se puede borrar sin papelera.
use crate::actions::{self, check, start_job, trash_now, JOB, STOP};
use crate::common::*;
use crate::rules::{self, kind_of, Category, CATEGORIES};
use crate::scan::{self, RESULTS};
use crate::sistema as so;
use serde::Serialize;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::atomic::Ordering::SeqCst;

const MIN: u64 = if cfg!(test) { 1 } else { 100 * MB };
const PER_GROUP: usize = 30;
const INSTALLERS: &[&str] = &["exe", "msi", "msix", "zip", "rar", "7z", "iso", "dmg", "pkg", "deb", "rpm", "appimage"];

/// (id, nombre, explicación)
const GROUPS: [(&str, &str, &str); 5] = [
    ("cache", "Cachés de programas", "Copias que el programa crea o descarga otra vez. Ciérralo antes de borrar."),
    ("build", "Archivos de compilación", "Se generan de nuevo al compilar o reinstalar las dependencias del proyecto."),
    ("vieja", "Copias viejas de programas", "Por el nombre parecen respaldos. Revisa antes: pueden tener partidas o configuración."),
    ("descargas", "Instaladores en Descargas", "Instaladores y comprimidos de hace más de un mes. Si ya los instalaste, sobran."),
    ("antiguos", "Archivos grandes sin cambios hace un año", "Son tuyos. Marca solo los que ya no necesites."),
];

#[derive(Serialize)]
struct Tip {
    path: String,
    size: u64,
    dir: bool,
    mtime: i64,
    /// Se puede borrar sin pasar por la papelera.
    forever: bool,
}

/// La ruta ya está cubierta por una categoría de limpieza.
fn managed(path: &str) -> bool {
    if cfg!(test) {
        return false; // las pruebas viven en la carpeta temporal
    }
    let p = norm(path);
    CATEGORIES.iter().flat_map(|c| &c.paths).map(|c| norm(c)).any(|c| inside(&p, &c) || inside(&c, &p))
}

/// Resultado de compilar o de instalar dependencias, comprobado por lo que hay al lado.
fn rebuildable(path: &str) -> bool {
    if norm(path).contains("_npx") {
        return false; // herramientas de npx que pueden estar abiertas ahora
    }
    match base(path) {
        "target" => Path::new(path).join("CACHEDIR.TAG").is_file(),
        "node_modules" => Path::new(parent(path)).join("package.json").is_file(),
        _ => false,
    }
}

/// «Package Cache» guarda desinstaladores y «Service Worker» datos de webs sin conexión: no son desechables.
fn program_cache(path: &str) -> bool {
    let p = norm(path);
    kind_of(path) == "cache" && !p.contains("package cache") && !p.contains("service worker")
}

/// Carpeta que un programa vuelve a crear. Una caché en carpetas tuyas va a la papelera, por si solo se llama así.
pub fn disposable(path: &str) -> bool {
    let own = |p: &Path| {
        let p = p.to_string_lossy();
        kind_of(&p) == "apps" || (base(&p).starts_with('.') && kind_of(&p) == "cache")
    };
    Path::new(path).is_dir() && (rebuildable(path) || (program_cache(path) && Path::new(path).ancestors()
        .take_while(|a| !cfg!(test) || a.to_string_lossy().contains("limpiador-prueba-")).any(own)))
}

pub fn for_drive(root: &str) -> Value {
    let year = now() - 365 * DAY;
    let month = now() - 30 * DAY;
    let downloads = dirs::download_dir().map(|d| norm(&d.to_string_lossy())).unwrap_or_default();
    let mut found: Vec<(usize, scan::Kid, i64)> = vec![];
    if let Some(res) = lk(&RESULTS).get(root) {
        for (up, node) in &res.children {
            for k in node.kids.iter().filter(|k| k.2 && k.0 >= MIN) {
                if program_cache(&k.1) && kind_of(up) != "cache" && !managed(&k.1) {
                    found.push((0, k.clone(), 0));
                } else if rebuildable(&k.1) && !managed(&k.1) {
                    found.push((1, k.clone(), 0));
                } else if rules::old_copy(&k.1) {
                    found.push((2, k.clone(), 0));
                }
            }
        }
        for (size, path, mtime) in res.big.iter().filter(|b| b.0 >= MIN && kind_of(&b.1) == "tuyo") {
            let ext = Path::new(path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            let kid = (*size, path.clone(), false);
            if *mtime < month && !downloads.is_empty() && inside(&norm(path), &downloads) && INSTALLERS.contains(&ext.as_str()) {
                found.push((3, kid, *mtime));
            } else if *mtime < year && *size >= 2 * MIN {
                found.push((4, kid, *mtime));
            }
        }
    }
    // Primero las carpetas de arriba: lo que está dentro de otra sugerencia no se repite.
    found.sort_by_key(|f| f.1 .1.len());
    let mut taken: Vec<String> = vec![];
    found.retain(|(_, k, _)| {
        let p = norm(&k.1);
        let fresh = !Path::new(&p).ancestors().any(|a| taken.binary_search(&a.to_string_lossy().into_owned()).is_ok());
        if fresh && k.2 {
            let at = taken.binary_search(&p).unwrap_or_else(|i| i);
            taken.insert(at, p);
        }
        fresh
    });
    found.sort_by_key(|f| std::cmp::Reverse(f.1 .0));
    let groups: Vec<Value> = GROUPS.iter().enumerate().filter_map(|(i, (id, name, why))| {
        let items: Vec<Tip> = found.iter().filter(|f| f.0 == i).filter(|f| check(&f.1 .1).is_ok()).take(PER_GROUP)
            .map(|(_, k, mtime)| Tip { path: k.1.clone(), size: k.0, dir: k.2, mtime: *mtime, forever: disposable(&k.1) }).collect();
        (!items.is_empty()).then(|| json!({"id": id, "name": name, "why": why, "size": items.iter().map(|t| t.size).sum::<u64>(), "items": items}))
    }).collect();
    // Fuera de Windows hay una sola papelera, en el disco de la carpeta de usuario.
    let here = cfg!(windows) || actions::on_drive(&home()).is_some_and(|d| d.root == root);
    let trash = if here { so::trash_info(Some(root)) } else { (0, 0) };
    json!({"root": root, "groups": groups, "trash": trash, "tools": system(root)})
}

/// Espacio que solo se recupera con las herramientas del sistema.
fn system(root: &str) -> Vec<Value> {
    #[allow(unused_mut)]
    let mut out: Vec<Value> = vec![];
    #[cfg(windows)]
    {
        let mut add = |size: u64, title: String, detail: String, tool: &str| out.push(json!({"size": size, "title": title, "detail": detail, "tool": tool}));
        if let Some(k) = scan::entry(&format!("{root}Windows\\SoftwareDistribution\\Download")).filter(|k| k.0 >= 500 * MB) {
            add(k.0, "Descargas de Windows Update".into(), "En el Liberador de espacio, pulsa «Limpiar archivos del sistema» y marca «Limpieza de Windows Update».".into(), "cleanmgr");
        }
        let ram = so::ram();
        for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
            let (name, size) = (e.file_name().to_string_lossy().to_lowercase(), e.metadata().map(|m| m.len()).unwrap_or(0));
            if name == "pagefile.sys" && ram > 0 && size > ram / 4 * 5 {
                add(size - ram, format!("Memoria virtual de {}", fmt(size)), format!("Tu PC tiene {} de RAM; un tamaño similar suele bastar. Está en \
                    Rendimiento, Configuración, Opciones avanzadas, Memoria virtual. Requiere reiniciar. Si después un programa se cierra por falta de memoria, vuelve a dejarla automática.", fmt(ram)), "advanced");
            } else if name == "hiberfil.sys" && size > GB {
                add(size, "Archivo de hibernación".into(), "Solo hace falta si usas Hibernar o Inicio rápido.".into(), "storage");
            }
        }
    }
    #[cfg(not(windows))]
    let _ = root;
    out
}

/// Quita lo elegido. Sin papelera solo lo que `disposable` acepta; el resto va siempre a la papelera.
pub fn remove(paths: Vec<String>, forever: bool) -> Res<()> {
    if paths.is_empty() {
        return Err("Elige algo para borrar.".into());
    }
    start_job("quitar", "Borrando".into(), move || {
        let sizes: Vec<u64> = paths.iter().map(|p| scan::entry(p).map_or(0, |k| k.0)).collect();
        lk(&JOB).total = sizes.iter().sum();
        let (mut freed, mut binned, mut skipped, mut errors) = (0, 0, 0, vec![]);
        for (path, size) in paths.iter().zip(sizes) {
            if STOP.load(SeqCst) {
                errors.push("Cancelado: el resto no se tocó.".to_string());
                break;
            }
            actions::current(path);
            let mut one = || -> Res<()> {
                if forever && disposable(path) {
                    check(path)?;
                    let out = rules::clean(&Category { paths: vec![path.clone()], ..Default::default() });
                    freed += out.freed;
                    skipped += out.skipped;
                    if rebuildable(path) || out.skipped == 0 {
                        let _ = std::fs::remove_dir(long(path)); // solo si quedó vacía
                    }
                    if out.deleted > 0 || out.skipped == 0 {
                        scan::forget(path);
                    }
                    actions::log(json!({"accion": "borrado", "ruta": path, "bytes": out.freed}));
                } else {
                    binned += trash_now(path)?.0;
                }
                Ok(())
            };
            if let Err(e) = one() {
                errors.push(format!("{}: {}", base(path), e.text()));
            }
            lk(&JOB).done += size;
        }
        scan::save_results()?;
        let mut text = vec![];
        if freed > 0 || binned == 0 {
            text.push(format!("Liberaste {}.", fmt(freed)));
        }
        if binned > 0 {
            text.push(format!("{} en la papelera: el espacio se libera al vaciarla.", fmt(binned)));
        }
        if skipped > 0 {
            text.push(format!("{skipped} archivos en uso se quedaron."));
        }
        if let Some(e) = errors.first() {
            text.push(format!("{} sin quitar. {e}", errors.len()));
        }
        Ok(text.join(" "))
    })
}

/// Vacía la papelera de un disco. No se puede deshacer; la interfaz lo confirma antes.
pub fn empty_trash(root: &str) -> Res<Value> {
    let _guard = lk(&scan::LOCK);
    if lk(&JOB).running {
        return Err("Espera a que termine la tarea en curso.".into());
    }
    if !so::drives().iter().any(|d| d.root == root) {
        return Err("Ese disco no existe.".into());
    }
    let size = so::trash_info(Some(root)).0;
    so::empty_trash(root)?;
    let freed = size.saturating_sub(so::trash_info(Some(root)).0);
    actions::log(json!({"accion": "vaciar", "ruta": root, "bytes": freed}));
    Ok(json!({"freed": freed}))
}
