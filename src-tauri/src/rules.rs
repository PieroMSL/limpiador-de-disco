//! Qué se puede limpiar y cómo se clasifica cada carpeta.
use crate::common::*;
use crate::sistema::is_link;
use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

#[derive(Default)]
pub struct Category {
    pub id: &'static str,
    pub name: &'static str,
    pub paths: Vec<String>,
    pub min_age: i64,
    /// No se limpia mientras alguno de estos programas esté abierto.
    pub process: &'static [&'static str],
    /// No se limpia mientras exista este archivo.
    pub lock: Option<String>,
    pub why: &'static str,
    pub effect: &'static str,
}

fn text(p: PathBuf) -> String {
    p.to_string_lossy().into_owned()
}

fn env_or(var: &str, other: PathBuf) -> PathBuf {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or(other)
}

/// Cachés de cada perfil de un navegador basado en Chromium.
fn chromium(base: PathBuf) -> Vec<String> {
    let mut profiles = vec!["Default".to_string()];
    for e in fs::read_dir(&base).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("Profile ") {
            profiles.push(name);
        }
    }
    profiles.iter().flat_map(|p| {
        [text(base.join(p).join("Cache").join("Cache_Data")), text(base.join(p).join("Code Cache"))]
    }).collect()
}

fn firefox(base: PathBuf) -> Vec<String> {
    fs::read_dir(base).into_iter().flatten().flatten().map(|e| text(e.path().join("cache2"))).collect()
}

pub static CATEGORIES: LazyLock<Vec<Category>> = LazyLock::new(|| {
    const WEB: (&str, &str) = ("Copias de páginas visitadas. No incluye contraseñas, historial ni sesiones.",
                               "Las páginas cargan más lento la primera vez.");
    let (Some(home), Some(cache)) = (dirs::home_dir(), dirs::cache_dir()) else { return vec![] };
    let win = cfg!(windows);
    let mac = cfg!(target_os = "macos");
    let pick = |w: PathBuf, m: PathBuf, l: PathBuf| if win { w } else if mac { m } else { l };
    let web = |id, name, paths, process| Category { id, name, paths, process, why: WEB.0, effect: WEB.1, ..Default::default() };
    let mut out = vec![];

    if win {
        let low = home.join("AppData").join("LocalLow");
        out.push(Category {
            id: "dxcache", name: "Caché de shaders (NVIDIA y DirectX)",
            paths: vec![text(cache.join("NVIDIA").join("DXCache")), text(cache.join("NVIDIA").join("GLCache")),
                        text(cache.join("D3DSCache")), text(low.join("NVIDIA").join("PerDriverVersion").join("DXCache"))],
            why: "Gráficos precalculados de tus juegos.",
            effect: "Se crea de nuevo sola. Los juegos pueden trabarse un poco la primera vez.", ..Default::default()
        });
        out.push(Category {
            id: "temp", name: "Archivos temporales", paths: vec![text(cache.join("Temp"))], min_age: 7 * DAY,
            why: "Restos de instaladores y programas. Solo los de más de 7 días.",
            effect: "Ninguno en el uso normal.", ..Default::default()
        });
    } else if mac {
        out.push(Category {
            id: "xcode", name: "Compilaciones de Xcode",
            paths: vec![text(home.join("Library/Developer/Xcode/DerivedData"))], process: &["xcode", "xcodebuild"],
            why: "Resultados intermedios de tus proyectos de Xcode.",
            effect: "La próxima compilación tarda más.", ..Default::default()
        });
        out.push(Category {
            id: "brew", name: "Descargas de Homebrew", paths: vec![text(cache.join("Homebrew").join("downloads"))],
            process: &["brew"], why: "Paquetes que Homebrew ya instaló.",
            effect: "Reinstalar un paquete lo descarga otra vez.", ..Default::default()
        });
    } else {
        out.push(Category {
            id: "shaders", name: "Caché de shaders (Mesa y NVIDIA)",
            paths: vec![text(cache.join("mesa_shader_cache")), text(cache.join("mesa_shader_cache_db")),
                        text(cache.join("nvidia").join("GLCache")), text(home.join(".nv").join("GLCache"))],
            why: "Gráficos precalculados de tus juegos.",
            effect: "Se crea de nuevo sola. Los juegos pueden trabarse un poco la primera vez.", ..Default::default()
        });
        out.push(Category {
            id: "miniaturas", name: "Miniaturas", paths: vec![text(cache.join("thumbnails"))],
            why: "Vistas previas de fotos y videos en el gestor de archivos.",
            effect: "Se crean de nuevo al abrir cada carpeta.", ..Default::default()
        });
    }
    out.push(Category {
        id: "npm", name: "Caché de npm",
        paths: vec![text(if win { cache.join("npm-cache") } else { home.join(".npm") }.join("_cacache"))],
        why: "Copias de paquetes de Node ya descargados.",
        effect: "La próxima instalación de paquetes los descarga otra vez.", ..Default::default()
    });
    out.push(Category {
        id: "pip", name: "Caché de pip", paths: vec![text(if win { cache.join("pip").join("Cache") } else { cache.join("pip") })],
        why: "Copias de paquetes de Python ya descargados.",
        effect: "La próxima instalación de paquetes los descarga otra vez.", ..Default::default()
    });
    let uv = pick(cache.join("uv").join("cache"), home.join(".cache").join("uv"), cache.join("uv"));
    let custom = env_or("UV_CACHE_DIR", uv.clone());
    let named = custom.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().contains("cache"));
    out.push(Category {
        id: "uv", name: "Caché de uv", paths: vec![text(if named { custom } else { uv })], process: &["uv", "uvx"],
        why: "Copias de paquetes y herramientas de Python descargados por uv.",
        effect: "Las herramientas abiertas con uvx se descargan otra vez al reiniciarlas.", ..Default::default()
    });
    out.push(Category {
        id: "gradle", name: "Caché de Gradle",
        paths: vec![text(env_or("GRADLE_USER_HOME", home.join(".gradle")).join("caches"))],
        process: &["java", "studio64", "studio"],
        why: "Librerías descargadas para compilar aplicaciones Android y Java.",
        effect: "La próxima compilación tarda más y necesita internet.", ..Default::default()
    });
    out.push(web("chrome", "Caché de Google Chrome", chromium(pick(
        cache.join("Google").join("Chrome").join("User Data"), cache.join("Google").join("Chrome"), cache.join("google-chrome"))),
        &["chrome", "google chrome"]));
    out.push(web("brave", "Caché de Brave", chromium(pick(
        cache.join("BraveSoftware").join("Brave-Browser").join("User Data"), cache.join("BraveSoftware").join("Brave-Browser"),
        cache.join("BraveSoftware").join("Brave-Browser"))), &["brave", "brave browser", "brave-browser"]));
    let edge = pick(cache.join("Microsoft").join("Edge").join("User Data"), cache.join("Microsoft Edge"), cache.join("microsoft-edge"));
    out.push(Category {
        lock: win.then(|| text(edge.join("lockfile"))),
        ..web("edge", "Caché de Microsoft Edge", chromium(edge.clone()), &["msedge", "microsoft edge"])
    });
    out.push(web("firefox", "Caché de Firefox", firefox(pick(
        cache.join("Mozilla").join("Firefox").join("Profiles"), cache.join("Firefox").join("Profiles"),
        cache.join("mozilla").join("firefox"))), &["firefox", "firefox-bin", "firefox-esr"]));
    if win || mac {
        out.push(Category {
            id: "dumps", name: "Informes de errores",
            paths: vec![text(if win { cache.join("CrashDumps") } else { home.join("Library/Logs/DiagnosticReports") })],
            why: "Informes de programas que se cerraron por un fallo.",
            effect: "Ninguno, salvo que estés depurando un fallo.", ..Default::default()
        });
    }
    out
});

pub fn category(id: &str) -> Option<&'static Category> {
    CATEGORIES.iter().find(|c| c.id == id)
}

pub fn real_dir(path: &str) -> bool {
    let p = Path::new(path);
    p.is_absolute() && p.is_dir() && real_path(path)
}

/// Archivos que la categoría permite borrar. Nunca sigue enlaces.
pub fn candidates(cat: &Category) -> Vec<(PathBuf, u64)> {
    let now = now();
    let mut out = vec![];
    for root in cat.paths.iter().filter(|p| real_dir(p)) {
        let mut stack = vec![long(root)];
        while let Some(dir) = stack.pop() {
            for e in fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = e.path();
                let Ok(st) = fs::symlink_metadata(&path) else { continue };
                if is_link(&st) {
                    continue;
                }
                if st.is_dir() {
                    stack.push(path);
                } else if st.is_file() {
                    let newest = nanos(st.modified()).max(nanos(st.created())) / 1_000_000_000;
                    if cat.min_age == 0 || now - newest >= cat.min_age {
                        out.push((path, st.len()));
                    }
                }
            }
        }
    }
    out
}

#[derive(serde::Serialize, Default, Debug)]
pub struct Cleaned {
    pub deleted: u64,
    pub freed: u64,
    pub skipped: u64,
}

/// Borra archivo por archivo. Lo que está en uso se omite.
pub fn clean(cat: &Category) -> Cleaned {
    let mut out = Cleaned::default();
    let mut folders = BTreeSet::new();
    for (path, size) in candidates(cat) {
        if crate::sistema::remove(&path) {
            out.deleted += 1;
            out.freed += size;
            folders.extend(path.parent().map(Path::to_path_buf));
        } else {
            out.skipped += 1;
        }
    }
    let roots: HashSet<PathBuf> = cat.paths.iter().map(|p| long(p)).collect();
    // De la más profunda a la menos: remove_dir solo borra carpetas vacías.
    for folder in folders.iter().rev() {
        let mut at = Some(folder.as_path());
        while let Some(dir) = at {
            if roots.contains(dir) || fs::remove_dir(dir).is_err() {
                break;
            }
            at = dir.parent();
        }
    }
    out
}

/// Ante la duda, se bloquea.
pub fn blocked(cat: &Category, procs: &HashSet<String>) -> bool {
    cat.lock.as_ref().is_some_and(|l| fs::symlink_metadata(l).is_ok())
        || (!cat.process.is_empty() && (procs.is_empty() || cat.process.iter().any(|p| procs.contains(*p))))
}

// ---------- Clasificación ----------

/// Carpetas del sistema en la raíz de un disco. En discos externos se protegen las de los tres sistemas.
const WIN_ROOTS: &[&str] = &["windows", "programdata", "$recycle.bin", "system volume information", "recovery", "$extend",
    "$windows.~bt", "$winreagent", "windows.old", "boot", "perflogs", "msocache",
    "pagefile.sys", "hiberfil.sys", "swapfile.sys", "dumpstack.log.tmp"];
const UNIX_ROOTS: &[&str] = &["bin", "boot", "dev", "etc", "lib", "lib32", "lib64", "libx32", "lost+found", "nix", "gnu", "ostree",
    "proc", "root", "run", "sbin", "srv", "swap", "swapfile", "swap.img", "sys", "sysroot", "timeshift", ".snapshots",
    "tmp", "usr", "var"];
const MAC_ROOTS: &[&str] = &["system", "library", "private", "cores", ".vol", ".spotlight-v100", ".fseventsd", ".trashes",
    ".documentrevisions-v100", ".temporaryitems", "network"];
const PROGRAM_DIRS: &[&str] = &["program files", "program files (x86)", "steamapps", "xboxgames", "epic games", "riot games"];
/// Carpetas que son un solo documento: dentro no se toca nada.
const PACKAGES: &[&str] = &[".photoslibrary", ".musiclibrary", ".tvlibrary", ".imovielibrary", ".fcpbundle", ".aplibrary",
    ".logicx", ".band", ".sparsebundle", ".pvm", ".utm"];

pub fn advice(kind: &str) -> &'static str {
    match kind {
        "sistema" => "Parte del sistema. No lo borres a mano.",
        "programas" => "Programa instalado. Desinstálalo, no borres la carpeta.",
        "cache" => "Parece caché. Cierra su programa y revisa el contenido antes de borrar.",
        "apps" => "Datos que guardan tus programas. Puede incluir configuración y partidas.",
        "mixto" => "Mezcla de archivos tuyos y datos de programas. Entra para ver el detalle.",
        _ => "Archivos tuyos. Solo tú sabes si aún los necesitas.",
    }
}

fn cached(part: &str) -> bool {
    // LocalCache de las apps de la Tienda guarda datos y sesiones: no es caché desechable.
    (part.contains("cache") && part != "localcache") || part == "temp" || part == "tmp"
}

fn old_name(name: &str) -> bool {
    [".old", ".viejo", ".bak", ".backup", "_old", "_backup", "-old", "-backup", " - copia", " - copy"].iter().any(|e| name.ends_with(e))
}
/// Copia vieja de los datos de un programa, como «juego.viejo» en AppData.
pub fn old_copy(path: &str) -> bool {
    old_name(&base(path).to_lowercase()) && base(parent(parent(path))).eq_ignore_ascii_case("appdata") && kind_of(path) == "tuyo"
}

/// Dentro de la carpeta de un usuario.
fn user_kind(p: &[&str]) -> &'static str {
    let Some(first) = p.first() else { return "mixto" };
    let any_cache = p.iter().any(|x| cached(x));
    match *first {
        // Respaldo que alguien dejó junto a los datos de programas: el programa ya no lo usa.
        "appdata" if p.len() >= 3 && old_name(p[2]) => "tuyo",
        "appdata" => {
            if p.len() >= 3 && p[1] == "local" && p[2] == "programs" { "programas" }
            else if any_cache { "cache" } else { "apps" }
        }
        "library" if cfg!(target_os = "macos") => {
            if any_cache || p.contains(&"deriveddata") { "cache" } else { "apps" }
        }
        "applications" if cfg!(target_os = "macos") => "programas",
        "snap" if cfg!(target_os = "linux") => "apps",
        x if x.starts_with('.') => {
            if p.starts_with(&[".local", "share", "trash"]) || x == ".trash" { "apps" }
            else if any_cache { "cache" } else { "apps" }
        }
        _ => if any_cache { "cache" } else { "tuyo" },
    }
}

pub fn kind_of(path: &str) -> &'static str {
    let lower = path.to_lowercase();
    #[cfg(test)]
    if let Some(at) = lower.find("limpiador-prueba-") {
        // Las pruebas viven en la carpeta temporal: se clasifican como si estuvieran en un disco propio.
        let tail: Vec<&str> = lower[at..].split(SEP).skip(1).filter(|x| !x.is_empty()).collect();
        return if tail.is_empty() { "tuyo" } else { classify(&tail, true) };
    }
    let parts: Vec<&str> = lower.split(SEP).filter(|x| !x.is_empty()).collect();
    if cfg!(windows) {
        return if parts.len() < 2 { "tuyo" } else { classify(&parts[1..], false) };
    }
    static HOME: LazyLock<String> = LazyLock::new(|| home().to_lowercase());
    if !HOME.is_empty() && inside(&lower, &HOME) {
        let tail: Vec<&str> = lower[HOME.len()..].split(SEP).filter(|x| !x.is_empty()).collect();
        return refine(&tail).unwrap_or_else(|| user_kind(&tail));
    }
    // Discos externos y otras particiones montadas.
    let skip = match parts.as_slice() {
        ["run", "media", _, _, ..] => 4,
        ["media", _, _, ..] => 3,
        ["mnt" | "volumes", _, ..] => 2,
        ["run", "media", ..] | ["media" | "mnt" | "volumes", ..] => return "tuyo",
        _ => 0,
    };
    if parts.len() == skip { "tuyo" } else { classify(&parts[skip..], skip > 0) }
}

/// Reglas que valen en cualquier lugar.
fn refine(p: &[&str]) -> Option<&'static str> {
    if p.iter().any(|x| PROGRAM_DIRS.contains(x) || (cfg!(target_os = "macos") && x.ends_with(".app"))) {
        return Some("programas");
    }
    let within = &p[..p.len().saturating_sub(1)];
    if within.contains(&".git") || within.iter().any(|x| PACKAGES.iter().any(|e| x.ends_with(e))) {
        return Some("apps");
    }
    None
}

fn classify(p: &[&str], external: bool) -> &'static str {
    let win = cfg!(windows);
    let unix = UNIX_ROOTS.contains(&p[0]) || MAC_ROOTS.contains(&p[0]);
    // En un disco externo «Library» o «tmp» pueden ser carpetas tuyas.
    let system = if external {
        WIN_ROOTS.contains(&p[0]) || (unix && !matches!(p[0], "library" | "network" | "tmp"))
    } else if win { WIN_ROOTS.contains(&p[0]) } else { unix };
    if system {
        // /usr/local es donde se instalan programas a mano.
        return if p.len() > 1 && p[0] == "usr" && p[1] == "local" { "programas" } else { "sistema" };
    }
    if !win && matches!(p[0], "opt" | "snap" | "applications") {
        return "programas";
    }
    if let Some(k) = refine(p) {
        return k;
    }
    if matches!(p[0], "users" | "home") {
        if p.len() <= 2 {
            return "mixto";
        }
        if p[1] == "shared" && !win {
            return "apps";
        }
        return user_kind(&p[2..]);
    }
    if p.iter().any(|x| cached(x)) {
        "cache"
    } else if p.contains(&"appdata") {
        "apps"
    } else {
        "tuyo"
    }
}

const TYPES: &[(&str, &str)] = &[
    ("Videos", "mp4 mkv avi mov wmv webm flv m4v mpg"),
    ("Imágenes", "jpg jpeg png gif bmp webp psd tif tiff heic raw svg dds tga"),
    ("Audio", "mp3 wav flac ogg m4a aac wma wem bnk fsb"),
    ("Documentos", "pdf doc docx xls xlsx ppt pptx odt ods odp pages numbers key txt csv epub"),
    ("Comprimidos", "zip rar 7z tar gz bz2 xz zst cab jar tpz tgz whl nupkg"),
    ("Discos virtuales", "iso vhd vhdx vmdk vdi qcow2 img chd cso avd dmg"),
    ("Modelos de IA", "gguf safetensors ckpt pt pth onnx npz"),
    ("Programas", "exe dll msi msix sys apk aab so dylib lib pdb pyd ocx winmd mui a o obj node deb rpm pkg appimage flatpak snap"),
    ("Datos de juegos", "pak ucas utoc vpk wad rpf forge bdt arc assets bundle ress resource rbxl big gcf pck"),
    ("Bases de datos", "db sqlite sqlite3 mdb ldb ibd edb sst log etl evtx wal"),
    ("Código y proyectos", "js ts tsx jsx py pyc java class c cpp h hpp cs rs go dart kt swift json map html css xml md lua luau pack idx rlib"),
];

pub fn type_of(name: &str, kind: &str) -> &'static str {
    static EXT: LazyLock<std::collections::HashMap<&str, &str>> =
        LazyLock::new(|| TYPES.iter().flat_map(|(name, exts)| exts.split(' ').map(|e| (e, *name))).collect());
    if kind == "sistema" {
        return "Sistema";
    }
    let ext = Path::new(name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    EXT.get(ext.as_str()).copied().unwrap_or(match kind {
        "cache" => "Cachés",
        "programas" => "Programas",
        "apps" => "Datos de programas",
        _ => "Otros",
    })
}
