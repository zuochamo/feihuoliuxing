//! Linux 版软件卸载：基于 dpkg / snap / flatpak 的已安装软件扫描与卸载。
#![allow(dead_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RegRoot {
    Hklm,
    Hkcu,
}

impl RegRoot {
    pub fn hkey(self) -> isize {
        match self {
            RegRoot::Hklm => 0,
            RegRoot::Hkcu => 1,
        }
    }
    pub fn short(self) -> &'static str {
        match self {
            RegRoot::Hklm => "APT",
            RegRoot::Hkcu => "USER",
        }
    }
}

#[derive(Clone, Debug)]
pub struct InstalledApp {
    pub id: String,
    pub root: RegRoot,
    pub subkey: String,
    pub reg_path: String,
    pub name: String,
    pub version: String,
    pub publisher: String,
    pub install_location: String,
    pub install_date: String,
    pub size_kb: u64,
    pub uninstall_string: String,
    pub quiet_uninstall_string: String,
    pub url: String,
    pub windows_installer: bool,
    pub product_code: Option<String>,
}

#[derive(Clone, Debug)]
pub struct UninstallCommand {
    pub program: String,
    pub raw_args: String,
    pub display: String,
    pub working_dir: Option<String>,
}

pub fn extract_guid(_s: &str) -> Option<String> {
    None
}

pub fn expand_env(s: &str) -> String {
    s.to_string()
}

fn run_capture(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

fn section_label(section: &str) -> String {
    let s = section.split('/').next().unwrap_or(section);
    match s {
        "utils" => "系统工具",
        "admin" => "系统管理",
        "net" => "网络工具",
        "web" => "网络服务",
        "graphics" => "图形图像",
        "sound" => "影音娱乐",
        "video" => "影音播放",
        "editors" => "编辑器",
        "text" => "办公文本",
        "office" => "办公效率",
        "science" => "科学计算",
        "devel" => "开发工具",
        "games" => "游戏",
        "x11" => "桌面环境",
        "gnome" => "GNOME 桌面",
        "kde" => "KDE 桌面",
        "libs" => "运行库",
        "interpreters" => "解释器",
        "python" => "Python",
        "fonts" => "字体",
        "doc" => "文档",
        "metapackages" => "元软件包",
        "mail" => "邮件",
        "news" => "资讯",
        "comm" => "通讯",
        "database" => "数据库",
        "misc" => "其他",
        _ => section,
    }
    .to_string()
}

pub fn scan_installed() -> Vec<InstalledApp> {
    let mut apps: Vec<InstalledApp> = Vec::new();
    // ---- APT / dpkg ----
    if let Some(text) = run_capture(
        "dpkg-query",
        &[
            "-W",
            "-f=${Package}\t${Version}\t${Installed-Size}\t${Maintainer}\t${Section}\t${Priority}\t${Summary}\n",
        ],
    ) {
        for line in text.lines() {
            let cols: Vec<&str> = line.split('\t').collect();
            if cols.len() < 7 {
                continue;
            }
            let pkg = cols[0].trim();
            let version = cols[1].trim();
            if pkg.is_empty() || version.is_empty() {
                continue;
            }
            let section = cols[4].trim();
            let priority = cols[5].trim();
            // 过滤底层运行库与必需组件，避免卸载列表过于庞杂
            if priority == "required"
                || section.starts_with("libs")
                || section.starts_with("libdevel")
                || section.contains("libs")
                || pkg.starts_with("lib")
                || pkg.ends_with("-dev")
                || pkg.ends_with("-dbg")
            {
                continue;
            }
            let size_kb: u64 = cols[2].trim().parse().unwrap_or(0);
            apps.push(InstalledApp {
                id: format!("apt:{}", pkg),
                root: RegRoot::Hklm,
                subkey: "apt".to_string(),
                reg_path: format!("APT 软件包 · {}", section_label(section)),
                name: pkg.to_string(),
                version: version.to_string(),
                publisher: cols[3].trim().to_string(),
                install_location: String::new(),
                install_date: String::new(),
                size_kb,
                uninstall_string: format!("apt-get remove -y {}", pkg),
                quiet_uninstall_string: format!("apt-get remove -y {}", pkg),
                url: String::new(),
                windows_installer: false,
                product_code: None,
            });
        }
    }
    // ---- snap ----
    if let Some(text) = run_capture("snap", &["list", "--color=never"]) {
        let mut lines = text.lines();
        let _header = lines.next();
        for line in lines {
            let cols: Vec<&str> = line.split_whitespace().collect();
            if cols.len() < 4 {
                continue;
            }
            let name = cols[0];
            let version = cols[1];
            let publisher = cols.get(4).copied().unwrap_or("");
            apps.push(InstalledApp {
                id: format!("snap:{}", name),
                root: RegRoot::Hkcu,
                subkey: "snap".to_string(),
                reg_path: "Snap 软件包".to_string(),
                name: name.to_string(),
                version: version.to_string(),
                publisher: publisher.to_string(),
                install_location: String::new(),
                install_date: String::new(),
                size_kb: 0,
                uninstall_string: format!("snap remove {}", name),
                quiet_uninstall_string: format!("snap remove {}", name),
                url: String::new(),
                windows_installer: false,
                product_code: None,
            });
        }
    }
    // ---- flatpak ----
    if let Some(text) = run_capture("flatpak", &["list", "--app", "--columns=application,name,version"] ) {
        for line in text.lines() {
            let cols: Vec<&str> = line.split('\t').collect();
            if cols.len() < 2 {
                continue;
            }
            let id = cols[0].trim();
            let name = cols[1].trim();
            let version = cols.get(2).map(|s| s.trim()).unwrap_or("");
            apps.push(InstalledApp {
                id: format!("flatpak:{}", id),
                root: RegRoot::Hkcu,
                subkey: "flatpak".to_string(),
                reg_path: "Flatpak 应用".to_string(),
                name: if name.is_empty() { id.to_string() } else { name.to_string() },
                version: version.to_string(),
                publisher: String::new(),
                install_location: String::new(),
                install_date: String::new(),
                size_kb: 0,
                uninstall_string: format!("flatpak uninstall -y {}", id),
                quiet_uninstall_string: format!("flatpak uninstall -y {}", id),
                url: String::new(),
                windows_installer: false,
                product_code: None,
            });
        }
    }
    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    apps
}

pub fn uninstall_command(app: &InstalledApp) -> Option<UninstallCommand> {
    match app.subkey.as_str() {
        "apt" => Some(UninstallCommand {
            program: "apt-get".to_string(),
            raw_args: format!("remove -y {}", app.name),
            display: format!("apt-get remove {}", app.name),
            working_dir: None,
        }),
        "snap" => Some(UninstallCommand {
            program: "snap".to_string(),
            raw_args: format!("remove {}", app.name),
            display: format!("snap remove {}", app.name),
            working_dir: None,
        }),
        "flatpak" => Some(UninstallCommand {
            program: "flatpak".to_string(),
            raw_args: format!("uninstall -y {}", app.id.trim_start_matches("flatpak:")),
            display: format!("flatpak uninstall {}", app.id.trim_start_matches("flatpak:")),
            working_dir: None,
        }),
        _ => None,
    }
}

fn privileged(program: &str, args: &[&str]) -> Command {
    let root = crate::win::is_elevated();
    if root {
        Command::new(program)
    } else {
        let pk = Path::new("/usr/bin/pkexec");
        if pk.exists() {
            let mut c = Command::new(pk);
            c.arg(program);
            c
        } else {
            Command::new(program)
        }
    }
}

pub fn run_uninstall(app: &InstalledApp) -> Result<String, String> {
    let cmd = uninstall_command(app).ok_or_else(|| "不支持的软件包类型".to_string())?;
    let args: Vec<&str> = cmd.raw_args.split_whitespace().collect();
    let mut c = privileged(&cmd.program, &args);
    c.args(&args);
    c.env("DEBIAN_FRONTEND", "noninteractive");
    let out = c.output().map_err(|e| format!("无法启动 {}：{}", cmd.program, e))?;
    if out.status.success() {
        Ok(format!("{} 卸载完成", app.name))
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(format!(
            "卸载 {} 失败：{}",
            app.name,
            if err.is_empty() { format!("退出码 {:?}", out.status.code()) } else { err }
        ))
    }
}

#[derive(Clone, Debug)]
pub enum ResidueTarget {
    Path(PathBuf),
}

#[derive(Clone, Debug)]
pub struct ResidueItem {
    pub target: ResidueTarget,
    pub display: String,
    pub kind: &'static str,
    pub reason: String,
    pub size_bytes: u64,
    pub strong: bool,
    pub selected: bool,
}

#[derive(Clone, Debug)]
pub struct ResidueReport {
    pub app_id: String,
    pub app_name: String,
    pub still_installed: bool,
    pub items: Vec<ResidueItem>,
}

#[derive(Clone, Debug, Default)]
pub struct CleanOutcome {
    pub removed: usize,
    pub failed: Vec<(String, String)>,
    pub backup_dir: Option<String>,
    pub backup_count: usize,
    pub cleaned_paths: Vec<String>,
    /// 仍被占用、已排入系统重启删除队列的残留项（Windows 专用，Linux 下始终为空）
    pub pending_reboot: Vec<String>,
}

fn dir_size(path: &Path) -> u64 {
    if path.is_file() {
        return std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    }
    let mut total = 0;
    if let Ok(rd) = std::fs::read_dir(path) {
        for e in rd.flatten() {
            let p = e.path();
            total += dir_size(&p);
        }
    }
    total
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn candidate_config_dirs(name: &str) -> Vec<PathBuf> {
    let home = home_dir();
    let lower = name.to_lowercase();
    let variants: Vec<String> = [lower.clone(), lower.replace(' ', "-"), lower.replace(' ', "")]
        .into_iter()
        .filter(|s| s.len() >= 3)
        .collect();
    let mut out = Vec::new();
    for base in [home.join(".config"), home.join(".cache"), home.join(".local/share")] {
        for v in &variants {
            let p = base.join(v);
            if p.is_dir() && !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

fn still_installed(app: &InstalledApp) -> bool {
    match app.subkey.as_str() {
        "apt" => {
            Command::new("dpkg-query")
                .args(["-W", "-f=${Status}", &app.name])
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).contains("install ok installed"))
                .unwrap_or(false)
        }
        "snap" => Command::new("snap")
            .args(["list", &app.name])
            .output()
            .ok()
            .map(|o| o.status.success())
            .unwrap_or(false),
        "flatpak" => Command::new("flatpak")
            .args(["info", app.id.trim_start_matches("flatpak:")])
            .output()
            .ok()
            .map(|o| o.status.success())
            .unwrap_or(false),
        _ => false,
    }
}

pub fn scan_residues(app: &InstalledApp) -> ResidueReport {
    let installed = still_installed(app);
    let mut items = Vec::new();
    if !installed {
        for p in candidate_config_dirs(&app.name) {
            items.push(ResidueItem {
                display: p.to_string_lossy().to_string(),
                kind: "配置残留",
                reason: format!("{} 的用户配置 / 缓存目录", app.name),
                size_bytes: dir_size(&p),
                strong: false,
                selected: false,
                target: ResidueTarget::Path(p),
            });
        }
    }
    ResidueReport {
        app_id: app.id.clone(),
        app_name: app.name.clone(),
        still_installed: installed,
        items,
    }
}

pub fn clean_residues(items: &[ResidueItem]) -> CleanOutcome {
    let mut outcome = CleanOutcome::default();
    let home = home_dir();
    for it in items {
        if !it.selected {
            continue;
        }
        let ResidueTarget::Path(p) = &it.target;
        // 仅允许删除用户主目录下的配置/缓存目录
        if !p.starts_with(&home) || p == &home {
            outcome.failed.push((it.display.clone(), "受保护路径，已跳过".to_string()));
            continue;
        }
        let res = if p.is_dir() {
            std::fs::remove_dir_all(p)
        } else {
            std::fs::remove_file(p)
        };
        match res {
            Ok(_) => {
                outcome.removed += 1;
                outcome.cleaned_paths.push(it.display.clone());
            }
            Err(e) => outcome.failed.push((it.display.clone(), e.to_string())),
        }
    }
    outcome
}

/// 记录扫描时间，供界面排序使用。
pub fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}