//! Linux（Ubuntu）版软件商店：自动识别当前发行版，加载对应的 Ubuntu 软件目录（apt / snap / flatpak）。
use crate::uninstall::InstalledApp;
use serde::Deserialize;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

const STORE_JSON_UBUNTU: &str = include_str!("../../resources/store_ubuntu.json");

#[derive(Clone, Debug, Deserialize)]
pub struct StoreApp {
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub category: String,
    pub size: String,
    pub desc: String,
    pub homepage: String,
    #[serde(default)]
    pub download_url: String,
    #[serde(default)]
    pub file_name: String,
    #[serde(default)]
    pub silent_args: String,
    /// 在 Linux 版中该字段保存软件包名（如 firefox / code）。
    #[serde(default)]
    pub winget: String,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub color: String,
    /// 包管理器：apt / snap / flatpak
    #[serde(default)]
    pub manager: String,
}

pub enum StoreEvent {
    Stage {
        id: String,
        text: String,
        progress: Option<f32>,
    },
    Done {
        id: String,
        ok: bool,
        message: String,
    },
}

#[derive(Clone, Debug)]
pub struct UpgradeInfo {
    pub current: String,
    pub available: String,
}

pub struct UpgradeCheck {
    pub winget_available: bool,
    /// 以小写包名为键的可用更新信息。
    pub upgrades: HashMap<String, UpgradeInfo>,
    pub error: Option<String>,
}

fn os_release_field(key: &str) -> Option<String> {
    std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with(&format!("{}=", key)))
                .map(|l| l[key.len() + 1..].trim().trim_matches('"').to_string())
        })
}

/// 当前系统对应的商店目录：Ubuntu / Debian 系统一使用 Ubuntu 软件系列。
pub fn catalog() -> Vec<StoreApp> {
    serde_json::from_str(STORE_JSON_UBUNTU).unwrap_or_default()
}

/// 当前系统是否被识别为 Ubuntu 系列。
pub fn detected_distro() -> String {
    os_release_field("PRETTY_NAME").unwrap_or_else(|| "Linux".to_string())
}

pub fn catalog_subtitle() -> String {
    format!(
        "已自动适配 {} 软件源（apt / snap / flatpak）· 一键安装 · 自动识别已安装状态与版本更新",
        os_release_field("NAME").unwrap_or_else(|| "Ubuntu".to_string())
    )
}

pub fn categories() -> Vec<&'static str> {
    vec![
        "全部",
        "AI 工具",
        "浏览器",
        "压缩解压",
        "影音播放",
        "社交通讯",
        "办公效率",
        "图形图像",
        "网络工具",
        "系统工具",
        "开发工具",
    ]
}

pub fn find_installed<'a>(app: &StoreApp, installed: &'a [InstalledApp]) -> Option<&'a InstalledApp> {
    let pkg = app.winget.trim().to_lowercase();
    let manager = app.manager.trim().to_lowercase();
    // 优先按 包管理器 + 包名 精确匹配（snap / flatpak 已由 uninstall 模块收录）
    if !pkg.is_empty() {
        for a in installed {
            if a.subkey == manager && a.name.to_lowercase() == pkg {
                return Some(a);
            }
            // apt 的显示名就是包名；flatpak 的 name 为应用显示名，需比对 id
            if manager == "flatpak" && a.subkey == "flatpak" && a.id.to_lowercase() == format!("flatpak:{}", pkg) {
                return Some(a);
            }
        }
    }
    // 回退：关键词匹配（例如通过其他方式安装的同名软件）
    let mut kws: Vec<String> = app.keywords.iter().map(|k| k.to_lowercase()).collect();
    if kws.is_empty() {
        kws.push(app.name.to_lowercase());
    }
    if manager == "apt" || manager.is_empty() {
        for a in installed {
            if a.subkey != "apt" {
                continue;
            }
            let n = a.name.to_lowercase();
            if kws.iter().any(|k| k == &n) {
                return Some(a);
            }
        }
    }
    None
}

fn has_cmd(cmd: &str) -> bool {
    Command::new("sh")
        .arg("-c")
        .arg(format!("command -v {} >/dev/null 2>&1", cmd))
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn is_root() -> bool {
    crate::win::is_elevated()
}

/// 构造需要特权的命令：root 直接运行，否则尝试 pkexec（桌面授权弹窗）。
fn priv_command(program: &str, args: &[&str]) -> Command {
    if is_root() || !Path::new("/usr/bin/pkexec").exists() {
        let mut c = Command::new(program);
        c.args(args);
        c
    } else {
        let mut c = Command::new("pkexec");
        c.arg(program).args(args);
        c
    }
}

fn stream_command(mut cmd: Command, app: &StoreApp, tx: &Sender<StoreEvent>, label: &str) -> Result<(), String> {
    if let Ok(path) = std::env::var("PATH") {
        let full = format!("/usr/sbin:/usr/local/sbin:{}", path);
        cmd.env("PATH", full);
    }
    cmd.env("DEBIAN_FRONTEND", "noninteractive");
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("无法启动{}：{}", label, e))?;
    let mut last_line = String::new();
    if let Some(out) = child.stdout.take() {
        let reader = BufReader::new(out);
        for line in reader.lines().map_while(Result::ok) {
            let l = line.trim().to_string();
            if l.is_empty() {
                continue;
            }
            last_line = l.clone();
            let _ = tx.send(StoreEvent::Stage {
                id: app.id.clone(),
                text: format!("{}：{}", label, l),
                progress: None,
            });
        }
    }
    let status = child.wait().map_err(|e| format!("等待进程失败：{}", e))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "{} 失败（退出码 {}）{}",
            label,
            status.code().unwrap_or(-1),
            if last_line.is_empty() { String::new() } else { format!("：{}", last_line) }
        ))
    }
}

fn display_missing(app: &StoreApp) -> Result<String, String> {
    if !app.homepage.trim().is_empty() {
        if crate::win::shell_execute("open", &app.homepage, "", "", crate::win::SW_SHOWNORMAL) {
            return Ok(format!("当前系统未安装所需的包管理器，已打开 {} 官网", app.name));
        }
    }
    Err(format!("{} 暂无可用的安装方式（缺少 {}）", app.name, app.manager))
}

fn run_install(app: &StoreApp, tx: &Sender<StoreEvent>) -> Result<String, String> {
    let pkg = app.winget.trim();
    if pkg.is_empty() {
        return display_missing(app);
    }
    let manager = app.manager.trim().to_lowercase();
    match manager.as_str() {
        "snap" => {
            if !has_cmd("snap") {
                return display_missing(app);
            }
            let _ = tx.send(StoreEvent::Stage {
                id: app.id.clone(),
                text: format!("正在通过 snap 安装 {}…", app.name),
                progress: None,
            });
            let mut c = priv_command("snap", &["install", pkg]);
            stream_command(c, app, tx, &format!("snap install {}", pkg))?;
            Ok(format!("{} 已通过 snap 安装完成", app.name))
        }
        "flatpak" => {
            if !has_cmd("flatpak") {
                return display_missing(app);
            }
            let _ = tx.send(StoreEvent::Stage {
                id: app.id.clone(),
                text: format!("正在通过 flatpak 安装 {}…", app.name),
                progress: None,
            });
            let c = priv_command("flatpak", &["install", "-y", "--noninteractive", "flathub", pkg]);
            stream_command(c, app, tx, &format!("flatpak install {}", pkg))?;
            Ok(format!("{} 已通过 flatpak 安装完成", app.name))
        }
        _ => {
            if !has_cmd("apt-get") {
                return display_missing(app);
            }
            let _ = tx.send(StoreEvent::Stage {
                id: app.id.clone(),
                text: format!("正在通过 apt 安装 {}…", app.name),
                progress: None,
            });
            let c = priv_command("apt-get", &["install", "-y", pkg]);
            stream_command(c, app, tx, &format!("apt-get install {}", pkg))?;
            Ok(format!("{} 已通过 apt 安装完成", app.name))
        }
    }
}

pub fn install(app: StoreApp, tx: Sender<StoreEvent>) {
    std::thread::spawn(move || {
        let _ = tx.send(StoreEvent::Stage {
            id: app.id.clone(),
            text: format!("正在准备安装 {}…", app.name),
            progress: None,
        });
        let res = run_install(&app, &tx);
        let (ok, message) = match res {
            Ok(m) => (true, m),
            Err(e) => (false, e),
        };
        let _ = tx.send(StoreEvent::Done {
            id: app.id.clone(),
            ok,
            message,
        });
    });
}

fn run_quick(program: &str, args: &[&str], timeout: Duration) -> Option<String> {
    if !has_cmd(program) {
        return None;
    }
    let mut child = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if start.elapsed() > timeout {
                    let _ = child.kill();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(80));
            }
            Err(_) => return None,
        }
    }
    let out = child.wait_with_output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

fn parse_apt_upgradable(output: &str) -> HashMap<String, UpgradeInfo> {
    let mut map = HashMap::new();
    for line in output.lines() {
        if line.starts_with("Listing") || line.trim().is_empty() {
            continue;
        }
        let Some((pkg, rest)) = line.split_once('/') else {
            continue;
        };
        let cols: Vec<&str> = rest.split_whitespace().collect();
        let available = cols.first().copied().unwrap_or("").to_string();
        let current = line
            .split("[upgradable from:")
            .nth(1)
            .and_then(|s| s.trim().trim_end_matches(']').split_whitespace().next())
            .unwrap_or("")
            .to_string();
        if available.is_empty() && current.is_empty() {
            continue;
        }
        map.insert(
            pkg.trim().to_lowercase(),
            UpgradeInfo { current, available },
        );
    }
    map
}

fn parse_snap_refresh(output: &str) -> HashMap<String, UpgradeInfo> {
    let mut map = HashMap::new();
    for line in output.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 3 {
            continue;
        }
        map.insert(
            cols[0].to_lowercase(),
            UpgradeInfo {
                current: String::new(),
                available: format!("{} ({})", cols[1], cols[2]),
            },
        );
    }
    map
}

fn parse_flatpak_updates(output: &str) -> HashMap<String, UpgradeInfo> {
    let mut map = HashMap::new();
    for line in output.lines() {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.is_empty() {
            continue;
        }
        let id = cols[0].trim().to_lowercase();
        if id.is_empty() {
            continue;
        }
        map.insert(
            id,
            UpgradeInfo {
                current: String::new(),
                available: cols.get(1).map(|s| s.trim().to_string()).unwrap_or_default(),
            },
        );
    }
    map
}

pub fn check_upgrades(ids: Vec<String>) -> UpgradeCheck {
    let wanted: Vec<String> = ids.into_iter().map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect();
    let apt_ok = has_cmd("apt-get");
    if !apt_ok {
        return UpgradeCheck {
            winget_available: false,
            upgrades: HashMap::new(),
            error: None,
        };
    }
    let mut all: HashMap<String, UpgradeInfo> = HashMap::new();
    if let Some(out) = run_quick("apt", &["list", "--upgradable"], Duration::from_secs(20)) {
        all.extend(parse_apt_upgradable(&out));
    }
    if let Some(out) = run_quick("snap", &["refresh", "--list"], Duration::from_secs(20)) {
        all.extend(parse_snap_refresh(&out));
    }
    if let Some(out) = run_quick("flatpak", &["remote-ls", "--updates", "--columns=application,version"], Duration::from_secs(20)) {
        all.extend(parse_flatpak_updates(&out));
    }
    let mut upgrades = HashMap::new();
    for w in &wanted {
        if let Some(info) = all.get(w) {
            upgrades.insert(w.clone(), info.clone());
        }
    }
    UpgradeCheck {
        winget_available: true,
        upgrades,
        error: None,
    }
}

fn run_upgrade(app: &StoreApp) -> Result<String, String> {
    let pkg = app.winget.trim();
    if pkg.is_empty() {
        return Err(format!("{} 未配置软件包名，无法自动更新", app.name));
    }
    let manager = app.manager.trim().to_lowercase();
    let (program, args): (&str, Vec<&str>) = match manager.as_str() {
        "snap" => ("snap", vec!["refresh", pkg]),
        "flatpak" => ("flatpak", vec!["update", "-y", pkg]),
        _ => ("apt-get", vec!["install", "--only-upgrade", "-y", pkg]),
    };
    let mut c = priv_command(program, &args);
    c.env("DEBIAN_FRONTEND", "noninteractive");
    let out = c.output().map_err(|e| format!("无法启动 {}：{}", program, e))?;
    if out.status.success() {
        Ok(format!("{} 已通过 {} 更新完成", app.name, manager))
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(format!(
            "{} 更新失败（退出码 {}）{}",
            app.name,
            out.status.code().unwrap_or(-1),
            if err.is_empty() { String::new() } else { format!("：{}", err) }
        ))
    }
}

pub fn upgrade(app: StoreApp, tx: Sender<StoreEvent>) {
    std::thread::spawn(move || {
        let _ = tx.send(StoreEvent::Stage {
            id: app.id.clone(),
            text: format!("正在通过 {} 更新 {}…", app.manager, app.name),
            progress: None,
        });
        let res = run_upgrade(&app);
        let (ok, message) = match res {
            Ok(m) => (true, m),
            Err(e) => (false, e),
        };
        let _ = tx.send(StoreEvent::Done {
            id: app.id.clone(),
            ok,
            message,
        });
    });
}