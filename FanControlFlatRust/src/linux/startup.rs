//! Linux 版开机启动管理：读取 ~/.config/autostart 与 /etc/xdg/autostart 下的 .desktop 文件。
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StartupSource {
    UserAutostart,
    SystemAutostart,
}

impl StartupSource {
    pub fn scope(self) -> &'static str {
        match self {
            StartupSource::UserAutostart => "当前用户",
            StartupSource::SystemAutostart => "所有用户",
        }
    }
    pub fn kind(self) -> &'static str {
        match self {
            StartupSource::UserAutostart => "用户自启动",
            StartupSource::SystemAutostart => "系统自启动",
        }
    }
}

#[derive(Clone)]
pub struct StartupItem {
    pub id: String,
    pub name: String,
    pub command: String,
    pub source: StartupSource,
    pub enabled: bool,
    pub key_name: String,
    pub path: Option<PathBuf>,
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn user_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"));
    base.join("autostart")
}

fn system_dir() -> PathBuf {
    PathBuf::from("/etc/xdg/autostart")
}

struct Desktop {
    name: String,
    exec: String,
    hidden: bool,
    enabled: bool,
}

fn parse_desktop(path: &Path) -> Option<Desktop> {
    let text = fs::read_to_string(path).ok()?;
    let mut in_entry = false;
    let mut name = String::new();
    let mut exec = String::new();
    let mut hidden = false;
    let mut enabled = true;
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            in_entry = l == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        if let Some((k, v)) = l.split_once('=') {
            let v = v.trim();
            match k.trim() {
                "Name" => name = v.to_string(),
                "Exec" => exec = v.to_string(),
                "Hidden" => hidden = v.eq_ignore_ascii_case("true"),
                "X-GNOME-Autostart-enabled" => enabled = !v.eq_ignore_ascii_case("false"),
                _ => {}
            }
        }
    }
    if name.is_empty() && exec.is_empty() {
        return None;
    }
    Some(Desktop { name, exec, hidden, enabled })
}

pub fn scan() -> Vec<StartupItem> {
    let mut items = Vec::new();
    let udir = user_dir();
    let sdir = system_dir();
    let mut seen_user = Vec::new();
    if let Ok(rd) = fs::read_dir(&udir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().map(|x| x != "desktop").unwrap_or(true) {
                continue;
            }
            let fname = e.file_name().to_string_lossy().to_string();
            let Some(d) = parse_desktop(&p) else { continue };
            if d.hidden || d.exec.trim().is_empty() {
                // 被用户禁用的条目也显示为“已禁用”，避免无法重新开启
                if d.hidden && !d.exec.trim().is_empty() {
                    items.push(StartupItem {
                        id: format!("user:{}", fname),
                        name: if d.name.is_empty() { fname.clone() } else { d.name.clone() },
                        command: d.exec.clone(),
                        source: StartupSource::UserAutostart,
                        enabled: false,
                        key_name: fname.clone(),
                        path: Some(p.clone()),
                    });
                    seen_user.push(fname);
                }
                continue;
            }
            items.push(StartupItem {
                id: format!("user:{}", fname),
                name: if d.name.is_empty() { fname.clone() } else { d.name.clone() },
                command: d.exec.clone(),
                source: StartupSource::UserAutostart,
                enabled: d.enabled,
                key_name: fname.clone(),
                path: Some(p.clone()),
            });
            seen_user.push(fname);
        }
    }
    if let Ok(rd) = fs::read_dir(&sdir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().map(|x| x != "desktop").unwrap_or(true) {
                continue;
            }
            let fname = e.file_name().to_string_lossy().to_string();
            if seen_user.contains(&fname) {
                continue;
            }
            let Some(d) = parse_desktop(&p) else { continue };
            if d.hidden || d.exec.trim().is_empty() || !d.enabled {
                continue;
            }
            items.push(StartupItem {
                id: format!("system:{}", fname),
                name: if d.name.is_empty() { fname.clone() } else { d.name.clone() },
                command: d.exec.clone(),
                source: StartupSource::SystemAutostart,
                enabled: true,
                key_name: fname.clone(),
                path: Some(p.clone()),
            });
        }
    }
    items.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    items
}

fn set_hidden(path: &Path, hidden: bool) -> Result<(), String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut out: Vec<String> = Vec::new();
    let mut replaced = false;
    let mut in_entry = false;
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            in_entry = l == "[Desktop Entry]";
            out.push(line.to_string());
            continue;
        }
        if in_entry && l.starts_with("Hidden=") {
            out.push(format!("Hidden={}", if hidden { "true" } else { "false" }));
            replaced = true;
        } else {
            out.push(line.to_string());
        }
    }
    if !replaced {
        // 插入到 [Desktop Entry] 之后
        if let Some(pos) = out.iter().position(|l| l.trim() == "[Desktop Entry]") {
            out.insert(pos + 1, format!("Hidden={}", if hidden { "true" } else { "false" }));
        }
    }
    fs::write(path, out.join("\n") + "\n").map_err(|e| e.to_string())
}

fn write_user_copy(src: &Path, name: &str, hidden: bool) -> Result<PathBuf, String> {
    let dir = user_dir();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let dst = dir.join(name);
    let text = fs::read_to_string(src).map_err(|e| e.to_string())?;
    let mut out: Vec<String> = Vec::new();
    let mut in_entry = false;
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            in_entry = l == "[Desktop Entry]";
            out.push(line.to_string());
            continue;
        }
        if in_entry && l.starts_with("Hidden=") {
            continue;
        }
        out.push(line.to_string());
    }
    if let Some(pos) = out.iter().position(|l| l.trim() == "[Desktop Entry]") {
        out.insert(pos + 1, format!("Hidden={}", if hidden { "true" } else { "false" }));
    }
    fs::write(&dst, out.join("\n") + "\n").map_err(|e| e.to_string())?;
    Ok(dst)
}

pub fn set_enabled(item: &StartupItem, enabled: bool) -> Result<(), String> {
    match item.source {
        StartupSource::UserAutostart => {
            if let Some(p) = &item.path {
                set_hidden(p, !enabled)
            } else {
                Err("启动项文件不存在".to_string())
            }
        }
        StartupSource::SystemAutostart => {
            if let Some(p) = &item.path {
                // 系统级条目通过写入用户级覆盖文件来禁用/启用
                let dst = user_dir().join(&item.key_name);
                if dst.exists() {
                    set_hidden(&dst, !enabled)
                } else {
                    write_user_copy(p, &item.key_name, !enabled).map(|_| ())
                }
            } else {
                Err("启动项文件不存在".to_string())
            }
        }
    }
}

pub fn delete(item: &StartupItem) -> Result<(), String> {
    match item.source {
        StartupSource::UserAutostart => {
            if let Some(p) = &item.path {
                fs::remove_file(p).map_err(|e| e.to_string())
            } else {
                Ok(())
            }
        }
        StartupSource::SystemAutostart => {
            // 系统级条目不允许直接删除，改为写入用户级禁用覆盖
            if let Some(p) = &item.path {
                write_user_copy(p, &item.key_name, true).map(|_| ())
            } else {
                Ok(())
            }
        }
    }
}
