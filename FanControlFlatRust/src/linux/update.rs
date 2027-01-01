//! Linux 版应用内更新：从更新源读取 update.json，下载 .deb 安装包后调用安装程序。
use crate::model::APP_VERSION;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const UPDATE_SOURCE: &str = "https://github.com/zuochamo/feihuoliuxing/releases/latest/download";
const MANIFEST_NAME: &str = "update.json";

pub fn effective_source(configured: &str) -> String {
    let s = configured.trim();
    if s.is_empty() {
        UPDATE_SOURCE.to_string()
    } else {
        s.to_string()
    }
}

#[derive(Clone, Debug, Deserialize)]
struct UpdateManifest {
    version: String,
    #[serde(default)]
    file: String,
    #[serde(default)]
    notes: String,
}

#[derive(Clone, Debug)]
pub struct UpdateInfo {
    pub version: String,
    pub notes: String,
    pub installer: PathBuf,
    pub size: u64,
}

fn parse_version(v: &str) -> Vec<u64> {
    v.trim()
        .trim_start_matches('v')
        .split(['.', '-', '+'])
        .map(|p| {
            let digits: String = p.chars().take_while(|c| c.is_ascii_digit()).collect();
            digits.parse::<u64>().unwrap_or(0)
        })
        .collect()
}

fn is_newer(remote: &str, local: &str) -> bool {
    let r = parse_version(remote);
    let l = parse_version(local);
    let n = r.len().max(l.len());
    for i in 0..n {
        let rv = r.get(i).copied().unwrap_or(0);
        let lv = l.get(i).copied().unwrap_or(0);
        if rv != lv {
            return rv > lv;
        }
    }
    false
}

fn is_url(s: &str) -> bool {
    s.starts_with("http://") || s.starts_with("https://")
}

fn join_source(source: &str, name: &str) -> String {
    format!("{}/{}", source.trim_end_matches('/'), name)
}

fn curl_get_text(url: &str) -> Result<String, String> {
    let out = Command::new("curl")
        .args(["-fsSL", "--connect-timeout", "10", "--max-time", "30", url])
        .output()
        .map_err(|e| format!("无法运行 curl：{}", e))?;
    if !out.status.success() {
        return Err(format!("请求更新源失败（curl 退出码 {:?}）", out.status.code()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

pub fn check(source: &str) -> Result<Option<UpdateInfo>, String> {
    let source = source.trim();
    if source.is_empty() {
        return Err("更新源为空".to_string());
    }
    let manifest_text = if is_url(source) {
        let url = if source.ends_with("update.json") {
            source.to_string()
        } else {
            join_source(source, MANIFEST_NAME)
        };
        curl_get_text(&url)?
    } else {
        let p = Path::new(source);
        let file = if p.is_dir() { p.join(MANIFEST_NAME) } else { p.to_path_buf() };
        std::fs::read_to_string(&file).map_err(|e| format!("无法读取更新清单 {}：{}", file.display(), e))?
    };
    let manifest: UpdateManifest =
        serde_json::from_str(&manifest_text).map_err(|e| format!("更新清单格式错误：{}", e))?;
    if !is_newer(&manifest.version, APP_VERSION) {
        return Ok(None);
    }
    let file = if manifest.file.trim().is_empty() {
        format!("FeiHuoLiuXing_{}_amd64.deb", manifest.version)
    } else {
        manifest.file.clone()
    };
    let installer = if is_url(source) {
        let base = source.trim_end_matches('/').trim_end_matches("update.json").trim_end_matches('/');
        PathBuf::from(format!("{}/{}", base, file))
    } else {
        let p = Path::new(source);
        let dir = if p.is_dir() { p } else { p.parent().unwrap_or(Path::new(".")) };
        dir.join(file)
    };
    let size = if is_url(source) {
        0
    } else {
        std::fs::metadata(&installer).map(|m| m.len()).unwrap_or(0)
    };
    Ok(Some(UpdateInfo {
        version: manifest.version,
        notes: manifest.notes,
        installer,
        size,
    }))
}

pub fn prepare(info: &UpdateInfo) -> Result<PathBuf, String> {
    let name = info
        .installer
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "feihuoliuxing_update.deb".to_string());
    let dest = std::env::temp_dir().join(format!("fhlx_update_{}", name));
    let s = info.installer.to_string_lossy().to_string();
    if is_url(&s) {
        let out = Command::new("curl")
            .args(["-fL", "--connect-timeout", "15", "-o"])
            .arg(&dest)
            .arg(&s)
            .output()
            .map_err(|e| format!("无法运行 curl：{}", e))?;
        if !out.status.success() {
            return Err("下载更新包失败，请检查网络连接".to_string());
        }
    } else if info.installer.is_file() {
        std::fs::copy(&info.installer, &dest).map_err(|e| format!("复制更新包失败：{}", e))?;
    } else {
        return Err(format!("更新包不存在：{}", info.installer.display()));
    }
    Ok(dest)
}

pub fn launch_installer(setup: &Path) -> Result<(), String> {
    let ext = setup
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "deb" => {
            let args = ["install", "-y", &setup.to_string_lossy()];
            let mut c = if crate::win::is_elevated() {
                Command::new("apt-get")
            } else {
                let mut pk = Command::new("pkexec");
                pk.arg("apt-get");
                pk
            };
            c.args(args);
            c.env("DEBIAN_FRONTEND", "noninteractive");
            let status = c.status().map_err(|e| format!("无法启动安装程序：{}", e))?;
            if status.success() {
                Ok(())
            } else {
                Err("安装程序返回失败".to_string())
            }
        }
        _ => {
            // AppImage 或其他可执行文件：赋予执行权限后启动
            let _ = Command::new("chmod").arg("+x").arg(setup).status();
            Command::new(setup)
                .spawn()
                .map(|_| ())
                .map_err(|e| format!("无法启动安装程序：{}", e))
        }
    }
}