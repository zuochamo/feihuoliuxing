use crate::model::APP_VERSION;
use crate::win;
use serde::Deserialize;
use std::path::{Path, PathBuf};

pub const UPDATE_SOURCE: &str = r"Z:\C软件整理\feihuoliuxing";
const MANIFEST_NAME: &str = "update.json";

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

fn resolve_source(source: &str) -> PathBuf {
    let direct = PathBuf::from(source);
    if direct.exists() {
        return direct;
    }
    let raw = source.trim();
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        // 提权后的进程有时看不到当前用户会话映射的网络盘符，尝试用 HKCU\Network 中的 UNC 路径回退。
        let letter = &raw[..1];
        let subkey = format!("Network\\{}", letter);
        if let Some(remote) = win::reg_read_string(win::HKEY_CURRENT_USER, &subkey, "RemotePath") {
            let remote = remote.trim();
            if !remote.is_empty() {
                let mut out = PathBuf::from(remote.trim_end_matches(['\\', '/']));
                let rest = raw[2..].trim_start_matches(['\\', '/']);
                for part in rest.split(['\\', '/']) {
                    if !part.is_empty() {
                        out.push(part);
                    }
                }
                if out.exists() {
                    return out;
                }
            }
        }
    }
    direct
}

fn parse_version(v: &str) -> Option<Vec<u64>> {
    let s = v.trim().trim_start_matches(['v', 'V']);
    let core = s.split(['-', '+']).next().unwrap_or(s);
    if core.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    for seg in core.split('.') {
        let digits: String = seg.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            return None;
        }
        parts.push(digits.parse::<u64>().ok()?);
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts)
    }
}

fn is_newer(remote: &str, current: &str) -> Option<bool> {
    let r = parse_version(remote)?;
    let c = parse_version(current)?;
    let n = r.len().max(c.len());
    for i in 0..n {
        let rv = r.get(i).copied().unwrap_or(0);
        let cv = c.get(i).copied().unwrap_or(0);
        if rv != cv {
            return Some(rv > cv);
        }
    }
    Some(false)
}

pub fn check(source: &str) -> Result<Option<UpdateInfo>, String> {
    let dir = resolve_source(source);
    if !dir.is_dir() {
        return Err(format!("更新源不可用：{}", dir.display()));
    }
    let manifest_path = dir.join(MANIFEST_NAME);
    let text = std::fs::read_to_string(&manifest_path)
        .map_err(|e| format!("无法读取更新清单 {}：{}", manifest_path.display(), e))?;
    let manifest: UpdateManifest = serde_json::from_str(&text)
        .map_err(|e| format!("更新清单格式错误：{}", e))?;
    let version = manifest
        .version
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();
    let newer = is_newer(&version, APP_VERSION)
        .ok_or_else(|| format!("更新清单版本号无效：{}", manifest.version))?;
    if !newer {
        return Ok(None);
    }
    let file = manifest.file.trim();
    if file.is_empty() {
        return Err("更新清单缺少安装包文件名".to_string());
    }
    let path = Path::new(file);
    if path.components().count() != 1
        || file.contains('/')
        || file.contains('\\')
        || file.contains("..")
    {
        return Err("更新清单中的安装包文件名无效".to_string());
    }
    let installer = dir.join(file);
    if !installer.is_file() {
        return Err(format!("更新包不存在：{}", installer.display()));
    }
    let size = std::fs::metadata(&installer).map(|m| m.len()).unwrap_or(0);
    Ok(Some(UpdateInfo {
        version,
        notes: manifest.notes.trim().to_string(),
        installer,
        size,
    }))
}

pub fn prepare(info: &UpdateInfo) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("FeiHuoLiuXing_Update");
    std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建更新临时目录：{}", e))?;
    let name = info
        .installer
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| format!("FeiHuoLiuXing_Setup_{}.exe", info.version));
    let dest = dir.join(name);
    let tmp = dest.with_extension("part");
    let _ = std::fs::remove_file(&tmp);
    std::fs::copy(&info.installer, &tmp)
        .map_err(|e| format!("复制更新安装包失败：{}", e))?;
    let _ = std::fs::remove_file(&dest);
    std::fs::rename(&tmp, &dest).map_err(|e| format!("准备更新安装包失败：{}", e))?;
    Ok(dest)
}

pub fn launch_installer(setup: &Path) -> Result<(), String> {
    if !setup.is_file() {
        return Err(format!("更新安装包不存在：{}", setup.display()));
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .ok_or_else(|| "无法获取当前程序目录".to_string())?;
    let pid = std::process::id();
    let mut cmd = std::process::Command::new(setup);
    cmd.arg("--silent")
        .arg("--update")
        .arg("--dir")
        .arg(&exe_dir)
        .arg("--pid")
        .arg(pid.to_string())
        .arg("--launch");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP);
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("无法启动更新安装程序：{}", e))
}

#[cfg(test)]
mod tests {
    use super::is_newer;

    #[test]
    fn compares_versions() {
        assert_eq!(is_newer("0.2.0", "0.1.0"), Some(true));
        assert_eq!(is_newer("0.2.0", "0.2.0"), Some(false));
        assert_eq!(is_newer("v1.10.0", "1.9.9"), Some(true));
        assert_eq!(is_newer("0.2", "0.2.0"), Some(false));
        assert_eq!(is_newer("bad", "0.1.0"), None);
    }
}
