//! Tipos y utilidades compartidas.
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MB: u64 = 1 << 20;
pub const GB: u64 = 1 << 30;
pub const DAY: i64 = 86400;
pub const SEP: char = std::path::MAIN_SEPARATOR;

/// Motivo por el que algo no se hizo.
#[derive(Debug)]
pub enum Fail {
    Cancelled,
    Msg(String),
}

pub type Res<T> = Result<T, Fail>;

impl From<io::Error> for Fail {
    fn from(e: io::Error) -> Self {
        Fail::Msg(format!("El sistema devolvió un error: {e}"))
    }
}
impl From<String> for Fail {
    fn from(s: String) -> Self {
        Fail::Msg(s)
    }
}
impl From<&str> for Fail {
    fn from(s: &str) -> Self {
        Fail::Msg(s.into())
    }
}
impl Fail {
    pub fn text(self) -> String {
        match self {
            Fail::Cancelled => "Cancelado.".into(),
            Fail::Msg(s) => s,
        }
    }
}

/// Bloquea un mutex aunque otro hilo haya fallado con él tomado.
pub fn lk<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn nanos(t: io::Result<SystemTime>) -> i64 {
    t.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_nanos() as i64).unwrap_or(0)
}

pub fn fmt(n: u64) -> String {
    if n >= GB {
        format!("{:.1} GB", n as f64 / GB as f64)
    } else {
        format!("{} MB", (n as f64 / MB as f64).round())
    }
}

/// Resuelve «.» y «..» sin tocar el disco.
pub fn clean_path(path: &str) -> PathBuf {
    let mut out = PathBuf::new();
    for c in Path::new(path).components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// Forma comparable de una ruta. Windows y macOS no distinguen mayúsculas.
pub fn norm(path: &str) -> String {
    let p = clean_path(path).to_string_lossy().into_owned();
    if cfg!(target_os = "linux") { p } else { p.to_lowercase() }
}

/// Ambas rutas deben venir de `norm`.
pub fn inside(child: &str, parent: &str) -> bool {
    child == parent || child.starts_with(&format!("{}{SEP}", parent.trim_end_matches(SEP)))
}

pub fn join(base: &str, name: &str) -> String {
    if base.ends_with(SEP) { format!("{base}{name}") } else { format!("{base}{SEP}{name}") }
}

pub fn parent(path: &str) -> &str {
    Path::new(path).parent().and_then(Path::to_str).unwrap_or("")
}

pub fn base(path: &str) -> &str {
    Path::new(path).file_name().and_then(|n| n.to_str()).unwrap_or(path)
}

/// Ruta para las llamadas al sistema: en Windows admite rutas largas y nombres raros.
pub fn long(path: &str) -> PathBuf {
    if cfg!(windows) && !path.starts_with(r"\\") { PathBuf::from(format!(r"\\?\{path}")) } else { path.into() }
}

/// La ruta no pasa por ningún enlace.
pub fn real_path(path: &str) -> bool {
    std::fs::canonicalize(path).is_ok_and(|p| {
        let p = p.to_string_lossy();
        norm(p.strip_prefix(r"\\?\").unwrap_or(&p)) == norm(path)
    })
}

pub fn home() -> String {
    dirs::home_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Carpeta donde la app guarda análisis, historial y ajustes.
pub fn data_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::var_os("LIMPIADOR_DATOS").map(PathBuf::from).unwrap_or_else(|| {
            dirs::data_local_dir().unwrap_or_else(std::env::temp_dir).join("limpiador-de-disco")
        });
        #[cfg(test)]
        let dir = {
            let _ = dir;
            std::env::temp_dir().join(format!("limpiador-datos-{}", std::process::id()))
        };
        let _ = std::fs::create_dir_all(&dir);
        dir
    })
}

pub fn write_json<T: serde::Serialize>(path: &Path, data: &T) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    {
        let mut f = io::BufWriter::new(std::fs::File::create(&tmp)?);
        serde_json::to_writer(&mut f, data)?;
        io::Write::flush(&mut f)?;
    }
    std::fs::rename(tmp, path)
}

pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}
