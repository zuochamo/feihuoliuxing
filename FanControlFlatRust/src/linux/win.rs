//! Linux (Ubuntu) 平台适配层：提供与 Windows `win` 模块同名的少量系统接口。
#![allow(dead_code)]

use std::process::Command;
use std::time::{Duration, SystemTime as StdSystemTime, UNIX_EPOCH};

pub const SW_SHOWNORMAL: i32 = 1;

#[derive(Clone, Copy, Default, Debug)]
pub struct SystemTime {
    pub year: u16,
    pub month: u16,
    pub day_of_week: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub milliseconds: u16,
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// 是否以 root 身份运行（Linux 下硬件传感器读取权限与 Windows 的管理员类似）。
pub fn is_elevated() -> bool {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("Uid:"))
                .and_then(|l| l.split_whitespace().nth(1).map(|v| v == "0"))
        })
        .unwrap_or(false)
}

pub fn module_path() -> String {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "FeiHuoLiuXing".to_string())
}

/// 使用 xdg-open 打开链接、目录或文件；等价于 Windows 的 ShellExecute。
pub fn shell_execute(_op: &str, file: &str, params: &str, dir: &str, _show: i32) -> bool {
    let target = if params.trim().is_empty() {
        file.to_string()
    } else {
        format!("{} {}", file, params)
    };
    let cmd = if dir.trim().is_empty() {
        format!("xdg-open {} >/dev/null 2>&1 &", shell_quote(&target))
    } else {
        format!("cd {} && xdg-open {} >/dev/null 2>&1 &", shell_quote(dir), shell_quote(&target))
    };
    Command::new("sh").arg("-c").arg(cmd).spawn().is_ok()
}

pub fn open_config_dir(dir: &str) {
    shell_execute("open", dir, "", "", SW_SHOWNORMAL);
}

pub fn sleep_ms(ms: u32) {
    std::thread::sleep(Duration::from_millis(ms as u64));
}

pub fn uptime_secs() -> u64 {
    std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next().and_then(|v| v.parse::<f64>().ok()))
        .map(|v| v as u64)
        .unwrap_or(0)
}

pub fn current_local_time() -> SystemTime {
    let now = StdSystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs() as libc::time_t;
    let millis = (now.subsec_millis()) as u16;
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&secs, &mut tm).is_null() {
            return SystemTime::default();
        }
        SystemTime {
            year: (tm.tm_year + 1900) as u16,
            month: (tm.tm_mon + 1) as u16,
            day_of_week: tm.tm_wday as u16,
            day: tm.tm_mday as u16,
            hour: tm.tm_hour as u16,
            minute: tm.tm_min as u16,
            second: tm.tm_sec as u16,
            milliseconds: millis,
        }
    }
}

pub fn computer_name() -> Option<String> {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("HOSTNAME").ok())
}

fn autostart_path() -> std::path::PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    base.join("autostart").join("feihuoliuxing.desktop")
}

pub fn auto_start_enabled() -> bool {
    autostart_path().is_file()
}

pub fn set_auto_start(enable: bool) -> Result<(), String> {
    let path = autostart_path();
    if enable {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let exe = module_path();
        let content = format!(
            "[Desktop Entry]\nType=Application\nName=飞火流星\nComment=硬件监控与系统工具箱\nExec={}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
            exe
        );
        std::fs::write(&path, content).map_err(|e| e.to_string())?;
    } else if path.exists() {
        std::fs::remove_file(&path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Windows 版遗留的宽字符辅助函数（Linux 版不使用）。
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}