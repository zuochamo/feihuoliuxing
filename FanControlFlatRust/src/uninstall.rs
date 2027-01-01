use crate::win::{self, Hkey, ERROR_NO_MORE_ITEMS, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};
use std::collections::{HashMap, HashSet};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const UNINSTALL_BASES: [&str; 2] = [
    "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
    "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RegRoot {
    Hklm,
    Hkcu,
}

impl RegRoot {
    pub fn hkey(self) -> Hkey {
        match self {
            RegRoot::Hklm => HKEY_LOCAL_MACHINE,
            RegRoot::Hkcu => HKEY_CURRENT_USER,
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            RegRoot::Hklm => "HKLM",
            RegRoot::Hkcu => "HKCU",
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

enum RegVal {
    Str(String),
    Dword(u32),
}

fn reg_get_str(vals: &HashMap<String, RegVal>, key: &str) -> String {
    match vals.get(key) {
        Some(RegVal::Str(s)) => s.trim().to_string(),
        _ => String::new(),
    }
}

fn reg_get_dword(vals: &HashMap<String, RegVal>, key: &str) -> Option<u32> {
    match vals.get(key) {
        Some(RegVal::Dword(v)) => Some(*v),
        Some(RegVal::Str(s)) => s.trim().parse::<u32>().ok(),
        _ => None,
    }
}

unsafe fn read_reg_values(root: Hkey, subkey: &str) -> Option<HashMap<String, RegVal>> {
    let mut key: Hkey = 0;
    if win::RegOpenKeyExW(root, win::wide(subkey).as_ptr(), 0, KEY_READ, &mut key) != 0 {
        return None;
    }
    let mut map = HashMap::new();
    let mut idx = 0u32;
    loop {
        let mut name_buf = [0u16; 512];
        let mut name_len = name_buf.len() as u32;
        let mut ty = 0u32;
        let mut data_len = 0u32;
        let rc = win::RegEnumValueW(
            key,
            idx,
            name_buf.as_mut_ptr(),
            &mut name_len,
            std::ptr::null_mut(),
            &mut ty,
            std::ptr::null_mut(),
            &mut data_len,
        );
        if rc == ERROR_NO_MORE_ITEMS as i32 {
            break;
        }
        if rc != 0 && rc != 234 {
            idx += 1;
            continue;
        }
        let raw_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
        if !raw_name.is_empty() {
            let wide_name = win::wide(&raw_name);
            let mut sz = 0u32;
            let mut ty2 = 0u32;
            if win::RegQueryValueExW(
                key,
                wide_name.as_ptr(),
                std::ptr::null_mut(),
                &mut ty2,
                std::ptr::null_mut(),
                &mut sz,
            ) == 0
                && sz > 0
                && sz <= 1024 * 1024
            {
                let mut buf = vec![0u8; sz as usize + 2];
                let mut sz2 = sz;
                if win::RegQueryValueExW(
                    key,
                    wide_name.as_ptr(),
                    std::ptr::null_mut(),
                    &mut ty2,
                    buf.as_mut_ptr(),
                    &mut sz2,
                ) == 0
                {
                    match ty2 {
                        1 | 2 => {
                            let words: Vec<u16> = buf[..sz2 as usize]
                                .chunks_exact(2)
                                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                                .take_while(|&w| w != 0)
                                .collect();
                            map.insert(
                                raw_name.to_lowercase(),
                                RegVal::Str(String::from_utf16_lossy(&words)),
                            );
                        }
                        4 if sz2 >= 4 => {
                            let v = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
                            map.insert(raw_name.to_lowercase(), RegVal::Dword(v));
                        }
                        _ => {}
                    }
                }
            }
        }
        idx += 1;
    }
    win::RegCloseKey(key);
    Some(map)
}

fn format_install_date(raw: &str) -> String {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() == 8 {
        format!("{}-{}-{}", &digits[0..4], &digits[4..6], &digits[6..8])
    } else if raw.trim().is_empty() {
        String::new()
    } else {
        raw.trim().to_string()
    }
}

fn valid_guid(s: &str) -> bool {
    if s.len() != 38 || !s.starts_with('{') || !s.ends_with('}') {
        return false;
    }
    let inner = &s[1..37];
    let bytes = inner.as_bytes();
    for (i, b) in bytes.iter().enumerate() {
        if i == 8 || i == 13 || i == 18 || i == 23 {
            if *b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

pub fn extract_guid(s: &str) -> Option<String> {
    let mut rest = s;
    while let Some(pos) = rest.find('{') {
        let sub = &rest[pos..];
        if sub.len() >= 38 {
            let cand = &sub[..38];
            if valid_guid(cand) {
                return Some(cand.to_string());
            }
        }
        rest = &rest[pos + 1..];
    }
    None
}

pub fn scan_installed() -> Vec<InstalledApp> {
    let mut apps: Vec<InstalledApp> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for root in [RegRoot::Hklm, RegRoot::Hkcu] {
        for base in UNINSTALL_BASES {
            for child in win::reg_enum_subkeys(root.hkey(), base) {
                let subkey = format!("{}\\{}", base, child);
                let Some(vals) = (unsafe { read_reg_values(root.hkey(), &subkey) }) else {
                    continue;
                };
                let name = reg_get_str(&vals, "displayname");
                if name.is_empty() {
                    continue;
                }
                if reg_get_dword(&vals, "systemcomponent").unwrap_or(0) == 1 {
                    continue;
                }
                if !reg_get_str(&vals, "parentkeyname").is_empty() {
                    continue;
                }
                let release_type = reg_get_str(&vals, "releasetype").to_lowercase();
                if release_type.contains("update") || release_type.contains("hotfix") {
                    continue;
                }
                let lname = name.to_lowercase();
                if lname.starts_with("update for ")
                    || lname.starts_with("security update for ")
                    || lname.starts_with("hotfix for ")
                {
                    continue;
                }
                let uninstall_string = reg_get_str(&vals, "uninstallstring");
                let quiet_uninstall_string = reg_get_str(&vals, "quietuninstallstring");
                let windows_installer = reg_get_dword(&vals, "windowsinstaller").unwrap_or(0) == 1;
                let product_code = extract_guid(&child)
                    .or_else(|| extract_guid(&uninstall_string))
                    .or_else(|| extract_guid(&quiet_uninstall_string));
                if uninstall_string.is_empty()
                    && quiet_uninstall_string.is_empty()
                    && !(windows_installer && product_code.is_some())
                {
                    continue;
                }
                let version = reg_get_str(&vals, "displayversion");
                let publisher = reg_get_str(&vals, "publisher");
                let dedupe = format!(
                    "d:{}|{}|{}",
                    lname,
                    version.to_lowercase(),
                    publisher.to_lowercase()
                );
                if !seen.insert(dedupe) {
                    continue;
                }
                let reg_path = format!("{}\\{}", root.short(), subkey);
                if !seen.insert(reg_path.clone()) {
                    continue;
                }
                apps.push(InstalledApp {
                    id: reg_path.clone(),
                    root,
                    subkey,
                    reg_path,
                    name,
                    version,
                    publisher,
                    install_location: reg_get_str(&vals, "installlocation"),
                    install_date: format_install_date(&reg_get_str(&vals, "installdate")),
                    size_kb: reg_get_dword(&vals, "estimatedsize").unwrap_or(0) as u64,
                    uninstall_string,
                    quiet_uninstall_string,
                    url: reg_get_str(&vals, "urlinfoabout"),
                    windows_installer,
                    product_code,
                });
            }
        }
    }
    apps.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.version.cmp(&b.version))
    });
    apps
}

pub fn expand_env(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let var = &after[..end];
            if !var.is_empty() && !var.contains('\\') && !var.contains('/') {
                if let Ok(v) = std::env::var(var) {
                    out.push_str(&v);
                    rest = &after[end + 1..];
                    continue;
                }
            }
            out.push('%');
            out.push_str(var);
            out.push('%');
            rest = &after[end + 1..];
        } else {
            out.push_str(&rest[start..]);
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn split_command_line(raw: &str) -> (String, String) {
    let t = raw.trim();
    if let Some(stripped) = t.strip_prefix('"') {
        if let Some(i) = stripped.find('"') {
            return (
                stripped[..i].to_string(),
                stripped[i + 1..].trim().to_string(),
            );
        }
    }
    let lower = t.to_ascii_lowercase();
    for ext in [".exe", ".cmd", ".bat", ".com"] {
        if let Some(pos) = lower.find(ext) {
            let end = pos + ext.len();
            let tail = &t[end..];
            if tail.is_empty()
                || tail.starts_with(char::is_whitespace)
                || tail.starts_with(',')
            {
                return (
                    t[..end].to_string(),
                    tail.trim().trim_start_matches(',').trim().to_string(),
                );
            }
        }
    }
    if let Some(pos) = t.find(char::is_whitespace) {
        (t[..pos].to_string(), t[pos..].trim().to_string())
    } else {
        (t.to_string(), String::new())
    }
}

pub fn uninstall_command(app: &InstalledApp) -> Option<UninstallCommand> {
    let raw_pick = if !app.uninstall_string.trim().is_empty() {
        app.uninstall_string.trim()
    } else {
        app.quiet_uninstall_string.trim()
    };
    let raw = expand_env(raw_pick);
    let lower = raw.to_lowercase();
    let quiet_lower = app.quiet_uninstall_string.to_lowercase();
    let is_msi = app.windows_installer || lower.contains("msiexec") || quiet_lower.contains("msiexec");
    if is_msi {
        if let Some(guid) = app
            .product_code
            .clone()
            .or_else(|| extract_guid(&raw))
            .or_else(|| extract_guid(&app.quiet_uninstall_string))
        {
            let args = format!("/x {}", guid);
            return Some(UninstallCommand {
                program: "msiexec.exe".to_string(),
                raw_args: args.clone(),
                display: format!("msiexec.exe {}", args),
                working_dir: None,
            });
        }
    }
    if raw.is_empty() {
        return None;
    }
    let (program, raw_args) = split_command_line(&raw);
    if program.is_empty() {
        return None;
    }
    let working_dir = Path::new(&program)
        .parent()
        .filter(|p| p.is_dir())
        .map(|p| p.to_string_lossy().to_string())
        .filter(|s| !s.trim().is_empty() && !s.to_lowercase().starts_with("c:\\windows\\"));
    let program_disp = if program.contains(' ') && !program.starts_with('"') {
        format!("\"{}\"", program)
    } else {
        program.clone()
    };
    let display = if raw_args.is_empty() {
        program_disp
    } else {
        format!("{} {}", program_disp, raw_args)
    };
    Some(UninstallCommand {
        program,
        raw_args,
        display,
        working_dir,
    })
}

pub fn run_uninstall(app: &InstalledApp) -> Result<String, String> {
    let cmd = uninstall_command(app).ok_or_else(|| "未找到可用的卸载命令".to_string())?;
    let mut c = std::process::Command::new(&cmd.program);
    if !cmd.raw_args.trim().is_empty() {
        c.raw_arg(&cmd.raw_args);
    }
    if let Some(dir) = &cmd.working_dir {
        c.current_dir(dir);
    }
    let mut child = c
        .spawn()
        .map_err(|e| format!("启动卸载程序失败（{}）：{}", cmd.program, e))?;
    let status = child
        .wait()
        .map_err(|e| format!("等待卸载程序结束失败：{}", e))?;
    let code = status.code().unwrap_or(-1);
    Ok(format!("卸载程序已结束（退出码 {}）", code))
}

// ======================= Leftover scanning =======================

#[derive(Clone, Debug)]
pub enum ResidueTarget {
    Path(PathBuf),
    Registry {
        root: RegRoot,
        subkey: String,
        full: String,
    },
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
    /// 仍被占用、已排入系统重启删除队列的残留项（重启后自动消失）
    pub pending_reboot: Vec<String>,
}

struct Keys {
    full: Vec<String>,
    words: Vec<String>,
}

fn strip_brackets(s: &str) -> String {
    let mut out = String::new();
    let mut depth = 0usize;
    for c in s.chars() {
        match c {
            '(' | '[' | '（' | '【' => depth += 1,
            ')' | ']' | '）' | '】' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

fn normalize_text(s: &str) -> String {
    let cleaned: String = s
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn compact_text(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).collect()
}

fn is_version_token(w: &str) -> bool {
    if w.is_empty() {
        return false;
    }
    if w.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return true;
    }
    let b = w.as_bytes();
    b.len() >= 2 && (b[0] == b'v' || b[0] == b'r') && b[1..].iter().all(|c| c.is_ascii_digit() || *c == b'.')
}

fn is_generic_word(w: &str) -> bool {
    matches!(
        w,
        "microsoft"
            | "windows"
            | "corporation"
            | "corp"
            | "inc"
            | "ltd"
            | "limited"
            | "llc"
            | "co"
            | "company"
            | "the"
            | "for"
            | "and"
            | "with"
            | "software"
            | "studio"
            | "technologies"
            | "technology"
            | "tech"
            | "systems"
            | "system"
            | "apps"
            | "app"
            | "application"
            | "applications"
            | "desktop"
            | "version"
            | "setup"
            | "installer"
            | "install"
            | "uninstall"
            | "uninstaller"
            | "update"
            | "updater"
            | "driver"
            | "drivers"
            | "runtime"
            | "redistributable"
            | "package"
            | "pack"
            | "client"
            | "server"
            | "pro"
            | "plus"
            | "free"
            | "home"
            | "edition"
            | "ultimate"
            | "professional"
            | "standard"
            | "community"
            | "enterprise"
            | "x64"
            | "x86"
            | "x32"
            | "arm64"
            | "bit"
            | "beta"
            | "alpha"
            | "release"
            | "preview"
            | "web"
            | "online"
            | "helper"
            | "service"
            | "services"
            | "manager"
            | "management"
            | "center"
            | "centre"
            | "tools"
            | "tool"
            | "utility"
            | "utilities"
            | "player"
            | "viewer"
            | "editor"
            | "reader"
            | "engine"
            | "framework"
            | "platform"
            | "component"
            | "components"
            | "library"
            | "libraries"
            | "support"
            | "assistant"
            | "control"
            | "suite"
    )
}

fn build_keys(app: &InstalledApp) -> Keys {
    let mut raw_names = vec![app.name.clone()];
    let install_raw = app.install_location.trim().trim_matches('"');
    if !install_raw.is_empty() {
        let expanded = expand_env(install_raw);
        let p = Path::new(&expanded);
        if let Some(n) = p.file_name() {
            raw_names.push(n.to_string_lossy().to_string());
        }
    }
    if let Some(parent) = uninstall_parent_dir(app) {
        if let Some(n) = parent.file_name() {
            raw_names.push(n.to_string_lossy().to_string());
        }
    }
    let mut full: Vec<String> = Vec::new();
    let mut words: Vec<String> = Vec::new();
    for raw in raw_names {
        let cleaned = strip_brackets(&raw);
        let norm = normalize_text(&cleaned);
        let filtered: Vec<&str> = norm
            .split(' ')
            .filter(|w| !w.is_empty() && !is_version_token(w) && !is_generic_word(w))
            .collect();
        let joined = filtered.join(" ");
        if joined.chars().count() >= 2 {
            full.push(joined);
        } else if norm.chars().count() >= 3
            && !norm.split(' ').any(|w| is_generic_word(w))
        {
            full.push(norm.clone());
        }
        for w in filtered {
            let clen = w.chars().count();
            if (w.is_ascii() && clen >= 3) || (!w.is_ascii() && clen >= 2) {
                words.push(w.to_string());
            }
        }
    }
    full.sort();
    full.dedup();
    words.sort();
    words.dedup();
    Keys { full, words }
}

fn known_vendor(n: &str) -> bool {
    matches!(
        n,
        "microsoft"
            | "google"
            | "mozilla"
            | "adobe"
            | "apple"
            | "intel"
            | "amd"
            | "nvidia"
            | "realtek"
            | "tencent"
            | "kingsoft"
            | "netease"
            | "baidu"
            | "alibaba"
            | "huawei"
            | "xiaomi"
            | "sogou"
            | "jetbrains"
            | "valve"
            | "ubisoft"
            | "blizzard"
            | "oracle"
            | "vmware"
            | "github"
            | "python"
            | "nodejs"
            | "everything"
    )
}

fn is_vendor_like(name: &str, keys: &Keys) -> bool {
    let n = normalize_text(&strip_brackets(name));
    if n.is_empty() {
        return false;
    }
    if known_vendor(&n) {
        return true;
    }
    keys.words.iter().any(|w| *w == n)
}

// Returns Some(true) for a strong match, Some(false) for a partial match.
fn match_strength(candidate: &str, keys: &Keys) -> Option<bool> {
    let n = normalize_text(&strip_brackets(candidate));
    if n.is_empty() || n.chars().count() < 2 {
        return None;
    }
    let nc = compact_text(&n);
    let n_words: Vec<&str> = n.split(' ').collect();
    for f in &keys.full {
        let fc = compact_text(f);
        if n == *f || (fc.chars().count() >= 3 && nc == fc) {
            return Some(true);
        }
        if n.starts_with(&format!("{} ", f)) {
            return Some(true);
        }
    }
    for w in &keys.words {
        if n_words.iter().any(|x| x == w) {
            if keys.full.len() == 1 && keys.full[0] == *w {
                return Some(true);
            }
            return Some(false);
        }
    }
    for f in &keys.full {
        if f.chars().count() >= 5 && (n.contains(f.as_str()) || (n.chars().count() >= 4 && f.contains(&n))) {
            return Some(false);
        }
    }
    for w in &keys.words {
        if w.chars().count() >= 5 && n.contains(w.as_str()) {
            return Some(false);
        }
    }
    None
}

fn exact_word_match(candidate: &str, keys: &Keys) -> bool {
    let n = normalize_text(&strip_brackets(candidate));
    if n.is_empty() {
        return false;
    }
    let ws: Vec<&str> = n.split(' ').collect();
    keys.words.iter().any(|w| {
        let wl = w.chars().count();
        (wl >= 4 || (!w.is_ascii() && wl >= 2)) && ws.iter().any(|x| x == w)
    })
}

fn uninstall_parent_dir(app: &InstalledApp) -> Option<PathBuf> {
    for raw in [&app.uninstall_string, &app.quiet_uninstall_string] {
        if raw.trim().is_empty() {
            continue;
        }
        let expanded = expand_env(raw.trim());
        if expanded.to_lowercase().contains("msiexec") {
            continue;
        }
        let (exe, _) = split_command_line(&expanded);
        let p = Path::new(&exe);
        let is_exe = p
            .extension()
            .map(|e| e.eq_ignore_ascii_case("exe"))
            .unwrap_or(false);
        if !is_exe {
            continue;
        }
        if let Some(parent) = p.parent() {
            if parent.is_dir() {
                return Some(parent.to_path_buf());
            }
        }
    }
    None
}

fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var(key).ok().map(PathBuf::from).filter(|p| !p.as_os_str().is_empty())
}

fn protected_paths() -> Vec<String> {
    let mut out = Vec::new();
    for k in [
        "WINDIR",
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
        "APPDATA",
        "LOCALAPPDATA",
        "USERPROFILE",
        "PUBLIC",
        "ALLUSERSPROFILE",
    ] {
        if let Some(p) = env_path(k) {
            out.push(p.to_string_lossy().replace('/', "\\").to_lowercase());
        }
    }
    if let Some(u) = env_path("USERPROFILE") {
        for sub in ["Desktop", "Documents", "Downloads", "Music", "Pictures", "Videos", "Favorites"] {
            out.push(u.join(sub).to_string_lossy().replace('/', "\\").to_lowercase());
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            out.push(dir.to_string_lossy().replace('/', "\\").to_lowercase());
        }
    }
    out
}

fn safe_to_delete(path: &Path) -> bool {
    if !path.exists() {
        return false;
    }
    let display = path.to_string_lossy().replace('/', "\\");
    let low = display.to_lowercase();
    let trimmed = low.trim_end_matches('\\');
    if trimmed.len() <= 3 {
        return false;
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\' {
        return false;
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if name.is_empty() || name == "." || name == ".." {
        return false;
    }
    let windir = env_path("WINDIR")
        .or_else(|| env_path("SystemRoot"))
        .map(|p| p.to_string_lossy().replace('/', "\\").to_lowercase().trim_end_matches('\\').to_string());
    if let Some(w) = windir {
        if trimmed == w || trimmed.starts_with(&format!("{}\\", w)) {
            return false;
        }
    }
    for root in protected_paths() {
        if root.is_empty() {
            continue;
        }
        let r = root.trim_end_matches('\\');
        if trimmed == r || r.starts_with(&format!("{}\\", trimmed)) {
            return false;
        }
    }
    if trimmed.ends_with("\\desktop")
        || trimmed.ends_with("\\start menu")
        || trimmed.ends_with("\\start menu\\programs")
    {
        return false;
    }
    if matches!(
        name.as_str(),
        "common files"
            | "windowsapps"
            | "modifiablewindowsapps"
            | "internet explorer"
            | "windows defender"
            | "windows nt"
            | "windows mail"
            | "windows media player"
            | "windows photo viewer"
            | "reference assemblies"
            | "uninstall information"
            | "installshield installation information"
    ) {
        return false;
    }
    true
}

fn safe_reg_subkey(subkey: &str) -> bool {
    let low = subkey.trim().trim_matches('\\').to_lowercase();
    if low.is_empty() {
        return false;
    }
    let denied = [
        "software",
        "software\\wow6432node",
        "software\\microsoft",
        "software\\microsoft\\windows",
        "software\\microsoft\\windows\\currentversion",
        "software\\classes",
        "software\\policies",
        "software\\wow6432node\\microsoft",
        "software\\wow6432node\\classes",
    ];
    if denied.contains(&low.as_str()) {
        return false;
    }
    low.split('\\').filter(|p| !p.is_empty()).count() >= 2
}

fn path_size(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.file_type().is_symlink() {
        return 0;
    }
    if meta.is_file() {
        return meta.len();
    }
    let mut total = 0u64;
    let mut budget = 100_000usize;
    let mut stack = vec![path.to_path_buf()];
    while let Some(p) = stack.pop() {
        if budget == 0 {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&p) else {
            continue;
        };
        for e in rd.flatten() {
            if budget == 0 {
                break;
            }
            budget = budget.saturating_sub(1);
            let Ok(m) = e.metadata() else {
                continue;
            };
            if m.file_type().is_symlink() {
                continue;
            }
            if m.is_dir() {
                stack.push(e.path());
            } else {
                total = total.saturating_add(m.len());
            }
        }
    }
    total
}

struct Collector {
    items: Vec<ResidueItem>,
    seen: HashMap<String, usize>,
    allow_default: bool,
}

impl Collector {
    fn rebuild_seen(&mut self) {
        self.seen.clear();
        for (idx, it) in self.items.iter().enumerate() {
            let key = match &it.target {
                ResidueTarget::Path(p) => format!("p:{}", p.to_string_lossy().replace('/', "\\").to_lowercase()),
                ResidueTarget::Registry { root, subkey, .. } => {
                    format!("r:{}:{}", root.short(), subkey.to_lowercase())
                }
            };
            self.seen.insert(key, idx);
        }
    }

    fn add_path(&mut self, path: PathBuf, reason: String, strong: bool) {
        if !safe_to_delete(&path) {
            return;
        }
        let display = path.to_string_lossy().to_string();
        let key = format!("p:{}", display.replace('/', "\\").to_lowercase());
        let norm = display
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase();
        let prefix = format!("{}\\", norm);
        let mut drop_new = false;
        let mut upgrade: Option<usize> = None;
        let mut remove_children: Vec<usize> = Vec::new();
        for (idx, it) in self.items.iter().enumerate() {
            let ResidueTarget::Path(existing) = &it.target else {
                continue;
            };
            let ex_norm = existing
                .to_string_lossy()
                .replace('/', "\\")
                .trim_end_matches('\\')
                .to_lowercase();
            let ex_prefix = format!("{}\\", ex_norm);
            if norm == ex_norm || norm.starts_with(&ex_prefix) {
                if it.strong || !strong {
                    drop_new = true;
                    break;
                }
                upgrade = Some(idx);
                break;
            }
            if ex_norm.starts_with(&prefix) {
                if strong || !it.strong {
                    remove_children.push(idx);
                } else {
                    drop_new = true;
                    break;
                }
            }
        }
        if drop_new {
            return;
        }
        if let Some(idx) = upgrade {
            let ex = &mut self.items[idx];
            ex.strong = true;
            ex.reason = reason;
            if self.allow_default {
                ex.selected = true;
            }
            return;
        }
        if !remove_children.is_empty() {
            for &idx in remove_children.iter().rev() {
                self.items.remove(idx);
            }
            self.rebuild_seen();
        }
        let selected = self.allow_default && strong;
        let kind = if path.is_dir() { "文件夹" } else { "快捷方式" };
        let size_bytes = path_size(&path);
        self.push(
            key,
            ResidueItem {
                target: ResidueTarget::Path(path),
                display,
                kind,
                reason,
                size_bytes,
                strong,
                selected,
            },
        );
    }

    fn add_reg(&mut self, root: RegRoot, subkey: String, reason: String, strong: bool) {
        if !safe_reg_subkey(&subkey) {
            return;
        }
        let key = format!("r:{}:{}", root.short(), subkey.to_lowercase());
        let full = format!("{}\\{}", root.short(), subkey);
        let selected = self.allow_default && strong;
        self.push(
            key,
            ResidueItem {
                target: ResidueTarget::Registry {
                    root,
                    subkey,
                    full: full.clone(),
                },
                display: full,
                kind: "注册表",
                reason,
                size_bytes: 0,
                strong,
                selected,
            },
        );
    }

    fn push(&mut self, key: String, item: ResidueItem) {
        let allow = self.allow_default;
        if let Some(&idx) = self.seen.get(&key) {
            let ex = &mut self.items[idx];
            if item.strong && !ex.strong {
                ex.strong = true;
                ex.reason = item.reason;
                if allow {
                    ex.selected = true;
                }
            }
            return;
        }
        self.seen.insert(key, self.items.len());
        self.items.push(item);
    }
}

fn is_skip_root_dir(name: &str) -> bool {
    let n = name.to_lowercase();
    matches!(
        n.as_str(),
        "common files"
            | "windowsapps"
            | "modifiablewindowsapps"
            | "internet explorer"
            | "windows defender"
            | "windows nt"
            | "windows mail"
            | "windows media player"
            | "windows photo viewer"
            | "reference assemblies"
            | "dotnet"
            | "microsoft.net"
            | "msbuild"
            | "uninstall information"
            | "installshield installation information"
            | "package cache"
            | "temp"
    )
}

fn scan_base_dir(root: &Path, keys: &Keys, col: &mut Collector, reason: &str) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if is_skip_root_dir(&name) {
            continue;
        }
        let path = entry.path();
        let m = match_strength(&name, keys);
        if m == Some(true) {
            col.add_path(path, reason.to_string(), true);
            continue;
        }
        let mut child_found = false;
        if is_vendor_like(&name, keys) {
            if let Ok(children) = std::fs::read_dir(&path) {
                for ch in children.flatten().take(64) {
                    if ch.file_type().map(|f| f.is_dir()).unwrap_or(false) {
                        let cname = ch.file_name().to_string_lossy().to_string();
                        if let Some(mut strong) = match_strength(&cname, keys) {
                            if !strong && exact_word_match(&cname, keys) {
                                strong = true;
                            }
                            let r = if strong {
                                reason.to_string()
                            } else {
                                format!("{}（部分匹配，请确认）", reason)
                            };
                            col.add_path(ch.path(), r, strong);
                            child_found = true;
                        }
                    }
                }
            }
        }
        if !child_found {
            if let Some(strong) = m {
                let r = if strong {
                    reason.to_string()
                } else {
                    format!("{}（部分匹配，请确认）", reason)
                };
                col.add_path(path, r, strong);
            }
        }
    }
}

fn scan_shortcut_dir(root: &Path, depth: usize, keys: &Keys, col: &mut Collector, reason: &str) {
    if depth == 0 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().to_string();
        if ft.is_dir() {
            if let Some(mut strong) = match_strength(&name, keys) {
                if !strong && exact_word_match(&name, keys) {
                    strong = true;
                }
                let r = if strong {
                    reason.to_string()
                } else {
                    format!("{}（部分匹配，请确认）", reason)
                };
                col.add_path(path, r, strong);
            } else if depth > 1 {
                scan_shortcut_dir(&path, depth - 1, keys, col, reason);
            }
        } else if ft.is_file() {
            let is_shortcut = path
                .extension()
                .map(|e| e.eq_ignore_ascii_case("lnk") || e.eq_ignore_ascii_case("url"))
                .unwrap_or(false);
            if !is_shortcut {
                continue;
            }
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            if let Some(mut strong) = match_strength(&stem, keys) {
                if !strong && exact_word_match(&stem, keys) {
                    strong = true;
                }
                let r = if strong {
                    format!("{}（快捷方式）", reason)
                } else {
                    format!("{}（快捷方式，部分匹配，请确认）", reason)
                };
                col.add_path(path, r, strong);
            }
        }
    }
}

fn is_skip_reg_container(name_lower: &str) -> bool {
    matches!(
        name_lower,
        "windows"
            | "classes"
            | "policies"
            | "clients"
            | "registeredapplications"
            | "schemes"
            | "wow6432node"
            | "setup"
    )
}

fn scan_residue_registry(keys: &Keys, col: &mut Collector) {
    let bases = [
        (RegRoot::Hkcu, "Software"),
        (RegRoot::Hkcu, "Software\\WOW6432Node"),
        (RegRoot::Hklm, "Software"),
        (RegRoot::Hklm, "Software\\WOW6432Node"),
    ];
    for (root, base) in bases {
        for child in win::reg_enum_subkeys(root.hkey(), base) {
            let cl = child.to_lowercase();
            if is_skip_reg_container(&cl) {
                continue;
            }
            let child_path = format!("{}\\{}", base, child);
            let m = match_strength(&child, keys);
            if m == Some(true) {
                col.add_reg(
                    root,
                    child_path,
                    "名称匹配的注册表软件项".to_string(),
                    true,
                );
                continue;
            }
            let mut child_found = false;
            if is_vendor_like(&child, keys) || m == Some(true) {
                let grandchildren = win::reg_enum_subkeys(root.hkey(), &child_path);
                for gc in grandchildren.into_iter().take(128) {
                    if let Some(mut strong) = match_strength(&gc, keys) {
                        if !strong && exact_word_match(&gc, keys) {
                            strong = true;
                        }
                        let r = if strong {
                            "名称匹配的注册表软件项".to_string()
                        } else {
                            "注册表软件项（部分匹配，请确认）".to_string()
                        };
                        col.add_reg(root, format!("{}\\{}", child_path, gc), r, strong);
                        child_found = true;
                    }
                }
            }
            if !child_found {
                if let Some(true) = m {
                    col.add_reg(
                        root,
                        child_path,
                        "名称匹配的注册表软件项".to_string(),
                        true,
                    );
                }
            }
        }
    }
}

pub fn scan_residues(app: &InstalledApp) -> ResidueReport {
    let still_installed = win::reg_read_string(app.root.hkey(), &app.subkey, "DisplayName").is_some();
    let keys = build_keys(app);
    let mut col = Collector {
        items: Vec::new(),
        seen: HashMap::new(),
        allow_default: !still_installed,
    };

    // 1. Install location recorded in registry.
    let install_raw = app.install_location.trim().trim_matches('"');
    if !install_raw.is_empty() {
        let p = PathBuf::from(
            expand_env(install_raw)
                .trim()
                .trim_end_matches(|c| c == '\\' || c == '/')
                .to_string(),
        );
        if p.is_dir() {
            col.add_path(p, "安装目录（注册表记录）".to_string(), true);
        }
    }

    // 2. Folder containing the uninstaller.
    if let Some(parent) = uninstall_parent_dir(app) {
        if safe_to_delete(&parent) {
            let base = parent
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let strength = match_strength(&base, &keys);
            if let Some(strong) = strength {
                let reason = if strong {
                    "卸载程序所在目录"
                } else {
                    "卸载程序所在目录（部分匹配，请确认）"
                };
                col.add_path(parent, reason.to_string(), strong);
            }
        }
    }

    // 3. Program / data directories.
    let roots: [(&str, &str); 5] = [
        ("ProgramFiles", "Program Files 中名称匹配的文件夹"),
        ("ProgramFiles(x86)", "Program Files (x86) 中名称匹配的文件夹"),
        ("ProgramData", "ProgramData 中名称匹配的文件夹"),
        ("LOCALAPPDATA", "用户本地数据中名称匹配的文件夹"),
        ("APPDATA", "用户漫游数据中名称匹配的文件夹"),
    ];
    for (var, reason) in roots {
        if let Some(root) = env_path(var) {
            scan_base_dir(&root, &keys, &mut col, reason);
        }
    }
    if let Some(local) = env_path("LOCALAPPDATA") {
        let programs = local.join("Programs");
        if programs.is_dir() {
            scan_base_dir(&programs, &keys, &mut col, "用户程序目录中名称匹配的文件夹");
        }
    }

    // 4. Start menu and desktop shortcuts.
    if let Some(pd) = env_path("ProgramData") {
        let dir = pd.join("Microsoft\\Windows\\Start Menu\\Programs");
        if dir.is_dir() {
            scan_shortcut_dir(&dir, 2, &keys, &mut col, "开始菜单中的快捷方式");
        }
    }
    if let Some(ad) = env_path("APPDATA") {
        let dir = ad.join("Microsoft\\Windows\\Start Menu\\Programs");
        if dir.is_dir() {
            scan_shortcut_dir(&dir, 2, &keys, &mut col, "开始菜单中的快捷方式");
        }
    }
    if let Some(up) = env_path("USERPROFILE") {
        let dir = up.join("Desktop");
        if dir.is_dir() {
            scan_shortcut_dir(&dir, 1, &keys, &mut col, "桌面快捷方式");
        }
    }
    if let Some(pb) = env_path("PUBLIC") {
        let dir = pb.join("Desktop");
        if dir.is_dir() {
            scan_shortcut_dir(&dir, 1, &keys, &mut col, "桌面快捷方式");
        }
    }

    // 5. Registry keys.
    scan_residue_registry(&keys, &mut col);

    let kind_order = |k: &str| match k {
        "文件夹" => 0,
        "快捷方式" => 1,
        _ => 2,
    };
    col.items.sort_by(|a, b| {
        b.strong
            .cmp(&a.strong)
            .then_with(|| kind_order(a.kind).cmp(&kind_order(b.kind)))
            .then_with(|| a.display.to_lowercase().cmp(&b.display.to_lowercase()))
    });

    ResidueReport {
        app_id: app.id.clone(),
        app_name: app.name.clone(),
        still_installed,
        items: col.items,
    }
}

// ======================= Cleaning =======================

const ERROR_ACCESS_DENIED: i32 = 5;
const ERROR_SHARING_VIOLATION: i32 = 32;
const ERROR_LOCK_VIOLATION: i32 = 33;
const MOVEFILE_DELAY_UNTIL_REBOOT: u32 = 0x4;

/// 被占用 / 拒绝访问这类“暂时删不掉”的错误，值得重试或排到重启后处理。
fn is_busy_error(e: &std::io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(ERROR_ACCESS_DENIED) | Some(ERROR_SHARING_VIOLATION) | Some(ERROR_LOCK_VIOLATION)
    )
}

fn remove_path_once(path: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    let ft = meta.file_type();
    if ft.is_symlink() {
        if meta.is_dir() {
            std::fs::remove_dir(path)
        } else {
            std::fs::remove_file(path)
        }
    } else if ft.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

/// 清除只读属性（部分残留文件/目录带只读位，直接删除会报拒绝访问）。
fn clear_readonly_tree(path: &Path) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if meta.file_type().is_symlink() {
        return;
    }
    if meta.is_dir() {
        if let Ok(rd) = std::fs::read_dir(path) {
            for entry in rd.flatten() {
                clear_readonly_tree(&entry.path());
            }
        }
    }
    if meta.permissions().readonly() {
        let mut perms = meta.permissions();
        perms.set_readonly(false);
        let _ = std::fs::set_permissions(path, perms);
    }
}

/// 普通删除：遇到占用/拒绝访问时先清只读位，再退避重试几次
/// （刚卸载完的程序、外壳扩展可能还映射着目录里的 DLL，卸载器一退出就能删掉）。
fn remove_path(path: &Path) -> std::io::Result<()> {
    const RETRY_DELAYS_MS: [u64; 5] = [0, 200, 400, 800, 1600];
    let mut last: Option<std::io::Error> = None;
    for (i, delay) in RETRY_DELAYS_MS.iter().enumerate() {
        if *delay > 0 {
            std::thread::sleep(std::time::Duration::from_millis(*delay));
        }
        match remove_path_once(path) {
            Ok(()) => return Ok(()),
            Err(e) => {
                if e.kind() == std::io::ErrorKind::NotFound {
                    return Ok(());
                }
                let busy = is_busy_error(&e);
                if i == 0 {
                    clear_readonly_tree(path);
                }
                last = Some(e);
                if !busy {
                    break;
                }
            }
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("删除失败")))
}

/// 把单个路径登记为“重启后删除”（写入系统 PendingFileRenameOperations）。
fn schedule_delete_on_reboot(path: &Path) -> std::io::Result<()> {
    let wide = win::wide(&path.to_string_lossy());
    let ok = unsafe { win::MoveFileExW(wide.as_ptr(), std::ptr::null(), MOVEFILE_DELAY_UNTIL_REBOOT) };
    if ok != 0 {
        Ok(())
    } else {
        Err(std::io::Error::from_raw_os_error(unsafe { win::GetLastError() } as i32))
    }
}

/// 仍然删不掉的残留：能删的继续删，被占用的文件/空目录逐个排入系统重启删除队列
/// （先子项后目录，保证系统在下次启动早期按顺序删除）。`queued` 返回排队数量。
fn defer_locked_entries(path: &Path, queued: &mut usize) -> std::io::Result<()> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let ft = meta.file_type();
    if ft.is_symlink() || !ft.is_dir() {
        let res = if ft.is_symlink() && meta.is_dir() {
            std::fs::remove_dir(path)
        } else {
            std::fs::remove_file(path)
        };
        return match res {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => {
                schedule_delete_on_reboot(path)?;
                *queued += 1;
                Ok(())
            }
        };
    }
    match std::fs::read_dir(path) {
        Ok(rd) => {
            for entry in rd.flatten() {
                defer_locked_entries(&entry.path(), queued)?;
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => {
            schedule_delete_on_reboot(path)?;
            *queued += 1;
            return Ok(());
        }
    }
    match std::fs::remove_dir(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => {
            schedule_delete_on_reboot(path)?;
            *queued += 1;
            Ok(())
        }
    }
}

fn describe_remove_error(e: &std::io::Error) -> String {
    let hint = match e.raw_os_error() {
        Some(ERROR_ACCESS_DENIED) => "拒绝访问，文件可能仍被其他程序占用或受保护",
        Some(ERROR_SHARING_VIOLATION) | Some(ERROR_LOCK_VIOLATION) => "文件正被其他程序占用",
        _ => "",
    };
    if hint.is_empty() {
        e.to_string()
    } else {
        format!("{}（{}）", hint, e)
    }
}

fn export_reg_backup(full_path: &str, file: &Path) -> bool {
    let mut c = std::process::Command::new("reg.exe");
    let file_s = file.to_string_lossy().to_string();
    c.args(["export", full_path, file_s.as_str(), "/y"])
        .creation_flags(CREATE_NO_WINDOW);
    c.output().map(|o| o.status.success()).unwrap_or(false)
}

pub fn clean_residues(items: &[ResidueItem]) -> CleanOutcome {
    let mut outcome = CleanOutcome::default();
    let mut selected: Vec<&ResidueItem> = items.iter().filter(|i| i.selected).collect();
    if selected.is_empty() {
        return outcome;
    }
    selected.sort_by_key(|i| match &i.target {
        ResidueTarget::Path(p) => (0u8, p.to_string_lossy().len()),
        ResidueTarget::Registry { .. } => (1u8, 0),
    });
    let has_reg = selected
        .iter()
        .any(|i| matches!(i.target, ResidueTarget::Registry { .. }));
    let mut backup_dir: Option<PathBuf> = None;
    if has_reg {
        let now = win::current_local_time();
        let name = format!(
            "{:04}{:02}{:02}-{:02}{:02}{:02}",
            now.year, now.month, now.day, now.hour, now.minute, now.second
        );
        let dir = crate::config::config_dir()
            .join("uninstall_backups")
            .join(name);
        if std::fs::create_dir_all(&dir).is_ok() {
            backup_dir = Some(dir);
        }
    }
    let mut reg_idx = 0usize;
    let mut removed_roots: Vec<String> = Vec::new();
    for item in selected {
        match &item.target {
            ResidueTarget::Path(path) => {
                let norm = item
                    .display
                    .replace('/', "\\")
                    .trim_end_matches('\\')
                    .to_lowercase();
                if removed_roots
                    .iter()
                    .any(|r| norm.starts_with(&format!("{}\\", r)))
                {
                    outcome.removed += 1;
                    outcome.cleaned_paths.push(item.display.clone());
                    continue;
                }
                if !safe_to_delete(path) {
                    outcome
                        .failed
                        .push((item.display.clone(), "路径受系统保护或已不存在".to_string()));
                    continue;
                }
                match remove_path(path) {
                    Ok(()) => {
                        removed_roots.push(norm);
                        outcome.removed += 1;
                        outcome.cleaned_paths.push(item.display.clone());
                    }
                    Err(e) => {
                        // 重试后仍删不掉（典型：刚卸载的程序/外壳扩展还映射着残留 DLL）：
                        // 能删的先删，删不掉的排到系统重启后自动删除，不再当作硬失败。
                        let mut queued = 0usize;
                        match defer_locked_entries(path, &mut queued) {
                            Ok(()) if queued == 0 => {
                                removed_roots.push(norm);
                                outcome.removed += 1;
                                outcome.cleaned_paths.push(item.display.clone());
                            }
                            Ok(()) => {
                                removed_roots.push(norm);
                                outcome.pending_reboot.push(item.display.clone());
                            }
                            Err(e2) => outcome.failed.push((
                                item.display.clone(),
                                format!(
                                    "{}；登记重启后删除也失败：{}",
                                    describe_remove_error(&e),
                                    describe_remove_error(&e2)
                                ),
                            )),
                        }
                    }
                }
            }
            ResidueTarget::Registry { root, subkey, full } => {
                if !safe_reg_subkey(subkey) {
                    outcome
                        .failed
                        .push((item.display.clone(), "注册表路径受系统保护".to_string()));
                    continue;
                }
                let Some(dir) = &backup_dir else {
                    outcome.failed.push((
                        item.display.clone(),
                        "无法创建注册表备份目录，已跳过删除".to_string(),
                    ));
                    continue;
                };
                let file = dir.join(format!("reg_{:02}.reg", reg_idx + 1));
                reg_idx += 1;
                if !export_reg_backup(full, &file) {
                    outcome.failed.push((
                        item.display.clone(),
                        "注册表备份失败，已跳过删除".to_string(),
                    ));
                    continue;
                }
                outcome.backup_count += 1;
                let rc = unsafe { win::RegDeleteTreeW(root.hkey(), win::wide(subkey).as_ptr()) };
                if rc == 0 || rc == 2 {
                    outcome.removed += 1;
                    outcome.cleaned_paths.push(item.display.clone());
                } else {
                    outcome
                        .failed
                        .push((item.display.clone(), format!("删除失败（错误 {}）", rc)));
                }
            }
        }
    }
    if outcome.backup_count > 0 {
        outcome.backup_dir = backup_dir.map(|d| d.to_string_lossy().to_string());
    }
    outcome
}
