//! Pruebas con archivos reales en la carpeta temporal. Van de una en una: comparten estado.
use crate::actions::{self, check, move_work, stamp, HOOK, JOB, STOP, TEST_ENV};
use crate::common::*;
use crate::rules::{self, kind_of, Category};
use crate::scan::{self, ScanResult, CANCEL, RESULTS};
use crate::{auto, dupes, ntfs, sistema, suggest};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

static ONE: Mutex<()> = Mutex::new(());

struct Box_ {
    dir: PathBuf,
    root: String,
    _one: MutexGuard<'static, ()>,
}

impl Box_ {
    fn new() -> Self {
        let one = lk(&ONE);
        static N: AtomicU32 = AtomicU32::new(0);
        let tmp = fs::canonicalize(std::env::temp_dir()).unwrap();
        let tmp = tmp.to_string_lossy().trim_start_matches(r"\\?\").to_string();
        let dir = Path::new(&tmp).join(format!("limpiador-prueba-{}-{}", std::process::id(), N.fetch_add(1, SeqCst)));
        fs::create_dir_all(&dir).unwrap();
        lk(&RESULTS).clear();
        lk(&TEST_ENV).clear();
        *lk(&HOOK) = None;
        CANCEL.store(false, SeqCst);
        STOP.store(false, SeqCst);
        let root = if cfg!(windows) { tmp[..3].to_string() } else { "/".into() };
        Box_ { dir, root, _one: one }
    }
    fn p(&self, rel: &str) -> String {
        rel.split('/').fold(self.dir.clone(), |d, x| d.join(x)).to_string_lossy().into_owned()
    }
    fn write(&self, rel: &str, data: &[u8]) -> String {
        let p = self.p(rel);
        fs::create_dir_all(parent(&p)).unwrap();
        fs::write(&p, data).unwrap();
        p
    }
    fn rescan(&self) {
        let mut res = scan::scan_tree(&self.dir.to_string_lossy(), &[]).unwrap();
        res.fast = false;
        lk(&RESULTS).insert(self.root.clone(), res);
    }
}
impl Drop for Box_ {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn wait() -> actions::Job {
    for _ in 0..600 {
        let j = lk(&JOB).clone();
        if !j.running {
            return j;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("el trabajo no terminó");
}

fn link(target: &str, at: &str) {
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J", at, target]).output().unwrap().status.success());
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, at).unwrap();
}

fn cat(path: &str) -> Category {
    Category { id: "x", paths: vec![path.into()], ..Default::default() }
}

fn refused(path: &str) -> String {
    check(path).expect_err(path).text()
}

fn exists(p: &str) -> bool {
    Path::new(p).exists()
}

// ---------- Limpieza ----------

#[test]
fn clean_deletes_cache_but_keeps_root_and_neighbours() {
    let b = Box_::new();
    b.write("cache/sub/a.bin", b"1234567890");
    let photo = b.write("fotos/foto.jpg", b"x");
    let out = rules::clean(&cat(&b.p("cache")));
    assert_eq!((out.deleted, out.freed, out.skipped), (1, 10, 0));
    assert!(exists(&b.p("cache")) && !exists(&b.p("cache/sub")) && exists(&photo));
}

#[test]
fn clean_never_follows_links() {
    let b = Box_::new();
    let photo = b.write("fotos/foto.jpg", b"x");
    b.write("cache/a", b"1");
    link(&b.p("fotos"), &b.p("cache/trampa"));
    link(&b.p("fotos"), &b.p("enlace"));
    assert_eq!(rules::clean(&cat(&b.p("cache"))).deleted, 1);
    assert_eq!(rules::clean(&cat(&b.p("enlace"))).deleted, 0);
    assert_eq!(rules::clean(&cat(&b.p("enlace/dentro"))).deleted, 0);
    assert!(exists(&photo));
}

#[test]
fn clean_respects_age_and_rejects_relative_paths() {
    let b = Box_::new();
    let f = b.write("cache/nuevo", b"1");
    assert_eq!(rules::clean(&Category { min_age: DAY, ..cat(&b.p("cache")) }).deleted, 0);
    assert!(exists(&f));
    for p in ["", ".", "cache"] {
        assert!(rules::candidates(&cat(p)).is_empty());
    }
}

#[test]
fn open_programs_block_cleaning() {
    let b = Box_::new();
    let set = |x: &[&str]| x.iter().map(|s| s.to_string()).collect();
    let c = Category { process: &["chrome"], ..cat(&b.p("cache")) };
    assert!(rules::blocked(&c, &set(&["chrome"])));
    assert!(rules::blocked(&c, &set(&[])), "sin datos de procesos se bloquea");
    assert!(!rules::blocked(&c, &set(&["otro"])));
    let f = b.write("lock", b"");
    assert!(rules::blocked(&Category { lock: Some(f), ..Default::default() }, &set(&["a"])));
    assert!(!sistema::running().is_empty());
}

#[test]
fn categories_stay_inside_the_user_folder() {
    let home = norm(&home());
    assert!(rules::CATEGORIES.len() > 6);
    for c in rules::CATEGORIES.iter() {
        for p in &c.paths {
            if std::env::var_os("GRADLE_USER_HOME").is_some() && c.id == "gradle" || std::env::var_os("UV_CACHE_DIR").is_some() && c.id == "uv" {
                continue;
            }
            assert!(inside(&norm(p), &home) && norm(p) != home, "{p}");
            assert!(clean_path(p).components().count() >= clean_path(&home).components().count() + 2, "demasiado general: {p}");
        }
    }
}

// ---------- Clasificación ----------

#[test]
fn kinds_of_this_system() {
    #[cfg(windows)]
    let cases = [
        (r"C:\", "tuyo"), (r"C:\Windows\System32", "sistema"), (r"C:\pagefile.sys", "sistema"), (r"D:\$RECYCLE.BIN\x", "sistema"),
        (r"C:\Program Files\X", "programas"), (r"G:\SteamLibrary\steamapps\common", "programas"),
        (r"C:\Users\Ana", "mixto"), (r"C:\Users\Ana\AppData\Local\NVIDIA\DXCache", "cache"), (r"C:\Users\Ana\AppData\Roaming\X", "apps"),
        (r"C:\Users\Ana\AppData\Local\Programs\X", "programas"), (r"C:\Users\Ana\AppData\Local\Packages\X\LocalCache\a", "apps"),
        (r"C:\Users\Ana\.ssh\id", "apps"), (r"C:\Users\Ana\Documents\a", "tuyo"), (r"D:\Proyecto\.git\objects\p.pack", "apps"),
        (r"D:\Proyecto\.git", "tuyo"), (r"D:\Fotos", "tuyo"),
    ];
    #[cfg(target_os = "linux")]
    let cases = [
        ("/", "tuyo"), ("/usr/lib/x", "sistema"), ("/etc", "sistema"), ("/var/lib/docker", "sistema"), ("/tmp/x", "sistema"),
        ("/usr/local/bin", "programas"), ("/opt/x", "programas"), ("/snap/x", "programas"), ("/home", "mixto"), ("/home/ana", "mixto"),
        ("/home/ana/.cache/x", "cache"), ("/home/ana/.config/x", "apps"), ("/home/ana/.ssh", "apps"), ("/home/ana/snap/x", "apps"),
        ("/home/ana/.local/share/Steam/steamapps/x", "programas"), ("/home/ana/Documentos", "tuyo"), ("/home/ana/p/.git/objects/x", "apps"),
        ("/mnt/datos", "tuyo"), ("/mnt/datos/fotos", "tuyo"), ("/mnt/win/Windows/System32", "sistema"), ("/media/ana/usb/etc/x", "sistema"),
        ("/run/media/ana/usb/fotos", "tuyo"), ("/run/user/1000", "sistema"), ("/media/ana/usb/Users/Ana/AppData/x", "apps"),
    ];
    #[cfg(target_os = "macos")]
    let cases = [
        ("/", "tuyo"), ("/System/Library", "sistema"), ("/Library/x", "sistema"), ("/private/var/x", "sistema"), ("/usr/bin", "sistema"),
        ("/Applications/X.app/Contents", "programas"), ("/opt/homebrew", "programas"), ("/Users", "mixto"), ("/Users/ana", "mixto"),
        ("/Users/ana/Library/Caches/x", "cache"), ("/Users/ana/Library/Mail", "apps"), ("/Users/ana/.ssh", "apps"),
        ("/Users/ana/Documents", "tuyo"), ("/Users/ana/Pictures/F.photoslibrary", "tuyo"), ("/Users/ana/Pictures/F.photoslibrary/originals/a", "apps"),
        ("/Users/Shared/x", "apps"), ("/Volumes/Disco/fotos", "tuyo"), ("/Volumes/Disco", "tuyo"), ("/Volumes/Mac/System/x", "sistema"),
    ];
    for (p, k) in cases {
        assert_eq!(kind_of(p), k, "{p}");
    }
    assert_eq!(rules::type_of("a.MP4", "tuyo"), "Videos");
    assert_eq!(rules::type_of("raro.zzz", "cache"), "Cachés");
}

#[test]
fn paths_compare_by_folder() {
    let s = |x: &str| x.replace('/', &SEP.to_string());
    assert!(inside(&s("/a/b"), &s("/a")) && inside(&s("/a"), &s("/a")) && inside(&s("/a"), &s("/")));
    assert!(!inside(&s("/ab"), &s("/a")) && !inside(&s("/a"), &s("/a/b")));
}

// ---------- Análisis ----------

#[test]
fn scan_adds_up_and_skips_links() {
    let b = Box_::new();
    b.write("uno/a.mp4", &[1; 100]);
    b.write("uno/dos/b.txt", &[1; 50]);
    link(&b.p("uno"), &b.p("trampa"));
    b.rescan();
    let all = lk(&RESULTS);
    let r = &all[&b.root];
    assert_eq!((r.total, r.files), (150, 2));
    assert_eq!(r.children[&b.p("uno")].kids[0], (100, b.p("uno/a.mp4"), false));
    assert_eq!(r.types["Videos"], 100);
}

#[test]
fn forget_updates_every_level() {
    let b = Box_::new();
    let f = b.write("uno/dos/b.txt", &[1; 50]);
    b.write("uno/a.mp4", &[1; 100]);
    b.rescan();
    scan::forget(&f);
    assert!(scan::entry(&f).is_none());
    assert_eq!(scan::entry(&b.p("uno")).unwrap().0, 100);
    assert_eq!(lk(&RESULTS)[&b.root].total, 100);
    scan::save_results().unwrap();
    let saved: std::collections::HashMap<String, ScanResult> = read_json(&data_dir().join("analisis.json")).unwrap();
    assert_eq!(saved[&b.root].total, 100);
}

#[test]
fn growth_shows_the_deepest_folder() {
    let big = |n: u64| n * GB;
    let kid = |s, p: &str| (s, p.to_string(), true);
    let mut r = ScanResult::default();
    let (a, c) = (join("r", "a"), join(&join("r", "a"), "b"));
    r.children.insert("r".into(), scan::Node { kids: vec![kid(big(9), &a)], rest: 0 });
    r.children.insert(a.clone(), scan::Node { kids: vec![kid(big(8), &c)], rest: 0 });
    assert!(scan::growth(&r).is_none());
    r.prev = Some(scan::Prev { time: 1, sizes: [(a, big(2)), (c.clone(), big(1))].into() });
    let g = scan::growth(&r).unwrap();
    assert_eq!((g.items.len(), &g.items[0].path, g.items[0].delta), (1, &c, big(7) as i64));
}

/// Disco NTFS mínimo: índice de 40 registros con una carpeta y dos archivos.
#[test]
fn fast_scan_reads_a_simulated_ntfs_disk() {
    let b = Box_::new();
    const REC: usize = 1024;
    let mut img = vec![0u8; 4096 + 40 * REC];
    img[3..7].copy_from_slice(b"NTFS");
    img[11..13].copy_from_slice(&512u16.to_le_bytes());
    img[13] = 8;
    img[48..56].copy_from_slice(&1u64.to_le_bytes());
    img[64] = (-10i8) as u8;
    let attr = |kind: u32, body: Vec<u8>| {
        let len = (24 + body.len()).div_ceil(8) * 8;
        let mut a = vec![0u8; len];
        a[..4].copy_from_slice(&kind.to_le_bytes());
        a[4..8].copy_from_slice(&(len as u32).to_le_bytes());
        a[16..20].copy_from_slice(&(body.len() as u32).to_le_bytes());
        a[20] = 24;
        a[24..24 + body.len()].copy_from_slice(&body);
        a
    };
    let runs = |real: u64, clusters: u8| {
        let mut a = vec![0u8; 72];
        a[..4].copy_from_slice(&0x80u32.to_le_bytes());
        a[4] = 72;
        a[8] = 1;
        a[32] = 64;
        a[48..56].copy_from_slice(&real.to_le_bytes());
        a[64..67].copy_from_slice(&[0x11, clusters, 1]);
        a
    };
    let name = |up: u64, text: &str, space: u8| {
        let mut n = vec![0u8; 66];
        n[..8].copy_from_slice(&up.to_le_bytes());
        n[64] = text.encode_utf16().count() as u8;
        n[65] = space;
        n.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        attr(0x30, n)
    };
    let mut put = |i: usize, dir: bool, attrs: Vec<Vec<u8>>| {
        let mut r = vec![0u8; REC];
        r[..4].copy_from_slice(b"FILE");
        r[4] = 48;
        r[6] = 3;
        r[20] = 56;
        r[22] = 1 | (dir as u8) << 1;
        let mut p = 56;
        for a in attrs {
            r[p..p + a.len()].copy_from_slice(&a);
            p += a.len();
        }
        r[p..p + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        // Marca de cada sector: el valor real se guarda aparte.
        r[48..50].copy_from_slice(&[7, 7]);
        for s in 1..3 {
            let e = s * 512 - 2;
            let real = [r[e], r[e + 1]];
            r[48 + 2 * s..50 + 2 * s].copy_from_slice(&real);
            r[e..e + 2].copy_from_slice(&[7, 7]);
        }
        img[4096 + i * REC..4096 + (i + 1) * REC].copy_from_slice(&r);
    };
    put(0, false, vec![runs(40 * REC as u64, 10)]);
    put(30, true, vec![name(5, "FOTOS~1", 2), name(5, "Fotos año", 1)]);
    put(31, false, vec![name(30, "a.jpg", 1), attr(0x80, vec![1; 100])]);
    put(32, false, vec![name(5, "b.iso", 1), runs(5 * GB, 1)]);
    let file = b.write("disco.img", &img);
    let r = ntfs::scan("X:", &file, |_| {}).unwrap();
    assert_eq!((r.total, r.files), (5 * GB + 100, 2));
    assert_eq!(r.children["X:"].kids, vec![(5 * GB, join("X:", "b.iso"), false), (100, join("X:", "Fotos año"), true)]);
    let bad = b.write("otro.img", &[0; 8192]);
    assert!(ntfs::scan("X:", &bad, |_| {}).is_err());
}

// ---------- Protecciones ----------

#[test]
fn check_accepts_only_scanned_own_files() {
    let b = Box_::new();
    let f = b.write("fotos/año/ñandú.txt", b"hola");
    b.write("windows/x", b"1");
    b.write("etc/x", b"1");
    b.write("steamapps/x", b"1");
    b.write("users/ana/.ssh/id", b"1");
    b.write("proyecto/.git/objects/p", b"1");
    b.rescan();
    check(&f).unwrap();
    check(&b.p("fotos")).unwrap();
    check(&b.p("proyecto")).unwrap();
    assert!(refused(&b.p("windows")).contains("sistema"));
    assert!(refused(&b.p("etc/x")).contains("sistema"));
    assert!(refused(&b.p("steamapps")).contains("programa"));
    assert!(refused(&b.p("users/ana/.ssh")).contains("programas"));
    assert!(refused(&b.p("proyecto/.git/objects")).contains("programas"));
    let s = SEP;
    for bad in ["".to_string(), "fotos".into(), b.root.clone(), format!("{}{s}..{s}fotos", b.p("fotos")), format!("{}{s}", b.p("fotos"))] {
        assert!(refused(&bad).contains("no válida"), "{bad}");
    }
    let new = b.write("nuevo", b"1");
    assert!(refused(&new).contains("Analiza"));
    fs::remove_file(&f).unwrap();
    assert!(refused(&f).contains("Analiza"));
}

#[test]
fn check_protects_links_and_folders_in_use_by_variables() {
    let b = Box_::new();
    b.write("fotos/a", b"1");
    b.write("modelos/sub/m.gguf", b"1");
    b.rescan();
    let var = |p: &str| *lk(&TEST_ENV) = vec![("OLLAMA_MODELS".into(), p.into())];
    var(&b.p("modelos/sub"));
    assert!(refused(&b.p("modelos")).contains("OLLAMA_MODELS"));
    assert!(refused(&b.p("modelos/sub/m.gguf")).contains("OLLAMA_MODELS"));
    check(&b.p("fotos")).unwrap();
    // Se reemplaza una carpeta analizada por un enlace.
    fs::rename(b.p("fotos"), b.p("otra")).unwrap();
    link(&b.p("otra"), &b.p("fotos"));
    assert!(refused(&b.p("fotos")).contains("acceso a otra carpeta"));
    assert!(refused(&b.p("fotos/a")).contains("acceso a otra carpeta"));
}

#[test]
fn check_protects_the_user_folder() {
    let _b = Box_::new();
    let home = home();
    let mut paths: Vec<String> = Path::new(&home).ancestors().map(|p| p.to_string_lossy().into_owned()).collect();
    paths.extend([dirs::document_dir(), dirs::download_dir()].into_iter().flatten().filter(|p| p.exists()).map(|p| p.to_string_lossy().into_owned()));
    // Aunque el análisis las conozca, no se aceptan. Solo se consulta, no se borra nada.
    let mut res = ScanResult::default();
    for p in &paths {
        res.children.insert(p.clone(), Default::default());
    }
    let root = if cfg!(windows) { home[..3].to_string() } else { "/".into() };
    lk(&RESULTS).insert(root, res);
    for p in &paths {
        refused(p);
    }
}

// ---------- Papelera y mover ----------

#[test]
fn trash_keeps_or_refuses_but_never_destroys() {
    let b = Box_::new();
    let f = b.write("fotos/limpiador-prueba.txt", b"hola");
    b.rescan();
    if !sistema::trash_reason(&f, 4).is_empty() {
        assert!(actions::trash(&f).is_err() && exists(&f));
        return;
    }
    let out = actions::trash(&f);
    #[cfg(target_os = "linux")]
    if out.is_err() {
        assert!(exists(&f), "sin papelera, el archivo se queda");
        return;
    }
    out.unwrap();
    assert!(!exists(&f) && scan::entry(&f).is_none());
    // Limpia solo lo que envió esta prueba.
    #[cfg(any(windows, target_os = "linux"))]
    {
        let mine: Vec<_> = trash::os_limited::list().unwrap().into_iter().filter(|i| i.original_path() == Path::new(&f)).collect();
        assert_eq!(mine.len(), 1);
        trash::os_limited::purge_all(mine).unwrap();
    }
}

#[test]
fn move_copies_verifies_and_removes() {
    let b = Box_::new();
    let f = b.write("fotos/sub/a.bin", &[7; 300_000]);
    b.write("fotos/vacio.txt", b"");
    fs::create_dir(b.p("fotos/hueca")).unwrap();
    b.rescan();
    let time = stamp(Path::new(&f)).unwrap().1;
    move_work(&b.p("fotos"), &b.p("destino/fotos"), 100 * GB, "X").unwrap();
    assert!(!exists(&b.p("fotos")) && exists(&b.p("destino/fotos/hueca")) && exists(&b.p("destino/fotos/vacio.txt")));
    assert_eq!(fs::read(b.p("destino/fotos/sub/a.bin")).unwrap(), vec![7; 300_000]);
    assert!((stamp(Path::new(&b.p("destino/fotos/sub/a.bin"))).unwrap().1 - time).abs() < 1_000_000_000);
    let one = b.write("solo.bin", b"123");
    b.rescan();
    move_work(&one, &b.p("destino/solo.bin"), 100 * GB, "X").unwrap();
    assert!(!exists(&one) && exists(&b.p("destino/solo.bin")));
}

#[test]
fn failed_move_leaves_the_original_intact() {
    let b = Box_::new();
    let f = b.write("fotos/a.bin", &[7; 1000]);
    b.rescan();
    let go = || move_work(&b.p("fotos"), &b.p("destino/fotos"), 100 * GB, "X").map_err(Fail::text);
    *lk(&HOOK) = Some(|p| fs::write(p, b"danado").unwrap());
    assert!(go().unwrap_err().contains("no coincide"));
    *lk(&HOOK) = Some(|_| STOP.store(true, SeqCst));
    lk(&JOB).fixed = false;
    assert!(go().is_err());
    STOP.store(false, SeqCst);
    *lk(&HOOK) = None;
    assert!(move_work(&b.p("fotos"), &b.p("destino/fotos"), 10, "X").map_err(Fail::text).unwrap_err().contains("No cabe"));
    b.write("destino/fotos/otra", b"1");
    assert!(go().unwrap_err().contains("Ya existe"));
    link(&b.p("destino"), &b.p("fotos/enlace"));
    assert!(move_work(&b.p("fotos"), &b.p("d2"), 100 * GB, "X").map_err(Fail::text).unwrap_err().contains("enlace"));
    assert_eq!(fs::read(&f).unwrap(), vec![7; 1000]);
    assert!(!exists(&b.p("destino/fotos.parcial")) && !exists(&b.p("d2")));
}

// ---------- Duplicados ----------

#[test]
fn removing_copies_always_keeps_one() {
    let b = Box_::new();
    let (x, y) = (b.write("uno/v.mp4", &[1; 200_000]), b.write("dos/w.mp4", &[1; 200_000]));
    let mut other = vec![1; 200_000];
    other[100_000] = 2; // mismo principio y final, distinto contenido
    let z = b.write("tres/z.mp4", &other);
    b.rescan();
    dupes::find().unwrap();
    assert_eq!(wait().error, "");
    let d = dupes::last().unwrap();
    assert_eq!((d.groups.len(), d.groups[0].files.len()), (1, 2));
    dupes::remove_copies(vec![x.clone(), y.clone(), z.clone(), x.clone()], true).unwrap();
    let j = wait();
    assert_eq!([exists(&x), exists(&y), exists(&z)].iter().filter(|e| **e).count(), 2);
    assert!(exists(&z) && j.result.contains("única copia"), "{}", j.result);
}

#[test]
fn changed_copy_is_not_removed() {
    let b = Box_::new();
    let (x, y) = (b.write("uno/v.mp4", &[1; 2000]), b.write("dos/v.mp4", &[1; 2000]));
    b.rescan();
    dupes::find().unwrap();
    wait();
    std::thread::sleep(Duration::from_millis(20));
    fs::write(&y, [2; 2000]).unwrap();
    dupes::remove_copies(vec![x.clone()], true).unwrap();
    wait();
    assert!(exists(&x) && exists(&y));
}

#[test]
fn repeated_folder_loses_only_identical_files() {
    let b = Box_::new();
    for r in ["F", "G"] {
        b.write(&format!("{r}/Juego/datos/grande.pak"), &[3; 200_000]);
        b.write(&format!("{r}/Juego/datos/otro.pak"), &[4; 210_000]);
        b.write(&format!("{r}/Juego/peq.ini"), b"igual");
    }
    b.write("F/Juego/partida.sav", b"mia");
    b.write("F/Juego/config.ini", b"aaaa");
    b.write("G/Juego/config.ini", b"bbbb");
    b.rescan();
    dupes::find().unwrap();
    assert_eq!(wait().error, "");
    let (f, g) = (b.p("F/Juego"), b.p("G/Juego"));
    assert_eq!(dupes::twins(&dupes::last().unwrap().groups)[0].paths, [f.clone(), g.clone()]);
    for (x, y) in [(&f, &b.p("G")), (&f, &f), (&b.p("F"), &g)] {
        assert!(dupes::compare(x, y).is_err());
    }
    assert!(dupes::remove_folder(&f, &g).is_err(), "sin comparar no se borra");
    dupes::compare(&f, &g).unwrap();
    assert_eq!(wait().error, "");
    let c = dupes::comparison();
    assert_eq!((c["same"].as_u64(), c["other"].as_u64()), (Some(3), Some(2)));
    std::thread::sleep(Duration::from_millis(20));
    b.write("G/Juego/peq.ini", b"cambio"); // la copia que se conserva cambió después
    dupes::remove_folder(&f, &g).unwrap();
    assert_eq!(wait().error, "");
    for (p, stays) in [("F/Juego/partida.sav", true), ("F/Juego/config.ini", true), ("F/Juego/peq.ini", true), ("F/Juego/datos", false),
                       ("G/Juego/datos/grande.pak", true), ("G/Juego/datos/otro.pak", true)] {
        assert_eq!(exists(&b.p(p)), stays, "{p}");
    }
    assert!(dupes::remove_folder(&f, &g).is_err());
}

// ---------- Qué borrar ----------

#[test]
fn suggestions_delete_only_what_programs_recreate() {
    let b = Box_::new();
    b.write("users/ana/appdata/roaming/juego/cache/a.bin", &[1; 900]);
    let save = b.write("users/ana/appdata/roaming/juego/partida.sav", &[1; 800]);
    b.write("users/ana/appdata/roaming/juego.viejo/mundo.dat", &[1; 700]);
    b.write("users/ana/appdata/local/package cache/setup.msi", &[1; 600]);
    b.write("mis cosas/cache/foto.jpg", &[1; 500]);
    b.write("app/target/CACHEDIR.TAG", b"x");
    b.write("app/target/debug/app.exe", &[1; 400]);
    b.write("otra/target/tesis.doc", &[1; 300]);
    b.write("web/node_modules/x/i.js", &[1; 200]);
    b.write("web/package.json", b"{}");
    link(&b.p("mis cosas"), &b.p("app/target/enlace"));
    b.rescan();
    let tips = suggest::for_drive(&b.root);
    let of = |id: &str| -> Vec<(String, bool)> {
        tips["groups"].as_array().unwrap().iter().filter(|g| g["id"] == id).flat_map(|g| g["items"].as_array().unwrap())
            .map(|i| (i["path"].as_str().unwrap().to_string(), i["forever"] == true)).collect()
    };
    let (cache, mine, old) = (b.p("users/ana/appdata/roaming/juego/cache"), b.p("mis cosas/cache"), b.p("users/ana/appdata/roaming/juego.viejo"));
    let (target, modules) = (b.p("app/target"), b.p("web/node_modules"));
    if cfg!(windows) {
        assert_eq!(of("cache"), [(cache.clone(), true), (mine.clone(), false)]);
        assert_eq!(of("vieja"), [(old.clone(), false)]);
    }
    assert_eq!(of("build"), [(target.clone(), true), (modules.clone(), true)]);
    for no in ["otra/target", "users/ana/appdata/local/package cache", "users/ana/appdata/roaming/juego", "mis cosas/cache"] {
        assert!(!suggest::disposable(&b.p(no)), "{no}");
    }
    suggest::remove(vec![target.clone(), modules.clone(), save.clone()], true).unwrap();
    let j = wait();
    assert_eq!(j.error, "");
    assert!(j.result.contains("sin quitar"), "{}", j.result);
    assert!(exists(&save) && exists(&b.p("mis cosas/cache/foto.jpg")) && exists(&b.p("otra/target/tesis.doc")) && exists(&b.p("web/package.json")));
    assert!(!exists(&modules) && !exists(&b.p("app/target/debug")));
    assert!(scan::entry(&modules).is_none());
}

#[test]
fn deleting_works_while_a_scan_runs() {
    let b = Box_::new();
    b.write("web/node_modules/x/i.js", &[1; 200]);
    b.write("web/package.json", b"{}");
    b.rescan();
    lk(&scan::PROGRESS).running = true;
    let started = suggest::remove(vec![b.p("web/node_modules")], true);
    let j = wait();
    lk(&scan::PROGRESS).running = false;
    assert!(started.is_ok() && j.error.is_empty() && !exists(&b.p("web/node_modules")));
}

// ---------- Avisos ----------

#[test]
fn alerts_only_when_needed() {
    let d = |free| sistema::Drive { root: if cfg!(windows) { "C:\\".into() } else { "/".into() }, label: String::new(), fs: String::new(),
                                    total: 100 * GB, used: 0, free, mounts: vec![] };
    let c = auto::Config::default();
    assert!(auto::alerts(&c, &[d(50 * GB)], &[]).is_empty());
    assert_eq!(auto::alerts(&c, &[d(5 * GB)], &[scan::Change { path: "x".into(), delta: 20 * GB as i64 }]).len(), 2);
}

#[test]
fn this_computer_has_drives() {
    let all = sistema::drives();
    assert!(!all.is_empty(), "sin discos");
    for d in &all {
        assert!(d.total >= d.free && !d.root.is_empty());
    }
}
