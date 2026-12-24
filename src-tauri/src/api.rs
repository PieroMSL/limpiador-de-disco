//! Lo que la interfaz puede pedir. Las rutas que envía se comprueban en `actions::check`.
use crate::common::*;
use crate::rules::{self, advice, category, kind_of, type_of, CATEGORIES};
use crate::scan::{self, growth, LOCK, PROGRESS, RESULTS};
use crate::sistema as so;
use crate::{actions, auto, dupes};
use serde_json::{json, Value};
use std::collections::HashMap;

const BIG_FILE: u64 = 200 * MB;

/// La ruta ya está cubierta por una categoría de limpieza.
fn managed(path: &str) -> bool {
    let p = norm(path);
    CATEGORIES.iter().flat_map(|c| &c.paths).map(|c| norm(c)).any(|c| inside(&p, &c) || inside(&c, &p))
}

fn recommendations() -> Vec<Value> {
    let mut recs: Vec<(u64, Value)> = vec![];
    let mut add = |size: u64, title: String, detail: String, action: Value| {
        recs.push((size, json!({"title": title, "size": size, "detail": detail, "action": action})));
    };
    #[cfg(windows)]
    {
        let ram = so::ram();
        for d in so::drives() {
            for e in std::fs::read_dir(&d.root).into_iter().flatten().flatten() {
                let (name, size) = (e.file_name().to_string_lossy().to_lowercase(), e.metadata().map(|m| m.len()).unwrap_or(0));
                if name == "pagefile.sys" && ram > 0 && size > ram / 4 * 5 {
                    add(size - ram, format!("Memoria virtual de {} en {}", fmt(size), &d.root[..2]),
                        format!("Tu PC tiene {} de RAM. Un archivo de paginación de tamaño similar suele bastar. En Opciones avanzadas: \
                                 Rendimiento, Configuración, Opciones avanzadas, Memoria virtual. Requiere reiniciar.", fmt(ram)),
                        json!({"tool": "advanced", "label": "Abrir opciones"}));
                } else if name == "hiberfil.sys" && size > GB {
                    add(size, "Archivo de hibernación".into(), "Solo hace falta si usas Hibernar o Inicio rápido.".into(),
                        json!({"tool": "storage", "label": "Ver almacenamiento"}));
                }
            }
        }
    }
    let (size, items) = so::trash_info(None);
    if size > 100 * MB {
        add(size, "Papelera".into(), format!("{items} elementos. Revísala antes de vaciarla."), json!({"tool": "recycle", "label": "Abrir papelera"}));
    }
    let year = now() - 365 * DAY;
    let (mut old, mut old_size) = (0, 0);
    let downloads = dirs::download_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    for res in lk(&RESULTS).values() {
        for (up, node) in &res.children {
            for (s, p, dir) in node.kids.iter().filter(|k| k.2 && k.0 >= GB) {
                if *dir && kind_of(p) == "cache" && kind_of(up) != "cache" && !managed(p) {
                    add(*s, format!("Posible caché: {}{SEP}{}", base(up), base(p)), p.clone(), json!({"folder": p, "label": "Revisar"}));
                } else if *p == downloads {
                    add(*s, "Carpeta Descargas".into(), "Suele acumular instaladores viejos.".into(), json!({"folder": p, "label": "Revisar"}));
                }
            }
        }
        for b in res.big.iter().filter(|b| b.0 >= BIG_FILE && b.2 < year && kind_of(&b.1) == "tuyo") {
            old += 1;
            old_size += b.0;
        }
    }
    if old > 0 {
        add(old_size, format!("{old} archivos grandes sin cambios hace más de un año"), "Candidatos para mover a otro disco o borrar.".into(),
            json!({"route": "archivos?edad=365", "label": "Ver archivos"}));
    }
    if let Some(d) = dupes::last().filter(|d| !d.groups.is_empty()) {
        add(d.groups.iter().map(|g| g.size * (g.files.len() as u64 - 1)).sum(), "Archivos duplicados".into(),
            format!("{} grupos con contenido idéntico.", d.groups.len()), json!({"route": "duplicados", "label": "Ver duplicados"}));
    }
    recs.sort_by_key(|r| std::cmp::Reverse(r.0));
    recs.into_iter().take(10).map(|r| r.1).collect()
}

fn report() -> Value {
    scan::load_results();
    let scans: HashMap<String, Value> = lk(&RESULTS).iter().map(|(r, s)| {
        (r.clone(), json!({"time": s.time, "files": s.files, "total": s.total, "kinds": s.kinds, "types": s.types, "growth": growth(s)}))
    }).collect();
    json!({"scans": scans, "recs": recommendations()})
}

fn folder(path: &str) -> Res<Value> {
    let all = lk(&RESULTS);
    let res = scan::root_of(&all, path).and_then(|r| all.get(r)).ok_or("Analiza este disco primero.")?;
    let empty = scan::Node::default();
    let node = res.children.get(path).unwrap_or(&empty);
    let kids: Vec<Value> = node.kids.iter().map(|(s, p, d)| {
        let kind = kind_of(p);
        let delta = res.prev.as_ref().filter(|_| *d).map(|v| *s as i64 - v.sizes.get(p).copied().unwrap_or(0) as i64);
        json!({"path": p, "size": s, "dir": d, "kind": kind, "advice": advice(kind), "can": actions::allowed(kind), "delta": delta})
    }).collect();
    Ok(json!({"path": path, "rest": node.rest, "time": res.time, "kids": kids}))
}

fn big_files() -> Value {
    let all = lk(&RESULTS);
    let mut rows: Vec<_> = all.values().flat_map(|r| &r.big).filter(|b| b.0 >= BIG_FILE).collect();
    rows.sort_unstable_by(|a, b| b.cmp(a));
    rows.into_iter().take(1000).map(|(s, p, m)| {
        let kind = kind_of(p);
        json!({"size": s, "path": p, "mtime": m, "kind": kind, "type": type_of(p, kind), "can": actions::allowed(kind)})
    }).collect()
}

fn history() -> Value {
    let text = std::fs::read_to_string(actions::log_file()).unwrap_or_default();
    let mut out: Vec<Value> = text.lines().filter_map(|l| {
        let r: Value = serde_json::from_str(l).ok()?;
        let path = r["ruta"].as_str().unwrap_or("");
        let bytes = r["bytes"].as_u64().unwrap_or(0);
        let one = |name: &str, detail: String, freed: u64, moved: u64| json!([{"name": name, "detail": detail, "freed": freed, "moved": moved}]);
        let items = if let Some(done) = r["resultado"].as_object() {
            done.iter().map(|(id, v)| {
                let mut v = v.clone();
                v["name"] = category(id).map_or(id.as_str(), |c| c.name).into();
                v["detail"] = "".into();
                v["moved"] = 0.into();
                v
            }).collect()
        } else {
            match r["accion"].as_str()? {
                "papelera" => one("Enviado a la papelera", path.into(), 0, bytes),
                "duplicado" => one("Copia repetida borrada", path.into(), bytes, 0),
                "mover" => one("Movido a otro disco", format!("{path} a {}", r["destino"].as_str()?),
                               if r["quedan"].as_u64() == Some(0) { bytes } else { 0 }, bytes),
                _ => return None,
            }
        };
        Some(json!({"date": r["fecha"], "items": items}))
    }).collect();
    out.reverse();
    out.into()
}

fn categories() -> Value {
    let (procs, sizes) = std::thread::scope(|s| {
        let procs = s.spawn(so::running);
        let jobs: Vec<_> = CATEGORIES.iter().map(|c| s.spawn(|| {
            let files = rules::candidates(c);
            (files.len(), files.iter().map(|f| f.1).sum::<u64>())
        })).collect();
        (procs.join().unwrap_or_default(), jobs.into_iter().map(|j| j.join().unwrap_or_default()).collect::<Vec<_>>())
    });
    CATEGORIES.iter().zip(sizes).map(|(c, (count, size))| {
        let paths: Vec<_> = c.paths.iter().filter(|p| rules::real_dir(p)).collect();
        json!({"id": c.id, "name": c.name, "why": c.why, "effect": c.effect, "count": count, "size": size, "blocked": rules::blocked(c, &procs), "paths": paths})
    }).collect()
}

fn clean(body: &Value) -> Res<Value> {
    let ids: Vec<&str> = body["ids"].as_array().ok_or(BAD)?.iter().filter_map(Value::as_str).collect();
    let cats: Vec<_> = CATEGORIES.iter().filter(|c| ids.contains(&c.id)).collect();
    let procs = so::running();
    let stuck: Vec<_> = cats.iter().filter(|c| rules::blocked(c, &procs)).map(|c| c.name).collect();
    if !stuck.is_empty() {
        return Err(format!("Cierra el programa antes de limpiar: {}", stuck.join(", ")).into());
    }
    let _guard = lk(&LOCK);
    if actions::busy() {
        return Err("Espera a que termine la tarea en curso.".into());
    }
    let out: HashMap<_, _> = cats.iter().map(|c| (c.id, rules::clean(c))).collect();
    actions::log(json!({"resultado": out}));
    Ok(json!(out))
}

const BAD: &str = "Petición inválida.";

pub fn dispatch(name: &str, body: &Value) -> Res<Value> {
    let text = |k: &str| body[k].as_str().ok_or(BAD);
    let list = |k: &str| -> Res<Vec<String>> { serde_json::from_value(body[k].clone()).map_err(|_| BAD.into()) };
    let none = Value::Null;
    Ok(match name {
        "state" => json!({"drives": so::drives(), "scan": *lk(&PROGRESS), "job": *lk(&actions::JOB),
                          "os": {"name": so::OS, "sep": SEP, "fast": cfg!(windows), "tools": so::tools()}}),
        "report" => report(),
        "files" => big_files(),
        "programs" => {
            let sizes = lk(&RESULTS).values().flat_map(scan::folder_sizes).map(|(p, s)| (norm(&p), s)).collect();
            json!(so::programs(&sizes))
        }
        "history" => history(),
        "inspect" => actions::inspect(text("path")?)?,
        "categories" => categories(),
        "preview" => {
            let mut files = rules::candidates(category(text("id")?).ok_or(BAD)?);
            files.sort_unstable_by_key(|f| std::cmp::Reverse(f.1));
            files.iter().take(50).map(|(p, s)| {
                let p = p.to_string_lossy();
                json!({"path": p.strip_prefix(r"\\?\").unwrap_or(&p), "size": s})
            }).collect()
        }
        "clean" => clean(body)?,
        "scan" => {
            if actions::busy() {
                return Err("Espera a que termine la tarea en curso.".into());
            }
            if !scan::start_scan(&list("drives")?, body["fast"] == true) {
                return Err("Ese disco no se puede analizar así.".into());
            }
            none
        }
        "cancel" => { actions::cancel(); none }
        "folder" => folder(text("path")?)?,
        "open" => {
            let path = text("path")?;
            if scan::entry(path).is_none() || !std::path::Path::new(path).exists() {
                return Err("Ya no existe. Analiza el disco otra vez.".into());
            }
            so::reveal(path)?;
            none
        }
        "trash" => actions::trash(text("path")?)?,
        "move" => { actions::move_to(text("path")?, text("root")?)?; none }
        "dupes" if body["start"] == true => { dupes::find()?; none }
        "dupes" => match dupes::last() {
            None => json!({}),
            Some(d) => json!({"time": d.time, "folders": dupes::twins(&d.groups), "groups": d.groups, "compare": dupes::comparison()}),
        },
        "remove_dupes" => { dupes::remove_copies(list("paths")?, body["forever"] == true)?; none }
        "compare" => { dupes::compare(text("target")?, text("keep")?)?; none }
        "remove_folder" => { dupes::remove_folder(text("target")?, text("keep")?)?; none }
        "settings" => {
            if body.as_object().is_some_and(|b| !b.is_empty()) {
                auto::save_config(body)?;
                if let Some(on) = body["task"].as_bool() {
                    auto::set_task(on)?;
                }
            }
            auto::settings()
        }
        "notify" => {
            if !auto::notify("Los avisos funcionan", "Así te avisará el Limpiador cuando quede poco espacio.") {
                return Err("El sistema no aceptó el aviso.".into());
            }
            none
        }
        "tool" => { so::open_tool(text("id")?)?; none }
        _ => return Err("No existe.".into()),
    })
}
