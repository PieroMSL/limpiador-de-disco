//! Papelera, mover a otro disco y trabajos largos. Todo se comprueba aquí, no en la interfaz.
use crate::common::*;
use crate::rules::{kind_of, CATEGORIES};
use crate::scan::{self, CANCEL, LOCK, PROGRESS};
use crate::sistema::*;
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

/// Espacio que siempre queda libre en el disco de destino.
const RESERVE: u64 = 5 * GB;
pub type Hash = [u8; 32];

#[derive(Serialize, Clone, Default)]
pub struct Job {
    pub running: bool,
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    pub done: u64,
    pub total: u64,
    pub current: String,
    pub error: String,
    pub result: String,
    /// Ya no se puede cancelar.
    pub fixed: bool,
}
pub static JOB: LazyLock<Mutex<Job>> = LazyLock::new(Default::default);
pub static STOP: AtomicBool = AtomicBool::new(false);

pub fn log_file() -> PathBuf {
    data_dir().join("historial.log")
}

pub fn log(mut entry: Value) {
    entry["fecha"] = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string().into();
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(log_file()) {
        let _ = writeln!(f, "{entry}");
    }
}

pub fn allowed(kind: &str) -> bool {
    kind == "tuyo" || kind == "cache"
}

// ---------- Qué está protegido ----------

#[cfg(test)]
pub static TEST_ENV: Mutex<Vec<(String, String)>> = Mutex::new(vec![]);

fn env_vars() -> Vec<(String, String)> {
    #[cfg(test)]
    return lk(&TEST_ENV).clone();
    #[cfg(not(test))]
    std::env::vars_os().map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned())).collect()
}

/// Carpetas a las que apuntan variables de entorno (PATH, OLLAMA_MODELS...).
fn env_folders() -> HashMap<String, String> {
    let mut out = HashMap::new();
    for (name, value) in env_vars() {
        if matches!(name.to_uppercase().as_str(), "TEMP" | "TMP" | "TMPDIR" | "PWD" | "OLDPWD" | "LIMPIADOR_DATOS") {
            continue;
        }
        for part in value.split(if cfg!(windows) { ';' } else { ':' }) {
            let part = part.trim_matches(['"', ' ']);
            if Path::new(part).is_absolute() && Path::new(part).parent().is_some() && !part.starts_with("//") {
                out.insert(norm(part), name.clone());
            }
        }
    }
    out
}

/// Error si la ruta no se puede quitar ni mover.
pub fn check(path: &str) -> Res<scan::Kid> {
    let p = Path::new(path);
    if !p.is_absolute() || p.parent().is_none() || clean_path(path).as_os_str() != p.as_os_str() || path.ends_with(SEP)
        || (cfg!(windows) && !(path.as_bytes()[0].is_ascii_uppercase() && path[1..].starts_with(":\\"))) {
        return Err("Ruta no válida.".into());
    }
    let (Some(item), Ok(st)) = (scan::entry(path), fs::symlink_metadata(long(path))) else {
        return Err("Ya no existe o cambió. Analiza el disco otra vez.".into());
    };
    let (kind, p) = (kind_of(path), norm(path));
    match kind {
        "sistema" => return Err("Es parte del sistema.".into()),
        "programas" => return Err("Es un programa instalado. Desinstálalo en vez de borrarlo.".into()),
        k if !allowed(k) => return Err("Guarda datos de programas. Borrarla puede hacerte perder configuración o partidas.".into()),
        _ => {}
    }
    if cfg!(windows) && path.encode_utf16().count() > 240 {
        return Err("La ruta es demasiado larga para la papelera de Windows.".into());
    }
    if is_link(&st) || !real_path(path) {
        return Err("Es un acceso a otra carpeta, no una carpeta real.".into());
    }
    if !st.is_dir() && !st.is_file() {
        return Err("No es un archivo ni una carpeta normal.".into());
    }
    let exe = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| norm(&d.to_string_lossy()))).unwrap_or_default();
    let data = norm(&data_dir().to_string_lossy());
    let bundle = std::env::var("APPIMAGE").map(|a| norm(&a)).unwrap_or_default();
    for own in [&exe, &data, &bundle] {
        if !own.is_empty() && (inside(own, &p) || (own != &bundle && inside(&p, own))) {
            return Err("Contiene esta aplicación.".into());
        }
    }
    let home = home();
    if inside(&norm(&home), &p) {
        return Err("Contiene tu carpeta de usuario.".into());
    }
    let own = [dirs::desktop_dir(), dirs::document_dir(), dirs::download_dir(), dirs::picture_dir(), dirs::video_dir(), dirs::audio_dir(),
               dirs::public_dir(), dirs::template_dir()];
    let own = own.into_iter().flatten().map(|d| d.to_string_lossy().into_owned());
    let named = [home.clone(), join(&home, "OneDrive")].into_iter().flat_map(|b| {
        ["Desktop", "Documents", "Downloads", "Pictures", "Videos", "Movies", "Music", "Public", "OneDrive", "Escritorio", "Documentos", "Imágenes"]
            .map(|n| join(&b, n))
    });
    // También si está dentro: «Mis cosas» que contiene Documentos no se puede quitar entera.
    if own.chain(named).any(|d| inside(&norm(&d), &p)) {
        return Err("Es una carpeta principal de tu usuario. Entra y elige algo de dentro.".into());
    }
    if mount_points().iter().any(|m| inside(&norm(m), &p)) {
        return Err("Contiene otro disco montado.".into());
    }
    for (folder, name) in program_folders() {
        if inside(&folder, &p) || inside(&p, &folder) {
            return Err(format!("Ahí está instalado {name}. Desinstálalo en vez de borrarlo.").into());
        }
    }
    if CATEGORIES.iter().flat_map(|c| &c.paths).any(|c| inside(&norm(c), &p)) {
        return Err("Se limpia desde la sección Limpieza.".into());
    }
    // Carpetas generales del usuario: contienen de todo, no pertenecen a un programa.
    let general: HashSet<String> = env_vars().into_iter().filter(|(k, _)| {
        let k = k.to_uppercase();
        matches!(k.as_str(), "USERPROFILE" | "APPDATA" | "LOCALAPPDATA" | "ONEDRIVE" | "ONEDRIVECONSUMER" | "HOME" | "PUBLIC") || k.starts_with("XDG_")
    }).flat_map(|(_, v)| v.split(if cfg!(windows) { ';' } else { ':' }).map(norm).collect::<Vec<_>>()).collect();
    let home = norm(&home);
    for (folder, name) in env_folders() {
        if inside(&folder, &p) || (!general.contains(&folder) && !inside(&home, &folder) && inside(&p, &folder)) {
            return Err(format!("Un programa la usa: la variable {name} del sistema apunta ahí.").into());
        }
    }
    Ok(item)
}

#[derive(Serialize, Default, Debug)]
pub struct Survey {
    pub files: u64,
    pub size: u64,
    pub newest: i64,
    pub git: bool,
    pub links: u64,
    pub partial: bool,
}

/// Cuenta el contenido real con un tope de tiempo.
pub fn survey(path: &str, seconds: u64) -> Survey {
    let mut out = Survey::default();
    let limit = Instant::now() + Duration::from_secs(seconds);
    let start = long(path);
    let secs = |st: &fs::Metadata| nanos(st.modified()) / 1_000_000_000;
    match fs::symlink_metadata(&start) {
        Ok(st) if !st.is_dir() => return Survey { files: 1, size: st.len(), newest: secs(&st), ..out },
        Err(_) => return out,
        _ => {}
    }
    let mut stack = vec![start];
    while let Some(dir) = stack.pop() {
        if Instant::now() > limit {
            out.partial = true;
            break;
        }
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            out.git |= e.file_name() == ".git";
            let Ok(st) = e.metadata() else { continue };
            if is_link(&st) {
                out.links += 1;
            } else if st.is_dir() {
                stack.push(e.path());
            } else {
                out.files += 1;
                out.size += st.len();
                out.newest = out.newest.max(secs(&st));
            }
        }
    }
    out
}

pub fn on_drive(path: &str) -> Option<Drive> {
    drives().into_iter().filter(|d| d.mounts.iter().any(|m| path.starts_with(&join(m, "")))).max_by_key(|d| {
        d.mounts.iter().filter(|m| path.starts_with(&join(m, ""))).map(|m| m.len()).max()
    })
}

pub fn inspect(path: &str) -> Res<Value> {
    let item = check(path)?;
    let info = survey(path, 6);
    let size = if info.partial { item.0.max(info.size) } else { info.size };
    let here = on_drive(path).map(|d| d.root);
    let targets: Vec<Value> = drives().into_iter().filter(|d| Some(&d.root) != here.as_ref())
        .map(|d| json!({"root": d.root, "label": d.label, "free": d.free, "ok": d.free >= size + RESERVE})).collect();
    let mut out = serde_json::to_value(&info).unwrap_or_default();
    out["path"] = path.into();
    out["size"] = size.into();
    out["trash"] = trash_reason(path, size).into();
    out["targets"] = targets.into();
    out["forever"] = crate::suggest::disposable(path).into();
    Ok(out)
}

// ---------- Papelera ----------

pub fn trash(path: &str) -> Res<Value> {
    let _guard = lk(&LOCK);
    if lk(&JOB).running {
        return Err("Espera a que termine la tarea en curso.".into());
    }
    let (size, kept) = trash_now(path)?;
    scan::save_results()?;
    Ok(json!({"size": size, "kept": kept}))
}

pub fn trash_now(path: &str) -> Res<(u64, bool)> {
    check(path)?;
    let info = survey(path, 60);
    if info.partial {
        return Err("Tiene demasiados archivos para comprobarla. Entra y elige partes más pequeñas.".into());
    }
    let reason = trash_reason(path, info.size);
    if !reason.is_empty() {
        return Err(reason.into());
    }
    let kept = send_to_trash(path)?;
    if fs::symlink_metadata(long(path)).is_ok() {
        return Err("El sistema no pudo moverlo. Cierra los programas que lo estén usando.".into());
    }
    scan::forget(path);
    log(json!({"accion": "papelera", "ruta": path, "bytes": info.size}));
    Ok((info.size, kept))
}

// ---------- Trabajos largos ----------

pub fn busy() -> bool {
    let scanning = lk(&PROGRESS).running;
    scanning || lk(&JOB).running
}

/// Hay algo en curso que no debe cortarse al cerrar la ventana.
pub fn working() -> bool {
    busy() || LOCK.try_lock().is_err()
}

pub fn cancel() {
    // La barra muestra primero el trabajo: se cancela lo que se ve.
    if lk(&JOB).running { STOP.store(true, SeqCst) } else { CANCEL.store(true, SeqCst) }
}

pub fn start_job(kind: &str, title: String, work: impl FnOnce() -> Res<String> + Send + 'static) -> Res<()> {
    let _guard = lk(&LOCK);
    // Un análisis en curso solo lee: no impide borrar ni mover.
    if lk(&JOB).running {
        return Err("Espera a que termine la tarea en curso.".into());
    }
    STOP.store(false, SeqCst);
    *lk(&JOB) = Job { running: true, kind: kind.into(), title, ..Default::default() };
    std::thread::spawn(move || {
        let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
        let mut j = lk(&JOB);
        match out {
            Ok(Ok(text)) => j.result = text,
            Ok(Err(Fail::Cancelled)) => j.result = "Cancelado. No se cambió nada.".into(),
            Ok(Err(Fail::Msg(e))) => j.error = e,
            Err(_) => j.error = "Falló por un error interno.".into(),
        }
        j.running = false;
    });
    Ok(())
}

pub fn step(n: u64) -> Res<()> {
    let mut j = lk(&JOB);
    if STOP.load(SeqCst) && !j.fixed {
        return Err(Fail::Cancelled);
    }
    j.done += n;
    Ok(())
}

pub fn current(text: impl Into<String>) {
    lk(&JOB).current = text.into();
}

// ---------- Mover a otro disco ----------

/// Archivo dentro de una carpeta: ruta relativa, tamaño y fecha.
#[derive(Clone, Debug)]
pub struct Entry {
    pub rel: PathBuf,
    pub size: u64,
    pub mtime: i64,
}

/// Lista exacta de carpetas y archivos. Falla si algo no se puede leer o no es normal.
pub fn tree(path: &str) -> Res<(Vec<PathBuf>, Vec<Entry>)> {
    let root = long(path);
    let st = fs::symlink_metadata(&root)?;
    if !st.is_dir() {
        return Ok((vec![], vec![Entry { rel: PathBuf::new(), size: st.len(), mtime: nanos(st.modified()) }]));
    }
    let (mut folders, mut files, mut stack) = (vec![], vec![], vec![PathBuf::new()]);
    while let Some(rel) = stack.pop() {
        step(0)?;
        for e in fs::read_dir(at(&root, &rel))? {
            let e = e?;
            let (name, st) = (rel.join(e.file_name()), fs::symlink_metadata(e.path())?);
            if is_link(&st) || !(st.is_dir() || st.is_file()) {
                return Err(format!("Contiene un enlace o un archivo solo en la nube: {}. No se cambió nada.", name.display()).into());
            }
            if st.is_dir() {
                stack.push(name);
            } else {
                files.push(Entry { rel: name, size: st.len(), mtime: nanos(st.modified()) });
            }
        }
        folders.push(rel);
    }
    Ok((folders, files))
}

/// Une sin agregar una barra final cuando `rel` está vacío (un solo archivo).
pub fn at(root: &Path, rel: &Path) -> PathBuf {
    if rel.as_os_str().is_empty() { root.to_path_buf() } else { root.join(rel) }
}

pub fn file_hash(path: &Path, count: bool) -> Res<Hash> {
    let (mut f, mut h, mut buf) = (File::open(path)?, Sha256::new(), vec![0; 4 * MB as usize]);
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            return Ok(h.finalize().into());
        }
        step(if count { n as u64 } else { 0 })?;
        h.update(&buf[..n]);
    }
}

fn copy_file(src: &Path, dst: &Path) -> Res<Hash> {
    let (mut a, mut h, mut buf) = (File::open(src)?, Sha256::new(), vec![0; 4 * MB as usize]);
    let st = a.metadata()?;
    // En macOS la copia del sistema conserva etiquetas y atributos; luego se comprueba igual.
    if cfg!(target_os = "macos") {
        fs::copy(src, dst)?;
        let hash = file_hash(src, true)?;
        File::open(dst)?.sync_all()?;
        let _ = OpenOptions::new().write(true).open(dst).and_then(|f| f.set_modified(st.modified()?));
        return Ok(hash);
    }
    let mut b = OpenOptions::new().write(true).create_new(true).open(dst)?;
    loop {
        let n = a.read(&mut buf)?;
        if n == 0 {
            break;
        }
        step(n as u64)?;
        h.update(&buf[..n]);
        b.write_all(&buf[..n])?;
    }
    b.sync_all()?;
    b.set_modified(st.modified()?)?;
    drop(b);
    let _ = fs::set_permissions(dst, st.permissions());
    Ok(h.finalize().into())
}

/// Borra las carpetas vacías, de la más profunda a la menos.
fn prune(root: &Path, folders: &[PathBuf]) {
    let mut list = folders.to_vec();
    list.sort_by_key(|f| std::cmp::Reverse(f.components().count()));
    for f in list {
        let _ = fs::remove_dir(at(root, &f));
    }
}

/// Copia, comprueba cada archivo con SHA-256 y solo entonces quita el original.
pub fn move_to(path: &str, root: &str) -> Res<()> {
    let from = on_drive(path).map(|d| d.root);
    if from.as_deref() == Some(root) || !drives().iter().any(|d| d.root == root) {
        return Err("Elige otro disco.".into());
    }
    check(path)?;
    let from = from.unwrap_or_default();
    let label = if cfg!(windows) { path[..1].to_string() } else if from == "/" { "sistema".into() } else { base(&from).to_string() };
    let tail = path[from.len()..].trim_start_matches(SEP);
    let dest = join(&join(&join(root, "Movidos"), &format!("Desde {label}")), tail);
    let free = drives().into_iter().find(|d| d.root == root).map_or(0, |d| d.free);
    let (path, root) = (path.to_string(), root.to_string());
    start_job("mover", format!("Moviendo {} a {}", base(&path), short(&root)), move || move_work(&path, &dest, free, &short(&root)))
}

pub fn short(root: &str) -> String {
    if cfg!(windows) { root[..2].into() } else { root.into() }
}

pub fn move_work(path: &str, dest: &str, free: u64, target: &str) -> Res<String> {
    let (folders, files) = tree(path)?;
    let size: u64 = files.iter().map(|f| f.size).sum();
    if free < size + RESERVE {
        return Err(format!("No cabe en {target}: necesita {} y hay {}.", fmt(size + RESERVE), fmt(free)).into());
    }
    let (src, dst, part) = (long(path), long(dest), long(&format!("{dest}.parcial")));
    if fs::symlink_metadata(&dst).is_ok() || fs::symlink_metadata(&part).is_ok() {
        return Err(format!("Ya existe {dest}. Revísalo antes de mover otra vez.").into());
    }
    lk(&JOB).total = size * 2;
    let label = |f: &Entry| if f.rel.as_os_str().is_empty() { base(path).to_string() } else { f.rel.to_string_lossy().into_owned() };
    let mut made = vec![];
    let mut copy = || -> Res<()> {
        fs::create_dir_all(dst.parent().ok_or("Destino no válido.")?)?;
        for f in &folders {
            fs::create_dir(at(&part, f))?;
        }
        let mut hashes = vec![];
        for f in &files {
            current(format!("Copiando {}", label(f)));
            made.push(at(&part, &f.rel));
            hashes.push(copy_file(&at(&src, &f.rel), &at(&part, &f.rel))?);
        }
        for (f, hash) in files.iter().zip(&hashes) {
            current(format!("Comprobando {}", label(f)));
            #[cfg(test)]
            tests_hook(&at(&part, &f.rel));
            if file_hash(&at(&part, &f.rel), true)? != *hash {
                return Err(format!("La copia de {} no coincide. El original sigue intacto.", label(f)).into());
            }
        }
        step(0)?;
        fs::rename(&part, &dst)?;
        Ok(())
    };
    if let Err(e) = copy() {
        // Solo se quita la copia incompleta que creó este trabajo.
        for f in &made {
            remove(f);
        }
        prune(&part, &folders);
        return Err(e);
    }
    {
        let mut j = lk(&JOB);
        j.fixed = true;
        j.current = "Quitando el original".into();
    }
    // Lo que cambió mientras se copiaba, o está en uso, se conserva.
    let left = files.iter().filter(|f| {
        let p = at(&src, &f.rel);
        !(stamp(&p) == Some((f.size, f.mtime)) && remove(&p))
    }).count();
    prune(&src, &folders);
    log(json!({"accion": "mover", "ruta": path, "destino": dest, "bytes": size, "quedan": left}));
    if fs::symlink_metadata(&src).is_ok() {
        return Ok(format!("Copiado y comprobado en {dest}. {left} archivos en uso o modificados siguen también en el original."));
    }
    scan::forget(path);
    scan::save_results()?;
    Ok(format!("Movido a {dest}. Liberaste {}.", fmt(size)))
}

#[cfg(test)]
pub static HOOK: Mutex<Option<fn(&Path)>> = Mutex::new(None);
#[cfg(test)]
fn tests_hook(p: &Path) {
    if let Some(f) = *lk(&HOOK) {
        f(p);
    }
}

/// Tamaño y fecha, o None si no existe o es un enlace.
pub fn stamp(path: &Path) -> Option<(u64, i64)> {
    fs::symlink_metadata(path).ok().filter(|st| !is_link(st) && st.is_file()).map(|st| (st.len(), nanos(st.modified())))
}
