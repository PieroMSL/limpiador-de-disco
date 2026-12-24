//! Ajustes, avisos y revisión diaria.
use crate::common::*;
use crate::scan::{self, Change};
use crate::sistema::{child, drives, Drive};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Config {
    /// Avisar si queda menos de este porcentaje libre.
    pub low: u64,
    /// Avisar si una carpeta crece más de estos GB.
    pub growth: u64,
    pub weekly: bool,
}
impl Default for Config {
    fn default() -> Self {
        Config { low: 10, growth: 10, weekly: true }
    }
}

fn config_file() -> PathBuf {
    data_dir().join("ajustes.json")
}
pub fn config() -> Config {
    read_json(&config_file()).unwrap_or_default()
}
pub fn save_config(new: &Value) -> Res<()> {
    let mut c = config();
    c.low = new["low"].as_u64().unwrap_or(c.low).clamp(1, 50);
    c.growth = new["growth"].as_u64().unwrap_or(c.growth).clamp(1, 500);
    c.weekly = new["weekly"].as_bool().unwrap_or(c.weekly);
    Ok(write_json(&config_file(), &c)?)
}
pub fn settings() -> Value {
    let mut v = serde_json::to_value(config()).unwrap_or_default();
    v["task"] = json!(task_on());
    v
}

/// Programa que debe abrir la tarea: en Linux, el AppImage y no su contenido temporal.
fn exe() -> String {
    std::env::var("APPIMAGE").ok().or_else(|| std::env::current_exe().ok().map(|p| p.to_string_lossy().into_owned())).unwrap_or_default()
}
#[cfg(any(windows, target_os = "macos"))]
fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

// ---------- Avisos ----------

#[cfg(windows)]
pub fn notify(title: &str, text: &str) -> bool {
    const ID: &str = "Limpiador.Disco";
    let reg = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).create_subkey(format!(r"Software\Classes\AppUserModelId\{ID}"));
    if let Ok((k, _)) = reg {
        let icon = data_dir().join("icon.png");
        let _ = std::fs::write(&icon, include_bytes!("../icons/128x128.png"));
        let _ = k.set_value("DisplayName", &"Limpiador de disco");
        let _ = k.set_value("IconUri", &icon.to_string_lossy().as_ref());
    }
    let toast = format!("<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>", xml(title), xml(text));
    // Script fijo: los datos van por variables de entorno, nunca dentro del texto.
    child("powershell").args(["-NoProfile", "-NonInteractive", "-Command", r"$ErrorActionPreference='Stop'
$null=[Windows.UI.Notifications.ToastNotificationManager,Windows.UI.Notifications,ContentType=WindowsRuntime]
$null=[Windows.Data.Xml.Dom.XmlDocument,Windows.Data.Xml.Dom,ContentType=WindowsRuntime]
$x=New-Object Windows.Data.Xml.Dom.XmlDocument; $x.LoadXml($env:LIMP_XML)
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($env:LIMP_ID).Show([Windows.UI.Notifications.ToastNotification]::new($x))"])
        .env("LIMP_XML", toast).env("LIMP_ID", ID).output().is_ok_and(|o| o.status.success())
}
#[cfg(target_os = "macos")]
pub fn notify(title: &str, text: &str) -> bool {
    child("osascript").args(["-e", "on run argv\ndisplay notification (item 2 of argv) with title (item 1 of argv)\nend run", title, text])
        .output().is_ok_and(|o| o.status.success())
}
#[cfg(target_os = "linux")]
pub fn notify(title: &str, text: &str) -> bool {
    child("notify-send").args(["-a", "Limpiador de disco", "-i", "limpiador-de-disco", "--", title, text]).output().is_ok_and(|o| o.status.success())
}

// ---------- Tarea diaria ----------

#[cfg(windows)]
mod task {
    use super::*;
    const NAME: &str = "Limpiador de disco";

    pub fn on() -> bool {
        child("schtasks").args(["/query", "/tn", NAME, "/xml"]).output()
            .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("--auto"))
    }
    pub fn set(on: bool) -> Res<()> {
        if !on {
            if self::on() {
                child("schtasks").args(["/delete", "/tn", NAME, "/f"]).output()?;
            }
            return Ok(());
        }
        let text = format!(r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
<RegistrationInfo><Description>Revisa el espacio libre y analiza los discos una vez por semana. No borra nada.</Description></RegistrationInfo>
<Triggers><CalendarTrigger><StartBoundary>2026-01-01T13:00:00</StartBoundary><ScheduleByDay><DaysInterval>1</DaysInterval></ScheduleByDay></CalendarTrigger></Triggers>
<Principals><Principal id="A"><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
<Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>true</DisallowStartIfOnBatteries><StartWhenAvailable>true</StartWhenAvailable><ExecutionTimeLimit>PT3H</ExecutionTimeLimit><Priority>8</Priority></Settings>
<Actions Context="A"><Exec><Command>{}</Command><Arguments>--auto</Arguments></Exec></Actions>
</Task>"#, xml(&exe()));
        let file = data_dir().join("tarea.xml");
        let bytes: Vec<u8> = [0xFEFF].into_iter().chain(text.encode_utf16()).flat_map(u16::to_le_bytes).collect();
        std::fs::write(&file, bytes)?;
        let out = child("schtasks").args(["/create", "/tn", NAME, "/xml"]).arg(&file).arg("/f").output();
        let _ = std::fs::remove_file(file);
        if out?.status.success() { Ok(()) } else { Err("Windows no dejó crear la tarea.".into()) }
    }
}

#[cfg(target_os = "macos")]
mod task {
    use super::*;
    const LABEL: &str = "com.pieromsl.limpiador-de-disco.revision";
    fn file() -> PathBuf {
        PathBuf::from(home()).join(format!("Library/LaunchAgents/{LABEL}.plist"))
    }
    pub fn on() -> bool {
        file().exists()
    }
    pub fn set(on: bool) -> Res<()> {
        let f = file();
        if f.exists() {
            let _ = child("launchctl").arg("unload").arg(&f).output();
            std::fs::remove_file(&f)?;
        }
        if !on {
            return Ok(());
        }
        std::fs::create_dir_all(f.parent().ok_or("Ruta no válida.")?)?;
        std::fs::write(&f, format!(r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key><string>{LABEL}</string>
<key>ProgramArguments</key><array><string>{}</string><string>--auto</string></array>
<key>StartCalendarInterval</key><dict><key>Hour</key><integer>13</integer><key>Minute</key><integer>0</integer></dict>
<key>ProcessType</key><string>Background</string>
</dict></plist>"#, xml(&exe())))?;
        if child("launchctl").arg("load").arg(&f).output()?.status.success() { Ok(()) } else { Err("macOS no dejó crear la tarea.".into()) }
    }
}

#[cfg(target_os = "linux")]
mod task {
    use super::*;
    const UNIT: &str = "limpiador-de-disco";
    fn dir() -> Res<PathBuf> {
        Ok(dirs::config_dir().ok_or("No se encontró la carpeta de configuración.")?.join("systemd/user"))
    }
    pub fn on() -> bool {
        dir().is_ok_and(|d| d.join(format!("{UNIT}.timer")).exists())
    }
    pub fn set(on: bool) -> Res<()> {
        let d = dir()?;
        let ctl = |args: &[&str]| child("systemctl").arg("--user").args(args).output().is_ok_and(|o| o.status.success());
        let timer = format!("{UNIT}.timer");
        let drop_files = || for ext in ["timer", "service"] {
            let _ = std::fs::remove_file(d.join(format!("{UNIT}.{ext}")));
        };
        if !on {
            ctl(&["disable", "--now", &timer]);
            drop_files();
            ctl(&["daemon-reload"]);
            return Ok(());
        }
        std::fs::create_dir_all(&d)?;
        let path = exe().replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%").replace('$', "$$");
        std::fs::write(d.join(format!("{UNIT}.service")), format!("[Unit]\nDescription=Limpiador de disco: revisa el espacio libre. No borra nada.\n\n\
            [Service]\nType=oneshot\nNice=15\nIOSchedulingClass=idle\nExecStart=\"{path}\" --auto\n"))?;
        std::fs::write(d.join(&timer), "[Unit]\nDescription=Revisión diaria del Limpiador de disco\n\n\
            [Timer]\nOnCalendar=*-*-* 13:00:00\nPersistent=true\n\n[Install]\nWantedBy=timers.target\n")?;
        if ctl(&["daemon-reload"]) && ctl(&["enable", "--now", &timer]) {
            return Ok(());
        }
        drop_files();
        Err("No se pudo crear la tarea. Hace falta systemd.".into())
    }
}
pub use task::{on as task_on, set as set_task};

/// Avisos que corresponden al estado actual.
pub fn alerts(c: &Config, disks: &[Drive], grown: &[Change]) -> Vec<(String, String)> {
    let mut out = vec![];
    let low: Vec<String> = disks.iter().filter(|d| d.total > 0 && 100 * d.free / d.total < c.low)
        .map(|d| format!("{} {} libres", crate::actions::short(&d.root), fmt(d.free))).collect();
    if !low.is_empty() {
        out.push(("Queda poco espacio".into(), format!("{}. Abre el Limpiador para ver qué borrar.", low.join(", "))));
    }
    let mut big: Vec<&Change> = grown.iter().filter(|g| g.delta >= (c.growth * GB) as i64).collect();
    big.sort_by_key(|g| std::cmp::Reverse(g.delta));
    if !big.is_empty() {
        let list: Vec<String> = big.iter().take(2).map(|g| format!("{} +{}", g.path, fmt(g.delta as u64))).collect();
        out.push(("Carpetas que crecieron mucho".into(), list.join(", ")));
    }
    out
}

/// Lo que hace la tarea diaria. Solo lee y avisa: nunca borra.
pub fn run_auto(app_open: bool) {
    let (conf, mut grown) = (config(), vec![]);
    if conf.weekly && !app_open {
        scan::load_results();
        let limit = now() - 13 * DAY / 2;
        let old: Vec<Drive> = drives().into_iter().filter(|d| lk(&scan::RESULTS).get(&d.root).is_none_or(|r| r.time < limit)).collect();
        if !old.is_empty() {
            let roots: Vec<String> = old.iter().map(|d| d.root.clone()).collect();
            let done = std::thread::Builder::new().stack_size(128 << 20).spawn(move || scan::run_scan(&old, false)).map(|t| t.join());
            if done.is_ok() {
                let all = lk(&scan::RESULTS);
                grown.extend(roots.iter().filter_map(|r| scan::growth(all.get(r)?)).flat_map(|g| g.items));
            }
        }
    }
    for (title, text) in alerts(&conf, &drives(), &grown) {
        notify(&title, &text);
    }
}
