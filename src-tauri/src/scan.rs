//! Análisis de discos. Solo lee: nunca modifica nada del disco analizado.
use crate::common::*;
use crate::rules::{kind_of, type_of};
use crate::sistema::{self, drives, file_id, is_link};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{LazyLock, Mutex};
use std::time::{Instant, SystemTime};

/// En pruebas y demostraciones se detallan también los archivos pequeños.
fn tiny() -> bool {
    cfg!(test) || (cfg!(debug_assertions) && std::env::var_os("LIMPIADOR_DEMO").is_some())
}
/// Carpetas más pequeñas no se detallan.
fn tree_min() -> u64 {
    if tiny() { 1 } else { 50 * MB }
}
/// Archivos que se guardan para buscar duplicados.
fn keep_file() -> u64 {
    if tiny() { 1 } else { 20 * MB }
}

#[derive(Serialize, Clone, Default)]
pub struct Progress {
    pub running: bool,
    pub queue: Vec<String>,
    pub drive: String,
    pub bytes: u64,
    pub used: u64,
    pub files: u64,
    pub current: String,
    pub started: i64,
    pub error: String,
    pub fast: bool,
}

/// (tamaño, ruta, es carpeta)
pub type Kid = (u64, String, bool);

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct Node {
    pub kids: Vec<Kid>,
    pub rest: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Prev {
    pub time: i64,
    pub sizes: HashMap<String, u64>,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct ScanResult {
    pub time: i64,
    pub files: u64,
    pub total: u64,
    pub children: HashMap<String, Node>,
    pub kinds: BTreeMap<String, u64>,
    pub types: BTreeMap<String, u64>,
    /// (tamaño, ruta, modificado)
    pub big: Vec<(u64, String, i64)>,
    #[serde(default)]
    pub fast: bool,
    #[serde(default)]
    pub prev: Option<Prev>,
}

/// Se toma al cambiar de estado o borrar: una sola operación a la vez.
pub static LOCK: Mutex<()> = Mutex::new(());
pub static CANCEL: AtomicBool = AtomicBool::new(false);
pub static PROGRESS: LazyLock<Mutex<Progress>> = LazyLock::new(Default::default);
/// Raíz del disco -> último análisis completo.
pub static RESULTS: LazyLock<Mutex<HashMap<String, ScanResult>>> = LazyLock::new(Default::default);
static LOADED: Mutex<Option<SystemTime>> = Mutex::new(None);

pub struct Item<N> {
    pub name: String,
    pub dir: bool,
    pub size: u64,
    pub mtime: i64,
    pub child: N,
}
pub trait Lister {
    type Node;
    fn list(&mut self, node: &Self::Node) -> Vec<Item<Self::Node>>;
}

struct Walk {
    res: ScanResult,
    bytes: u64,
    shown: Instant,
}

impl Walk {
    fn run<L: Lister>(&mut self, l: &mut L, node: &L::Node, path: &str, depth: u32) -> Res<u64> {
        if CANCEL.load(SeqCst) {
            return Err(Fail::Cancelled);
        }
        if self.shown.elapsed().as_millis() > 200 {
            self.shown = Instant::now();
            let mut p = lk(&PROGRESS);
            (p.files, p.bytes, p.current) = (self.res.files, self.bytes, path.to_string());
        }
        let folder_kind = kind_of(path);
        let (mut total, mut node_out) = (0, Node::default());
        for i in l.list(node) {
            let full = join(path, &i.name);
            let size = if i.dir {
                self.run(l, &i.child, &full, depth + 1)?
            } else {
                self.res.files += 1;
                self.bytes += i.size;
                let kind = match if depth == 1 { kind_of(&full) } else { folder_kind } { "mixto" => "tuyo", k => k };
                *self.res.kinds.entry(kind.into()).or_default() += i.size;
                *self.res.types.entry(type_of(&i.name, kind).into()).or_default() += i.size;
                if i.size >= keep_file() {
                    self.res.big.push((i.size, full.clone(), i.mtime));
                }
                i.size
            };
            total += size;
            if size >= tree_min() {
                node_out.kids.push((size, full, i.dir));
            } else {
                node_out.rest += size;
            }
        }
        if !node_out.kids.is_empty() || depth == 1 {
            node_out.kids.sort_unstable_by(|a, b| b.cmp(a));
            self.res.children.insert(path.to_string(), node_out);
        }
        Ok(total)
    }
}

/// Suma tamaños por carpeta, clase y tipo.
pub fn aggregate<L: Lister>(root: &str, l: &mut L, start: &L::Node) -> Res<ScanResult> {
    let mut w = Walk { res: ScanResult::default(), bytes: 0, shown: Instant::now() };
    w.res.total = w.run(l, start, root, 1)?;
    w.res.big.sort_unstable_by(|a, b| b.cmp(a));
    w.res.time = now();
    Ok(w.res)
}

// ---------- Modo normal: recorre las carpetas ----------

struct Folders {
    /// Archivos con varios nombres: se cuentan una vez.
    seen: HashSet<(u64, u64)>,
    #[cfg(unix)]
    devs: HashSet<u64>,
}

impl Lister for Folders {
    type Node = PathBuf;

    fn list(&mut self, dir: &PathBuf) -> Vec<Item<PathBuf>> {
        let mut out = vec![];
        #[cfg(windows)]
        let (inner, windows) = {
            let s = dir.to_string_lossy().to_lowercase();
            let inner = s.get(7..).unwrap_or("").to_string();
            let windows = inner == "windows" || inner.starts_with("windows\\");
            (inner, windows)
        };
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            // En Windows sale del propio listado; en Unix equivale a lstat. Nunca sigue enlaces.
            let Ok(st) = e.metadata() else { continue };
            if is_link(&st) {
                continue;
            }
            let (path, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
            if st.is_dir() {
                // Restos de actualizaciones: cientos de miles de carpetas casi vacías.
                #[cfg(windows)]
                if inner == "windows\\winsxs" && name.eq_ignore_ascii_case("temp") {
                    continue;
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if !self.devs.contains(&st.dev()) || path.as_os_str() == "/System/Volumes"
                        || (dir.as_os_str() == "/" && matches!(name.as_str(), ".nofollow" | ".resolve" | ".vol")) {
                        continue;
                    }
                }
                out.push(Item { name, dir: true, size: 0, mtime: 0, child: path });
                continue;
            }
            #[allow(unused_mut)]
            let mut size = st.len();
            #[cfg(windows)]
            let linked = windows && size > 0;
            #[cfg(unix)]
            let linked = {
                use std::os::unix::fs::MetadataExt;
                // Los archivos con huecos ocupan menos de lo que dicen medir.
                size = size.min(st.blocks() * 512);
                st.nlink() > 1
            };
            if linked {
                if let Some((dev, ino, names)) = file_id(&path) {
                    if names > 1 && !self.seen.insert((dev, ino)) {
                        size = 0;
                    }
                }
            }
            out.push(Item { name, dir: false, size, mtime: nanos(st.modified()) / 1_000_000_000, child: PathBuf::new() });
        }
        out
    }
}

pub fn scan_tree(root: &str, #[allow(unused)] mounts: &[String]) -> Res<ScanResult> {
    let mut l = Folders {
        seen: HashSet::new(),
        #[cfg(unix)]
        devs: {
            use std::os::unix::fs::MetadataExt;
            let mut all = mounts.to_vec();
            all.push(root.to_string());
            if cfg!(target_os = "macos") && root == "/" {
                all.push("/System/Volumes/Data".into());
            }
            all.iter().filter_map(|m| fs::symlink_metadata(m).ok()).map(|m| m.dev()).collect()
        },
    };
    aggregate(root, &mut l, &long(root))
}

// ---------- Modo rápido (solo Windows) ----------

#[cfg(windows)]
mod fast {
    use super::*;
    use std::path::Path;

    fn file(dir: &Path, letter: char, ext: &str) -> PathBuf {
        dir.join(format!("rapido-{letter}.{ext}"))
    }

    #[derive(Serialize, Deserialize)]
    enum Out {
        Ok(Box<ScanResult>),
        Error(String),
    }

    /// Corre como administrador en otro proceso: lee el índice y deja el resultado en un archivo.
    pub fn helper(letters: &str, dir: &Path) {
        for c in letters.chars() {
            let mut last = Instant::now();
            let res = crate::ntfs::scan(&format!("{c}:\\"), &format!(r"\\.\{c}:"), |pct| {
                if last.elapsed().as_millis() > 700 {
                    last = Instant::now();
                    let _ = fs::write(file(dir, c, "progreso"), pct.to_string());
                }
            });
            let out = match res { Ok(r) => Out::Ok(Box::new(r)), Err(e) => Out::Error(e.text()) };
            let _ = write_json(&file(dir, c, "json"), &out);
        }
    }

    pub fn scan(roots: &[Drive]) -> Res<()> {
        let dir = data_dir();
        lk(&PROGRESS).current = "Esperando tu permiso en la ventana de Windows".into();
        let letters: String = roots.iter().filter_map(|d| d.root.chars().next()).collect();
        for c in letters.chars() {
            for ext in ["json", "progreso"] {
                let _ = fs::remove_file(file(dir, c, ext));
            }
        }
        let helper = sistema::run_elevated(&format!("--rapido {letters} \"{}\"", dir.display()))
            .ok_or("No se dio permiso de administrador. Usa el análisis normal.")?;
        for (d, c) in roots.iter().zip(letters.chars()) {
            begin(d);
            lk(&PROGRESS).current = "Leyendo el índice del disco".into();
            let (done, pct) = (file(dir, c, "json"), file(dir, c, "progreso"));
            while !done.exists() {
                if CANCEL.load(SeqCst) {
                    return Err(Fail::Cancelled);
                }
                let ended = helper.ended(400);
                if let Some(p) = fs::read_to_string(&pct).ok().and_then(|s| s.parse::<f64>().ok()) {
                    lk(&PROGRESS).bytes = (d.used as f64 * p / 100.0) as u64;
                }
                if ended && !done.exists() {
                    return Err("El análisis rápido se cerró antes de terminar.".into());
                }
            }
            let out: Option<Out> = read_json(&done);
            let _ = (fs::remove_file(done), fs::remove_file(pct));
            match out {
                Some(Out::Ok(r)) => install(&d.root, *r, true)?,
                // Discos virtuales, de red o cifrados no dejan leer su índice: se recorren sus carpetas.
                Some(Out::Error(_)) | None => {
                    begin(d);
                    install(&d.root, scan_tree(&d.root, &d.mounts)?, false)?;
                }
            }
        }
        Ok(())
    }
}
#[cfg(windows)]
pub use fast::helper as fast_helper;

// ---------- Resultados ----------

use sistema::Drive;

fn begin(d: &Drive) {
    let mut p = lk(&PROGRESS);
    (p.drive, p.bytes, p.files, p.used, p.current) = (d.root.clone(), 0, 0, d.used, d.root.clone());
}

pub fn folder_sizes(res: &ScanResult) -> HashMap<String, u64> {
    res.children.values().flat_map(|n| &n.kids).filter(|k| k.2).map(|k| (k.1.clone(), k.0)).collect()
}

fn install(root: &str, mut res: ScanResult, fast: bool) -> Res<()> {
    res.fast = fast;
    {
        let mut all = lk(&RESULTS);
        // Solo se comparan análisis del mismo tipo: cada modo cuenta distinto los archivos de Windows.
        if let Some(old) = all.get(root).filter(|o| o.fast == fast) {
            res.prev = Some(Prev { time: old.time, sizes: folder_sizes(old) });
        }
        all.insert(root.to_string(), res);
    }
    lk(&PROGRESS).queue.retain(|r| r != root);
    save_results()
}

pub fn run_scan(roots: &[Drive], fast: bool) {
    let work = || -> Res<()> {
        #[cfg(windows)]
        if fast {
            return fast::scan(roots);
        }
        let _ = fast;
        for d in roots {
            begin(d);
            install(&d.root, scan_tree(&d.root, &d.mounts)?, false)?;
        }
        Ok(())
    };
    let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
    let mut p = lk(&PROGRESS);
    match out {
        Ok(Err(Fail::Msg(e))) => p.error = e,
        Err(_) => p.error = "El análisis falló por un error interno.".into(),
        _ => {}
    }
    p.running = false;
    p.queue.clear();
    p.drive.clear();
    p.current.clear();
}

fn results_file() -> PathBuf {
    data_dir().join("analisis.json")
}
fn stamp() -> Option<SystemTime> {
    fs::metadata(results_file()).ok()?.modified().ok()
}

pub fn save_results() -> Res<()> {
    write_json(&results_file(), &*lk(&RESULTS))?;
    *lk(&LOADED) = stamp();
    Ok(())
}

/// Carga el último análisis; también recoge el que haya hecho la revisión automática.
pub fn load_results() {
    let at = stamp();
    if at.is_none() || at == *lk(&LOADED) || lk(&PROGRESS).running {
        return;
    }
    if let Some(data) = read_json(&results_file()) {
        *lk(&RESULTS) = data;
        *lk(&LOADED) = at;
    }
}

pub fn start_scan(wanted: &[String], fast: bool) -> bool {
    let roots: Vec<Drive> = drives().into_iter()
        .filter(|d| wanted.contains(&d.root) && (!fast || (cfg!(windows) && d.fs == "NTFS"))).collect();
    {
        let _guard = lk(&LOCK);
        let mut p = lk(&PROGRESS);
        if p.running || roots.is_empty() {
            return false;
        }
        CANCEL.store(false, SeqCst);
        *p = Progress { running: true, queue: roots.iter().map(|d| d.root.clone()).collect(), started: now(), fast,
                        drive: roots[0].root.clone(), used: roots[0].used, ..Default::default() };
    }
    // Pila amplia: hay carpetas con cientos de niveles.
    std::thread::Builder::new().stack_size(128 << 20).spawn(move || run_scan(&roots, fast)).map_err(|_| lk(&PROGRESS).running = false).is_ok()
}

#[derive(Serialize)]
pub struct Change {
    pub path: String,
    pub delta: i64,
}
#[derive(Serialize)]
pub struct Growth {
    pub since: i64,
    pub items: Vec<Change>,
}

/// Carpetas que más cambiaron. Muestra la más profunda que explica el cambio.
pub fn growth(res: &ScanResult) -> Option<Growth> {
    let prev = res.prev.as_ref()?;
    let delta: HashMap<String, i64> = folder_sizes(res).into_iter()
        .map(|(p, s)| { let d = s as i64 - prev.sizes.get(&p).copied().unwrap_or(0) as i64; (p, d) }).collect();
    let mut items: Vec<Change> = delta.iter().filter(|(p, d)| {
        d.unsigned_abs() >= 200 * MB && !res.children.get(*p).is_some_and(|n| n.kids.iter().any(|k| {
            k.2 && delta.get(&k.1).copied().unwrap_or(0).unsigned_abs() as f64 >= d.unsigned_abs() as f64 * 0.7
        }))
    }).map(|(p, d)| Change { path: p.clone(), delta: *d }).collect();
    items.sort_by_key(|c| std::cmp::Reverse(c.delta.unsigned_abs()));
    items.truncate(8);
    Some(Growth { since: prev.time, items })
}

/// Raíz del disco analizado que contiene la ruta.
pub fn root_of<'a>(all: &'a HashMap<String, ScanResult>, path: &str) -> Option<&'a String> {
    all.keys().filter(|r| path == r.as_str() || path.starts_with(&join(r, ""))).max_by_key(|r| r.len())
}

fn entry_in(res: &ScanResult, path: &str) -> Option<Kid> {
    res.children.get(parent(path)).and_then(|n| n.kids.iter().find(|k| k.1 == path)).cloned()
        .or_else(|| res.big.iter().find(|b| b.1 == path).map(|b| (b.0, path.to_string(), false)))
        .or_else(|| res.children.get(path).map(|n| (n.rest, path.to_string(), true)))
}

/// La entrada si la ruta salió en un análisis.
pub fn entry(path: &str) -> Option<Kid> {
    let all = lk(&RESULTS);
    entry_in(all.get(root_of(&all, path)?)?, path)
}

/// Quita del análisis algo que ya no está, sin volver a recorrer el disco.
pub fn forget(path: &str) {
    let mut all = lk(&RESULTS);
    let Some(root) = root_of(&all, path).cloned() else { return };
    let Some(res) = all.get_mut(&root) else { return };
    let Some(item) = entry_in(res, path) else { return };
    let (size, within) = (item.0, join(path, ""));
    if let Some(here) = res.children.get_mut(parent(path)) {
        match here.kids.iter().position(|k| *k == item) {
            Some(i) => { here.kids.remove(i); }
            None => here.rest = here.rest.saturating_sub(size),
        }
    }
    let mut up = parent(path).to_string();
    while up.len() > root.len() {
        let above = parent(&up).to_string();
        if let Some(n) = res.children.get_mut(&above) {
            for k in n.kids.iter_mut().filter(|k| k.1 == up) {
                k.0 = k.0.saturating_sub(size);
            }
            n.kids.sort_unstable_by(|a, b| b.cmp(a));
        }
        up = above;
    }
    let gone = |p: &str| p == path || p.starts_with(&within);
    res.children.retain(|p, _| !gone(p));
    for (s, p, _) in res.big.iter().filter(|b| gone(&b.1)) {
        if let Some(t) = res.types.get_mut(type_of(p, kind_of(p))) {
            *t = t.saturating_sub(*s);
        }
    }
    res.big.retain(|b| !gone(&b.1));
    if let Some(k) = res.kinds.get_mut(kind_of(path)) {
        *k = k.saturating_sub(size);
    }
    res.total = res.total.saturating_sub(size);
}
