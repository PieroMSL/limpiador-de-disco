//! Archivos duplicados y carpetas repetidas.
use crate::actions::*;
use crate::common::*;
use crate::rules::kind_of;
use crate::scan::{self, RESULTS};
use crate::sistema::{file_id, remove};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::SeqCst;
use std::sync::Mutex;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Copy {
    pub path: String,
    /// Nanosegundos en el archivo guardado; segundos al enviarlo a la interfaz.
    pub mtime: i64,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Group {
    pub size: u64,
    pub files: Vec<Copy>,
}
impl Group {
    fn extra(&self) -> u64 {
        self.size * (self.files.len() as u64).saturating_sub(1)
    }
}
#[derive(Serialize, Deserialize)]
pub struct Dupes {
    pub time: i64,
    pub groups: Vec<Group>,
}

fn dupes_file() -> PathBuf {
    data_dir().join("duplicados.json")
}

/// Huella del principio y el final: descarta rápido los que no son iguales.
fn edges(path: &Path, size: u64) -> Res<Hash> {
    let (mut f, mut h, mut buf) = (File::open(path)?, Sha256::new(), vec![]);
    Read::by_ref(&mut f).take(65536).read_to_end(&mut buf)?;
    h.update(&buf);
    if size > 131072 {
        buf.clear();
        f.seek(SeekFrom::End(-65536))?;
        f.read_to_end(&mut buf)?;
        h.update(&buf);
    }
    Ok(h.finalize().into())
}

pub fn find() -> Res<()> {
    start_job("duplicados", "Buscando duplicados".into(), || {
        let mut by_size: HashMap<u64, Vec<String>> = HashMap::new();
        for (size, path, _) in lk(&RESULTS).values().flat_map(|r| &r.big) {
            if kind_of(path) == "tuyo" {
                by_size.entry(*size).or_default().push(path.clone());
            }
        }
        let mut sizes: Vec<_> = by_size.into_iter().filter(|(_, p)| p.len() > 1).collect();
        sizes.sort_by_key(|s| std::cmp::Reverse(s.0));
        lk(&JOB).total = sizes.iter().map(|(s, p)| s * p.len() as u64).sum();
        let mut found: Vec<Group> = vec![];
        for (size, paths) in sizes {
            let (mut first, mut seen): (HashMap<Hash, Vec<Copy>>, _) = (HashMap::new(), HashSet::new());
            for path in paths {
                current(&path);
                step(0)?;
                let p = long(&path);
                // Se salta si cambió o si es el mismo archivo con otro nombre.
                let ok = stamp(&p).filter(|s| s.0 == size).zip(file_id(&p)).filter(|(_, i)| seen.insert((i.0, i.1)));
                match ok.and_then(|(s, _)| Some((s.1, edges(&p, size).ok()?))) {
                    Some((mtime, hash)) => first.entry(hash).or_default().push(Copy { path, mtime }),
                    None => step(size)?,
                }
            }
            for same in first.into_values() {
                if same.len() < 2 {
                    step(size)?;
                    continue;
                }
                let mut full: HashMap<Hash, Vec<Copy>> = HashMap::new();
                for c in same {
                    current(&c.path);
                    match file_hash(&long(&c.path), true) {
                        Ok(h) => full.entry(h).or_default().push(c),
                        Err(Fail::Cancelled) => return Err(Fail::Cancelled),
                        Err(_) => {}
                    }
                }
                found.extend(full.into_values().filter(|f| f.len() > 1).map(|files| Group { size, files }));
            }
        }
        found.sort_by_key(|g| std::cmp::Reverse(g.extra()));
        write_json(&dupes_file(), &Dupes { time: now(), groups: found.clone() })?;
        Ok(if found.is_empty() { "No hay archivos idénticos de más de 20 MB.".into() } else {
            format!("{} grupos de archivos idénticos, {} repetidos.", found.len(), fmt(found.iter().map(Group::extra).sum()))
        })
    })
}

fn same(c: &Copy, size: u64) -> bool {
    stamp(&long(&c.path)) == Some((size, c.mtime))
}

fn raw() -> Vec<Group> {
    read_json::<Dupes>(&dupes_file()).map(|d| d.groups).unwrap_or_default()
}

/// Última búsqueda, sin lo que cambió o desapareció desde entonces.
pub fn last() -> Option<Dupes> {
    let mut d: Dupes = read_json(&dupes_file())?;
    for g in &mut d.groups {
        let size = g.size;
        g.files.retain(|c| same(c, size));
        g.files.iter_mut().for_each(|c| c.mtime /= 1_000_000_000);
    }
    d.groups.retain(|g| g.files.len() > 1);
    Some(d)
}

/// Quita copias elegidas. Antes de cada una confirma que queda otra idéntica y sin cambios.
pub fn remove_copies(paths: Vec<String>, forever: bool) -> Res<()> {
    if paths.is_empty() {
        return Err("Elige al menos una copia.".into());
    }
    let groups = raw();
    start_job("quitar", "Quitando copias".into(), move || {
        let mut seen = HashSet::new();
        let owner = |p: &str| groups.iter().find(|g| g.files.iter().any(|c| c.path == p));
        lk(&JOB).total = paths.iter().filter_map(|p| owner(p)).map(|g| g.size).sum();
        let (mut done, mut size, mut errors) = (0, 0, vec![]);
        for path in paths.iter().filter(|p| seen.insert(p.as_str())) {
            if STOP.load(SeqCst) {
                errors.push("Cancelado: el resto no se tocó.".to_string());
                break;
            }
            current(path);
            let one = || -> Res<u64> {
                let g = owner(path).ok_or("Busca duplicados otra vez.")?;
                if !g.files.iter().any(|c| c.path == *path && same(c, g.size)) {
                    return Err("El archivo cambió.".into());
                }
                if !g.files.iter().any(|c| c.path != *path && same(c, g.size)) {
                    return Err("Es la única copia que queda.".into());
                }
                if forever {
                    check(path)?;
                    if !remove(&long(path)) {
                        return Err("Está en uso o no tienes permiso.".into());
                    }
                    scan::forget(path);
                    log(json!({"accion": "duplicado", "ruta": path, "bytes": g.size}));
                } else {
                    trash_now(path)?;
                }
                Ok(g.size)
            };
            match one() {
                Ok(n) => {
                    done += 1;
                    size += n;
                    lk(&JOB).done += n;
                }
                Err(e) => errors.push(format!("{}: {}", base(path), e.text())),
            }
        }
        scan::save_results()?;
        let mut text = format!("{done} copias {}, {}.", if forever { "borradas" } else { "enviadas a la papelera" }, fmt(size));
        if done > 0 && !forever {
            text += " El espacio se libera al vaciarla.";
        }
        if let Some(e) = errors.first() {
            text += &format!(" {} sin quitar. {e}", errors.len());
        }
        Ok(text)
    })
}

// ---------- Carpetas repetidas ----------

#[derive(Serialize, Clone, Debug)]
pub struct Twin {
    pub paths: [String; 2],
    pub files: u64,
    pub size: u64,
}

/// Carpetas más altas con el mismo nombre que contienen a ambos archivos en el mismo lugar.
pub fn twin(a: &str, b: &str) -> Option<[String; 2]> {
    let (pa, pb): (Vec<&str>, Vec<&str>) = (a.split(SEP).collect(), b.split(SEP).collect());
    let max = pa.len().min(pb.len()) - 1;
    let equal = pa.iter().rev().zip(pb.iter().rev()).take(max).take_while(|(x, y)| norm(x) == norm(y)).count();
    if equal < 2 {
        return None; // solo coincide el nombre del archivo
    }
    let top = |p: &[&str]| p[..p.len() - equal + 1].join(&SEP.to_string());
    let mut out = [top(&pa), top(&pb)];
    out.sort();
    let (x, y) = (norm(&out[0]), norm(&out[1]));
    (!inside(&x, &y) && !inside(&y, &x)).then_some(out)
}

pub fn twins(groups: &[Group]) -> Vec<Twin> {
    let mut found: HashMap<[String; 2], (u64, u64)> = HashMap::new();
    for g in groups {
        let files = &g.files[..g.files.len().min(12)];
        for (i, a) in files.iter().enumerate() {
            for b in &files[i + 1..] {
                if let Some(pair) = twin(&a.path, &b.path) {
                    let t = found.entry(pair).or_default();
                    t.0 += 1;
                    t.1 += g.size;
                }
            }
        }
    }
    let mut out: Vec<Twin> = found.into_iter().filter(|(_, (n, s))| *n > 1 || *s >= GB)
        .map(|(paths, (files, size))| Twin { paths, files, size }).collect();
    out.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.paths.cmp(&b.paths)));
    out.truncate(30);
    out
}

struct Compared {
    target: String,
    keep: String,
    /// Archivo idéntico, y el estado de la copia que se conserva.
    same: Vec<(Entry, (u64, i64))>,
    other: Vec<PathBuf>,
    size: u64,
    time: i64,
}
static COMPARE: Mutex<Option<Compared>> = Mutex::new(None);

/// Comprueba archivo por archivo qué parte de `target` existe idéntica en `keep`. No borra nada.
pub fn compare(target: &str, keep: &str) -> Res<()> {
    let mut pair = [target.to_string(), keep.to_string()];
    pair.sort();
    if !twins(&last().map(|d| d.groups).unwrap_or_default()).iter().any(|t| t.paths == pair) {
        return Err("Busca duplicados otra vez.".into());
    }
    check(target)?;
    if !Path::new(keep).is_dir() || !real_path(keep) {
        return Err("La carpeta que se conservaría ya no existe.".into());
    }
    let (target, keep) = (target.to_string(), keep.to_string());
    start_job("comparar", format!("Comparando {}", base(&target)), move || {
        *lk(&COMPARE) = None;
        // Ya comparados por contenido en la búsqueda y sin cambios desde entonces.
        let mut proven: HashMap<PathBuf, usize> = HashMap::new();
        for (i, g) in raw().iter().enumerate() {
            proven.extend(g.files.iter().filter(|c| same(c, g.size)).map(|c| (long(&c.path), i)));
        }
        let (_, files) = tree(&target)?;
        lk(&JOB).total = files.iter().map(|f| f.size).sum();
        let (mut same, mut other) = (vec![], vec![]);
        for f in files {
            let (a, b) = (long(&target).join(&f.rel), long(&keep).join(&f.rel));
            current(f.rel.to_string_lossy());
            step(f.size)?;
            let there = stamp(&b).filter(|s| s.0 == f.size);
            let equal = there.is_some() && match (proven.get(&a), proven.get(&b)) {
                (Some(x), Some(y)) if x == y => true,
                _ => match (file_hash(&a, false), file_hash(&b, false)) {
                    (Err(Fail::Cancelled), _) | (_, Err(Fail::Cancelled)) => return Err(Fail::Cancelled),
                    (Ok(x), Ok(y)) => x == y,
                    _ => false,
                },
            };
            match there {
                Some(s) if equal => same.push((f, s)),
                _ => other.push(f.rel),
            }
        }
        let text = format!("Comparación lista: {} archivos idénticos y {} distintos.", same.len(), other.len());
        let size = same.iter().map(|s| s.0.size).sum();
        *lk(&COMPARE) = Some(Compared { target, keep, same, other, size, time: now() });
        Ok(text)
    })
}

pub fn comparison() -> Value {
    lk(&COMPARE).as_ref().map_or(Value::Null, |c| {
        let sample: Vec<_> = c.other.iter().take(20).map(|p| p.to_string_lossy()).collect();
        json!({"target": c.target, "keep": c.keep, "same": c.same.len(), "size": c.size, "other": c.other.len(), "sample": sample})
    })
}

/// Borra de `target` solo lo que la comparación encontró idéntico en `keep` y sigue sin cambios.
pub fn remove_folder(target: &str, keep: &str) -> Res<()> {
    let fresh = lk(&COMPARE).as_ref().is_some_and(|c| c.target == target && c.keep == keep && now() - c.time <= 3600);
    if !fresh {
        return Err("Compara las carpetas otra vez.".into());
    }
    check(target)?;
    start_job("quitar", format!("Borrando {}", base(target)), move || {
        let plan = lk(&COMPARE).take().ok_or("Compara las carpetas otra vez.")?;
        lk(&JOB).total = plan.size;
        let (src, dst) = (long(&plan.target), long(&plan.keep));
        let (mut done, mut size, mut left) = (0, 0, 0);
        for (f, there) in &plan.same {
            if STOP.load(SeqCst) {
                break;
            }
            let (a, b) = (src.join(&f.rel), dst.join(&f.rel));
            current(f.rel.to_string_lossy());
            if stamp(&b) == Some(*there) && stamp(&a) == Some((f.size, f.mtime)) && remove(&a) {
                done += 1;
                size += f.size;
            } else {
                left += 1;
            }
            lk(&JOB).done += f.size;
        }
        empty_folders(&src);
        log(json!({"accion": "duplicado", "ruta": plan.target, "bytes": size, "conserva": plan.keep}));
        let mut text = format!("Liberaste {}: {done} archivos repetidos borrados de {}.", fmt(size), plan.target);
        if fs::symlink_metadata(&src).is_err() {
            scan::forget(&plan.target);
            scan::save_results()?;
        } else {
            text += &format!(" Quedan ahí los archivos distintos{}. Actualiza el análisis de ese disco.", if left > 0 { " o en uso" } else { "" });
        }
        Ok(if STOP.load(SeqCst) { format!("Cancelado a mitad. {text}") } else { text })
    })
}

/// Borra solo carpetas vacías, sin seguir enlaces.
fn empty_folders(dir: &Path) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.metadata().is_ok_and(|m| m.is_dir() && !crate::sistema::is_link(&m)) {
            empty_folders(&e.path());
        }
    }
    let _ = fs::remove_dir(dir);
}
