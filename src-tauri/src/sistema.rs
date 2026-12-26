//! Todo lo que depende del sistema operativo.
use crate::common::*;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, Metadata};
use std::path::Path;
use std::process::Command;

pub const OS: &str = if cfg!(windows) { "Windows" } else if cfg!(target_os = "macos") { "macOS" } else { "Linux" };

// ---------- Discos ----------

#[derive(Serialize, Clone, Debug)]
pub struct Drive {
    pub root: String,
    pub label: String,
    pub fs: String,
    pub total: u64,
    pub used: u64,
    pub free: u64,
    /// Otros puntos de montaje del mismo disco (subvolúmenes).
    #[serde(skip)]
    pub mounts: Vec<String>,
}

fn all_disks() -> sysinfo::Disks {
    sysinfo::Disks::new_with_refreshed_list_specifics(sysinfo::DiskRefreshKind::nothing().with_storage())
}

pub fn mount_points() -> Vec<String> {
    all_disks().iter().map(|d| d.mount_point().to_string_lossy().into_owned()).collect()
}

fn wanted(root: &str, fs: &str) -> bool {
    if cfg!(windows) {
        return true;
    }
    let bad_fs = ["squashfs", "overlay", "tmpfs", "devtmpfs", "ramfs", "efivarfs", "iso9660", "nfs", "nfs4", "cifs", "smbfs", "smb3",
                  "afpfs", "webdav", "autofs", "devfs", "9p", "fuse.sshfs", "fuse.portal", "fuse.rclone"];
    let bad = ["/boot", "/snap", "/var/lib", "/var/snap", "/System/Volumes", "/private/var/vm", "/.snapshots", "/timeshift", "/dev",
               "/proc", "/sys", "/etc"];
    !bad_fs.contains(&fs) && !bad.iter().any(|b| inside(root, b)) && (!inside(root, "/run") || inside(root, "/run/media"))
}

pub fn drives() -> Vec<Drive> {
    let mut groups: BTreeMap<String, Drive> = BTreeMap::new();
    for d in all_disks().iter() {
        let root = d.mount_point().to_string_lossy().into_owned();
        let fs = d.file_system().to_string_lossy().into_owned();
        if d.total_space() == 0 || (cfg!(windows) && d.is_removable()) || !wanted(&root, &fs) {
            continue;
        }
        let name = d.name().to_string_lossy().into_owned();
        let label = if cfg!(windows) { name.clone() } else if root == "/" { "Sistema".into() } else { base(&root).to_string() };
        let (total, free) = (d.total_space(), d.available_space());
        // En Linux varias carpetas pueden ser el mismo disco: se agrupan bajo la más corta.
        let key = if cfg!(target_os = "linux") { name } else { root.clone() };
        let new = Drive { mounts: vec![root.clone()], root, label, fs, total, used: total.saturating_sub(free), free };
        match groups.get_mut(&key) {
            None => { groups.insert(key, new); }
            Some(old) => {
                let mut mounts = std::mem::take(&mut old.mounts);
                mounts.extend(new.mounts.iter().cloned());
                if new.root.len() < old.root.len() {
                    *old = new;
                }
                old.mounts = mounts;
            }
        }
    }
    let mut out: Vec<Drive> = groups.into_values().collect();
    out.sort_by(|a, b| a.root.cmp(&b.root));
    out
}

// ---------- Archivos ----------

/// Enlace, junction o archivo que solo está en la nube.
pub fn is_link(st: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        st.file_attributes() & 0x400 != 0
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        st.file_type().is_symlink() || st.st_flags() & 0x4000_0000 != 0
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    st.file_type().is_symlink()
}

/// (disco, número de archivo, cantidad de nombres)
#[cfg(windows)]
pub fn file_id(path: &Path) -> Option<(u64, u64, u64)> {
    use std::os::windows::fs::OpenOptionsExt;
    // Sin permiso de lectura: solo consulta datos. No sigue enlaces.
    let f = fs::OpenOptions::new().access_mode(0).share_mode(7).custom_flags(0x0220_0000).open(path).ok()?;
    let i = winapi_util::file::information(&f).ok()?;
    Some((i.volume_serial_number(), i.file_index(), i.number_of_links()))
}
#[cfg(unix)]
pub fn file_id(path: &Path) -> Option<(u64, u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let st = fs::symlink_metadata(path).ok()?;
    Some((st.dev(), st.ino(), st.nlink()))
}

/// Borra un archivo; en Windows también si es de solo lectura.
pub fn remove(path: &Path) -> bool {
    fs::remove_file(path).is_ok() || remove_readonly(path)
}
#[cfg(windows)]
fn remove_readonly(path: &Path) -> bool {
    let Ok(st) = fs::symlink_metadata(path) else { return false };
    let mut p = st.permissions();
    if !p.readonly() {
        return false;
    }
    #[allow(clippy::permissions_set_readonly_false)]
    p.set_readonly(false);
    if fs::set_permissions(path, p.clone()).is_err() {
        return false;
    }
    let done = fs::remove_file(path).is_ok();
    if !done {
        p.set_readonly(true);
        let _ = fs::set_permissions(path, p);
    }
    done
}
#[cfg(unix)]
fn remove_readonly(_: &Path) -> bool {
    false
}

// ---------- Procesos y memoria ----------

/// Nombres de programas abiertos, en minúsculas y sin «.exe». Vacío si no se pudo consultar.
pub fn running() -> HashSet<String> {
    let mut s = sysinfo::System::new();
    s.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    s.processes().values().map(|p| {
        let n = p.name().to_string_lossy().to_lowercase();
        n.strip_suffix(".exe").unwrap_or(&n).to_string()
    }).collect()
}

#[cfg(windows)]
pub fn ram() -> u64 {
    let mut s = sysinfo::System::new();
    s.refresh_memory();
    s.total_memory()
}

// ---------- Papelera ----------

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// (bytes, elementos) de la papelera de un disco, o de todos.
#[cfg(windows)]
pub fn trash_info(root: Option<&str>) -> (u64, u64) {
    use windows_sys::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};
    let root = root.map(wide);
    let mut i: SHQUERYRBINFO = unsafe { std::mem::zeroed() };
    i.cbSize = std::mem::size_of::<SHQUERYRBINFO>() as u32;
    let code = unsafe { SHQueryRecycleBinW(root.as_ref().map_or(std::ptr::null(), |r| r.as_ptr()), &mut i) };
    if code == 0 { (i.i64Size as u64, i.i64NumItems as u64) } else { (0, 0) }
}
#[cfg(unix)]
pub fn trash_info(_: Option<&str>) -> (u64, u64) {
    let dir = trash_dir();
    let items = fs::read_dir(&dir).map(|d| d.flatten().filter(|e| e.file_name() != ".DS_Store").count()).unwrap_or(0);
    if items == 0 { (0, 0) } else { (crate::actions::survey(&dir, 4).size, items as u64) }
}
/// Vacía la papelera de un disco, sin preguntar.
#[cfg(windows)]
pub fn empty_trash(root: &str) -> Res<()> {
    use windows_sys::Win32::UI::Shell::{SHEmptyRecycleBinW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND};
    let code = unsafe { SHEmptyRecycleBinW(std::ptr::null_mut(), wide(root).as_ptr(), SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND) };
    if code == 0 { Ok(()) } else { Err("Windows no pudo vaciar la papelera.".into()) }
}
#[cfg(target_os = "linux")]
pub fn empty_trash(_: &str) -> Res<()> {
    let all = trash::os_limited::list().map_err(|e| e.to_string())?;
    trash::os_limited::purge_all(all).map_err(|e| format!("No se pudo vaciar la papelera: {e}").into())
}
#[cfg(target_os = "macos")]
pub fn empty_trash(_: &str) -> Res<()> {
    let ok = child("osascript").args(["-e", "tell application \"Finder\" to empty trash"]).output()?.status.success();
    if ok { Ok(()) } else { Err("macOS no dejó vaciar la papelera. Vacíala desde el Dock.".into()) }
}

#[cfg(unix)]
fn trash_dir() -> String {
    if cfg!(target_os = "macos") {
        join(&home(), ".Trash")
    } else {
        dirs::data_dir().map(|d| d.join("Trash/files").to_string_lossy().into_owned()).unwrap_or_default()
    }
}

/// Capacidad de la papelera del disco; 0 si está desactivada, None si no se sabe.
#[cfg(windows)]
fn trash_limit(root: &str) -> Option<u64> {
    use windows_sys::Win32::Storage::FileSystem::GetVolumeNameForVolumeMountPointW;
    let mut name = [0u16; 64];
    if unsafe { GetVolumeNameForVolumeMountPointW(wide(root).as_ptr(), name.as_mut_ptr(), 64) } == 0 {
        return None;
    }
    let name = String::from_utf16_lossy(&name);
    let guid = &name[name.find('{')?..=name.find('}')?];
    let key = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{guid}")).ok()?;
    if key.get_value::<u32, _>("NukeOnDelete").ok()? != 0 {
        return Some(0);
    }
    Some(key.get_value::<u32, _>("MaxCapacity").ok()? as u64 * MB)
}

/// Motivo por el que el sistema no podría guardarlo en la papelera, o cadena vacía.
#[cfg(windows)]
pub fn trash_reason(path: &str, size: u64) -> String {
    let root = &path[..3];
    let short = &path[..2];
    let used = trash_info(Some(root)).0;
    match trash_limit(root) {
        None => "No se pudo comprobar la papelera de este disco.".into(),
        Some(0) => "La papelera está desactivada en este disco: se borraría para siempre.".into(),
        Some(l) if size > l => format!("Pesa {} y la papelera de {short} admite {}: Windows lo borraría para siempre. \
            Muévelo a otro disco o envía partes más pequeñas.", fmt(size), fmt(l)),
        Some(l) if used + size > l => format!("La papelera de {short} no tiene sitio ({} usados de {}). Vacíala primero.", fmt(used), fmt(l)),
        _ => String::new(),
    }
}
#[cfg(unix)]
pub fn trash_reason(_: &str, _: u64) -> String {
    String::new()
}

/// Envía a la papelera. Devuelve si se confirmó que quedó allí.
pub fn send_to_trash(path: &str) -> Res<bool> {
    #[cfg(windows)]
    {
        let before = trash_info(Some(&path[..3])).1;
        trash::delete(path).map_err(|_| "Windows no pudo moverlo. Cierra los programas que lo estén usando.")?;
        Ok(trash_info(Some(&path[..3])).1 > before)
    }
    #[cfg(unix)]
    {
        #[allow(unused_mut)]
        let mut ctx = trash::TrashContext::new();
        #[cfg(target_os = "macos")]
        {
            use trash::macos::{DeleteMethod, TrashContextExtMacos};
            ctx.set_delete_method(DeleteMethod::NsFileManager);
        }
        ctx.delete(path).map_err(|e| format!("El sistema no pudo enviarlo a la papelera: {e}"))?;
        Ok(true)
    }
}

// ---------- Programas instalados ----------

#[derive(Serialize, Default, Clone)]
pub struct Program {
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub size: u64,
    pub drive: String,
    pub date: String,
    #[serde(skip)]
    #[cfg_attr(not(windows), allow(dead_code))]
    pub place: String,
}

#[cfg(windows)]
fn uninstall_entries() -> Vec<Program> {
    use winreg::enums::*;
    const KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    let mut out = vec![];
    for (hive, flag) in [(HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY), (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY), (HKEY_CURRENT_USER, 0)] {
        let Ok(root) = winreg::RegKey::predef(hive).open_subkey_with_flags(KEY, KEY_READ | flag) else { continue };
        for name in root.enum_keys().flatten() {
            let Ok(k) = root.open_subkey(&name) else { continue };
            let get = |n: &str| k.get_value::<String, _>(n).unwrap_or_default().trim().to_string();
            let name = get("DisplayName");
            if name.is_empty() {
                continue;
            }
            let hidden = k.get_value::<u32, _>("SystemComponent").unwrap_or(0) == 1 || !get("ParentKeyName").is_empty();
            let date = get("InstallDate");
            out.push(Program {
                publisher: get("Publisher"),
                version: get("DisplayVersion"),
                size: k.get_value::<u32, _>("EstimatedSize").unwrap_or(0) as u64 * 1024,
                date: if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) {
                    format!("{}-{}-{}", &date[..4], &date[4..6], &date[6..])
                } else { String::new() },
                place: get("InstallLocation").trim_matches(['"', ' ']).to_string(),
                drive: if hidden { "-".into() } else { String::new() },
                name,
            });
        }
    }
    out
}

/// Carpeta (normalizada) -> programa instalado en ella.
pub fn program_folders() -> HashMap<String, String> {
    #[cfg(windows)]
    {
        // Leer el registro tarda; una lista de sugerencias lo pide decenas de veces seguidas.
        static LAST: std::sync::Mutex<Option<(std::time::Instant, HashMap<String, String>)>> = std::sync::Mutex::new(None);
        let mut last = lk(&LAST);
        if let Some((_, all)) = last.as_ref().filter(|l| l.0.elapsed().as_secs() < 10) {
            return all.clone();
        }
        let all: HashMap<String, String> = uninstall_entries().into_iter().filter(|p| p.place.len() > 3 && Path::new(&p.place).is_absolute())
            .map(|p| (norm(&p.place), p.name)).collect();
        *last = Some((std::time::Instant::now(), all.clone()));
        all
    }
    #[cfg(unix)]
    HashMap::new()
}

/// `sizes`: tamaño de cada carpeta analizada, por ruta normalizada.
pub fn programs(sizes: &HashMap<String, u64>) -> Vec<Program> {
    #[allow(unused_mut)]
    let mut out: Vec<Program> = vec![];
    #[cfg(windows)]
    {
        let mut found: HashMap<(String, String), Program> = HashMap::new();
        for mut p in uninstall_entries().into_iter().filter(|p| p.drive.is_empty()) {
            if p.place.len() > 3 {
                p.size = p.size.max(sizes.get(&norm(&p.place)).copied().unwrap_or(0));
                p.drive = p.place.chars().take(2).collect::<String>().to_uppercase();
            }
            let key = (p.name.clone(), p.version.clone());
            if found.get(&key).is_none_or(|o| o.size < p.size) {
                found.insert(key, p);
            }
        }
        out = found.into_values().collect();
    }
    #[cfg(target_os = "macos")]
    for dir in ["/Applications".to_string(), join(&home(), "Applications")] {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = e.path();
            if path.extension().is_none_or(|x| x != "app") {
                continue;
            }
            let info = plist::Value::from_file(path.join("Contents/Info.plist")).ok();
            let get = |k: &str| info.as_ref().and_then(|v| v.as_dictionary()?.get(k)?.as_string().map(str::to_string)).unwrap_or_default();
            out.push(Program {
                name: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
                publisher: get("CFBundleIdentifier"), version: get("CFBundleShortVersionString"),
                size: sizes.get(&norm(&path.to_string_lossy())).copied().unwrap_or(0), ..Default::default()
            });
        }
    }
    #[cfg(target_os = "linux")]
    {
        let _ = sizes;
        let run = |cmd: &str, args: &[&str]| {
            child(cmd).args(args).env("LC_ALL", "C").output().ok().filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
        };
        let table = |text: String, unit: u64| -> Vec<Program> {
            text.lines().filter_map(|l| {
                let f: Vec<&str> = l.split('\t').collect();
                (f.len() == 4).then(|| Program {
                    name: f[0].into(), version: f[1].into(), size: f[2].parse::<u64>().unwrap_or(0) * unit, publisher: f[3].into(),
                    ..Default::default()
                })
            }).collect()
        };
        out = table(run("dpkg-query", &["-W", "-f", "${Package}\t${Version}\t${Installed-Size}\t${Maintainer}\n"]), 1024);
        if out.is_empty() {
            out = table(run("rpm", &["-qa", "--qf", "%{NAME}\t%{VERSION}\t%{SIZE}\t%{VENDOR}\n"]), 1);
        }
        if out.is_empty() {
            for block in run("pacman", &["-Qi"]).split("\n\n") {
                let get = |k: &str| block.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_once(" : ")).map(|x| x.1.trim().to_string()).unwrap_or_default();
                let size = get("Installed Size");
                let (n, unit) = size.split_once(' ').unwrap_or(("0", ""));
                let unit = match unit { "KiB" => 1024, "MiB" => MB, "GiB" => GB, _ => 1 };
                if !get("Name").is_empty() {
                    out.push(Program { name: get("Name"), version: get("Version"), size: (n.parse::<f64>().unwrap_or(0.0) * unit as f64) as u64,
                                       publisher: get("Packager"), ..Default::default() });
                }
            }
        }
    }
    out.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
    out
}

// ---------- Abrir cosas ----------

/// Proceso hijo sin consola y, dentro de un AppImage, sin las librerías del AppImage.
pub fn child(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    #[cfg(target_os = "linux")]
    if std::env::var_os("APPDIR").is_some() {
        for v in ["LD_LIBRARY_PATH", "LD_PRELOAD", "GTK_PATH", "GTK_EXE_PREFIX", "GTK_DATA_PREFIX", "GTK_IM_MODULE_FILE", "GDK_PIXBUF_MODULE_FILE",
                  "GIO_EXTRA_MODULES", "GSETTINGS_SCHEMA_DIR", "PYTHONHOME", "PYTHONPATH", "GDK_BACKEND"] {
            c.env_remove(v);
        }
    }
    c
}

#[cfg(windows)]
fn shell_open(verb: &str, file: &str, args: &str, wait: bool) -> Option<usize> {
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    let (verb, file, args) = (wide(verb), wide(file), wide(args));
    let mut i: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    i.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    i.fMask = if wait { SEE_MASK_NOCLOSEPROCESS } else { 0 };
    i.lpVerb = verb.as_ptr();
    i.lpFile = file.as_ptr();
    i.lpParameters = args.as_ptr();
    i.nShow = if wait { 0 } else { 1 };
    (unsafe { ShellExecuteExW(&mut i) } != 0).then_some(i.hProcess as usize)
}

/// Lanza este programa como administrador. None si el usuario no aceptó.
#[cfg(windows)]
pub fn run_elevated(args: &str) -> Option<Elevated> {
    let exe = std::env::current_exe().ok()?;
    shell_open("runas", &exe.to_string_lossy(), args, true).filter(|h| *h != 0).map(Elevated)
}
#[cfg(windows)]
pub struct Elevated(usize);
#[cfg(windows)]
impl Elevated {
    /// Espera hasta `ms` y devuelve si ya terminó.
    pub fn ended(&self, ms: u32) -> bool {
        unsafe { windows_sys::Win32::System::Threading::WaitForSingleObject(self.0 as _, ms) == 0 }
    }
}
#[cfg(windows)]
impl Drop for Elevated {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0 as _) };
    }
}

/// Muestra el archivo en el explorador del sistema. Nunca lo ejecuta.
pub fn reveal(path: &str) -> Res<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        Command::new("explorer").raw_arg(format!("/select,\"{path}\"")).spawn()?;
    }
    #[cfg(target_os = "macos")]
    child("open").arg("-R").arg(path).spawn()?;
    #[cfg(target_os = "linux")]
    child("xdg-open").arg(parent(path)).spawn().map_err(|_| "No se encontró xdg-open para abrir la carpeta.")?;
    Ok(())
}

/// Pantallas del sistema que la interfaz puede abrir. Comandos fijos.
pub fn tools() -> &'static [&'static str] {
    if cfg!(windows) { &["apps", "storage", "recycle", "advanced", "cleanmgr", "dism"] }
    else if cfg!(target_os = "macos") { &["apps", "storage", "recycle"] } else { &["recycle"] }
}

pub fn open_tool(id: &str) -> Res<()> {
    #[cfg(windows)]
    {
        let (verb, file, args) = match id {
            "apps" => ("open", "ms-settings:appsfeatures", ""),
            "storage" => ("open", "ms-settings:storagesense", ""),
            "recycle" => ("open", "shell:RecycleBinFolder", ""),
            "advanced" => ("open", "SystemPropertiesAdvanced.exe", ""),
            "cleanmgr" => ("runas", "cleanmgr.exe", ""),
            "dism" => ("runas", "cmd.exe", "/k Dism.exe /Online /Cleanup-Image /StartComponentCleanup"),
            _ => return Err("No existe.".into()),
        };
        shell_open(verb, file, args, false).ok_or("Windows no abrió la herramienta. ¿Rechazaste el permiso?")?;
    }
    #[cfg(target_os = "macos")]
    child("open").arg(match id {
        "apps" => "/Applications".to_string(),
        "storage" => "x-apple.systempreferences:com.apple.settings.Storage".to_string(),
        "recycle" => trash_dir(),
        _ => return Err("No existe.".into()),
    }).spawn()?;
    #[cfg(target_os = "linux")]
    {
        if id != "recycle" {
            return Err("No existe.".into());
        }
        child("xdg-open").arg("trash:///").spawn().map_err(|_| "No se encontró xdg-open.")?;
    }
    Ok(())
}
