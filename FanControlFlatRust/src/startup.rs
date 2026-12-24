use crate::win::{self, Hkey, ERROR_NO_MORE_ITEMS, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};
use std::path::{Path, PathBuf};

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN32_KEY: &str = "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run";
const APPROVED_RUN: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";
const APPROVED_RUN32: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run32";
const APPROVED_FOLDER: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\StartupFolder";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StartupSource {
    HkcuRun,
    HklmRun,
    HklmRun32,
    UserFolder,
    CommonFolder,
}

impl StartupSource {
    fn id_prefix(self) -> &'static str {
        match self {
            StartupSource::HkcuRun => "hkcu_run",
            StartupSource::HklmRun => "hklm_run",
            StartupSource::HklmRun32 => "hklm_run32",
            StartupSource::UserFolder => "user_startup",
            StartupSource::CommonFolder => "common_startup",
        }
    }

    fn order(self) -> u8 {
        match self {
            StartupSource::HkcuRun => 0,
            StartupSource::HklmRun => 1,
            StartupSource::HklmRun32 => 2,
            StartupSource::UserFolder => 3,
            StartupSource::CommonFolder => 4,
        }
    }

    fn is_registry(self) -> bool {
        matches!(
            self,
            StartupSource::HkcuRun | StartupSource::HklmRun | StartupSource::HklmRun32
        )
    }

    pub fn scope(self) -> &'static str {
        match self {
            StartupSource::HkcuRun | StartupSource::UserFolder => "当前用户",
            _ => "所有用户",
        }
    }

    pub fn kind(self) -> &'static str {
        if self.is_registry() {
            "注册表"
        } else {
            "启动文件夹"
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

fn run_target(source: StartupSource) -> (Hkey, &'static str) {
    match source {
        StartupSource::HkcuRun => (HKEY_CURRENT_USER, RUN_KEY),
        StartupSource::HklmRun => (HKEY_LOCAL_MACHINE, RUN_KEY),
        StartupSource::HklmRun32 => (HKEY_LOCAL_MACHINE, RUN32_KEY),
        _ => (HKEY_CURRENT_USER, RUN_KEY),
    }
}

fn approval_target(source: StartupSource) -> (Hkey, &'static str) {
    match source {
        StartupSource::HkcuRun => (HKEY_CURRENT_USER, APPROVED_RUN),
        StartupSource::HklmRun => (HKEY_LOCAL_MACHINE, APPROVED_RUN),
        StartupSource::HklmRun32 => (HKEY_LOCAL_MACHINE, APPROVED_RUN32),
        StartupSource::UserFolder => (HKEY_CURRENT_USER, APPROVED_FOLDER),
        StartupSource::CommonFolder => (HKEY_LOCAL_MACHINE, APPROVED_FOLDER),
    }
}

fn startup_folders() -> Vec<(StartupSource, PathBuf)> {
    let mut out = Vec::new();
    if let Ok(appdata) = std::env::var("APPDATA") {
        out.push((
            StartupSource::UserFolder,
            Path::new(&appdata).join("Microsoft\\Windows\\Start Menu\\Programs\\Startup"),
        ));
    }
    if let Ok(program_data) = std::env::var("ProgramData") {
        out.push((
            StartupSource::CommonFolder,
            Path::new(&program_data).join("Microsoft\\Windows\\Start Menu\\Programs\\Startup"),
        ));
    }
    out
}

fn enum_run_values(root: Hkey, subkey: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    unsafe {
        let mut key: Hkey = 0;
        if win::RegOpenKeyExW(root, win::wide(subkey).as_ptr(), 0, KEY_READ, &mut key) != 0 {
            return out;
        }
        let mut idx = 0u32;
        loop {
            let mut name_buf = [0u16; 512];
            let mut name_len = name_buf.len() as u32;
            let mut ty = 0u32;
            let rc = win::RegEnumValueW(
                key,
                idx,
                name_buf.as_mut_ptr(),
                &mut name_len,
                std::ptr::null_mut(),
                &mut ty,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            if rc == ERROR_NO_MORE_ITEMS as i32 {
                break;
            }
            if rc == 0 && name_len > 0 {
                let name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
                if !name.is_empty() {
                    let wide_name = win::wide(&name);
                    let mut size = 0u32;
                    let mut ty2 = 0u32;
                    if win::RegQueryValueExW(
                        key,
                        wide_name.as_ptr(),
                        std::ptr::null_mut(),
                        &mut ty2,
                        std::ptr::null_mut(),
                        &mut size,
                    ) == 0
                        && size > 0
                        && size <= 256 * 1024
                    {
                        let mut buf = vec![0u8; size as usize + 2];
                        let mut size2 = size;
                        if win::RegQueryValueExW(
                            key,
                            wide_name.as_ptr(),
                            std::ptr::null_mut(),
                            &mut ty2,
                            buf.as_mut_ptr(),
                            &mut size2,
                        ) == 0
                            && (ty2 == 1 || ty2 == 2)
                        {
                            let words: Vec<u16> = buf[..size2 as usize]
                                .chunks_exact(2)
                                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                                .take_while(|&w| w != 0)
                                .collect();
                            out.push((name, String::from_utf16_lossy(&words)));
                        }
                    }
                }
            }
            idx += 1;
        }
        win::RegCloseKey(key);
    }
    out
}

fn approval_disabled(root: Hkey, subkey: &str, name: &str) -> bool {
    match win::reg_read_bytes(root, subkey, name) {
        Some((bytes, _)) => bytes.first().map(|b| (b & 1) == 1).unwrap_or(false),
        None => false,
    }
}

pub fn scan() -> Vec<StartupItem> {
    let mut items = Vec::new();
    for (source, root, key) in [
        (StartupSource::HkcuRun, HKEY_CURRENT_USER, RUN_KEY),
        (StartupSource::HklmRun, HKEY_LOCAL_MACHINE, RUN_KEY),
        (StartupSource::HklmRun32, HKEY_LOCAL_MACHINE, RUN32_KEY),
    ] {
        let (aroot, akey) = approval_target(source);
        for (name, command) in enum_run_values(root, key) {
            if name.is_empty() {
                continue;
            }
            let disabled = approval_disabled(aroot, akey, &name);
            items.push(StartupItem {
                id: format!("{}:{}", source.id_prefix(), name.to_lowercase()),
                name: name.clone(),
                command: command.trim().to_string(),
                source,
                enabled: !disabled,
                key_name: name,
                path: None,
            });
        }
    }
    for (source, dir) in startup_folders() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let (aroot, akey) = approval_target(source);
        for entry in entries.flatten() {
            let path = entry.path();
            let is_file = entry.file_type().map(|t| t.is_file()).unwrap_or(false);
            if !is_file || path.is_dir() {
                continue;
            }
            let file_name = entry.file_name().to_string_lossy().to_string();
            if file_name.is_empty()
                || file_name.eq_ignore_ascii_case("desktop.ini")
                || file_name.starts_with('.')
            {
                continue;
            }
            let disabled = approval_disabled(aroot, akey, &file_name);
            items.push(StartupItem {
                id: format!("{}:{}", source.id_prefix(), file_name.to_lowercase()),
                name: file_name.clone(),
                command: path.to_string_lossy().to_string(),
                source,
                enabled: !disabled,
                key_name: file_name,
                path: Some(path),
            });
        }
    }
    items.sort_by(|a, b| {
        (a.source.order(), a.name.to_lowercase()).cmp(&(b.source.order(), b.name.to_lowercase()))
    });
    items
}

fn reg_error(action: &str, name: &str, code: u32) -> String {
    let hint = if code == 5 {
        "，需要以管理员身份运行"
    } else {
        ""
    };
    format!("{}启动项「{}」失败（错误码 {}）{}", action, name, code, hint)
}

pub fn set_enabled(item: &StartupItem, enabled: bool) -> Result<(), String> {
    if !item.source.is_registry() {
        let exists = item.path.as_ref().map(|p| p.exists()).unwrap_or(false);
        if !exists {
            return Err(format!("启动文件「{}」已不存在", item.name));
        }
    }
    let (root, key) = approval_target(item.source);
    let mut data = [0u8; 12];
    if enabled {
        data[0] = 0x02;
    } else {
        data[0] = 0x03;
        let mut ft = win::FileTime::default();
        unsafe {
            win::GetSystemTimeAsFileTime(&mut ft);
        }
        data[4..8].copy_from_slice(&ft.low.to_le_bytes());
        data[8..12].copy_from_slice(&ft.high.to_le_bytes());
    }
    win::reg_write_bytes(root, key, &item.key_name, &data)
        .map_err(|code| reg_error(if enabled { "启用" } else { "禁用" }, &item.name, code))
}

pub fn delete(item: &StartupItem) -> Result<(), String> {
    if item.source.is_registry() {
        let (root, key) = run_target(item.source);
        win::reg_delete_value(root, key, &item.key_name)
            .map_err(|code| reg_error("删除", &item.name, code))?;
        let (aroot, akey) = approval_target(item.source);
        let _ = win::reg_delete_value(aroot, akey, &item.key_name);
        return Ok(());
    }
    let path = item
        .path
        .as_ref()
        .ok_or_else(|| format!("找不到启动项「{}」的文件路径", item.name))?;
    std::fs::remove_file(path)
        .map_err(|e| format!("删除启动文件「{}」失败：{}", item.name, e))?;
    let (aroot, akey) = approval_target(item.source);
    let _ = win::reg_delete_value(aroot, akey, &item.key_name);
    Ok(())
}
